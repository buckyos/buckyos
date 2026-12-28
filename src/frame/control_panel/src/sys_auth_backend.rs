use crate::{gateway_etc_dir, ControlPanelServer, PrincipalSession, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult, RPCSessionToken};
use buckyos_api::{
    get_buckyos_api_runtime, is_aiworkspace_host_label, is_system_delegation_target,
    is_system_login_target, token_auth_method, token_session_ceiling,
    validate_verify_hub_token_claims, zone_document_hostname, AccessDenial, AppDeploymentState,
    AppId, AppInstanceId, AuthTarget, BuckyOSRuntime, ControlPanelClient, CurrentIdentity,
    DelegateUserSessionResult, DenyReason, LoginByPasswordResponse, SessionCeiling, SessionScope,
    SystemServiceId, TokenPair, TokenPrincipalKind, TokenUse, UserSettings, UserState, UserType,
    AIWORKSPACE_GATEWAY_APP_KEY, AIWORKSPACE_UNIQUE_ID, CONTROL_PANEL_SERVICE_UNIQUE_ID,
};
use buckyos_http_server::{server_err, ServerError, ServerErrorCode, ServerResult, StreamInfo};
use buckyos_kit::buckyos_get_unix_timestamp;
use bytes::Bytes;
use http::header::{HOST, LOCATION, SET_COOKIE};
use http_body_util::combinators::BoxBody;
use log::{info, warn};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

const GATEWAY_SSO_SESSION_COOKIE: &str = "buckyos_session_token";
const GATEWAY_SSO_REFRESH_COOKIE: &str = "buckyos_refresh_token";
const PENDING_SSO_LOGIN_TTL_SECS: u64 = 60;
/// Gateway `app_info` key of `sys.<zone>`, the Desktop's host besides the Zone root.
const DESKTOP_SYS_HOST_KEY: &str = "sys";
const MAX_SAFE_JSON_INTEGER_U64: u64 = (1u64 << 53) - 1;
pub(super) const PREPARE_APP_LAUNCH_METHOD: &str = "auth.prepare_app_launch";
/// How long one look at an App's web service on this node waits for an answer.
const APP_WEB_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Serialize)]
struct AuthLoginResponse {
    #[serde(flatten)]
    login_result: LoginByPasswordResponse,
    sso_nonce: u64,
    identity: CurrentIdentity,
}

/// Control Panel methods a restricted Limited session (scope `account_self`)
/// reaches; each acts on the caller's own account only. `desktop.api` stands
/// for the desktop state and Desktop folder HTTP API.
const ACCOUNT_SELF_METHODS: [&str; 13] = [
    "auth.invite.set_password",
    PREPARE_APP_LAUNCH_METHOD,
    "ui.locale.get",
    "user.get",
    "user.profile.get",
    "user.profile.set",
    "user.preferences.get",
    "user.update",
    "user.change_password",
    "zone.presentation.get",
    "apps.list",
    "apps.availability.check",
    "desktop.api",
];

/// Methods every verified user session reaches, External included.
const ANY_SESSION_METHODS: [&str; 4] = ["auth.current_identity", "user.invite.accept", "auth.share.accept", "auth.share.identity"];

/// Expected outcomes of `auth.prepare_app_launch`. kRPC errors reach the browser as plain
/// text, so everything the desktop branches on travels as this status instead.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
enum AppLaunchResult {
    Ready {
        callback_url: String,
    },
    /// The App's web service does not answer yet; nothing was issued. Ask again.
    Starting,
    /// Waiting will not open the App: its nodes could not deploy or start it, or it is stopped.
    NotRunning {
        state: AppDeploymentState,
    },
    SourceSessionInactive,
    AccessDenied,
    InvalidTarget,
}

/// Where the Gateway of this node sends an App host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppWebRoute {
    /// The Gateway serves the App's files itself (a static web App).
    Gateway,
    /// A port on this node.
    Local(u16),
    /// Another node.
    Remote,
    /// No route yet: a new App the Gateway of this node has not picked up.
    Missing,
}

impl AppWebRoute {
    fn from_gateway_info(gateway_info: &Value, app_key: &str) -> Self {
        let Some(app_info) = gateway_info
            .get("app_info")
            .and_then(|apps| apps.get(app_key))
        else {
            return Self::Missing;
        };
        if app_info.get("dir_pkg_id").is_some() {
            return Self::Gateway;
        }
        let this_node = gateway_info
            .pointer("/node_info/this_node_id")
            .and_then(Value::as_str);
        let node = app_info.get("node_id").and_then(Value::as_str);
        match app_info
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
        {
            Some(port) if node.is_some() && node == this_node => Self::Local(port),
            _ => Self::Remote,
        }
    }

    /// The launch when no port on this node answered for the App, from the deployment the nodes report. Files the
    /// Gateway serves and an instance on another node cannot be asked, so the report of running is taken.
    fn waiting(self, state: AppDeploymentState) -> Option<AppLaunchResult> {
        match state {
            AppDeploymentState::DeployFailed
            | AppDeploymentState::StartFailed
            | AppDeploymentState::Stopped => Some(AppLaunchResult::NotRunning { state }),
            AppDeploymentState::Running if matches!(self, Self::Gateway | Self::Remote) => None,
            _ => Some(AppLaunchResult::Starting),
        }
    }
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct PrepareAppLaunchParams {
    /// The App instance the page belongs to — or, for a page of a system service on its own origin (an AI
    /// Workspace on `aiws-<id>.<zone>`), `service_id` instead.
    #[serde(default)]
    app_instance_id: Option<String>,
    #[serde(default)]
    service_id: Option<String>,
    redirect_url: String,
}

impl PrepareAppLaunchParams {
    /// What the caller asked to be signed into, for the log.
    fn target_name(&self) -> String {
        match (&self.app_instance_id, &self.service_id) {
            (Some(app), _) => app.clone(),
            (None, Some(service)) => format!("system:{service}"),
            (None, None) => String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct PendingSsoLogin {
    pub session_token: String,
    pub refresh_token: String,
    pub auth_target: AuthTarget,
    pub canonical_origin: String,
    pub canonical_redirect_url: String,
    pub created_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedSsoAuthTarget {
    pub(crate) auth_target: AuthTarget,
    pub(crate) canonical_origin: String,
    pub(crate) canonical_redirect_url: String,
}

#[derive(Debug)]
enum PendingSsoLookupResult {
    Found(PendingSsoLogin),
    Expired { created_at: u64, age_secs: u64 },
    Missing,
}

impl ControlPanelServer {
    pub(super) async fn handle_auth_describe_target(
        &self,
        req: RPCRequest,
    ) -> Result<RPCResponse, RPCErrors> {
        let redirect_url = Self::require_param_str(&req, "redirect_url")?;
        let runtime = get_buckyos_api_runtime()?;
        let resolved = Self::resolve_sso_auth_target(
            &redirect_url,
            Self::sso_zone_host(runtime)?.as_str(),
            !runtime.force_https,
            runtime.node_gateway_port,
        )?;
        let display_name = match &resolved.auth_target {
            AuthTarget::App { app_instance_id } => {
                let client = runtime.get_system_config_client().await?;
                let key = buckyos_api::user_app_spec_key(
                    app_instance_id.owner_user_id(),
                    app_instance_id.app_id(),
                );
                let spec = match client.get(&key).await {
                    Ok(value) => Some(serde_json::from_str::<buckyos_api::AppServiceSpec>(&value.value)
                        .map_err(|error| RPCErrors::ReasonError(error.to_string()))?),
                    Err(buckyos_api::SystemConfigError::KeyNotFound(_)) => None,
                    Err(error) => return Err(RPCErrors::ReasonError(error.to_string())),
                };
                spec.map(|spec| spec.app_doc.show_name)
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| app_instance_id.app_id().to_string())
            }
            AuthTarget::System { service_id } => match service_id.as_str() {
                "control-panel" => "Desktop".to_string(),
                "aiworkspace" => "AI Workspace".to_string(),
                "msg-center" => "Message Hub".to_string(),
                _ => buckyos_api::find_system_builtin_app(service_id.as_str())
                    .map(|app| app.show_name.to_string())
                    .unwrap_or_else(|| service_id.to_string()),
            },
        };
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "target": resolved.auth_target,
                "display_name": display_name,
            })),
            req.seq,
        ))
    }

    //这个不是kapi,只能在当前域名内调用
    pub(super) async fn handle_auth_login(
        &self,
        req: RPCRequest,
    ) -> Result<RPCResponse, RPCErrors> {
        let username = Self::require_param_str(&req, "username")?;
        let password = Self::require_param_str(&req, "password")?;
        let requested_appid = Self::param_str(&req, "appid");
        let redirect_url = Self::param_str(&req, "redirect_url");
        let login_nonce = req
            .params
            .get("login_nonce")
            .and_then(|value| value.as_u64())
            .or(Some(req.seq));

        let runtime: &buckyos_api::BuckyOSRuntime = get_buckyos_api_runtime()?;
        let resolved_target = match redirect_url.as_deref() {
            Some(redirect_url) => Some(Self::resolve_sso_auth_target(
                redirect_url,
                Self::sso_zone_host(runtime)?.as_str(),
                !runtime.force_https,
                runtime.node_gateway_port,
            )?),
            None => None,
        };
        let auth_target = match resolved_target.as_ref() {
            Some(resolved) => resolved.auth_target.clone(),
            None => serde_json::from_value::<AuthTarget>(
                req.params.get("target").cloned().ok_or_else(|| {
                    RPCErrors::ParseRequestError(
                        "direct login requires a structured target".to_string(),
                    )
                })?,
            )
            .map_err(|error| {
                RPCErrors::ParseRequestError(format!("invalid login target: {error}"))
            })?,
        };
        if let Some(requested_appid) = requested_appid.as_deref() {
            if requested_appid != auth_target.appid_claim() {
                return Err(RPCErrors::ParseRequestError(format!(
                    "appid `{requested_appid}` does not match redirect target `{}`",
                    auth_target.appid_claim()
                )));
            }
        }
        let verify_hub_client = runtime.get_verify_hub_client().await?;
        let login_result = verify_hub_client
            .login_by_password(username.clone(), password, auth_target.clone(), login_nonce)
            .await?;
        let sso_nonce = match resolved_target.as_ref() {
            Some(resolved) => {
                let nonce = self
                    .store_new_pending_sso_login(
                        login_result.session_token.clone(),
                        login_result.refresh_token.clone(),
                        resolved,
                    )
                    .await;
                info!(
                    "prepared pending sso login pid={} username='{}' principal_kind='user' target='{}' origin='{}'",
                    std::process::id(),
                    username,
                    auth_target.canonical_key(),
                    resolved.canonical_origin
                );
                nonce
            }
            None => 0,
        };
        let identity = self
            .current_identity_for_token(&login_result.session_token)
            .await?;
        let response = AuthLoginResponse {
            login_result,
            sso_nonce,
            identity,
        };

        Ok(RPCResponse::new(
            RPCResult::Success(json!(response)),
            req.seq,
        ))
    }

    /// Desktop app launch: exchanges the caller's Control Panel user session for a session of
    /// the target App instance and parks it behind a one-time `/sso_callback` on the App host.
    pub(super) async fn handle_auth_prepare_app_launch(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let source_token = Self::extract_rpc_session_token(&req)
            .ok_or_else(|| RPCErrors::InvalidToken("missing session token".to_string()))?;
        if !principal.is_control_panel_session || RPCSessionToken::from_string(&source_token)?.sudo
        {
            return Err(RPCErrors::NoPermission(
                "app launch requires a Control Panel user session".to_string(),
            ));
        }
        let params: PrepareAppLaunchParams = Self::typed_params(&req)?;
        if principal.session.is_external
            && (params.service_id.as_deref() != Some(AIWORKSPACE_UNIQUE_ID)
                || params.app_instance_id.is_some())
        {
            return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed)
                .at(CONTROL_PANEL_SERVICE_UNIQUE_ID, PREPARE_APP_LAUNCH_METHOD)
                .into_rpc_error());
        }
        let result = self
            .prepare_app_launch(principal.username.as_str(), &source_token, &params)
            .await?;
        info!(
            "prepare_app_launch user='{}' target='{}' status={}",
            principal.username,
            params.target_name(),
            Self::app_launch_status_name(&result)
        );
        Ok(Self::app_launch_response(result, req.seq))
    }

    /// The dispatcher's authentication rejected the caller's token outright: for the launch
    /// method that is the expected "sign in again" outcome, not an error.
    pub(super) fn app_launch_source_inactive_response(seq: u64) -> RPCResponse {
        Self::app_launch_response(AppLaunchResult::SourceSessionInactive, seq)
    }

    fn app_launch_response(result: AppLaunchResult, seq: u64) -> RPCResponse {
        RPCResponse::new(RPCResult::Success(json!(result)), seq)
    }

    fn app_launch_status_name(result: &AppLaunchResult) -> &'static str {
        match result {
            AppLaunchResult::Ready { .. } => "ready",
            AppLaunchResult::Starting => "starting",
            AppLaunchResult::NotRunning { .. } => "not_running",
            AppLaunchResult::SourceSessionInactive => "source_session_inactive",
            AppLaunchResult::AccessDenied => "access_denied",
            AppLaunchResult::InvalidTarget => "invalid_target",
        }
    }

    async fn prepare_app_launch(
        &self,
        user_id: &str,
        source_token: &str,
        params: &PrepareAppLaunchParams,
    ) -> Result<AppLaunchResult, RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        let zone_host = Self::sso_zone_host(runtime)?;
        let resolved = Self::resolve_sso_auth_target(
            params.redirect_url.as_str(),
            zone_host.as_str(),
            !runtime.force_https,
            runtime.node_gateway_port,
        );
        let app = match params
            .app_instance_id
            .as_deref()
            .map(str::parse::<AppInstanceId>)
        {
            Some(Ok(app_instance_id)) => Self::parse_sso_redirect_url(
                params.redirect_url.as_str(),
                zone_host.as_str(),
                !runtime.force_https,
                runtime.node_gateway_port,
            )
            .ok()
            .filter(|(_, _, is_zone_root)| !is_zone_root)
            .map(|(_, app_key, _)| (app_instance_id, app_key)),
            _ => None,
        };
        let route = match &app {
            Some((_, app_key)) => Some(AppWebRoute::from_gateway_info(
                &Self::read_node_gateway_info()?,
                app_key,
            )),
            None => None,
        };
        let resolved = Self::resolve_app_launch_target(params, resolved)?;
        if let (Some((app_instance_id, app_key)), Some(route)) = (&app, route) {
            if resolved.is_some() || route == AppWebRoute::Missing {
                if let Some(waiting) =
                    Self::app_launch_wait(user_id, app_instance_id, app_key, route).await?
                {
                    return Ok(waiting);
                }
            }
        }
        let Some(resolved) = resolved else {
            return Ok(AppLaunchResult::InvalidTarget);
        };
        let verify_hub_client = runtime.get_verify_hub_client().await?;
        let token_pair = match verify_hub_client
            .delegate_user_session(source_token, resolved.auth_target.clone())
            .await?
        {
            DelegateUserSessionResult::Issued(token_pair) => token_pair,
            DelegateUserSessionResult::SourceInactive => {
                return Ok(AppLaunchResult::SourceSessionInactive);
            }
            DelegateUserSessionResult::AccessDenied => return Ok(AppLaunchResult::AccessDenied),
        };
        if let Err(error) =
            Self::validate_delegated_token_pair(&token_pair, user_id, &resolved.auth_target)
        {
            if let Err(logout_error) = verify_hub_client.logout(&token_pair.refresh_token).await {
                warn!("failed to revoke rejected delegated session: {logout_error}");
            }
            return Err(error);
        }
        let nonce = self
            .store_new_pending_sso_login(
                token_pair.session_token,
                token_pair.refresh_token,
                &resolved,
            )
            .await;
        Ok(AppLaunchResult::Ready {
            callback_url: Self::sso_callback_url(&resolved, nonce)?,
        })
    }

    /// Before any session is issued, the installed deployment must be served: `None` once it is (a static App when
    /// the Gateway has switched to its files; a port on this node is asked over HTTP, as the Gateway will).
    /// Otherwise the launch waits or fails on what the nodes report. A user who may not use the App learns nothing
    /// of its state.
    async fn app_launch_wait(
        user_id: &str,
        app_instance_id: &AppInstanceId,
        app_key: &str,
        route: AppWebRoute,
    ) -> Result<Option<AppLaunchResult>, RPCErrors> {
        let resolver = Self::app_availability_resolver().await?;
        let installation = match resolver.resolve_installation(app_instance_id).await {
            Ok(installation) => installation,
            Err(RPCErrors::KeyNotExist(_)) => return Ok(Some(AppLaunchResult::InvalidTarget)),
            Err(error) => return Err(error),
        };
        if route == AppWebRoute::Missing
            && !crate::app_servcie_mgr::app_web_hosts(&installation)
                .iter()
                .any(|host| host.eq_ignore_ascii_case(app_key))
        {
            return Ok(Some(AppLaunchResult::InvalidTarget));
        }
        match resolver.check_user(user_id, app_instance_id).await {
            Ok(decision) if decision.allowed => {}
            Ok(_) | Err(RPCErrors::KeyNotExist(_) | RPCErrors::NoPermission(_)) => {
                return Ok(Some(AppLaunchResult::AccessDenied));
            }
            Err(error) => return Err(error),
        }
        if installation.spec.spec_config.rdb_upgrade.is_some() {
            let status = crate::app_servcie_mgr::upgrade_status(&installation.spec)?;
            if !status.as_ref().is_some_and(|s| {
                s.active_deployment.as_ref() == Some(&installation.spec.deployment)
            }) {
                return Ok(Some(AppLaunchResult::Starting));
            }
        }
        if let AppWebRoute::Local(port) = route {
            if Self::app_web_port_answers(port).await {
                return Ok(None);
            }
        }
        let state = if route == AppWebRoute::Gateway {
            crate::app_servcie_mgr::static_web_state(&installation.spec).await?
        } else {
            crate::app_servcie_mgr::app_deployment(&installation.spec)
                .await?
                .state
        };
        Ok(route.waiting(state))
    }

    /// Any HTTP answer counts, and so does a request the service took and is still working on: the Gateway waits for
    /// it too. A port forwarder takes the connection before the service behind it listens, then drops it, so an open
    /// port alone does not.
    async fn app_web_port_answers(port: u16) -> bool {
        static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
        let client = CLIENT.get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .pool_max_idle_per_host(0)
                .connect_timeout(APP_WEB_PROBE_TIMEOUT)
                .timeout(APP_WEB_PROBE_TIMEOUT)
                .build()
                .map_err(|error| warn!("app web probe client unavailable: {error}"))
                .ok()
        });
        let Some(client) = client else {
            return true;
        };
        match client.get(format!("http://127.0.0.1:{port}/")).send().await {
            Ok(_) => true,
            Err(error) => error.is_timeout() && !error.is_connect(),
        }
    }

    /// `None` when the URL is not this Zone's Gateway route of exactly the requested target — the App
    /// instance, or a system service that may be delegated to (AI Workspace pages on their own origin);
    /// route lookups that fail for other reasons stay errors.
    fn resolve_app_launch_target(
        params: &PrepareAppLaunchParams,
        resolved: Result<ResolvedSsoAuthTarget, RPCErrors>,
    ) -> Result<Option<ResolvedSsoAuthTarget>, RPCErrors> {
        let resolved = match resolved {
            Ok(resolved) => resolved,
            Err(RPCErrors::ParseRequestError(_) | RPCErrors::NoPermission(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let expected = match (&params.app_instance_id, &params.service_id) {
            (Some(app_instance_id), _) => match app_instance_id.parse::<AppInstanceId>() {
                Ok(app_instance_id) => AuthTarget::app(app_instance_id),
                Err(_) => return Ok(None),
            },
            (None, Some(service_id)) => match service_id.parse::<SystemServiceId>() {
                Ok(service_id) if is_system_delegation_target(service_id.as_str()) => {
                    AuthTarget::system(service_id)
                }
                _ => return Ok(None),
            },
            (None, None) => return Ok(None),
        };
        Ok((resolved.auth_target == expected).then_some(resolved))
    }

    fn validate_delegated_token_pair(
        token_pair: &TokenPair,
        user_id: &str,
        target: &AuthTarget,
    ) -> Result<(), RPCErrors> {
        Self::validate_sso_token_pair(
            &token_pair.session_token,
            &token_pair.refresh_token,
            target,
        )?;
        let now = buckyos_get_unix_timestamp();
        for (token, token_use) in [
            (&token_pair.session_token, TokenUse::Session),
            (&token_pair.refresh_token, TokenUse::Refresh),
        ] {
            let parsed = RPCSessionToken::from_string(token)?;
            let claims = validate_verify_hub_token_claims(&parsed, token_use)?;
            if claims.principal_kind != TokenPrincipalKind::User
                || parsed.sub.as_deref() != Some(user_id)
                || !parsed.exp.map(|exp| exp > now).unwrap_or(false)
            {
                return Err(RPCErrors::InvalidToken(
                    "delegated token pair does not belong to the launching user".to_string(),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn sso_callback_url(
        resolved: &ResolvedSsoAuthTarget,
        nonce: u64,
    ) -> Result<String, RPCErrors> {
        let mut url =
            url::Url::parse(format!("{}/sso_callback", resolved.canonical_origin).as_str())
                .map_err(|error| {
                    RPCErrors::ReasonError(format!("invalid callback origin: {error}"))
                })?;
        url.query_pairs_mut()
            .append_pair("nonce", nonce.to_string().as_str())
            .append_pair("redirect_url", resolved.canonical_redirect_url.as_str());
        Ok(url.to_string())
    }

    //handle sso_callback(callbback_nonce) ，特殊的get方法
    // 如果有nonce,说明是登录成功的返回，把RefrechTokens写入HttpOnly Cookie中
    pub(super) async fn serve_sso_callback(
        &self,
        req: http::Request<BoxBody<Bytes, ServerError>>,
        _info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        //uri like : /sso_callback?nonce=1234567890&redirect_url=https://example.com
        // get nonce from query
        // load refresh_token by nonce from memory
        // set HttpOnly Cookie with refresh_token
        // redirect to redirect_url
        let redirect_url = Self::http_query_param(&req, "redirect_url").ok_or_else(|| {
            server_err!(
                ServerErrorCode::BadRequest,
                "Missing redirect_url in sso callback"
            )
        })?;
        let nonce = Self::http_query_param(&req, "nonce")
            .and_then(|value| value.trim().parse::<u64>().ok())
            .ok_or_else(|| {
                server_err!(ServerErrorCode::BadRequest, "Missing nonce in sso callback")
            })?;
        info!(
            "received sso_callback pid={} host='{}'",
            std::process::id(),
            req.headers()
                .get(HOST)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
        );

        let pending = match self.take_pending_sso_login(nonce).await {
            PendingSsoLookupResult::Found(pending) => pending,
            PendingSsoLookupResult::Expired {
                created_at,
                age_secs,
            } => {
                return Err(server_err!(
                    ServerErrorCode::BadRequest,
                    "SSO login callback expired: created_at={} age_secs={} ttl_secs={}",
                    created_at,
                    age_secs,
                    PENDING_SSO_LOGIN_TTL_SECS
                ));
            }
            PendingSsoLookupResult::Missing => {
                return Err(server_err!(
                    ServerErrorCode::BadRequest,
                    "SSO login callback nonce is unknown"
                ));
            }
        };
        let runtime = get_buckyos_api_runtime().map_err(Self::rpc_to_server_error)?;
        let validation = (|| -> Result<(), RPCErrors> {
            let zone_host = Self::sso_zone_host(runtime)?;
            let callback_target = Self::resolve_sso_auth_target(
                redirect_url.as_str(),
                zone_host.as_str(),
                !runtime.force_https,
                runtime.node_gateway_port,
            )?;
            let request_origin =
                Self::request_origin(&req, !runtime.force_https, runtime.node_gateway_port)?;
            let request_target = Self::resolve_sso_auth_target(
                format!("{request_origin}/").as_str(),
                zone_host.as_str(),
                !runtime.force_https,
                runtime.node_gateway_port,
            )?;
            Self::validate_sso_callback_binding(&callback_target, &request_target, &pending)?;
            let session = RPCSessionToken::from_string(&pending.session_token)?;
            let session_claims = validate_verify_hub_token_claims(&session, TokenUse::Session)?;
            let refresh = RPCSessionToken::from_string(&pending.refresh_token)?;
            let refresh_claims = validate_verify_hub_token_claims(&refresh, TokenUse::Refresh)?;
            if session.sudo
                || session_claims.target != pending.auth_target
                || refresh_claims.target != pending.auth_target
            {
                return Err(RPCErrors::InvalidToken(
                    "pending SSO token pair does not match its delivery target".to_string(),
                ));
            }
            Ok(())
        })();
        if let Err(error) = validation {
            self.revoke_pending_sso_login(&pending).await;
            return Err(Self::rpc_to_server_error(error));
        }
        info!(
            "sso_callback delivering target='{}' origin='{}'",
            pending.auth_target.canonical_key(),
            pending.canonical_origin
        );
        let cookies = Self::build_sso_cookie_headers(
            &req,
            pending.session_token.as_str(),
            pending.refresh_token.as_str(),
        )?;
        let mut response = http::Response::builder()
            .status(http::StatusCode::FOUND)
            .header(http::header::CACHE_CONTROL, "no-store")
            .header(LOCATION, pending.canonical_redirect_url.as_str());
        for cookie in cookies {
            response = response.header(SET_COOKIE, cookie);
        }

        response
            .body(Self::boxed_http_body(Vec::new()))
            .map_err(|error| {
                server_err!(
                    ServerErrorCode::InvalidData,
                    "Failed to build sso callback redirect: {}",
                    error
                )
            })
    }

    //handle sso_refresh
    // cooke中必然有refresh_token, 刷新refresh_token+返回access_token+用户信息
    pub(super) async fn serve_sso_refresh(
        &self,
        req: http::Request<BoxBody<Bytes, ServerError>>,
        _info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        //uri like : /sso_refresh
        // get refresh_token from HttpOnly Cookie
        // if need, refresh refresh_token by verify_hub
        // generate new access_token+user_info
        // set http only cookie with new refresh_token
        // return access_token+user_info
        let refresh_token = match Self::extract_http_cookie(&req, GATEWAY_SSO_REFRESH_COOKIE) {
            Some(value) => value,
            None => {
                warn!("sso_refresh missing refresh token cookie");
                return Self::build_http_json_response(
                    http::StatusCode::UNAUTHORIZED,
                    json!({ "error": "missing refresh token cookie" }),
                );
            }
        };
        info!("sso_refresh received refresh token cookie");
        let runtime = get_buckyos_api_runtime().map_err(Self::rpc_to_server_error)?;
        let expected_target = match (|| -> Result<AuthTarget, RPCErrors> {
            let parsed = RPCSessionToken::from_string(&refresh_token)?;
            let claims = validate_verify_hub_token_claims(&parsed, TokenUse::Refresh)?;
            let request_origin =
                Self::request_origin(&req, !runtime.force_https, runtime.node_gateway_port)?;
            let current_route = Self::resolve_sso_auth_target(
                format!("{request_origin}/").as_str(),
                Self::sso_zone_host(runtime)?.as_str(),
                !runtime.force_https,
                runtime.node_gateway_port,
            )?;
            Self::validate_sso_refresh_route(&current_route, &claims.target)?;
            Ok(claims.target)
        })() {
            Ok(target) => target,
            Err(error) => return Self::build_sso_auth_error_response(&req, &error),
        };
        match self.refresh_auth_tokens(refresh_token.as_str()).await {
            Ok(token_pair) => {
                if let Err(error) = Self::validate_sso_token_pair(
                    &token_pair.session_token,
                    &token_pair.refresh_token,
                    &expected_target,
                ) {
                    return Self::build_sso_auth_error_response(&req, &error);
                }
                // The rotated pair goes out whatever happens next: losing it would sign
                // the browser out once the refresh grace period ends.
                let cookies = Self::build_sso_cookie_headers(
                    &req,
                    token_pair.session_token.as_str(),
                    token_pair.refresh_token.as_str(),
                )?;
                let identity = self
                    .current_identity_for_token(token_pair.session_token.as_str())
                    .await;
                let (status, body) =
                    Self::sso_refresh_body(token_pair.session_token.as_str(), identity);
                let mut response = http::Response::builder()
                    .status(status)
                    .header(http::header::CONTENT_TYPE, "application/json")
                    .header(http::header::CACHE_CONTROL, "no-store");
                for cookie in cookies {
                    response = response.header(SET_COOKIE, cookie);
                }
                let body = serde_json::to_vec(&body).map_err(|error| {
                    server_err!(
                        ServerErrorCode::InvalidData,
                        "Failed to serialize sso refresh response: {}",
                        error
                    )
                })?;
                response.body(Self::boxed_http_body(body)).map_err(|error| {
                    server_err!(
                        ServerErrorCode::InvalidData,
                        "Failed to build sso refresh response: {}",
                        error
                    )
                })
            }
            Err(error) => Self::build_sso_auth_error_response(&req, &error),
        }
    }

    /// `/sso_refresh` body: the new session and identity, or 503 when the identity
    /// cannot be built (the error keeps its D-4 `code` / `data`).
    fn sso_refresh_body(
        session_token: &str,
        identity: Result<CurrentIdentity, RPCErrors>,
    ) -> (http::StatusCode, Value) {
        match identity {
            Ok(identity) => (
                http::StatusCode::OK,
                json!({ "session_token": session_token, "identity": identity }),
            ),
            Err(error) => {
                warn!("sso_refresh rotated the session but has no identity: {error}");
                let mut body = json!({ "error": error.to_string() });
                if let Some(detail) = error.detail() {
                    body["code"] = json!(detail.code);
                    if let Some(data) = detail.data.as_ref() {
                        body["data"] = data.clone();
                    }
                }
                (http::StatusCode::SERVICE_UNAVAILABLE, body)
            }
        }
    }

    //handle sso_logout 这个是标准的krpc/post方法
    pub(super) async fn serve_sso_logout(
        &self,
        req: http::Request<BoxBody<Bytes, ServerError>>,
        _info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        //uri like : /sso_logout
        // get refresh_token from HttpOnly Cookie
        // logout refresh_token by verify_hub
        // clear HttpOnly Cookie
        // return ok
        if let Some(refresh_token) = Self::extract_http_cookie(&req, GATEWAY_SSO_REFRESH_COOKIE) {
            info!("sso_logout received refresh token cookie");
            let runtime = get_buckyos_api_runtime().map_err(Self::rpc_to_server_error)?;
            let verify_hub_client = runtime
                .get_verify_hub_client()
                .await
                .map_err(Self::rpc_to_server_error)?;
            let _ = verify_hub_client.logout(refresh_token.as_str()).await;
        }

        let mut response = http::Response::builder()
            .status(http::StatusCode::OK)
            .header(http::header::CONTENT_TYPE, "application/json")
            .header(http::header::CACHE_CONTROL, "no-store");
        for cookie in Self::build_clear_auth_cookie_headers(&req) {
            response = response.header(SET_COOKIE, cookie);
        }
        let body = serde_json::to_vec(&json!({ "ok": true })).map_err(|error| {
            server_err!(
                ServerErrorCode::InvalidData,
                "Failed to serialize sso logout response: {}",
                error
            )
        })?;
        response.body(Self::boxed_http_body(body)).map_err(|error| {
            server_err!(
                ServerErrorCode::InvalidData,
                "Failed to build sso logout response: {}",
                error
            )
        })
    }

    pub(super) fn normalize_session_token(token: Option<String>) -> Option<String> {
        token
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    async fn refresh_auth_tokens(
        &self,
        refresh_token: &str,
    ) -> Result<buckyos_api::TokenPair, RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        let verify_hub_client = runtime.get_verify_hub_client().await?;
        verify_hub_client.refresh_token(refresh_token).await
    }

    async fn revoke_pending_sso_login(&self, pending: &PendingSsoLogin) {
        let result = async {
            let runtime = get_buckyos_api_runtime()?;
            let client = runtime.get_verify_hub_client().await?;
            client.logout(&pending.refresh_token).await
        }
        .await;
        if let Err(error) = result {
            warn!("failed to revoke rejected pending SSO login: {error}");
        }
    }

    pub(crate) async fn store_new_pending_sso_login(
        &self,
        session_token: String,
        refresh_token: String,
        resolved: &ResolvedSsoAuthTarget,
    ) -> u64 {
        // The browser reads the nonce through JSON as a JS number, so keep it within
        // Number.MAX_SAFE_INTEGER to avoid precision loss in the callback URL.
        // Use OS-backed randomness so the nonce is not guessable within the short callback TTL.
        let nonce = (OsRng.next_u64() & MAX_SAFE_JSON_INTEGER_U64).max(1);
        self.store_pending_sso_login(
            nonce,
            PendingSsoLogin {
                session_token,
                refresh_token,
                auth_target: resolved.auth_target.clone(),
                canonical_origin: resolved.canonical_origin.clone(),
                canonical_redirect_url: resolved.canonical_redirect_url.clone(),
                created_at: buckyos_get_unix_timestamp(),
            },
        )
        .await;
        nonce
    }

    async fn store_pending_sso_login(&self, nonce: u64, pending: PendingSsoLogin) {
        let now = buckyos_get_unix_timestamp();
        let mut cache = self.pending_sso_logins.lock().await;
        let before_len = cache.len();
        cache.retain(|_, value| now.saturating_sub(value.created_at) <= PENDING_SSO_LOGIN_TTL_SECS);
        let evicted = before_len.saturating_sub(cache.len());
        let created_at = pending.created_at;
        cache.insert(nonce, pending);
        info!(
            "store pending sso login pid={} created_at={} now={} ttl_secs={} cache_before={} evicted={} cache_after={} cache=[{}]",
            std::process::id(),
            created_at,
            now,
            PENDING_SSO_LOGIN_TTL_SECS,
            before_len,
            evicted,
            cache.len(),
            Self::summarize_pending_sso_logins(&cache, now)
        );
    }

    async fn take_pending_sso_login(&self, nonce: u64) -> PendingSsoLookupResult {
        let now = buckyos_get_unix_timestamp();
        let mut cache = self.pending_sso_logins.lock().await;
        let before_len = cache.len();
        let target_state = cache
            .get(&nonce)
            .map(|value| (value.created_at, now.saturating_sub(value.created_at)));
        cache.retain(|_, value| now.saturating_sub(value.created_at) <= PENDING_SSO_LOGIN_TTL_SECS);
        let evicted = before_len.saturating_sub(cache.len());
        if let Some((created_at, age_secs)) = target_state {
            if age_secs > PENDING_SSO_LOGIN_TTL_SECS {
                warn!(
                    "pending sso login expired pid={} created_at={} now={} age_secs={} ttl_secs={} cache_before={} evicted={} cache_after={} cache=[{}]",
                    std::process::id(),
                    created_at,
                    now,
                    age_secs,
                    PENDING_SSO_LOGIN_TTL_SECS,
                    before_len,
                    evicted,
                    cache.len(),
                    Self::summarize_pending_sso_logins(&cache, now)
                );
                return PendingSsoLookupResult::Expired {
                    created_at,
                    age_secs,
                };
            }
        }

        match cache.remove(&nonce) {
            Some(pending) => {
                info!(
                    "take pending sso login hit pid={} created_at={} now={} age_secs={} cache_before={} evicted={} cache_after={} cache=[{}]",
                    std::process::id(),
                    pending.created_at,
                    now,
                    now.saturating_sub(pending.created_at),
                    before_len,
                    evicted,
                    cache.len(),
                    Self::summarize_pending_sso_logins(&cache, now)
                );
                PendingSsoLookupResult::Found(pending)
            }
            None => {
                warn!(
                    "take pending sso login miss pid={} now={} ttl_secs={} cache_before={} evicted={} cache_after={} cache=[{}]",
                    std::process::id(),
                    now,
                    PENDING_SSO_LOGIN_TTL_SECS,
                    before_len,
                    evicted,
                    cache.len(),
                    Self::summarize_pending_sso_logins(&cache, now)
                );
                PendingSsoLookupResult::Missing
            }
        }
    }

    fn summarize_pending_sso_logins(cache: &HashMap<u64, PendingSsoLogin>, now: u64) -> String {
        let mut entries = cache
            .values()
            .map(|value| {
                format!(
                    "{}:{}s",
                    value.auth_target.canonical_key(),
                    now.saturating_sub(value.created_at)
                )
            })
            .collect::<Vec<_>>();
        entries.sort();
        if entries.len() > 8 {
            entries.truncate(8);
            entries.push("...".to_string());
        }
        if entries.is_empty() {
            "empty".to_string()
        } else {
            entries.join(", ")
        }
    }

    pub(crate) fn http_query_param(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
        key: &str,
    ) -> Option<String> {
        let query = req.uri().query()?;
        url::form_urlencoded::parse(query.as_bytes())
            .find_map(|(param_key, value)| {
                if param_key == key {
                    Some(value.into_owned())
                } else {
                    None
                }
            })
            .and_then(|value| Self::normalize_session_token(Some(value)))
    }

    /// Subjects of the SSO session and refresh cookies the browser already holds,
    /// read without verification or expiry checks: they only ever refuse a delivery.
    pub(crate) fn sso_cookie_subjects(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
    ) -> Vec<String> {
        [GATEWAY_SSO_SESSION_COOKIE, GATEWAY_SSO_REFRESH_COOKIE]
            .into_iter()
            .filter_map(|name| Self::extract_http_cookie(req, name))
            .filter_map(|token| RPCSessionToken::from_string(&token).ok()?.sub)
            .map(|subject| subject.trim().to_string())
            .filter(|subject| !subject.is_empty())
            .collect()
    }

    pub(crate) fn extract_http_cookie(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
        cookie_name: &str,
    ) -> Option<String> {
        req.headers()
            .get(http::header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|raw| {
                raw.split(';').find_map(|segment| {
                    let mut parts = segment.trim().splitn(2, '=');
                    let key = parts.next()?.trim();
                    let value = parts.next()?.trim();
                    if key != cookie_name || value.is_empty() {
                        return None;
                    }
                    Some(value.to_string())
                })
            })
            .and_then(|value| Self::normalize_session_token(Some(value)))
    }

    fn request_is_secure(req: &http::Request<BoxBody<Bytes, ServerError>>) -> bool {
        if let Some(value) = req.headers().get("X-Forwarded-Proto") {
            if let Ok(proto) = value.to_str() {
                return proto
                    .split(',')
                    .next()
                    .map(|value| value.trim().eq_ignore_ascii_case("https"))
                    .unwrap_or(false);
            }
        }

        if let Some(value) = req.headers().get("Forwarded") {
            if let Ok(forwarded) = value.to_str() {
                for item in forwarded.split(';').flat_map(|segment| segment.split(',')) {
                    let item = item.trim();
                    if let Some(proto) = item.strip_prefix("proto=") {
                        return proto.trim().eq_ignore_ascii_case("https");
                    }
                }
            }
        }

        false
    }

    pub(crate) fn request_origin(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
        allow_http: bool,
        gateway_port: u16,
    ) -> Result<String, RPCErrors> {
        let scheme = if Self::request_is_secure(req) {
            "https"
        } else if allow_http {
            "http"
        } else {
            return Err(RPCErrors::ParseRequestError(
                "callback request is not HTTPS".to_string(),
            ));
        };
        let authority = req
            .headers()
            .get(HOST)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RPCErrors::ParseRequestError("request is missing Host".to_string()))?;
        let url =
            url::Url::parse(format!("{scheme}://{authority}/").as_str()).map_err(|error| {
                RPCErrors::ParseRequestError(format!("invalid request origin: {error}"))
            })?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(RPCErrors::ParseRequestError(
                "request origin cannot contain credentials".to_string(),
            ));
        }
        if let Some(port) = url.port() {
            if !(allow_http && port == gateway_port) {
                return Err(RPCErrors::ParseRequestError(format!(
                    "request origin port {port} is not exposed by the gateway"
                )));
            }
        }
        Ok(url.origin().ascii_serialization())
    }

    fn token_max_age(token: &str) -> Option<u64> {
        let parsed = RPCSessionToken::from_string(token).ok()?;
        let exp = parsed.exp?;
        Some(exp.saturating_sub(buckyos_get_unix_timestamp()))
    }

    fn build_host_cookie_header(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
        name: &str,
        value: Option<&str>,
        http_only: bool,
        max_age: Option<u64>,
    ) -> String {
        let mut parts = vec![match value {
            Some(value) => format!("{}={}", name, value),
            None => format!("{}=", name),
        }];
        parts.push("Path=/".to_string());
        parts.push("SameSite=Lax".to_string());
        if let Some(max_age) = max_age {
            parts.push(format!("Max-Age={}", max_age));
        } else {
            parts.push("Max-Age=0".to_string());
            parts.push("Expires=Thu, 01 Jan 1970 00:00:00 GMT".to_string());
        }
        if http_only {
            parts.push("HttpOnly".to_string());
        }
        if Self::request_is_secure(req) {
            parts.push("Secure".to_string());
        }
        parts.join("; ")
    }

    fn build_refresh_cookie_header(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
        value: Option<&str>,
        max_age: Option<u64>,
    ) -> String {
        Self::build_host_cookie_header(req, GATEWAY_SSO_REFRESH_COOKIE, value, true, max_age)
    }

    fn build_session_cookie_headers(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
        session_token: &str,
    ) -> ServerResult<Vec<String>> {
        let max_age = Self::token_max_age(session_token).ok_or_else(|| {
            server_err!(
                ServerErrorCode::BadRequest,
                "session token is missing expiration"
            )
        })?;
        Ok(vec![Self::build_host_cookie_header(
            req,
            GATEWAY_SSO_SESSION_COOKIE,
            Some(session_token),
            false,
            Some(max_age),
        )])
    }

    pub(crate) fn build_sso_cookie_headers(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
        session_token: &str,
        refresh_token: &str,
    ) -> ServerResult<Vec<String>> {
        let mut headers = Self::build_session_cookie_headers(req, session_token)?;
        let refresh_max_age = Self::token_max_age(refresh_token).ok_or_else(|| {
            server_err!(
                ServerErrorCode::BadRequest,
                "refresh token is missing expiration"
            )
        })?;
        headers.push(Self::build_refresh_cookie_header(
            req,
            Some(refresh_token),
            Some(refresh_max_age),
        ));
        Ok(headers)
    }

    fn build_clear_auth_cookie_headers(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
    ) -> Vec<String> {
        vec![
            Self::build_host_cookie_header(req, GATEWAY_SSO_SESSION_COOKIE, None, false, None),
            Self::build_refresh_cookie_header(req, None, None),
        ]
    }

    fn auth_error_status(error: &RPCErrors) -> http::StatusCode {
        match error {
            RPCErrors::InvalidToken(_)
            | RPCErrors::InvalidPassword
            | RPCErrors::NoPermission(_) => http::StatusCode::UNAUTHORIZED,
            RPCErrors::ParseRequestError(_) => http::StatusCode::BAD_REQUEST,
            _ => http::StatusCode::BAD_REQUEST,
        }
    }

    pub(crate) fn validate_sso_token_pair(
        session_token: &str,
        refresh_token: &str,
        expected_target: &AuthTarget,
    ) -> Result<(), RPCErrors> {
        let session = RPCSessionToken::from_string(session_token)?;
        let session_claims = validate_verify_hub_token_claims(&session, TokenUse::Session)?;
        let refresh = RPCSessionToken::from_string(refresh_token)?;
        let refresh_claims = validate_verify_hub_token_claims(&refresh, TokenUse::Refresh)?;
        if session.sudo
            || session_claims.target != *expected_target
            || refresh_claims.target != *expected_target
        {
            return Err(RPCErrors::InvalidToken(
                "SSO token pair target or use mismatch".to_string(),
            ));
        }
        Ok(())
    }

    fn validate_sso_callback_binding(
        callback_target: &ResolvedSsoAuthTarget,
        request_target: &ResolvedSsoAuthTarget,
        pending: &PendingSsoLogin,
    ) -> Result<(), RPCErrors> {
        if callback_target.auth_target != pending.auth_target
            || request_target.auth_target != pending.auth_target
            || callback_target.canonical_origin != pending.canonical_origin
            || request_target.canonical_origin != pending.canonical_origin
            || callback_target.canonical_redirect_url != pending.canonical_redirect_url
        {
            return Err(RPCErrors::InvalidToken(
                "SSO callback target or canonical origin does not match pending login".to_string(),
            ));
        }
        Ok(())
    }

    fn validate_sso_refresh_route(
        current_route: &ResolvedSsoAuthTarget,
        token_target: &AuthTarget,
    ) -> Result<(), RPCErrors> {
        if current_route.auth_target != *token_target {
            return Err(RPCErrors::InvalidToken(
                "refresh token target does not match the current Gateway route".to_string(),
            ));
        }
        Ok(())
    }

    fn build_sso_auth_error_response(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
        error: &RPCErrors,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        let mut response = http::Response::builder()
            .status(Self::auth_error_status(error))
            .header(http::header::CONTENT_TYPE, "application/json")
            .header(http::header::CACHE_CONTROL, "no-store");
        for cookie in Self::build_clear_auth_cookie_headers(req) {
            response = response.header(SET_COOKIE, cookie);
        }
        let body =
            serde_json::to_vec(&json!({ "error": error.to_string() })).map_err(|encode_error| {
                server_err!(
                    ServerErrorCode::InvalidData,
                    "Failed to serialize sso auth error: {}",
                    encode_error
                )
            })?;
        response
            .body(Self::boxed_http_body(body))
            .map_err(|build_error| {
                server_err!(
                    ServerErrorCode::InvalidData,
                    "Failed to build sso auth error response: {}",
                    build_error
                )
            })
    }

    pub(crate) fn rpc_to_server_error(error: RPCErrors) -> ServerError {
        server_err!(ServerErrorCode::BadRequest, "{}", error)
    }

    fn is_public_rpc_method(method: &str) -> bool {
        matches!(
            method,
            "auth.login"
                | "auth.sso_config"
                | "auth.describe_target"
                | "auth.share.describe"
                | "auth.entry.describe"
                | "auth.register"
                | "auth.invite.describe"
                | "auth.invite.login"
                | "auth.invite.request_resend"
                | "auth.app_login.exchange"
                | "auth.did.begin"
                | "auth.oauth.begin"
                | "user.invite.get"
                | "user.invite.accept_password"
                | "zone.presentation.get"
                // The command line asks this before it touches a developer identity, so before it can sign in.
                | "system.dev_mode.get"
        )
    }

    /// The origin of this Zone's root as the browser reached it: the request's own
    /// origin when its host is the Zone host (http and the gateway port only where
    /// the runtime allows them), otherwise `https://<zone_host>`.
    pub(crate) fn zone_root_origin(req: &RPCRequest, zone_host: &str) -> String {
        Self::param_str(req, crate::REQ_ORIGIN_PARAM)
            .and_then(|origin| url::Url::parse(&origin).ok())
            .filter(|url| {
                url.host_str()
                    .map(|host| host.trim_end_matches('.').eq_ignore_ascii_case(zone_host))
                    .unwrap_or(false)
            })
            .map(|url| url.origin().ascii_serialization())
            .unwrap_or_else(|| format!("https://{zone_host}"))
    }

    /// A restricted session acts on its own account only.
    pub(crate) fn require_restricted_self_target(
        principal: &RpcAuthPrincipal,
        req: &RPCRequest,
    ) -> Result<(), RPCErrors> {
        if !principal.is_restricted() {
            return Ok(());
        }
        match Self::param_str(req, "user_id") {
            Some(user_id) if user_id != principal.username => {
                Err(AccessDenial::new(DenyReason::SessionKindNotAllowed)
                    .at(CONTROL_PANEL_SERVICE_UNIQUE_ID, req.method.as_str())
                    .into_rpc_error())
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn sso_zone_host(runtime: &BuckyOSRuntime) -> Result<String, RPCErrors> {
        let zone_config = runtime
            .get_zone_config()
            .ok_or_else(|| RPCErrors::ReasonError("SSO requires a Zone config".to_string()))?;
        let zone_document = zone_config.zone_document().map_err(|error| {
            RPCErrors::ReasonError(format!("load SSO Zone document failed: {error}"))
        })?;
        if zone_document
            .hostname
            .trim()
            .trim_end_matches('.')
            .is_empty()
        {
            return Err(RPCErrors::ReasonError(
                "SSO requires a published Zone hostname".to_string(),
            ));
        }
        Ok(zone_document_hostname(&zone_document).to_ascii_lowercase())
    }

    pub(crate) fn resolve_sso_auth_target(
        redirect_url: &str,
        zone_host: &str,
        allow_http: bool,
        gateway_port: u16,
    ) -> Result<ResolvedSsoAuthTarget, RPCErrors> {
        let redirect_url = redirect_url.trim();
        if redirect_url.is_empty() {
            return Err(RPCErrors::ParseRequestError(
                "redirect_url is required".to_string(),
            ));
        }
        let zone_host = zone_host.trim().trim_matches('.').to_ascii_lowercase();
        if zone_host.is_empty() {
            return Err(RPCErrors::ReasonError("missing zone host".to_string()));
        }

        let (url, app_key, is_zone_root) =
            Self::parse_sso_redirect_url(redirect_url, &zone_host, allow_http, gateway_port)?;
        Self::resolve_sso_auth_target_from_gateway_info(
            &url,
            &app_key,
            is_zone_root,
            &Self::read_node_gateway_info()?,
        )
    }

    fn read_node_gateway_info() -> Result<Value, RPCErrors> {
        let gateway_info_path = gateway_etc_dir().join("node_gateway_info.json");
        let content = std::fs::read_to_string(gateway_info_path.as_path()).map_err(|error| {
            RPCErrors::ReasonError(format!("read node_gateway_info.json failed: {}", error))
        })?;
        serde_json::from_str(content.as_str()).map_err(|error| {
            RPCErrors::ReasonError(format!("parse node_gateway_info.json failed: {}", error))
        })
    }

    fn parse_sso_redirect_url(
        redirect_url: &str,
        zone_host: &str,
        allow_http: bool,
        gateway_port: u16,
    ) -> Result<(url::Url, String, bool), RPCErrors> {
        let url = url::Url::parse(redirect_url).map_err(|error| {
            RPCErrors::ParseRequestError(format!("Invalid redirect_url: {error}"))
        })?;
        match url.scheme() {
            "https" => {}
            "http" if allow_http => {}
            "http" => {
                return Err(RPCErrors::ParseRequestError(
                    "http redirect_url is disabled".to_string(),
                ));
            }
            _ => {
                return Err(RPCErrors::ParseRequestError(
                    "redirect_url scheme must be https".to_string(),
                ));
            }
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(RPCErrors::ParseRequestError(
                "redirect_url cannot contain credentials".to_string(),
            ));
        }
        if let Some(port) = url.port() {
            if !(allow_http && port == gateway_port) {
                return Err(RPCErrors::ParseRequestError(format!(
                    "redirect_url port {port} is not exposed by the gateway"
                )));
            }
        }
        let host = url
            .host_str()
            .map(|value| value.trim().trim_matches('.').to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RPCErrors::ParseRequestError("redirect_url missing host".to_string()))?;
        if host == zone_host {
            return Ok((url, "_".to_string(), true));
        }
        let dot_suffix = format!(".{zone_host}");
        let dash_suffix = format!("-{zone_host}");
        let prefix = host
            .strip_suffix(&dot_suffix)
            .or_else(|| host.strip_suffix(&dash_suffix))
            .ok_or_else(|| {
                RPCErrors::ParseRequestError(
                    "redirect_url host is outside current zone".to_string(),
                )
            })?;
        let app_key = prefix
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '-'))
            .then(|| prefix.to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                RPCErrors::ParseRequestError(
                    "redirect_url host does not resolve to an app".to_string(),
                )
            })?;
        // `aiws-<workspace id>.<zone>`: every AI Workspace's own origin; the gateway folds these hosts onto
        // the one `aiws` service entry (boot_gateway.yaml get_app_info_from_req), so does the SSO route.
        let app_key = if is_aiworkspace_host_label(&app_key) {
            AIWORKSPACE_GATEWAY_APP_KEY.to_string()
        } else {
            app_key
        };
        Ok((url, app_key, false))
    }

    fn resolve_sso_auth_target_from_gateway_info(
        url: &url::Url,
        app_key: &str,
        is_zone_root: bool,
        gateway_info: &Value,
    ) -> Result<ResolvedSsoAuthTarget, RPCErrors> {
        let app_info = gateway_info
            .get("app_info")
            .and_then(|value| value.get(app_key))
            .and_then(Value::as_object)
            .ok_or_else(|| {
                RPCErrors::ParseRequestError(format!(
                    "redirect_url app '{}' is not present in gateway info",
                    app_key
                ))
            })?;

        let field = |name: &str| -> Result<Option<&str>, RPCErrors> {
            match app_info.get(name) {
                None => Ok(None),
                Some(Value::String(value)) if !value.is_empty() && value.trim() == value => {
                    Ok(Some(value.as_str()))
                }
                Some(_) => Err(RPCErrors::ParseRequestError(format!(
                    "gateway app_info['{app_key}'].{name} must be a non-empty canonical string"
                ))),
            }
        };
        let app_id = field("app_id")?;
        let app_instance_id = field("app_instance_id")?;
        let app_owner_user_id = field("app_owner_user_id")?;
        let service_id = field("service_id")?;
        let has_app_fields =
            app_id.is_some() || app_instance_id.is_some() || app_owner_user_id.is_some();
        let auth_target = match (has_app_fields, service_id) {
            (true, None) => {
                let app_id = AppId::parse(app_id.ok_or_else(|| {
                    RPCErrors::ParseRequestError("App route is missing app_id".to_string())
                })?)
                .map_err(RPCErrors::ParseRequestError)?;
                let app_instance_id = app_instance_id
                    .ok_or_else(|| {
                        RPCErrors::ParseRequestError(
                            "App route is missing app_instance_id".to_string(),
                        )
                    })?
                    .parse::<AppInstanceId>()
                    .map_err(RPCErrors::ParseRequestError)?;
                let owner_user_id = app_owner_user_id.ok_or_else(|| {
                    RPCErrors::ParseRequestError(
                        "App route is missing app_owner_user_id".to_string(),
                    )
                })?;
                if app_instance_id.app_id() != &app_id
                    || app_instance_id.owner_user_id() != owner_user_id
                {
                    return Err(RPCErrors::ParseRequestError(
                        "App route identity fields do not match app_instance_id".to_string(),
                    ));
                }
                AuthTarget::app(app_instance_id)
            }
            (false, Some(service_id)) => {
                let service_id =
                    SystemServiceId::parse(service_id).map_err(RPCErrors::ParseRequestError)?;
                if !is_system_login_target(service_id.as_str()) {
                    return Err(RPCErrors::NoPermission(format!(
                        "system service '{}' does not allow interactive user login",
                        service_id
                    )));
                }
                // The Desktop's own origins: the Zone root, and `sys.<zone>`, its entry when the root is given
                // to an App (buckyos.ai's official site). `www`/`homestation` serve public pages and get none.
                if service_id.as_str() == CONTROL_PANEL_SERVICE_UNIQUE_ID
                    && !is_zone_root
                    && app_key != DESKTOP_SYS_HOST_KEY
                {
                    return Err(RPCErrors::ParseRequestError(
                        "control-panel system tokens can only be delivered to the Zone root or sys origin"
                            .to_string(),
                    ));
                }
                AuthTarget::system(service_id)
            }
            _ => {
                return Err(RPCErrors::ParseRequestError(format!(
                    "gateway app_info['{app_key}'] mixes or omits App/System identity fields"
                )));
            }
        };

        Ok(ResolvedSsoAuthTarget {
            auth_target,
            canonical_origin: url.origin().ascii_serialization(),
            canonical_redirect_url: url.to_string(),
        })
    }

    pub(super) fn extract_rpc_session_token(req: &RPCRequest) -> Option<String> {
        Self::normalize_session_token(req.token.clone())
            .or_else(|| Self::normalize_session_token(Self::param_str(req, "session_token")))
    }

    pub(super) fn extract_http_session_token(
        req: &http::Request<BoxBody<Bytes, ServerError>>,
    ) -> Option<String> {
        if let Some(value) = req.headers().get("X-Auth") {
            if let Ok(token) = value.to_str() {
                if let Some(token) = Self::normalize_session_token(Some(token.to_string())) {
                    return Some(token);
                }
            }
        }

        if let Some(value) = req.headers().get(http::header::AUTHORIZATION) {
            if let Ok(raw) = value.to_str() {
                if let Some(token) = raw.strip_prefix("Bearer ") {
                    if let Some(token) = Self::normalize_session_token(Some(token.to_string())) {
                        return Some(token);
                    }
                }
            }
        }

        if let Some(query) = req.uri().query() {
            for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
                if key == "auth" || key == "session_token" {
                    if let Some(token) = Self::normalize_session_token(Some(value.to_string())) {
                        return Some(token);
                    }
                }
            }
        }

        if let Some(cookie_header) = req.headers().get("Cookie") {
            if let Ok(raw_cookie) = cookie_header.to_str() {
                for piece in raw_cookie.split(';') {
                    let segment = piece.trim();
                    for key in ["auth=", "control-panel_token=", "control_panel_token="] {
                        if let Some(token) = segment.strip_prefix(key) {
                            if let Some(token) =
                                Self::normalize_session_token(Some(token.to_string()))
                            {
                                return Some(token);
                            }
                        }
                    }
                }
            }
        }

        None
    }

    pub(super) async fn authenticate_session_token_for_method(
        &self,
        method: &str,
        token: Option<String>,
    ) -> Result<Option<RpcAuthPrincipal>, RPCErrors> {
        if Self::is_public_rpc_method(method) || (matches!(method, "user.invite.accept" | "auth.share.accept" | "auth.share.identity") && token.is_none()) {
            return Ok(None);
        }

        let token = Self::normalize_session_token(token)
            .ok_or_else(|| RPCErrors::InvalidToken("missing session token".to_string()))?;

        let runtime = get_buckyos_api_runtime()?;
        let (parsed, ceiling) = verify_session_any_ceiling(runtime, &token).await?;
        let claims = validate_verify_hub_token_claims(&parsed, TokenUse::Session)?;
        let is_external = buckyos_api::token_is_external(&parsed);
        let is_control_panel_session = is_control_panel_user_session(&parsed)?;
        // An App-signed customer session (EXT-09) lives on the App's origin and targets that App;
        // it reaches the same own-account methods a Control Panel restricted session does.
        let is_app_ticket = parsed.extra.contains_key(buckyos_api::TOKEN_SUPPORT_TICKET)
            && token_auth_method(&parsed) == Some(buckyos_api::AuthMethod::ExclusiveInvite)
            && matches!(claims.target, AuthTarget::App { .. })
            && claims.principal_kind == TokenPrincipalKind::User;
        if is_app_ticket && !matches!(method,"auth.current_identity"|"auth.invite.set_password") {
            return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed).into_rpc_error());
        }
        let is_app_login_session = token_auth_method(&parsed)
            == Some(buckyos_api::AuthMethod::AppAccessToken)
            && matches!(claims.target, AuthTarget::App { .. })
            && claims.principal_kind == TokenPrincipalKind::User;
        restricted_method_access(
            method,
            &ceiling,
            is_external,
            is_control_panel_session || is_app_login_session || is_app_ticket,
        )
        .map_err(
            |denial| {
                denial
                    .at(CONTROL_PANEL_SERVICE_UNIQUE_ID, method)
                    .into_rpc_error()
            },
        )?;
        let session = PrincipalSession {
            ceiling,
            auth_method: token_auth_method(&parsed),
            is_external,
            is_sudo: parsed.sudo,
        };
        let is_user_session = claims.principal_kind == TokenPrincipalKind::User;
        let is_device_session = claims.principal_kind == TokenPrincipalKind::Device;
        let authenticated_app_id = claims.target.canonical_key();
        let username = parsed
            .sub
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RPCErrors::InvalidToken("session token missing subject".to_string()))?;
        if matches!(method, "resource.share.issue" | "resource.share.verify_grant" | "user.invite.create")
            && matches!(claims.principal_kind, TokenPrincipalKind::System | TokenPrincipalKind::Device)
            && matches!(&claims.target, AuthTarget::System { .. })
            && !session.is_sudo
        {
            return Ok(Some(RpcAuthPrincipal {
                owner_user_id: username.clone(), username, authenticated_app_id,
                user_type: UserType::Limited, owner_did: String::new(), is_user_session: false,
                is_control_panel_session: false, principal_kind: claims.principal_kind, agent_permission_mode: None, session,
            }));
        }
        if is_external {
            // No account record: the DID is the principal. Only methods that need no
            // account reach here, so the type is the least privileged placeholder.
            return Ok(Some(RpcAuthPrincipal {
                owner_user_id: username.clone(),
                owner_did: username.clone(),
                username,
                authenticated_app_id,
                user_type: UserType::Limited,
                is_user_session,
                is_control_panel_session,
                principal_kind: claims.principal_kind,
                agent_permission_mode: None,
                session,
            }));
        }
        let system_config_client = runtime.get_system_config_client().await?;
        if is_device_session {
            let device = ControlPanelClient::from_shared(system_config_client)
                .get_device_config(username.as_str())
                .await
                .map_err(|error| match error {
                    // Only a device that really is not registered invalidates the
                    // session; a failed system_config read is retryable and must not
                    // look like a bad token to the caller.
                    RPCErrors::KeyNotExist(path) => RPCErrors::InvalidToken(format!(
                        "failed to load device identity: device doc {} not found",
                        path
                    )),
                    other => {
                        RPCErrors::ReasonError(format!("failed to load device identity: {}", other))
                    }
                })?;
            return Ok(Some(RpcAuthPrincipal {
                username,
                owner_user_id: device.owner.id.clone(),
                authenticated_app_id,
                user_type: UserType::Root,
                owner_did: device.owner.to_string(),
                is_user_session: false,
                is_control_panel_session: false,
                principal_kind: claims.principal_kind,
                agent_permission_mode: None,
                session,
            }));
        }
        let mut owner_user = username.clone();
        // An Agent's own session acts as its owner, with its permission mode, on the owner's resources and on
        // packages (rule A).
        let owner_agent = claims.principal_kind == TokenPrincipalKind::Agent
            && (method.starts_with("owner.") || crate::app_install_frontdoor::is_package_method(method));
        let agent_permission_mode = if owner_agent {
            let did = name_lib::DID::from_str(&username)
                .map_err(|_| RPCErrors::InvalidToken("invalid Agent DID".into()))?;
            let id = buckyos_api::AgentId::from_agent_did(&did).map_err(RPCErrors::InvalidToken)?;
            let kv = crate::agent_mgr::ZoneKv::connect().await?;
            let unavailable = || RPCErrors::NoPermission("Agent owner binding unavailable".into());
            let key = buckyos_api::agent_name_reservation_key(&id);
            owner_user = crate::agent_mgr::get_typed::<buckyos_api::AgentNameReservation>(&kv, &key)
                .await?
                .ok_or_else(unavailable)?
                .owner_user_id;
            let key = buckyos_api::agent_spec_key(&owner_user, &id);
            let spec = crate::agent_mgr::get_value::<buckyos_api::AgentSpec>(&kv, &key)
                .await
                .ok_or_else(unavailable)?;
            if spec.validate().is_err()
                || spec.agent_did != did
                || spec.binding.target_app_instance_id.owner_user_id() != owner_user
            {
                return Err(unavailable());
            }
            Some(spec.permission_mode)
        } else if claims.principal_kind == TokenPrincipalKind::App {
            match &claims.target {
                AuthTarget::App { app_instance_id } => {
                    buckyos_api::load_agent_permission_mode(
                        system_config_client.as_ref(),
                        app_instance_id,
                    )
                    .await?
                }
                AuthTarget::System { .. } => None,
            }
        } else {
            None
        };
        let settings_path = format!("users/{}/settings", owner_user);
        let settings_val = system_config_client
            .get(&settings_path)
            .await
            .map_err(|error| {
                RPCErrors::InvalidToken(format!("failed to load user settings: {}", error))
            })?;
        let user_settings: UserSettings = serde_json::from_str(settings_val.value.as_str())
            .map_err(|error| {
                RPCErrors::InvalidToken(format!("failed to parse user settings: {}", error))
            })?;
        if !matches!(user_settings.state, UserState::Active) {
            return Err(RPCErrors::InvalidToken(format!(
                "user '{}' is not active",
                username
            )));
        }
        let owner_did = match ControlPanelClient::from_shared(system_config_client)
            .get_user_did(&owner_user)
            .await
        {
            Ok(did) => did.to_string(),
            Err(error) => {
                warn!("failed to load the DID document of {username}: {error}");
                String::new()
            }
        };

        Ok(Some(RpcAuthPrincipal {
            owner_user_id: owner_user,
            username,
            authenticated_app_id,
            user_type: user_settings.user_type,
            owner_did,
            is_user_session,
            is_control_panel_session,
            principal_kind: claims.principal_kind,
            agent_permission_mode,
            session,
        }))
    }

    pub(super) async fn authenticate_rpc_request(
        &self,
        req: &RPCRequest,
    ) -> Result<Option<RpcAuthPrincipal>, RPCErrors> {
        self.authenticate_session_token_for_method(
            req.method.as_str(),
            Self::extract_rpc_session_token(req),
        )
        .await
    }
}

/// Verify a verify-hub session whatever its ceiling; the caller decides what a
/// restricted one opens. The unverified ceiling only picks the scope the shared
/// check is asked for: the signature covers the same claims, and the ceiling
/// returned is read again from the verified token.
async fn verify_session_any_ceiling(
    runtime: &BuckyOSRuntime,
    token: &str,
) -> Result<(RPCSessionToken, SessionCeiling), RPCErrors> {
    let claimed = token_session_ceiling(&RPCSessionToken::from_string(token)?)?;
    let verified = match claimed.scopes.iter().next() {
        Some(scope) if claimed.restricted => {
            runtime.verify_session_token_opened(token, *scope).await?
        }
        _ => runtime.verify_trusted_session_token(token).await?,
    };
    let ceiling = token_session_ceiling(&verified)?;
    Ok((verified, ceiling))
}

/// D-4 default deny for restricted sessions (SSO-04): a Limited session reaches
/// its own-account methods, an External one its identity, invitation acceptance and workspace handoff, and
/// either only as a Control Panel (Zone root) session or an App-signed customer session
/// (`self_service_session`).
fn restricted_method_access(
    method: &str,
    ceiling: &SessionCeiling,
    is_external: bool,
    self_service_session: bool,
) -> Result<(), AccessDenial> {
    if !ceiling.restricted && !is_external {
        return Ok(());
    }
    if !self_service_session {
        return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed));
    }
    if ANY_SESSION_METHODS.contains(&method) {
        return Ok(());
    }
    let required_scope = if is_external && method == PREPARE_APP_LAUNCH_METHOD {
        // The launch handler also checks the root session, requested service and gateway route.
        SessionScope::AiWorkspace
    } else if !is_external && ACCOUNT_SELF_METHODS.contains(&method) {
        SessionScope::AccountSelf
    } else {
        return Err(AccessDenial::new(DenyReason::SessionKindNotAllowed));
    };
    if !ceiling.scopes.contains(&required_scope) {
        return Err(AccessDenial::new(DenyReason::SessionCeilingExceeded));
    }
    Ok(())
}

fn is_control_panel_user_session(token: &RPCSessionToken) -> Result<bool, RPCErrors> {
    let claims = validate_verify_hub_token_claims(token, TokenUse::Session)?;
    Ok(claims.principal_kind == TokenPrincipalKind::User
        && matches!(
            claims.target,
            AuthTarget::System { service_id }
                if service_id.as_str() == CONTROL_PANEL_SERVICE_UNIQUE_ID
        ))
}

#[cfg(test)]
#[path = "sys_auth_backend_tests.rs"]
mod tests;
