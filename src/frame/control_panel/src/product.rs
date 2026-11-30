//! The product edition (`system/product`) as control-panel publishes,
//! enforces and shows it: which apps an installation runs and who holds the
//! one Agent run slot of BuckyOS Desktop Lite.

use crate::ControlPanelServer;
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use crate::pikg::PikgReader;
use buckyos_api::{
    get_buckyos_api_runtime, AdmissionDenied, AdmissionFacts, AdmissionOrigin, AgentSlot, AppDoc,
    InstallInspection, InstallReadiness, ProductProfile, ReadinessState, SystemConfigError,
    AGENT_SLOT_KEY, PRODUCT_PROFILE_KEY, SCRIPT_CONFIG_FILE,
};
use name_lib::DID;
use buckyos_kit::get_buckyos_root_dir;
use log::info;
use serde_json::json;

/// Keeps `system/product` equal to the installed product profile
/// (`etc/product.json`), before control-panel serves anything: a fresh
/// installation, a restart and a product update (e.g. a new preinstalled
/// script app version) all show the edition the installation was shipped
/// as. An unreadable profile stops control-panel, never runs it as the full
/// edition.
pub(crate) async fn publish_installed_product() -> anyhow::Result<()> {
    let product =
        ProductProfile::load_installed(&get_buckyos_root_dir()).map_err(anyhow::Error::msg)?;
    let raw = serde_json::to_string(&product)?;
    let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
    client.invalidate_cache(PRODUCT_PROFILE_KEY).await;
    let current = match client.get(PRODUCT_PROFILE_KEY).await {
        Ok(value) => Some(value.value),
        Err(SystemConfigError::KeyNotFound(_)) => None,
        Err(error) => anyhow::bail!("read {PRODUCT_PROFILE_KEY} failed: {error}"),
    };
    if current.as_deref() != Some(raw.as_str()) {
        info!("product profile: {} edition ({PRODUCT_PROFILE_KEY} updated)", product.edition);
        client.set(PRODUCT_PROFILE_KEY, &raw).await?;
    }
    Ok(())
}

pub(crate) async fn current_product() -> Result<ProductProfile, RPCErrors> {
    let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
    match client.get(PRODUCT_PROFILE_KEY).await {
        Ok(value) => ProductProfile::parse(&value.value).map_err(RPCErrors::ReasonError),
        Err(SystemConfigError::KeyNotFound(_)) => Ok(ProductProfile::full()),
        Err(error) => Err(RPCErrors::ReasonError(format!(
            "read {PRODUCT_PROFILE_KEY} failed: {error}"
        ))),
    }
}

pub(crate) async fn current_agent_slot() -> Result<Option<AgentSlot>, RPCErrors> {
    let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
    client.invalidate_cache(AGENT_SLOT_KEY).await;
    match client.get(AGENT_SLOT_KEY).await {
        Ok(value) => serde_json::from_str(&value.value)
            .map(Some)
            .map_err(|error| RPCErrors::ReasonError(format!("invalid {AGENT_SLOT_KEY}: {error}"))),
        Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
        Err(error) => Err(RPCErrors::ReasonError(format!(
            "read {AGENT_SLOT_KEY} failed: {error}"
        ))),
    }
}

/// Marks an inspection the product cannot carry out: the plan's target is
/// not ready and the reason is the first target issue, so `apps.inspect`
/// shows it and an install task stops at Inspect.
pub(crate) fn block_inspection(inspection: &mut InstallInspection, denied: &AdmissionDenied) {
    let status = &mut inspection.status;
    status
        .target_issues
        .insert(0, format!("{} ({})", denied, denied.code()));
    status.readiness.target = ReadinessState::NotReady;
    if status.readiness.install != InstallReadiness::IdentityRevoked {
        status.readiness.install = InstallReadiness::UnsupportedTarget;
    }
}

/// `admit_app_with` as an inspection constraint.
pub(crate) fn apply_admission(
    product: &ProductProfile,
    app_doc: &AppDoc,
    origin: AdmissionOrigin,
    facts: AdmissionFacts<'_>,
    inspection: &mut InstallInspection,
) {
    if let Err(denied) = product.admit_app_with(app_doc, origin, facts) {
        block_inspection(inspection, &denied);
    }
}

/// What a user's own script app is judged by where the product admits no
/// other service apps (Lite): the DID of the user it is installed for and,
/// from a staged pikg, the entry its `script` package names.
#[derive(Debug, Default)]
pub(crate) struct OwnScriptFacts {
    installer: Option<DID>,
    script_entry: Option<String>,
}

impl OwnScriptFacts {
    pub(crate) fn facts(&self) -> AdmissionFacts<'_> {
        AdmissionFacts {
            installer: self.installer.as_ref(),
            script_entry: self.script_entry.as_deref(),
        }
    }
}

pub(crate) async fn own_script_facts(
    product: &ProductProfile,
    app_doc: &AppDoc,
    owner_user_id: &str,
    pikg: Option<&PikgReader>,
) -> Result<OwnScriptFacts, RPCErrors> {
    if product.capabilities.user_service_apps || app_doc.pkg_list.script.is_none() {
        return Ok(OwnScriptFacts::default());
    }
    let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
    let key = format!("users/{owner_user_id}/doc");
    let installer = match client.get(&key).await {
        Ok(value) => buckyos_api::user_did_from_doc_value(&key, &value.value).ok(),
        Err(SystemConfigError::KeyNotFound(_)) => None,
        Err(error) => return Err(RPCErrors::ReasonError(format!("read {key} failed: {error}"))),
    };
    let script_entry = match pikg {
        Some(reader) => reader
            .read_payload_file("script", SCRIPT_CONFIG_FILE)
            .await
            .ok()
            .flatten()
            .and_then(|raw| named_script_entry(&raw)),
        None => None,
    };
    Ok(OwnScriptFacts { installer, script_entry })
}

/// The `entry` of a `buckyos_script.json`.
fn named_script_entry(raw: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(raw).ok()?;
    Some(value.get("entry")?.as_str()?.to_string()).filter(|entry| !entry.trim().is_empty())
}

impl ControlPanelServer {
    /// system.product.get: the edition, what it runs and the Agent run slot.
    pub(crate) async fn handle_system_product_get(
        &self,
        req: RPCRequest,
    ) -> Result<RPCResponse, RPCErrors> {
        let product = current_product().await?;
        let agent_slot = if product.capabilities.max_running_agents.is_some() {
            current_agent_slot().await?
        } else {
            None
        };
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "edition": product.edition,
                "capabilities": product.capabilities,
                "preinstalled_script_apps": product.preinstalled_script_apps,
                "agent_slot": agent_slot,
            })),
            req.seq,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_staged_script_package_names_its_entry() {
        assert_eq!(named_script_entry(br#"{"entry":"main.py"}"#).as_deref(), Some("main.py"));
        assert_eq!(named_script_entry(br#"{"entry":" "}"#), None);
        assert_eq!(named_script_entry(br#"{}"#), None);
        assert_eq!(named_script_entry(b"not json"), None);
    }
}
