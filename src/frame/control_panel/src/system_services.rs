use crate::agent_mgr::{get_json, AgentKv, ZoneKv};
use crate::user_mgr::require_control_panel_admin;
use crate::{ControlPanelServer, RpcAuthPrincipal};
use buckyos_api::{KernelServiceSpec, ServiceState};
use buckyos_kit::KVAction;
use futures::future::try_join_all;
use kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

#[derive(Deserialize, Serialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct ServiceSetting {
    service_id: String,
    enabled: bool,
}

fn authorize(principal: &RpcAuthPrincipal, write: bool) -> Result<(), RPCErrors> {
    require_control_panel_admin(principal)?;
    if principal.is_restricted() || !principal.is_user_session {
        return Err(RPCErrors::NoPermission(
            "System services require an unrestricted Control Panel user session".into(),
        ));
    }
    if write && !principal.session.is_sudo {
        return Err(RPCErrors::NoPermission(
            "Changing system services requires sudo".into(),
        ));
    }
    Ok(())
}

async fn read_setting(
    kv: &dyn AgentKv,
    service_id: &str,
) -> Result<Option<(ServiceSetting, u64)>, RPCErrors> {
    if !KernelServiceSpec::is_optional_system_service(service_id) {
        return Err(RPCErrors::NoPermission(
            "Only optional system services can be changed".into(),
        ));
    }
    let key = format!("services/{service_id}/spec");
    let Some((spec, revision)) = get_json::<KernelServiceSpec>(kv, &key).await? else {
        return Ok(None);
    };
    if spec.state == ServiceState::Deleted {
        return Ok(None);
    }
    Ok(Some((
        ServiceSetting {
            service_id: service_id.into(),
            enabled: spec.enable,
        },
        revision,
    )))
}

async fn list_services(kv: &dyn AgentKv) -> Result<Vec<ServiceSetting>, RPCErrors> {
    let settings = try_join_all(
        KernelServiceSpec::OPTIONAL_SERVICES
            .iter()
            .map(|id| read_setting(kv, id)),
    )
    .await?;
    Ok(settings
        .into_iter()
        .flatten()
        .map(|(setting, _)| setting)
        .collect())
}

async fn set_enabled(kv: &dyn AgentKv, setting: &ServiceSetting) -> Result<(), RPCErrors> {
    let key = format!("services/{}/spec", setting.service_id);
    let (current, revision) = read_setting(kv, &setting.service_id)
        .await?
        .ok_or_else(|| RPCErrors::KeyNotExist(key.clone()))?;
    if current.enabled == setting.enabled {
        return Ok(());
    }
    let patch = KVAction::SetByJsonPath(HashMap::from([(
        "enable".into(),
        Some(json!(setting.enabled)),
    )]));
    kv.exec_tx(HashMap::from([(key.clone(), patch)]), Some((key, revision)))
        .await
}

impl ControlPanelServer {
    pub(crate) async fn handle_system_services(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let result = match req.method.as_str() {
            "system.services.list" => {
                authorize(principal, false)?;
                json!({"services": list_services(&ZoneKv::connect().await?).await?})
            }
            "system.services.set_enabled" => {
                authorize(principal, true)?;
                let setting: ServiceSetting = Self::typed_params(&req)?;
                set_enabled(&ZoneKv::connect().await?, &setting).await?;
                log::info!(
                    "{} set system service {} enabled={}",
                    principal.username,
                    setting.service_id,
                    setting.enabled
                );
                json!(setting)
            }
            _ => return Err(RPCErrors::UnknownMethod(req.method)),
        };
        Ok(RPCResponse::new(RPCResult::Success(result), req.seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exclusive_invite::tests::MemKv;
    use buckyos_api::{generate_aicc_service_doc, TokenPrincipalKind, UserType};
    use serde_json::Value;

    #[test]
    fn only_unrestricted_control_panel_admins_can_manage_services_and_writes_need_sudo() {
        let mut caller = RpcAuthPrincipal {
            username: "alice".into(),
            owner_user_id: "alice".into(),
            owner_did: "did:bns:alice".into(),
            authenticated_app_id: "system:control-panel".into(),
            user_type: UserType::Admin,
            is_user_session: true,
            is_control_panel_session: true,
            principal_kind: TokenPrincipalKind::User,
            agent_permission_mode: None,
            session: Default::default(),
        };
        assert!(authorize(&caller, false).is_ok());
        assert!(authorize(&caller, true).is_err());
        caller.session.is_sudo = true;
        assert!(authorize(&caller, true).is_ok());
        caller.session.ceiling.restricted = true;
        assert!(authorize(&caller, true).is_err());
        caller.session.ceiling.restricted = false;
        caller.is_control_panel_session = false;
        assert!(authorize(&caller, true).is_err());
        caller.is_control_panel_session = true;
        caller.user_type = UserType::User;
        assert!(authorize(&caller, false).is_err());
        assert!(authorize(&caller, true).is_err());
    }

    #[tokio::test]
    async fn lists_only_the_six_optional_frame_services() {
        let kv = MemKv::default();
        let optional = [
            "aicc",
            "aiworkspace",
            "homestation",
            "local-models",
            "msg-center",
            "repo-service",
        ];
        for id in optional.into_iter().chain([
            "control-panel",
            "nfs-server",
            "verify-hub",
            "scheduler",
            "task-manager",
            "kmsg",
            "workflow",
            "unregistered",
        ]) {
            kv.put(
                &format!("services/{id}/spec"),
                &json!({
                    "service_doc": generate_aicc_service_doc(), "enable": true, "app_index": 0,
                    "state": "running", "expected_instance_count": 1, "spec_config": {}
                }),
            );
        }
        let services = list_services(&kv).await.unwrap();
        let ids: Vec<_> = services.iter().map(|s| s.service_id.as_str()).collect();
        assert_eq!(ids, optional);
    }

    #[tokio::test]
    async fn toggles_only_enable_and_keeps_disabled_services_visible() {
        let kv = MemKv::default();
        let key = "services/aicc/spec";
        let mut spec = json!({
            "service_doc": generate_aicc_service_doc(), "enable": true, "app_index": 0,
            "state": "running", "expected_instance_count": 1, "spec_config": {},
            "extra": {"keep": true}
        });
        kv.put(key, &spec);
        for enabled in [false, true] {
            let setting = ServiceSetting {
                service_id: "aicc".into(),
                enabled,
            };
            set_enabled(&kv, &setting).await.unwrap();
            let before = kv.get(key).await.unwrap();
            set_enabled(&kv, &setting).await.unwrap();
            assert_eq!(before, kv.get(key).await.unwrap());
            spec["enable"] = json!(enabled);
            assert_eq!(kv.read::<Value>(key), spec);
            assert_eq!(list_services(&kv).await.unwrap(), [setting]);
        }
    }

    #[tokio::test]
    async fn protected_unregistered_or_deleted_services_cannot_be_changed() {
        let kv = MemKv::default();
        for id in [
            "control-panel",
            "scheduler",
            "verify-hub",
            "task-manager",
            "kmsg",
            "workflow",
            "nfs-server",
            "system-config",
            "gateway",
            "custom",
            "../aicc",
            "aicc/../scheduler",
            "x@alice",
        ] {
            let setting = ServiceSetting {
                service_id: id.into(),
                enabled: false,
            };
            assert!(matches!(
                set_enabled(&kv, &setting).await,
                Err(RPCErrors::NoPermission(_))
            ));
        }
        let setting = ServiceSetting {
            service_id: "aicc".into(),
            enabled: true,
        };
        assert!(matches!(
            set_enabled(&kv, &setting).await,
            Err(RPCErrors::KeyNotExist(_))
        ));
        kv.put(
            "services/aicc/spec",
            &json!({
                "service_doc": generate_aicc_service_doc(), "enable": false, "app_index": 0,
                "state": "deleted", "expected_instance_count": 1, "spec_config": {}
            }),
        );
        assert!(list_services(&kv).await.unwrap().is_empty());
        assert!(set_enabled(&kv, &setting).await.is_err());
        assert!(!kv.read::<Value>("services/aicc/spec")["enable"]
            .as_bool()
            .unwrap());
    }
}
