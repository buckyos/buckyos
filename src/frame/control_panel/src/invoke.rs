use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use buckyos_api::{get_buckyos_api_runtime, SystemConfigError, TokenPrincipalKind};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Handler {
    schema_version: u32,
    app: String,
    path: String,
}

fn parse_handler(raw: &str) -> Option<Value> {
    let h: Handler = serde_json::from_str(raw).ok()?;
    if h.schema_version != 1
        || h.app.is_empty()
        || h.app.len() > 255
        || matches!(h.app.as_str(), "." | "..")
        || !h
            .app
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.@-".contains(&b))
        || !h.path.starts_with('/')
        || h.path.starts_with("//")
        || h.path.len() > 4096
        || h.path.contains(['?', '#', '\\', '%'])
        || h.path.chars().any(char::is_control)
        || h.path.split('/').any(|part| matches!(part, "." | ".."))
    {
        return None;
    }
    Some(json!({ "app": h.app, "path": h.path }))
}

impl ControlPanelServer {
    pub(crate) async fn handle_invoke_resolve(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let action = Self::require_param_str(&req, "action")?;
        if !matches!(action.as_str(), "app.install" | "file.saveas") {
            return Err(RPCErrors::ParseRequestError("unknown intent".into()));
        }
        let mut keys = Vec::new();
        if principal.principal_kind == TokenPrincipalKind::User && !principal.session.is_external {
            keys.push(format!("users/{}/invoke/{action}", principal.username));
        }
        keys.push(format!("system/invoke/{action}"));
        let client = get_buckyos_api_runtime()?
            .get_system_config_client()
            .await?;
        for key in keys {
            match client.get(&key).await {
                Ok(raw) => {
                    let handler = parse_handler(&raw.value)
                        .ok_or_else(|| RPCErrors::ReasonError("invalid intent handler".into()))?;
                    return Ok(RPCResponse::new(RPCResult::Success(handler), req.seq));
                }
                Err(SystemConfigError::KeyNotFound(_)) => continue,
                Err(error) => return Err(RPCErrors::ReasonError(error.to_string())),
            }
        }
        Ok(RPCResponse::new(RPCResult::Success(json!({})), req.seq))
    }
}

#[test]
fn handler_is_an_app_page_without_extra_parameters() {
    for path in [
        "//elsewhere",
        "/../admin",
        "/%2e%2e/a",
        "/save?url=x",
        "https://external",
        "/a#x",
    ] {
        assert!(
            parse_handler(&json!({"schema_version":1,"app":"test","path":path}).to_string())
                .is_none()
        );
    }
    assert!(parse_handler(r#"{"schema_version":1,"app":"notes","path":"/save"}"#).is_some());
    assert!(parse_handler(r#"{"schema_version":2,"app":"notes","path":"/save"}"#).is_none());
}
