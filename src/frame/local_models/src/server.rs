//! `/kapi/local-models`: kRPC management with BuckyOS sessions, `/v1/*` inference entry with the Bearer key.

use crate::entry::HttpBody;
use crate::service::{LmError, LocalModels};
use async_trait::async_trait;
use buckyos_api::{
    get_buckyos_api_runtime, token_principal_kind, TokenPrincipalKind, UserSettings, LM_METHOD_CATALOG_LIST,
    LM_METHOD_DEVICE_SET, LM_METHOD_ENGINE_LIST, LM_METHOD_ENGINE_SELECT, LM_METHOD_HARDWARE_GET, LM_METHOD_MODEL_LIST,
    LM_METHOD_DEPLOY_OPTIONS, LM_METHOD_DEPLOY_PREPARE, LM_METHOD_MODEL_LOAD, LM_METHOD_MODEL_SET, LM_METHOD_MODEL_UNLOAD,
    LOCAL_MODELS_INFER_PATH,
};
use buckyos_http_server::{serve_http_by_rpc_handler, HttpServer, ServerResult, StreamInfo};
use kRPC::{RPCErrors, RPCHandler, RPCRequest, RPCResponse, RPCResult};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::net::IpAddr;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub id: String,
    pub admin: bool,
}

#[async_trait]
pub trait Authorizer: Send + Sync + 'static {
    async fn caller(&self, token: Option<&str>) -> Result<Caller, RPCErrors>;
}

/// Users: an active Admin or Root account. System services and devices of the Zone count as administrators.
pub struct SessionAuthorizer;

#[async_trait]
impl Authorizer for SessionAuthorizer {
    async fn caller(&self, token: Option<&str>) -> Result<Caller, RPCErrors> {
        let token = token.filter(|t| !t.is_empty()).ok_or_else(|| RPCErrors::InvalidToken("a session token is required".to_string()))?;
        let runtime = get_buckyos_api_runtime().map_err(|e| RPCErrors::ReasonError(e.to_string()))?;
        let session = runtime.verify_trusted_session_token(token).await.map_err(|e| RPCErrors::InvalidToken(e.to_string()))?;
        let id = session.sub.clone().unwrap_or_default();
        let admin = match token_principal_kind(&session)? {
            TokenPrincipalKind::System | TokenPrincipalKind::Device => true,
            TokenPrincipalKind::User => {
                let client = runtime.get_system_config_client().await.map_err(|e| RPCErrors::ReasonError(e.to_string()))?;
                match client.get(&format!("users/{id}/settings")).await {
                    Ok(v) => serde_json::from_str::<UserSettings>(&v.value)
                        .map(|u| u.is_active() && u.user_type.is_privileged())
                        .unwrap_or(false),
                    Err(_) => false,
                }
            }
            TokenPrincipalKind::App | TokenPrincipalKind::Agent => false,
        };
        Ok(Caller { id, admin })
    }
}

pub struct LocalModelsServer {
    svc: Arc<LocalModels>,
    auth: Arc<dyn Authorizer>,
}

impl LocalModelsServer {
    pub fn new(svc: Arc<LocalModels>, auth: Arc<dyn Authorizer>) -> Self {
        Self { svc, auth }
    }
}

fn params<T: DeserializeOwned>(value: Value) -> Result<T, RPCErrors> {
    let value = if value.is_null() { Value::Object(Default::default()) } else { value };
    serde_json::from_value(value).map_err(|e| RPCErrors::ParseRequestError(e.to_string()))
}

fn to_rpc(e: LmError) -> RPCErrors {
    match e {
        LmError::Invalid(m) => RPCErrors::ParseRequestError(m),
        LmError::NotFound(m) => RPCErrors::KeyNotExist(m),
        LmError::Unavailable(m) => RPCErrors::ReasonError(m),
    }
}

fn result<T: serde::Serialize>(r: Result<T, LmError>) -> Result<Value, RPCErrors> {
    let v = r.map_err(to_rpc)?;
    serde_json::to_value(v).map_err(|e| RPCErrors::ReasonError(e.to_string()))
}

/// Runs a management method for a caller already checked by the server.
pub async fn dispatch(svc: &Arc<LocalModels>, method: &str, p: Value, caller: &Caller) -> Result<Value, RPCErrors> {
    if method != LM_METHOD_MODEL_LIST && !caller.admin {
        return Err(RPCErrors::NoPermission(format!("{method} is for administrators")));
    }
    match method {
        LM_METHOD_MODEL_LIST => result(svc.model_list().await),
        LM_METHOD_HARDWARE_GET => result(svc.hardware_get(params(p)?).await),
        LM_METHOD_ENGINE_LIST => result(svc.engine_list(params(p)?).await),
        LM_METHOD_ENGINE_SELECT => result(svc.engine_select(params(p)?).await),
        LM_METHOD_DEVICE_SET => result(svc.device_set(params(p)?).await),
        LM_METHOD_CATALOG_LIST => result(svc.catalog_list().await),
        LM_METHOD_MODEL_SET => result(svc.model_set(params(p)?).await),
        LM_METHOD_MODEL_LOAD => result(svc.model_load(params(p)?).await),
        LM_METHOD_MODEL_UNLOAD => result(svc.model_unload(params(p)?).await),
        LM_METHOD_DEPLOY_OPTIONS => result(svc.deploy_options(params(p)?).await),
        LM_METHOD_DEPLOY_PREPARE => result(svc.deploy_prepare(params(p)?).await),
        _ => Err(RPCErrors::UnknownMethod(method.to_string())),
    }
}

#[async_trait]
impl RPCHandler for LocalModelsServer {
    async fn handle_rpc_call(&self, req: RPCRequest, _ip_from: IpAddr) -> Result<RPCResponse, RPCErrors> {
        let caller = self.auth.caller(req.token.as_deref()).await?;
        let value = dispatch(&self.svc, &req.method, req.params, &caller).await?;
        if req.method != LM_METHOD_MODEL_LIST {
            log::info!("{} by {}", req.method, caller.id);
        }
        Ok(RPCResponse { result: RPCResult::Success(value), seq: req.seq, trace_id: req.trace_id })
    }
}

#[async_trait]
impl HttpServer for LocalModelsServer {
    async fn serve_request(&self, req: http::Request<HttpBody>, info: StreamInfo) -> ServerResult<http::Response<HttpBody>> {
        let path = req.uri().path();
        if path == LOCAL_MODELS_INFER_PATH || path.starts_with(&format!("{LOCAL_MODELS_INFER_PATH}/")) {
            return Ok(self.svc.serve_entry(req).await);
        }
        serve_http_by_rpc_handler(req, info, self).await
    }

    fn id(&self) -> String {
        "local-models".to_string()
    }

    fn http_version(&self) -> http::Version {
        http::Version::HTTP_11
    }

    fn http3_port(&self) -> Option<u16> {
        None
    }
}
