use crate::agent_mgr::ZoneKv;
use crate::{ControlPanelServer, RpcAuthPrincipal};
use buckyos_api::{
    generate_sn_user_device_token, get_buckyos_api_runtime, login_sn_user_by_device_token,
    read_sn_ai_token_summary, AiccListView, ProviderInstanceAuthMode, ProviderListRequest,
    ProviderListResponse, SnAiTokenSummary, SnProviderProfileResp, SnUserLoginError, SnUserSession,
    SnZoneInfoResp, CONTROL_PANEL_SERVICE_NAME,
};
use kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::timeout;
use url::Url;

const MANAGED_SN_PROVIDER: &str = "sn-aicc-provider";

pub(crate) fn zone_sn() -> Option<String> {
    let sn = get_buckyos_api_runtime()
        .ok()?
        .get_zone_config()?
        .zone_document()
        .ok()?
        .sn?;
    let sn = sn.trim();
    (!sn.is_empty()).then(|| sn.to_owned())
}

fn https_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https" && url.username().is_empty() && url.password().is_none())
        .then_some(url)
}

fn account_origin(
    principal: &RpcAuthPrincipal,
    owner: Option<&str>,
    sn: Option<&str>,
) -> Result<Url, RPCErrors> {
    if !crate::terminal::owner_session(principal) || owner != Some(principal.username.as_str()) {
        return Err(RPCErrors::NoPermission(
            "SN account requires the Zone owner's Control Panel session".into(),
        ));
    }
    let sn = sn
        .map(str::trim)
        .filter(|sn| !sn.is_empty())
        .ok_or_else(|| RPCErrors::NoPermission("Zone has no SN".into()))?;
    let origin = if sn.contains("://") {
        https_url(sn)
    } else {
        https_url(&format!("https://{sn}"))
    };
    origin
        .filter(|url| url.path() == "/" && url.query().is_none() && url.fragment().is_none())
        .ok_or_else(|| RPCErrors::ReasonError("invalid Zone SN origin".into()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenRequest {
    target: Target,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Target {
    Recharge,
    Manage,
}

impl Target {
    fn advertised(self, profile: Option<&SnProviderProfileResp>) -> Option<Url> {
        let profile = profile?;
        let raw = match self {
            Self::Recharge => profile.recharge_url.as_deref(),
            Self::Manage => profile.manage_url.as_deref(),
        };
        raw.and_then(https_url)
    }

    fn page(self, origin: &Url, profile: Option<&SnProviderProfileResp>) -> Url {
        self.advertised(profile).unwrap_or_else(|| {
            let mut url = origin.clone();
            url.set_path(match self {
                Self::Recharge => "/billing/ai-token",
                Self::Manage => "/userinfo",
            });
            url
        })
    }
}

async fn provider_list() -> Option<ProviderListResponse> {
    timeout(Duration::from_secs(3), async {
        let client = get_buckyos_api_runtime()
            .ok()?
            .get_aicc_client()
            .await
            .ok()?;
        client
            .list_providers(ProviderListRequest {
                view: Some(AiccListView::Manage),
                ..Default::default()
            })
            .await
            .ok()
    })
    .await
    .ok()
    .flatten()
}

fn provider_status(origin: &Url, list: &ProviderListResponse) -> Value {
    let mut endpoint = origin.clone();
    endpoint.set_path("/kapi/aicc");
    let managed = list
        .providers
        .iter()
        .find(|provider| provider.provider_instance_name == MANAGED_SN_PROVIDER);
    let state = match managed {
        None => "missing",
        Some(provider)
            if provider.provider_profile_id != "zone-aicc"
                || provider.auth.mode != Some(ProviderInstanceAuthMode::DynamicLogin)
                || https_url(&provider.base_url).as_ref() != Some(&endpoint) =>
        {
            "conflict"
        }
        Some(provider) if provider.enabled => "enabled",
        Some(_) => "disabled",
    };
    json!({ "state": state, "settings_revision": list.settings_revision })
}

fn select_profile<'a>(
    origin: &Url,
    list: Option<&'a ProviderListResponse>,
) -> Option<&'a SnProviderProfileResp> {
    list?
        .providers
        .iter()
        .filter(|provider| {
            provider.provider_profile_id == "zone-aicc"
                && provider.upstream.is_some()
                && https_url(&provider.base_url).is_some_and(|url| url.origin() == origin.origin())
        })
        .min_by_key(|provider| provider.provider_instance_name != MANAGED_SN_PROVIDER)
        .and_then(|provider| provider.upstream.as_ref())
}

async fn relay(account: &str) -> Option<String> {
    let path = crate::gateway_etc_dir().join("sn_zone_info.json");
    cached_relay(account, &tokio::fs::read(path).await.ok()?)
}

fn cached_relay(account: &str, bytes: &[u8]) -> Option<String> {
    let info: SnZoneInfoResp = serde_json::from_slice(bytes).ok()?;
    if info.code != 0 || info.zone != account {
        return None;
    }
    info.relay_sn
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum BalanceError {
    Unsupported,
    NotReady,
    Unavailable,
}

impl From<SnUserLoginError> for BalanceError {
    fn from(error: SnUserLoginError) -> Self {
        match error.status_code() {
            Some(404 | 405 | 501) => Self::Unsupported,
            Some(409) => Self::NotReady,
            _ => Self::Unavailable,
        }
    }
}

struct Account<'a> {
    name: &'a str,
    origin: Url,
}

impl Account<'_> {
    async fn login(
        &self,
        redirect: Option<&Url>,
    ) -> Result<(reqwest::Client, SnUserSession), BalanceError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(4))
            .build()
            .map_err(|_| BalanceError::Unavailable)?;
        let token = generate_sn_user_device_token(self.name, CONTROL_PANEL_SERVICE_NAME)?;
        let mut login = self.origin.clone();
        login.set_path("/api/user/login_by_device_token");
        let session = login_sn_user_by_device_token(
            &client,
            login.as_str(),
            &token,
            redirect.map(Url::as_str),
        )
        .await?;
        Ok((client, session))
    }

    async fn balance(&self) -> Result<SnAiTokenSummary, BalanceError> {
        let (client, session) = self.login(None).await?;
        Ok(read_sn_ai_token_summary(&client, self.origin.as_str(), &session.session_token).await?)
    }

    async fn status(&self) -> Value {
        let (relay, list, balance) =
            tokio::join!(relay(self.name), provider_list(), self.balance());
        self.status_view(relay, list.as_ref(), balance)
    }

    fn status_view(
        &self,
        relay: Option<String>,
        list: Option<&ProviderListResponse>,
        balance: Result<SnAiTokenSummary, BalanceError>,
    ) -> Value {
        let profile = select_profile(&self.origin, list);
        let error = balance.as_ref().err().copied();
        let has_billing = error != Some(BalanceError::Unsupported);
        json!({
            "account_name": self.name,
            "sn": &self.origin[url::Position::BeforeHost..url::Position::AfterPort],
            "relay": relay,
            "provider": list.map(|list| provider_status(&self.origin, list)),
            "upstream": profile.map(|profile| json!({
                "state": profile.state,
                "base_url": profile.base_url,
                "message": profile.message,
            })),
            "balance": balance.ok(),
            "balance_error": error,
            "can_recharge": has_billing || Target::Recharge.advertised(profile).is_some(),
            "can_manage": has_billing || Target::Manage.advertised(profile).is_some(),
        })
    }

    async fn open(&self, target: Target) -> Url {
        let list = provider_list().await;
        let page = target.page(&self.origin, select_profile(&self.origin, list.as_ref()));
        self.open_page(page, async |redirect| {
            self.login(Some(redirect)).await.ok()?.1.sso_nonce
        })
        .await
    }

    async fn open_page(&self, page: Url, login: impl AsyncFnOnce(&Url) -> Option<u64>) -> Url {
        if self.origin.origin() != page.origin() {
            return page;
        }
        let Some(nonce) = login(&page).await else {
            return page;
        };
        let mut callback = self.origin.clone();
        callback.set_path("/api/user/sso_callback");
        callback
            .query_pairs_mut()
            .append_pair("nonce", &nonce.to_string())
            .append_pair("redirect_url", page.as_str());
        callback
    }
}

impl ControlPanelServer {
    pub(crate) async fn handle_sn_account(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let owner = crate::agent_runtimes::zone_owner(&ZoneKv::connect().await?).await;
        let origin = account_origin(principal, owner.as_deref(), zone_sn().as_deref())?;
        let account = Account {
            name: &principal.username,
            origin,
        };
        let result = match req.method.as_str() {
            "sn.account.status" => account.status().await,
            "sn.account.open" => {
                let request = Self::typed_params::<OpenRequest>(&req)?;
                json!({ "url": account.open(request.target).await.as_str() })
            }
            _ => return Err(RPCErrors::UnknownMethod(req.method)),
        };
        Ok(RPCResponse::new(RPCResult::Success(result), req.seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::{ProviderInstanceView, SnProviderState, TokenPrincipalKind, UserType};

    fn owner() -> RpcAuthPrincipal {
        RpcAuthPrincipal {
            username: "alice".into(),
            owner_user_id: "alice".into(),
            owner_did: "did:bns:alice".into(),
            is_user_session: true,
            is_control_panel_session: true,
            authenticated_app_id: "system:control-panel".into(),
            principal_kind: TokenPrincipalKind::User,
            user_type: UserType::Admin,
            agent_permission_mode: None,
            session: Default::default(),
        }
    }

    fn account() -> Account<'static> {
        Account {
            name: "alice",
            origin: Url::parse("https://sn.example:8443").unwrap(),
        }
    }

    #[test]
    fn only_the_owner_using_the_control_panel_of_a_zone_with_an_sn_is_allowed() {
        let sn = Some(" sn.example:8443 ");
        let alice = Some("alice");
        assert_eq!(
            account_origin(&owner(), alice, sn).unwrap(),
            account().origin
        );
        assert!(account_origin(&owner(), Some("bob"), sn).is_err());
        assert!(account_origin(&owner(), None, sn).is_err());
        for invalid in [
            None,
            Some("  "),
            Some("http://sn.example"),
            Some("a@sn.example"),
            Some("sn.example/path"),
            Some("sn.example?x"),
        ] {
            assert!(account_origin(&owner(), alice, invalid).is_err());
        }
        let mut caller = owner();
        caller.is_control_panel_session = false;
        assert!(account_origin(&caller, alice, sn).is_err());
        caller = owner();
        caller.is_user_session = false;
        assert!(account_origin(&caller, alice, sn).is_err());
        caller = owner();
        caller.session.is_external = true;
        assert!(account_origin(&caller, alice, sn).is_err());
    }

    #[test]
    fn the_caller_can_choose_a_page_but_never_supply_a_redirect() {
        for target in ["recharge", "manage"] {
            assert!(serde_json::from_value::<OpenRequest>(json!({ "target": target })).is_ok());
        }
        for invalid in [
            json!({"target": "https://evil.example"}),
            json!({"target": "manage", "redirect_url": "https://evil.example"}),
            json!({}),
        ] {
            assert!(serde_json::from_value::<OpenRequest>(invalid).is_err());
        }
        let origin = account().origin;
        assert_eq!(
            Target::Recharge.page(&origin, None).as_str(),
            "https://sn.example:8443/billing/ai-token"
        );
        assert_eq!(
            Target::Manage.page(&origin, None).as_str(),
            "https://sn.example:8443/userinfo"
        );
    }

    #[tokio::test]
    async fn only_same_origin_clicks_request_a_nonce_and_login_failure_returns_the_page() {
        let account = account();
        let mut profile: SnProviderProfileResp = serde_json::from_value(json!({
            "state":"switching",
            "recharge_url": "https://sn.example:8443/top-up?from=a+b&next=%2Faccount#tab",
            "manage_url": "https://other.example/account"
        }))
        .unwrap();
        let page = Target::Recharge.page(&account.origin, Some(&profile));
        let callback = account
            .open_page(page.clone(), async |url| {
                assert_eq!(url.as_str(), profile.recharge_url.as_deref().unwrap());
                Some(123456789)
            })
            .await;
        assert_eq!(callback.origin(), account.origin.origin());
        assert_eq!(callback.path(), "/api/user/sso_callback");
        assert_eq!(
            callback.query_pairs().collect::<Vec<_>>(),
            [
                ("nonce".into(), "123456789".into()),
                ("redirect_url".into(), page.as_str().into())
            ]
        );
        assert_eq!(account.open_page(page.clone(), async |_| None).await, page);
        for url in [
            "https://other.example/account",
            "https://sn.example/account",
            "https://sn.example.evil/account",
        ] {
            profile.manage_url = Some(url.into());
            let page = Target::Manage.page(&account.origin, Some(&profile));
            let direct = account
                .open_page(page, async |_| panic!("external page must not log in"))
                .await;
            assert_eq!(direct.as_str(), url);
        }
        for url in [
            "http://sn.example/",
            "javascript:alert(1)",
            "https://sn.example@other.example",
        ] {
            profile.manage_url = Some(url.into());
            assert_eq!(
                Target::Manage.page(&account.origin, Some(&profile)),
                Target::Manage.page(&account.origin, None)
            );
        }
    }

    #[test]
    fn cached_info_must_belong_to_this_account() {
        let info = json!({"code":0, "zone":"alice", "bns_name":"alice", "self_cert":false, "updated_at":1, "relay_sn":" relay.example "}).to_string();
        assert_eq!(
            cached_relay("alice", info.as_bytes()).as_deref(),
            Some("relay.example")
        );
        assert!(cached_relay("bob", info.as_bytes()).is_none());
        assert!(cached_relay("alice", b"{").is_none());
    }

    fn provider(name: &str, host: &str, state: &str) -> ProviderInstanceView {
        serde_json::from_value(json!({
            "provider_instance_name": name, "provider_type":"cloud_api",
            "provider_profile_id":"zone-aicc", "protocol_adapter_id":"aicc-krpc",
            "base_url":format!("https://{host}/kapi/aicc"), "enabled":true,
            "auth":{"mode":"dynamic_login","configured":true}, "health":{"state":"not_loaded"},
            "inventory":{"state":"not_loaded","model_count":0,"filtered_capabilities":[],
                         "unmatched_models":[],"unavailable_presets":[],"unpriced_models":[]},
            "upstream":{"state":state}
        }))
        .unwrap()
    }

    fn list(providers: Vec<ProviderInstanceView>) -> ProviderListResponse {
        ProviderListResponse {
            providers,
            settings_revision: 42,
            inventory_revision: "1:2".into(),
        }
    }

    #[test]
    fn only_this_zones_sn_supplies_the_profile_even_while_no_models_are_loaded() {
        let origin = account().origin;
        let other = provider("sn-aicc-provider", "sn.example", "ready");
        let manual = provider("manual", "sn.example:8443", "pending");
        assert!(select_profile(&origin, Some(&list(vec![other.clone()]))).is_none());
        assert_eq!(
            select_profile(&origin, Some(&list(vec![other, manual.clone()])))
                .unwrap()
                .state,
            SnProviderState::Pending
        );
        let managed = provider("sn-aicc-provider", "sn.example:8443", "switching");
        assert_eq!(
            select_profile(&origin, Some(&list(vec![manual, managed])))
                .unwrap()
                .state,
            SnProviderState::Switching
        );
    }

    #[test]
    fn provider_state_uses_the_managed_instance_even_without_an_upstream() {
        let account = account();
        let mut providers = list(vec![provider("manual", "sn.example:8443", "ready")]);
        let view = account.status_view(None, Some(&providers), Err(BalanceError::Unavailable));
        assert_eq!(view["upstream"]["state"], "ready");
        assert_eq!(
            view["provider"],
            json!({"state":"missing","settings_revision":42})
        );

        let mut managed = provider("sn-aicc-provider", "sn.example:8443", "ready");
        managed.upstream = None;
        providers.providers = vec![managed];
        for (enabled, state) in [(false, "disabled"), (true, "enabled")] {
            providers.providers[0].enabled = enabled;
            let view = account.status_view(None, Some(&providers), Err(BalanceError::Unavailable));
            assert!(view["upstream"].is_null());
            assert_eq!(
                view["provider"],
                json!({"state":state,"settings_revision":42})
            );
        }
    }

    #[test]
    fn a_repurposed_instance_is_never_offered_for_recovery() {
        let origin = account().origin;
        let mut managed = provider("sn-aicc-provider", "sn.example:8443", "ready");
        managed.enabled = false;
        let mut different_profile = managed.clone();
        different_profile.provider_profile_id = "sn".into();
        let mut different_auth = managed.clone();
        different_auth.auth.mode = Some(ProviderInstanceAuthMode::ApiKey);
        let mut different_path = managed.clone();
        different_path.base_url = "https://sn.example:8443/kapi/other".into();
        for provider in [
            different_profile,
            different_auth,
            different_path,
            provider("sn-aicc-provider", "sn.example", "ready"),
        ] {
            assert_eq!(
                provider_status(&origin, &list(vec![provider])),
                json!({"state":"conflict","settings_revision":42})
            );
        }
    }

    #[test]
    fn status_preserves_partial_results_and_hides_unsupported_pages() {
        let account = account();
        let mut providers = list(vec![provider(
            "sn-aicc-provider",
            "sn.example:8443",
            "ready",
        )]);
        providers.providers[0].upstream.as_mut().unwrap().base_url =
            Some("https://aicc.example/kapi/aicc".into());
        let view = account.status_view(
            Some("relay.example".into()),
            Some(&providers),
            Err(BalanceError::Unavailable),
        );
        assert_eq!(view["account_name"], "alice");
        assert_eq!(view["sn"], "sn.example:8443");
        assert_eq!(view["relay"], "relay.example");
        assert_eq!(view["upstream"]["state"], "ready");
        assert_eq!(view["balance_error"], "unavailable");
        assert_eq!(view["can_recharge"], true);
        let view = account.status_view(None, Some(&providers), Err(BalanceError::Unsupported));
        assert_eq!(view["can_manage"], false);
        assert_eq!(view["can_recharge"], false);
        providers.providers[0].upstream.as_mut().unwrap().manage_url =
            Some("https://management.example/".into());
        let view = account.status_view(None, Some(&providers), Err(BalanceError::Unsupported));
        assert_eq!(view["can_manage"], true);
        assert_eq!(view["can_recharge"], false);
        assert!(view["upstream"].get("manage_url").is_none());
        let view = account.status_view(
            None,
            None,
            Ok(SnAiTokenSummary {
                unit: "credit".into(),
                balance: "-0.000001".into(),
            }),
        );
        assert_eq!(view["balance"]["balance"], "-0.000001");
        assert_eq!(view.get("provider"), Some(&Value::Null));
        assert!(view["balance_error"].is_null() && view["upstream"].is_null());
    }
}
