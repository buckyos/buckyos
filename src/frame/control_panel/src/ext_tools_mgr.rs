//! Extension packages of the Zone (ExtTools TODO §3.9.2, X2): the catalog is what the Repo has published plus what the
//! release's seed carries, the desired state is what the administrator ticked, and the per-node status is what each node's
//! reconciler reports. Nothing here installs: the scheduler multiplies the desired state with each node's platform and
//! node_daemon converges on that. A package's online items are downloaded by the nodes themselves; from here the
//! administrator can only ask a node to try again.
//!
//! A package is its AppId (design/pikg/types.md §3.4). The desired state is kept under the manifest `id`, the one name a
//! node's tools root has room for, and records whose package of that name it is: versions are chosen within that AppId,
//! and another publisher's package of the same id takes its place only when the administrator confirms it (rule 4).

use crate::agent_mgr::{list_records, ZoneKv};
use crate::app_install_frontdoor::{higher_risk, recorded_risk, require_package_actor, PackageChange};
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{kRPC, RPCErrors, RPCRequest, RPCResponse, RPCResult};
use buckyos_api::ext_tools_install::{ExtToolsPinFile, EXT_TOOLS_PIN_DIR};
use buckyos_api::pikg::PikgReader;
use buckyos_api::pikg_trust::{
    assess_reader, PikgInstallRecord, PikgRiskLevel, PikgSecurityLevel, PikgSourceKind, PikgSourceRecord, PikgTrust, PikgVersionDecision,
    PikgVersionRejection,
};
use buckyos_api::{
    ext_tools_desired_key, ext_tools_node_status_key, ext_tools_online_request_key, ext_tools_plan_disable, ext_tools_plan_enable,
    ext_tools_platform_of_device, ext_tools_sort_versions, ext_tools_sub_pkg_errors, ext_tools_version_newer, get_buckyos_api_runtime,
    AgentInstallState, AppDoc, AppId, AppType, ExtToolsCatalogEntry, ExtToolsDesired, ExtToolsEnableRequest, ExtToolsManifest,
    ExtToolsNodeStatus, ExtToolsOnlineRequest, ExtToolsPlan, PikgActorKind, PikgApprover, PikgStagingPurpose, RepoListFilter, EXT_TOOLS_DESIRED_PREFIX,
    EXT_MODEL_LOADER_PACKAGE_ID, EXT_TOOLS_MANIFEST_FILE,
};
use buckyos_api::SystemConfigClient;
use name_lib::{DeviceInfo, DID};
use named_store::NamedDataMgr;
use ndn_lib::{load_named_obj_and_verify, FileObject, NamedObject, ObjId};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const META_APP_TYPE: &str = "app_type";
const META_MANIFEST: &str = "ext_manifest";
const META_DIGEST: &str = "pikg_digest";
const META_APP_ID: &str = "app_id";
const META_APP_DOC_ID: &str = "app_doc_id";
const META_RECORD: &str = "pikg_record";
/// How long `ext_tools.skills` waits for one Agent.
const SKILLS_TIMEOUT_SECS: u64 = 5;

fn reason(error: impl std::fmt::Display) -> RPCErrors {
    RPCErrors::ReasonError(error.to_string())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A package's manifest, the same in every payload it carries: what the Repo keeps on the PIKG's file object, so that
/// listing the catalog does not open a multi-gigabyte file. Its `platforms` are the PIKG's sub packages, one for one.
pub(crate) async fn ext_manifest_of_pikg(reader: &PikgReader) -> Result<ExtToolsManifest, RPCErrors> {
    let inspection = reader.inspection();
    let mut manifest: Option<ExtToolsManifest> = None;
    let mut keys = Vec::new();
    for (key, _) in inspection.app_doc.pkg_list.iter() {
        if !buckyos_api::is_ext_tools_sub_pkg(&key) {
            return Err(reason(format!("`{key}` is not an extension package's sub package")));
        }
        let raw = reader.read_payload_file(&key, EXT_TOOLS_MANIFEST_FILE).await.map_err(reason)?;
        let raw = raw.ok_or_else(|| reason(format!("{key} has no {EXT_TOOLS_MANIFEST_FILE}")))?;
        let found = ExtToolsManifest::parse(&String::from_utf8_lossy(&raw)).map_err(reason)?;
        match &manifest {
            Some(first) if first != &found => return Err(reason(format!("{key} carries a different manifest"))),
            Some(_) => {}
            None => manifest = Some(found),
        }
        keys.push(key);
    }
    let manifest = manifest.ok_or_else(|| reason("the package has no payload"))?;
    if manifest.id != inspection.app_doc._base.name || manifest.version != inspection.app_doc.version {
        return Err(reason(format!(
            "the manifest is {} {}, the AppDoc is {} {}",
            manifest.id, manifest.version, inspection.app_doc._base.name, inspection.app_doc.version
        )));
    }
    let errors = ext_tools_sub_pkg_errors(&manifest, keys.iter().map(String::as_str));
    if !errors.is_empty() {
        return Err(reason(errors.join("; ")));
    }
    let reserved = buckyos_api::ext_tools_reserved_provides(&manifest);
    if !reserved.is_empty() {
        return Err(reason(format!("{} provides standard commands: {}", manifest.id, reserved.join(", "))));
    }
    Ok(manifest)
}

pub(crate) fn ext_tools_file_meta(file: &mut FileObject, manifest: &ExtToolsManifest, pikg_digest: &str) {
    file.meta.insert(META_MANIFEST.to_string(), json!(manifest));
    file.meta.insert(META_DIGEST.to_string(), json!(normalize_digest(pikg_digest)));
}

/// What the catalog reads besides the manifest: whose package it is and rule 3 as it was imported.
pub(crate) fn ext_tools_record_meta(file: &mut FileObject, record: &PikgInstallRecord) {
    file.meta.insert(META_APP_ID.to_string(), json!(record.app_id));
    file.meta.insert(META_RECORD.to_string(), json!(record));
}

pub(crate) fn normalize_digest(digest: &str) -> String {
    if digest.starts_with("sha256:") {
        digest.to_string()
    } else {
        format!("sha256:{digest}")
    }
}

fn record_value<'a>(meta: &'a Value, key: &str) -> Option<&'a Value> {
    meta.get(key).or_else(|| meta.get("meta").and_then(|inner| inner.get(key)))
}

/// The AppId of a Repo record: kept with it, or the file's name (`<AppId>.pikg`, the AppId starting with the package id),
/// or the AppDID its name and owner make.
fn app_id_of_record(meta: &Value, manifest: &ExtToolsManifest) -> String {
    if let Some(app_id) = record_value(meta, META_APP_ID).and_then(Value::as_str) {
        return app_id.to_string();
    }
    let named = meta.get("name").and_then(Value::as_str).and_then(|n| n.strip_suffix(".pikg")).and_then(|n| AppId::parse(n).ok());
    if let Some(app_id) = named.filter(|a| a.as_str().starts_with(&format!("{}.", manifest.id))) {
        return app_id.to_string();
    }
    meta.get("owner")
        .and_then(Value::as_str)
        .and_then(|owner| DID::from_str(owner).ok())
        .and_then(|owner| AppDoc::derive_bns_app_did(&manifest.id, &owner).ok())
        .and_then(|did| AppId::from_app_did(&did).ok())
        .map(|app_id| app_id.to_string())
        .unwrap_or_default()
}

fn catalog_entry(content_id: &str, meta: &Value) -> Option<ExtToolsCatalogEntry> {
    if record_value(meta, META_APP_TYPE).and_then(Value::as_str) != Some("ext_tools") {
        return None;
    }
    let manifest: ExtToolsManifest = serde_json::from_value(record_value(meta, META_MANIFEST)?.clone()).ok()?;
    let pikg_digest = record_value(meta, META_DIGEST)?.as_str()?.to_string();
    Some(ExtToolsCatalogEntry {
        app_id: app_id_of_record(meta, &manifest),
        app_doc_object_id: record_value(meta, META_APP_DOC_ID).and_then(Value::as_str).unwrap_or_default().to_string(),
        record: record_value(meta, META_RECORD).and_then(|r| serde_json::from_value(r.clone()).ok()),
        seed: false,
        manifest,
        pikg_digest,
        content_id: content_id.to_string(),
    })
}

/// One publisher's package of one id: every version that can be enabled, newest first.
fn catalog_json(entries: &[ExtToolsCatalogEntry]) -> Vec<Value> {
    let mut grouped: BTreeMap<(&str, &str), Vec<ExtToolsCatalogEntry>> = BTreeMap::new();
    for entry in entries {
        grouped.entry((entry.manifest.id.as_str(), entry.app_id.as_str())).or_default().push(entry.clone());
    }
    let publishers = |id: &str| grouped.keys().filter(|(other, _)| *other == id).count();
    grouped
        .iter()
        .map(|((id, app_id), versions)| {
            let mut versions = versions.clone();
            ext_tools_sort_versions(&mut versions);
            let mut names: Vec<&str> = Vec::new();
            for version in &versions {
                if !names.contains(&version.manifest.version.as_str()) {
                    names.push(&version.manifest.version);
                }
            }
            json!({
                "id": id,
                "app_id": app_id,
                "latest": versions[0],
                "versions": names,
                "seed": versions.iter().find(|v| v.seed).map(|v| &v.manifest.version),
                "conflict": publishers(id) > 1,
            })
        })
        .collect()
}

/// The release's seed on this node: `$BUCKYOS_ROOT/bin/ext-tools`. Every node carries its own; this one stands for what
/// the release ships.
pub(crate) fn seed_entries() -> Vec<ExtToolsCatalogEntry> {
    let dir = buckyos_kit::get_buckyos_root_dir().join(EXT_TOOLS_PIN_DIR);
    match ExtToolsPinFile::load(&dir) {
        Ok(Some(pin)) => pin.catalog_entries(),
        Ok(None) => Vec::new(),
        Err(error) => {
            log::warn!("ext_tools: the seed's pin file: {error}");
            Vec::new()
        }
    }
}

/// The security and risk level of a staged package (§3.13), the signer classified for the administrator importing it,
/// the risk for the actor who imports it (an Agent rates a package nobody here signed as coming from outside).
async fn trust_of(reader: &PikgReader, source: PikgSourceKind, installer: &str, actor: PikgActorKind) -> Result<PikgTrust, RPCErrors> {
    assess_reader(reader, source, installer, actor).await.map_err(reason)
}

/// Rule 3 for enabling `entry`: as it was imported (levels, signer, source), approved now by `by`. A package from the seed
/// came with the system.
fn approval_record(entry: &ExtToolsCatalogEntry, by: &PikgApprover, at_secs: u64) -> Option<PikgInstallRecord> {
    let imported = match (&entry.record, entry.seed) {
        (Some(record), _) => record.clone(),
        (None, true) => PikgInstallRecord {
            app_id: entry.app_id.clone(),
            version: entry.manifest.version.clone(),
            app_doc_object_id: entry.app_doc_object_id.clone(),
            pikg_digest: entry.pikg_digest.clone(),
            security_level: PikgSecurityLevel::System,
            risk_level: buckyos_api::pikg_trust::risk_level_of(
                buckyos_api::pikg_trust::PikgContentClass::NodeCode,
                PikgSecurityLevel::System,
                PikgSourceKind::System,
            ),
            signer_did: None,
            approved_by: String::new(),
            approved_at: 0,
            acting_agent: None,
            source: PikgSourceRecord { kind: PikgSourceKind::System, ..Default::default() },
            dev_overwrite: false,
        },
        (None, false) => return None,
    };
    Some(PikgInstallRecord { approved_by: by.approved_by.clone(), approved_at: at_secs, acting_agent: by.acting_agent.clone(), ..imported })
}

/// Rule A for `set_desired`: the highest risk level among the packages it enables (as imported) and the ones it
/// disables (as recorded when they were enabled); a package without a record counts as high.
fn set_desired_risk(plan: &ExtToolsPlan, desired: &BTreeMap<String, ExtToolsDesired>) -> PikgRiskLevel {
    let by = PikgApprover::default();
    let enabling = plan.enable.iter().map(|entry| recorded_risk(approval_record(entry, &by, 0).as_ref()));
    let disabling = plan.disable.iter().map(|id| recorded_risk(desired.get(id).and_then(|d| d.record.as_ref())));
    enabling.chain(disabling).fold(PikgRiskLevel::Low, higher_risk)
}

/// The nodes to ask for online item `item` of package `id`: every node that reports having it, or the one named.
fn online_request_nodes(reports: &BTreeMap<String, ExtToolsNodeStatus>, id: &str, item: &str, node: Option<&str>) -> Result<Vec<String>, String> {
    let having: Vec<String> = reports.iter().filter(|(_, status)| status.online.contains_key(item)).map(|(node, _)| node.clone()).collect();
    match node {
        Some(node) if having.iter().any(|known| known == node) => Ok(vec![node.to_string()]),
        Some(node) => Err(format!("node {node} has no online item {item} of {id}")),
        None if having.is_empty() => Err(format!("no node has an online item {item} of {id}")),
        None => Ok(having),
    }
}

/// The desired record `set_desired` writes for one package of a plan; `None`: what is there already says it.
pub(crate) fn desired_for(entry: &ExtToolsCatalogEntry, old: Option<&ExtToolsDesired>, decision: Option<PikgVersionDecision>, by: &PikgApprover, now: u64) -> Option<ExtToolsDesired> {
    let unchanged = old.is_some_and(|d| d.enabled && d.app_id == entry.app_id && d.pikg_digest == entry.pikg_digest && d.content_id == entry.content_id);
    if unchanged && decision == Some(PikgVersionDecision::Satisfied) {
        return None;
    }
    let previous = match old.filter(|d| d.enabled && d.app_id == entry.app_id) {
        Some(d) if d.version == entry.manifest.version => d.previous.clone(),
        Some(d) => Some(d.version_ref()),
        None => None,
    };
    Some(ExtToolsDesired {
        schema: buckyos_api::EXT_TOOLS_DESIRED_SCHEMA.to_string(),
        app_id: entry.app_id.clone(),
        version: entry.manifest.version.clone(),
        pikg_digest: entry.pikg_digest.clone(),
        content_id: entry.content_id.clone(),
        app_doc_object_id: entry.app_doc_object_id.clone(),
        seed: entry.seed,
        enabled: true,
        platforms: entry.manifest.platforms.clone(),
        requires: entry.manifest.requires.iter().map(|r| r.id.clone()).collect(),
        by: by.approved_by.clone(),
        at_ms: now,
        previous,
        record: approval_record(entry, by, now / 1000),
    })
}

/// What an import would do, before it does it: the dialog shows this and asks.
pub(crate) struct ImportPreview {
    pub entry: ExtToolsCatalogEntry,
    trust: PikgTrust,
    /// The same version of the same AppId is in the Repo already.
    pub in_repo: Option<ExtToolsCatalogEntry>,
    pub rejection: Option<PikgVersionRejection>,
    /// Other publishers whose package has the same id, in the Repo, in the seed or enabled.
    conflicts: Vec<Value>,
    pub enable_plan: ExtToolsPlan,
}

pub(crate) fn import_preview(entry: ExtToolsCatalogEntry, trust: PikgTrust, catalog: &[ExtToolsCatalogEntry], desired: &BTreeMap<String, ExtToolsDesired>) -> ImportPreview {
    let id = entry.manifest.id.clone();
    let in_repo = catalog.iter().find(|e| !e.seed && e.app_id == entry.app_id && e.manifest.version == entry.manifest.version).cloned();
    let rejection = in_repo.as_ref().and_then(|existing| {
        let same = if !existing.app_doc_object_id.is_empty() && !entry.app_doc_object_id.is_empty() {
            existing.app_doc_object_id == entry.app_doc_object_id
        } else {
            existing.pikg_digest == entry.pikg_digest
        };
        (!same).then(|| PikgVersionRejection::SameVersionDifferentContent { version: entry.manifest.version.clone() })
    });
    let mut publishers: BTreeMap<String, (Vec<String>, bool)> = BTreeMap::new();
    for other in catalog.iter().filter(|e| e.manifest.id == id && !e.app_id.is_empty() && e.app_id != entry.app_id) {
        let known = publishers.entry(other.app_id.clone()).or_default();
        if !known.0.contains(&other.manifest.version) {
            known.0.push(other.manifest.version.clone());
        }
    }
    if let Some(enabled) = desired.get(&id).filter(|d| d.enabled && !d.app_id.is_empty() && d.app_id != entry.app_id) {
        publishers.entry(enabled.app_id.clone()).or_default().1 = true;
    }
    let conflicts = publishers.into_iter().map(|(app_id, (versions, enabled))| json!({"app_id": app_id, "versions": versions, "enabled": enabled})).collect();
    let mut offered: Vec<ExtToolsCatalogEntry> = catalog.iter().filter(|e| !(e.app_id == entry.app_id && e.manifest.version == entry.manifest.version && !e.seed)).cloned().collect();
    offered.push(in_repo.clone().unwrap_or_else(|| entry.clone()));
    let request = ExtToolsEnableRequest { id, version: Some(entry.manifest.version.clone()), app_id: Some(entry.app_id.clone()), rollback: false, replace: true };
    let enable_plan = ext_tools_plan_enable(&offered, desired, &request);
    ImportPreview { entry, trust, in_repo, rejection, conflicts, enable_plan }
}

impl ImportPreview {
    fn to_json(&self, desired: &BTreeMap<String, ExtToolsDesired>) -> Value {
        let id = &self.entry.manifest.id;
        json!({
            "id": id,
            "app_id": self.entry.app_id,
            "version": self.entry.manifest.version,
            "app_doc_object_id": self.entry.app_doc_object_id,
            "pikg_digest": self.entry.pikg_digest,
            "manifest": self.entry.manifest,
            "trust": self.trust,
            "in_repo": self.in_repo.is_some(),
            "rejection": self.rejection,
            "conflicts": self.conflicts,
            "enabled": desired.get(id).filter(|d| d.enabled).map(|d| json!({"app_id": d.app_id, "version": d.version})),
            "enable_plan": self.enable_plan,
        })
    }
}

#[derive(Debug, Default)]
pub(crate) struct DesiredState {
    pub records: BTreeMap<String, ExtToolsDesired>,
    /// Records that do not read, by id: left alone everywhere (nodes keep what they have) and shown as they are.
    pub errors: BTreeMap<String, String>,
}

/// What can be enabled: the Repo's, then the seed's.
pub(crate) async fn enableable_entries() -> Result<Vec<ExtToolsCatalogEntry>, RPCErrors> {
    let repo = get_buckyos_api_runtime()?.get_repo_client().await.map_err(reason)?;
    let records = repo.list(Some(RepoListFilter { status: Some("pinned".to_string()), ..Default::default() })).await?;
    let mut entries: Vec<ExtToolsCatalogEntry> = records.iter().filter_map(|record| catalog_entry(&record.content_id, &record.meta)).collect();
    entries.extend(seed_entries());
    Ok(entries)
}

pub(crate) async fn desired_state_in(client: &SystemConfigClient) -> DesiredState {
    let prefix = EXT_TOOLS_DESIRED_PREFIX.trim_end_matches('/');
    let ids = client.list(prefix).await.map_err(reason).unwrap_or_default();
    let mut state = DesiredState::default();
    for id in ids {
        let read = client.get(&ext_tools_desired_key(&id)).await.map_err(|e| e.to_string());
        match read.and_then(|value| ExtToolsDesired::parse(&id, &value.value)) {
            Ok(desired) => {
                state.records.insert(id, desired);
            }
            Err(error) => {
                log::warn!("ext_tools: {error}");
                state.errors.insert(id, error);
            }
        }
    }
    state
}

/// Puts an extension package whose PIKG FileObject `staged_id` is in `store` into the Repo, byte for byte, with what the
/// catalog reads (manifest, digest, AppId, rule 3 as imported). Returns the Repo's content id.
pub(crate) async fn publish_ext_tools_pikg(
    store: &NamedDataMgr,
    staged_id: &ObjId,
    reader: &PikgReader,
    manifest: &ExtToolsManifest,
    record: &PikgInstallRecord,
) -> Result<ObjId, RPCErrors> {
    let object = store.get_object(staged_id).await.map_err(reason)?;
    let mut file: FileObject = load_named_obj_and_verify(staged_id, &object).map_err(reason)?;
    file.name = format!("{}.pikg", record.app_id);
    crate::app_installer::AppInstaller::published_pikg_meta(&mut file, &reader.inspection().app_doc, &reader.inspection().app_doc_object_id);
    ext_tools_file_meta(&mut file, manifest, reader.pikg_digest());
    ext_tools_record_meta(&mut file, record);
    let (file_id, file_body) = file.gen_obj_id();
    store.put_object(&file_id, &file_body).await.map_err(reason)?;
    let repo = get_buckyos_api_runtime()?.get_repo_client().await.map_err(reason)?;
    repo.store(&file_id.to_string()).await
}

impl ControlPanelServer {
    /// `ext_tools.download`: ask the nodes that have online item `item` of package `id` (or only `node`) to download it
    /// again, whatever became of the last attempt. A node's reconciler takes the request on its next round, and a node
    /// in the middle of that download answers it with the one under way. Anyone signed in to this Zone may ask (a user,
    /// an Agent, a service): whoever uses an item first asks for it. Only an item a package installed there declares is
    /// downloaded, so a request installs nothing; the reconciler decides whether a failed item is tried again yet.
    pub(crate) async fn handle_ext_tools_download(&self, req: RPCRequest, principal: Option<&RpcAuthPrincipal>) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        if principal.session.is_external {
            return Err(RPCErrors::NoPermission("[install:session_not_allowed] only sessions of this Zone ask its nodes to download".into()));
        }
        let id = Self::require_param_str(&req, "id")?;
        let item = Self::require_param_str(&req, "item")?;
        let node = Self::param_str(&req, "node");
        let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
        let mut reports: BTreeMap<String, ExtToolsNodeStatus> = BTreeMap::new();
        for node in client.list("devices").await.map_err(reason)? {
            if let Ok(value) = client.get(&ext_tools_node_status_key(&node, &id)).await {
                if let Ok(status) = serde_json::from_str(&value.value) {
                    reports.insert(node, status);
                }
            }
        }
        let nodes = online_request_nodes(&reports, &id, &item, node.as_deref()).map_err(reason)?;
        let request_ms = now_ms();
        let request = ExtToolsOnlineRequest { package: id.clone(), request_ms, by: principal.username.clone() };
        let raw = serde_json::to_string(&request).map_err(reason)?;
        for node in &nodes {
            client.set(&ext_tools_online_request_key(node, &item), &raw).await.map_err(reason)?;
        }
        Ok(RPCResponse::new(RPCResult::Success(json!({"ok": true, "id": id, "item": item, "request_ms": request_ms, "nodes": nodes})), req.seq))
    }

    async fn ext_tools_enableable(&self) -> Result<Vec<ExtToolsCatalogEntry>, RPCErrors> {
        enableable_entries().await
    }

    async fn ext_tools_desired(&self) -> Result<DesiredState, RPCErrors> {
        let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
        Ok(desired_state_in(&client).await)
    }

    /// `ext_tools.catalog`: what can be enabled — by publisher and id, the Repo's versions and the seed's — and what each
    /// package provides. An Agent asks this to tell which package would give a skill its missing command.
    pub(crate) async fn handle_ext_tools_catalog(&self, req: RPCRequest) -> Result<RPCResponse, RPCErrors> {
        let entries = self.ext_tools_enableable().await?;
        Ok(RPCResponse::new(RPCResult::Success(json!({"packages": catalog_json(&entries)})), req.seq))
    }

    /// `ext_tools.status`: package × node, for the administration page. A package is one id as the nodes have it: its
    /// publisher (`app_id`), that publisher's versions (`latest`, `versions`, `upgrade`, `seed`), other publishers of the
    /// same id (`others`), the desired record or why it does not read (`desired_error`), and each node's report with its
    /// online items (`nodes.<node>.online.<item>`) and, per tools root, the commands that wait for them.
    pub(crate) async fn handle_ext_tools_status(&self, req: RPCRequest) -> Result<RPCResponse, RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        let client = runtime.get_system_config_client().await?;
        let entries = self.ext_tools_enableable().await?;
        let desired = self.ext_tools_desired().await?;
        let mut nodes = Vec::new();
        let mut reports: BTreeMap<String, BTreeMap<String, ExtToolsNodeStatus>> = BTreeMap::new();
        for node in client.list("devices").await.map_err(reason)? {
            if let Ok(info) = client.get(&format!("devices/{node}/info")).await {
                if let Ok(info) = serde_json::from_str::<DeviceInfo>(&info.value) {
                    nodes.push(json!({
                        "id": node,
                        "os": info.os,
                        "arch": info.arch,
                        "platform": ext_tools_platform_of_device(&info.os, &info.arch).map(|p| p.name),
                        "containers": info.device_doc.support_container,
                    }));
                }
            }
            for id in client.list(&format!("nodes/{node}/ext_tools")).await.unwrap_or_default() {
                if let Ok(value) = client.get(&ext_tools_node_status_key(&node, &id)).await {
                    if let Ok(status) = serde_json::from_str(&value.value) {
                        reports.entry(id).or_default().insert(node.clone(), status);
                    }
                }
            }
        }
        let mut packages = status_packages(&entries, &desired, &reports);
        let subscription = crate::ext_tools_feed::subscription_status(&client, desired.records.get(EXT_MODEL_LOADER_PACKAGE_ID)).await;
        for package in packages.iter_mut() {
            package["subscription"] = if package["id"] == json!(EXT_MODEL_LOADER_PACKAGE_ID) { subscription.clone() } else { Value::Null };
        }
        Ok(RPCResponse::new(RPCResult::Success(json!({"packages": packages, "nodes": nodes})), req.seq))
    }

    /// `ext_tools.check_feed`: checks the `local-models` subscription now and applies its ext-model-loader release (a
    /// failed one is tried again). A failure is not an error here: it is in `subscription.failure`.
    pub(crate) async fn handle_ext_tools_check_feed(&self, req: RPCRequest, principal: Option<&RpcAuthPrincipal>) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_package_actor(principal, PackageChange::PLAN)?;
        if let Err(error) = crate::ext_tools_feed::check_feed_now().await {
            log::warn!("ext_tools.check_feed: {error}");
        }
        let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
        let desired = desired_state_in(&client).await;
        let subscription = crate::ext_tools_feed::subscription_status(&client, desired.records.get(EXT_MODEL_LOADER_PACKAGE_ID)).await;
        Ok(RPCResponse::new(RPCResult::Success(json!({"ok": true, "subscription": subscription})), req.seq))
    }

    fn ext_tools_request(req: &RPCRequest) -> Result<(ExtToolsEnableRequest, bool), RPCErrors> {
        let id = Self::require_param_str(req, "id")?;
        let flag = |name: &str| req.params.get(name).and_then(Value::as_bool).unwrap_or(false);
        let enabled = req.params.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let request = ExtToolsEnableRequest {
            id,
            version: Self::param_str(req, "version"),
            app_id: Self::param_str(req, "app_id"),
            rollback: flag("rollback"),
            replace: flag("replace"),
        };
        Ok((request, enabled))
    }

    fn ext_tools_plan_of(entries: &[ExtToolsCatalogEntry], desired: &BTreeMap<String, ExtToolsDesired>, request: &ExtToolsEnableRequest, enabled: bool) -> ExtToolsPlan {
        if enabled {
            ext_tools_plan_enable(entries, desired, request)
        } else {
            ext_tools_plan_disable(entries, desired, &request.id)
        }
    }

    /// `ext_tools.plan`: what the same `set_desired` would do, for the confirmation page.
    pub(crate) async fn handle_ext_tools_plan(&self, req: RPCRequest) -> Result<RPCResponse, RPCErrors> {
        let (request, enabled) = Self::ext_tools_request(&req)?;
        let entries = self.ext_tools_enableable().await?;
        let desired = self.ext_tools_desired().await?;
        let plan = Self::ext_tools_plan_of(&entries, &desired.records, &request, enabled);
        Ok(RPCResponse::new(RPCResult::Success(serde_json::to_value(plan).map_err(reason)?), req.seq))
    }

    /// `ext_tools.set_desired { id, enabled, version?, app_id?, rollback?, replace? }` (an administrator, in the Control
    /// Panel or on the command line): enable, upgrade, go back to the
    /// previous version, replace another publisher's package of the id, or disable. The whole `requires` chain lands in
    /// one transaction, or nothing does; each record keeps rule 3 and the version it replaced.
    pub(crate) async fn handle_ext_tools_set_desired(&self, req: RPCRequest, principal: Option<&RpcAuthPrincipal>) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_package_actor(principal, PackageChange::PLAN)?;
        let (request, enabled) = Self::ext_tools_request(&req)?;
        let id = request.id.clone();
        let entries = self.ext_tools_enableable().await?;
        let desired = self.ext_tools_desired().await?.records;
        let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
        let now = now_ms();
        // A seeded package neither the Repo nor this release's seed can name: asking for it again means leaving it to
        // whatever seeded it, which only needs the Zone to have no more to say about it.
        if enabled && !entries.iter().any(|e| e.manifest.id == id) && desired.get(&id).is_some_and(|d| !d.enabled) {
            client.delete(&ext_tools_desired_key(&id)).await.map_err(reason)?;
            return Ok(RPCResponse::new(RPCResult::Success(json!({"ok": true, "plan": ExtToolsPlan::default()})), req.seq));
        }
        let plan = Self::ext_tools_plan_of(&entries, &desired, &request, enabled);
        if !plan.errors.is_empty() {
            return Err(reason(plan.errors.join("; ")));
        }
        let actor = require_package_actor(principal, PackageChange::commit(set_desired_risk(&plan, &desired)).without_sudo())?;
        let approver = actor.approver();
        let mut writes: Vec<(String, ExtToolsDesired)> = plan
            .enable
            .iter()
            .filter_map(|entry| {
                let id = &entry.manifest.id;
                desired_for(entry, desired.get(id), plan.decisions.get(id).copied(), &approver, now).map(|state| (id.clone(), state))
            })
            .collect();
        for gone in &plan.disable {
            let Some(mut state) = desired.get(gone).cloned() else {
                writes.push((
                    gone.clone(),
                    ExtToolsDesired {
                        schema: buckyos_api::EXT_TOOLS_DESIRED_SCHEMA.to_string(),
                        app_id: String::new(),
                        version: String::new(),
                        pikg_digest: String::new(),
                        content_id: String::new(),
                        app_doc_object_id: String::new(),
                        seed: false,
                        enabled: false,
                        platforms: Vec::new(),
                        requires: Vec::new(),
                        by: actor.owner_user_id.clone(),
                        at_ms: now,
                        previous: None,
                        record: None,
                    },
                ));
                continue;
            };
            state.enabled = false;
            state.by = actor.owner_user_id.clone();
            state.at_ms = now;
            writes.push((gone.clone(), state));
        }
        let mut tx = std::collections::HashMap::new();
        for (key, state) in writes {
            let raw = serde_json::to_string(&state).map_err(reason)?;
            tx.insert(ext_tools_desired_key(&key), buckyos_kit::KVAction::Update(raw));
        }
        if !tx.is_empty() {
            client.exec_tx(tx, None).await.map_err(reason)?;
        }
        Ok(RPCResponse::new(RPCResult::Success(json!({"ok": true, "plan": plan})), req.seq))
    }

    /// `ext_tools.import { staging_handle, dry_run?, confirm_conflict?, source? }`: put an already built `.pikg` (an
    /// official release asset, or a system integrator's package) into the Repo byte for byte, so that the Zone's digest is
    /// the one the installer's seed carries. An administrator with a sudo session (the command line counts as one); a dry
    /// run needs no sudo. `source` defaults to the one the handle was finalized with. `dry_run` only
    /// says what it would do (`in_repo`, `rejection`, `conflicts`, `trust`, and `enable_plan`: what enabling it right after
    /// would be). The same version of the same AppId with other content is refused (rule 4); another publisher's package
    /// of the same id needs `confirm_conflict`.
    pub(crate) async fn handle_ext_tools_import(&self, req: RPCRequest, principal: Option<&RpcAuthPrincipal>) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let dry_run = req.params.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
        let actor = require_package_actor(principal, if dry_run { PackageChange::PLAN } else { PackageChange::COMMIT })?;
        let handle = Self::require_param_str(&req, "staging_handle")?;
        let confirm_conflict = req.params.get("confirm_conflict").and_then(Value::as_bool).unwrap_or(false);
        let asked_source: Option<PikgSourceRecord> = match req.params.get("source").filter(|v| !v.is_null()) {
            Some(value) => Some(serde_json::from_value(value.clone()).map_err(|e| RPCErrors::ParseRequestError(format!("source: {e}")))?),
            None => None,
        };
        let runtime = get_buckyos_api_runtime()?;
        let (metadata, staged_id) = self
            .staging_store
            .resolve(&handle, principal.username.as_str(), principal.authenticated_app_id.as_str(), &runtime.zone_id, PikgStagingPurpose::Inspect, None)
            .await?;
        let source = asked_source.unwrap_or_else(|| metadata.source.clone());
        let reader = self.staging_store.reader(&staged_id, &metadata.pikg_digest).await?;
        let app_doc = reader.inspection().app_doc.clone();
        if app_doc.get_app_type() != AppType::ExtTools {
            return Err(reason(format!("{} is not an extension package", app_doc._base.name)));
        }
        let manifest = ext_manifest_of_pikg(&reader).await?;
        let app_id = AppId::from_app_did(app_doc.app_did()).map_err(RPCErrors::ReasonError)?;
        let app_doc_object_id = reader.inspection().app_doc_object_id.to_string();
        let pikg_digest = normalize_digest(reader.pikg_digest());
        let trust = trust_of(&reader, source.kind, &actor.owner_user_id, actor.kind).await?;
        if !dry_run {
            require_package_actor(principal, PackageChange::commit(trust.risk_level))
                .map_err(|error| crate::app_install_frontdoor::with_signing_hint(error, &trust))?;
        }
        let record = PikgInstallRecord {
            app_id: app_id.to_string(),
            version: manifest.version.clone(),
            app_doc_object_id: app_doc_object_id.clone(),
            pikg_digest: pikg_digest.clone(),
            security_level: trust.security_level,
            risk_level: trust.risk_level,
            signer_did: trust.signer.as_ref().map(|s| s.signer_did.clone()),
            approved_by: actor.owner_user_id.clone(),
            approved_at: now_ms() / 1000,
            acting_agent: actor.acting_agent.clone(),
            source,
            dev_overwrite: false,
        };
        let candidate = ExtToolsCatalogEntry {
            manifest: manifest.clone(),
            pikg_digest: pikg_digest.clone(),
            content_id: String::new(),
            app_id: app_id.to_string(),
            app_doc_object_id: app_doc_object_id.clone(),
            seed: false,
            record: Some(record.clone()),
        };
        let catalog = self.ext_tools_enableable().await?;
        let desired = self.ext_tools_desired().await?.records;
        let preview = import_preview(candidate, trust, &catalog, &desired);
        let mut result = preview.to_json(&desired);
        if dry_run {
            result["ok"] = json!(true);
            result["dry_run"] = json!(true);
            return Ok(RPCResponse::new(RPCResult::Success(result), req.seq));
        }
        if let Some(rejection) = &preview.rejection {
            return Err(reason(format!("{} {}: {rejection}", manifest.id, manifest.version)));
        }
        if !preview.conflicts.is_empty() && !confirm_conflict {
            let others: Vec<&str> = preview.conflicts.iter().filter_map(|c| c["app_id"].as_str()).collect();
            return Err(reason(format!(
                "{} is also the id of another publisher's package ({}): importing it needs confirm_conflict",
                manifest.id,
                others.join(", ")
            )));
        }
        if let Some(existing) = &preview.in_repo {
            result["ok"] = json!(true);
            result["stored"] = json!(false);
            result["content_id"] = json!(existing.content_id);
            result["entry"] = json!(existing);
            return Ok(RPCResponse::new(RPCResult::Success(result), req.seq));
        }
        let store = self.staging_store.named_store().await?;
        let stored = publish_ext_tools_pikg(&store, &staged_id, &reader, &manifest, &record).await?;
        let mut entry = preview.entry.clone();
        entry.content_id = stored.to_string();
        result["ok"] = json!(true);
        result["stored"] = json!(true);
        result["content_id"] = json!(entry.content_id);
        result["entry"] = json!(entry);
        Ok(RPCResponse::new(RPCResult::Success(result), req.seq))
    }

    /// `ext_tools.skills`: command -> the skills that rely on it, from each Agent's own `skills.list` (front matter
    /// `commands`), asked with the caller's session: an Agent answers its owner and root, so an administrator who is
    /// neither sees the Agents that did not answer in `agents`. The static answer to "who would this package help".
    pub(crate) async fn handle_ext_tools_skills(&self, req: RPCRequest, principal: Option<&RpcAuthPrincipal>) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let admin = principal.user_type.is_privileged();
        let kv = ZoneKv::connect().await?;
        let scope = (!admin).then_some(principal.owner_user_id.as_str());
        let agents: Vec<(String, String)> = list_records(&kv, scope)
            .await?
            .into_iter()
            .filter(|(_, record)| record.state != AgentInstallState::Removed)
            .map(|(owner, record)| (owner, record.agent_id.to_string()))
            .collect();
        let port = get_buckyos_api_runtime()?.node_gateway_port;
        let token = req.token.clone();
        let asked = futures::future::join_all(agents.iter().map(|(_, agent_id)| {
            let client = kRPC::new_with_timeout_secs(&format!("http://127.0.0.1:{port}/kapi/{agent_id}"), token.clone(), SKILLS_TIMEOUT_SECS);
            async move { client.call("skills.list", json!({})).await }
        }))
        .await;
        let mut commands: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut answered = Vec::new();
        for ((owner, agent_id), result) in agents.iter().zip(asked) {
            match result {
                Ok(skills) => {
                    for (command, skill) in skills_by_command(&skills) {
                        let used = json!({"agent_id": agent_id, "skill": skill});
                        let list = commands.entry(command).or_default();
                        if !list.contains(&used) {
                            list.push(used);
                        }
                    }
                    answered.push(json!({"agent_id": agent_id, "owner": owner, "ok": true}));
                }
                Err(error) => answered.push(json!({"agent_id": agent_id, "owner": owner, "ok": false, "error": error.to_string()})),
            }
        }
        Ok(RPCResponse::new(RPCResult::Success(json!({"commands": commands, "agents": answered})), req.seq))
    }
}

/// `(command, skill name)` of an Agent's `skills.list` answer.
fn skills_by_command(skills: &Value) -> Vec<(String, String)> {
    let list = skills.as_array().or_else(|| skills.get("skills").and_then(Value::as_array));
    list.into_iter()
        .flatten()
        .filter_map(|skill| {
            let name = skill.get("name")?.as_str()?;
            let commands = skill.get("commands")?.as_array()?;
            Some(commands.iter().filter_map(Value::as_str).map(move |command| (command.to_string(), name.to_string())))
        })
        .flatten()
        .collect()
}

/// The status page's packages: one per id the Zone knows of, from the catalog, the desired state, the nodes' reports and
/// the seed.
fn status_packages(entries: &[ExtToolsCatalogEntry], desired: &DesiredState, reports: &BTreeMap<String, BTreeMap<String, ExtToolsNodeStatus>>) -> Vec<Value> {
    let mut ids: BTreeSet<String> = entries.iter().map(|e| e.manifest.id.clone()).collect();
    ids.extend(desired.records.keys().cloned());
    ids.extend(desired.errors.keys().cloned());
    ids.extend(reports.keys().cloned());
    let catalog = catalog_json(entries);
    ids.into_iter()
        .map(|id| {
            let record = desired.records.get(&id);
            let publishers: Vec<&Value> = catalog.iter().filter(|c| c["id"] == json!(id)).collect();
            let app_id = record
                .map(|d| d.app_id.clone())
                .filter(|a| !a.is_empty())
                .or_else(|| publishers.iter().find(|p| p["seed"].is_string()).and_then(|p| p["app_id"].as_str()).map(str::to_string))
                .or_else(|| (publishers.len() == 1).then(|| publishers[0]["app_id"].as_str().unwrap_or_default().to_string()))
                .unwrap_or_default();
            let own = publishers.iter().find(|p| p["app_id"] == json!(app_id)).copied();
            let others: Vec<Value> = publishers
                .iter()
                .filter(|p| p["app_id"] != json!(app_id))
                .map(|p| json!({"app_id": p["app_id"], "latest": p["latest"], "versions": p["versions"]}))
                .collect();
            let nodes = reports.get(&id);
            let current = record
                .filter(|d| d.enabled)
                .map(|d| d.version.clone())
                .or_else(|| nodes.and_then(|n| n.values().map(|s| s.version.clone()).find(|v| !v.is_empty())));
            let mut own_entries: Vec<&ExtToolsCatalogEntry> = entries.iter().filter(|e| e.manifest.id == id && (e.app_id == app_id || app_id.is_empty())).collect();
            own_entries.sort_by(|a, b| {
                if ext_tools_version_newer(&a.manifest.version, &b.manifest.version) {
                    std::cmp::Ordering::Less
                } else if ext_tools_version_newer(&b.manifest.version, &a.manifest.version) {
                    std::cmp::Ordering::Greater
                } else {
                    a.seed.cmp(&b.seed)
                }
            });
            let upgrade = match (&current, own_entries.first()) {
                (Some(current), Some(newest)) if ext_tools_version_newer(&newest.manifest.version, current) => {
                    Some(json!({"version": newest.manifest.version, "seed": newest.seed}))
                }
                _ => None,
            };
            let seed = own_entries.iter().find(|e| e.seed).map(|e| json!({"version": e.manifest.version, "pikg_digest": e.pikg_digest, "newer": current.as_ref().is_some_and(|c| ext_tools_version_newer(&e.manifest.version, c))}));
            json!({
                "id": id,
                "app_id": app_id,
                "latest": own.map(|p| &p["latest"]),
                "versions": own.map(|p| &p["versions"]),
                "desired": record,
                "desired_error": desired.errors.get(&id),
                "nodes": nodes,
                "seed": seed,
                "upgrade": upgrade,
                "others": others,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: &str) -> Value {
        json!({
            "schema": "buckyos.ext_tools/1", "id": "ext-core", "version": version,
            "provides": [{"command": "ffmpeg", "version_probe": "ffmpeg -version"}],
            "platforms": ["linux-x86_64"],
        })
    }

    fn entry(version: &str, app_id: &str, seed: bool) -> ExtToolsCatalogEntry {
        ExtToolsCatalogEntry {
            manifest: serde_json::from_value(manifest(version)).unwrap(),
            pikg_digest: format!("sha256:{app_id}-{version}"),
            content_id: if seed { String::new() } else { format!("file:{app_id}-{version}") },
            app_id: app_id.to_string(),
            app_doc_object_id: format!("appdoc:{app_id}-{version}"),
            seed,
            record: None,
        }
    }

    const OFFICIAL: &str = "ext-core.buckyos.bns.did";
    const OTHER: &str = "ext-core.vendor.bns.did";

    #[test]
    fn a_repo_record_is_a_catalog_entry_only_when_it_is_an_extension_package() {
        let flat = json!({"app_type": "ext_tools", "ext_manifest": manifest("1.0.0"), "pikg_digest": "sha256:ab", "app_doc_id": "appdoc:1", "app_id": OFFICIAL});
        let entry = catalog_entry("file:1", &flat).unwrap();
        assert_eq!(entry.manifest.id, "ext-core");
        assert_eq!(entry.content_id, "file:1");
        assert_eq!(entry.app_id, OFFICIAL);
        assert_eq!(entry.app_doc_object_id, "appdoc:1");
        let nested = json!({"name": format!("{OFFICIAL}.pikg"), "meta": {"app_type": "ext_tools", "ext_manifest": manifest("1.0.0"), "pikg_digest": "sha256:ab", "app_doc_id": "appdoc:1"}});
        assert_eq!(catalog_entry("file:1", &nested).unwrap(), entry, "the AppId from the file name");
        let owned = json!({"name": "ext-core-1.0.0.pikg", "owner": "did:bns:buckyos", "meta": {"app_type": "ext_tools", "ext_manifest": manifest("1.0.0"), "pikg_digest": "sha256:ab"}});
        assert_eq!(catalog_entry("file:1", &owned).unwrap().app_id, OFFICIAL, "the AppDID name and owner make");
        assert!(catalog_entry("file:2", &json!({"app_type": "dapp"})).is_none());
        assert!(catalog_entry("file:3", &json!({"app_type": "ext_tools"})).is_none(), "published before manifests were kept: nothing to resolve with");
    }

    #[test]
    fn a_download_is_asked_of_the_nodes_that_have_the_online_item() {
        let report = |items: Value| -> ExtToolsNodeStatus { serde_json::from_value(json!({"version": "1.4.0", "stage": "active", "online": items, "at_ms": 1})).unwrap() };
        let chromium = json!({"chromium": {"state": "failed", "version": "159.0", "size_bytes": 10, "downloaded_bytes": 4, "error": "HTTP 404", "updated_at_ms": 1}});
        let reports = BTreeMap::from([("ood1".to_string(), report(chromium.clone())), ("ood2".to_string(), report(chromium)), ("mac".to_string(), report(json!({})))]);
        assert_eq!(serde_json::to_value(&reports["ood1"]).unwrap()["online"]["chromium"]["state"], "failed", "the status carries it through");
        assert_eq!(online_request_nodes(&reports, "ext-core", "chromium", None).unwrap(), vec!["ood1".to_string(), "ood2".to_string()]);
        assert_eq!(online_request_nodes(&reports, "ext-core", "chromium", Some("ood2")).unwrap(), vec!["ood2".to_string()]);
        assert_eq!(online_request_nodes(&reports, "ext-core", "chromium", Some("mac")).unwrap_err(), "node mac has no online item chromium of ext-core");
        assert_eq!(online_request_nodes(&reports, "ext-core", "firefox", None).unwrap_err(), "no node has an online item firefox of ext-core");
        assert_eq!(buckyos_api::ext_tools_online_request_key("ood1", "chromium"), "nodes/ood1/ext_tools_online/chromium");
    }

    #[test]
    fn the_skills_a_package_helps_come_from_each_agents_skill_list() {
        let listed = json!([
            {"kind": "work", "name": "aigc_video", "commands": ["ffmpeg", "ffprobe"]},
            {"kind": "plan", "name": "plan_simple"},
            {"kind": "work", "name": "pdf", "commands": ["pdftotext"]},
        ]);
        assert_eq!(
            skills_by_command(&listed),
            vec![("ffmpeg".to_string(), "aigc_video".to_string()), ("ffprobe".to_string(), "aigc_video".to_string()), ("pdftotext".to_string(), "pdf".to_string())]
        );
        assert!(skills_by_command(&json!({"error": "x"})).is_empty());
    }

    #[test]
    fn the_catalog_lists_each_publishers_package_once_with_its_newest_first() {
        let listed = catalog_json(&[entry("1.9.0", OFFICIAL, false), entry("1.10.0", OFFICIAL, true), entry("1.10.0", OFFICIAL, false), entry("2.0.0", OTHER, false)]);
        assert_eq!(listed.len(), 2);
        let official = listed.iter().find(|p| p["app_id"] == OFFICIAL).unwrap();
        assert_eq!(official["latest"]["manifest"]["version"], "1.10.0");
        assert_eq!(official["latest"]["seed"], json!(null), "of one version, the Repo's copy");
        assert_eq!(official["versions"], json!(["1.10.0", "1.9.0"]));
        assert_eq!(official["seed"], "1.10.0");
        assert_eq!(official["conflict"], true);
    }

    #[test]
    fn a_record_that_does_not_read_is_shown_and_the_rest_still_is() {
        let desired = DesiredState {
            records: BTreeMap::from([("ext-core".to_string(), desired_for(&entry("1.0.0", OFFICIAL, false), None, None, &root(), 1000).unwrap())]),
            errors: BTreeMap::from([("ext-broken".to_string(), "missing field `version`".to_string())]),
        };
        let packages = status_packages(&[entry("1.0.0", OFFICIAL, false), entry("1.1.0", OFFICIAL, true)], &desired, &BTreeMap::new());
        let broken = packages.iter().find(|p| p["id"] == "ext-broken").unwrap();
        assert_eq!(broken["desired_error"], "missing field `version`");
        let core = packages.iter().find(|p| p["id"] == "ext-core").unwrap();
        assert_eq!(core["upgrade"], json!({"version": "1.1.0", "seed": true}), "a newer seed than what is enabled: offered, not done");
        assert_eq!(core["seed"]["newer"], true);
    }

    #[test]
    fn a_seeded_package_nobody_enabled_shows_with_its_seed() {
        let report: ExtToolsNodeStatus = serde_json::from_value(json!({"version": "1.0.0", "stage": "active", "at_ms": 1})).unwrap();
        let reports = BTreeMap::from([("ext-core".to_string(), BTreeMap::from([("ood1".to_string(), report)]))]);
        let packages = status_packages(&[entry("1.0.0", OFFICIAL, true), entry("1.2.0", OTHER, false)], &DesiredState::default(), &reports);
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0]["app_id"], OFFICIAL, "the seed's publisher when nothing else says");
        assert_eq!(packages[0]["upgrade"], json!(null), "another publisher's newer version is no upgrade");
        assert_eq!(packages[0]["others"][0]["app_id"], OTHER);
    }

    fn root() -> PikgApprover {
        PikgApprover { approved_by: "root".to_string(), acting_agent: None }
    }

    #[test]
    fn an_agent_enables_what_is_not_high_risk_and_is_recorded() {
        let mut imported = entry("1.0.0", OFFICIAL, false);
        let seeded = entry("1.1.0", OFFICIAL, true);
        let plan = |enable: Vec<ExtToolsCatalogEntry>, disable: Vec<String>| ExtToolsPlan { enable, disable, ..Default::default() };
        let none = BTreeMap::new();
        assert_eq!(set_desired_risk(&plan(vec![seeded.clone()], vec![]), &none), PikgRiskLevel::Low, "the seed came with the system");
        assert_eq!(set_desired_risk(&plan(vec![imported.clone()], vec![]), &none), PikgRiskLevel::High, "no record: high");
        imported.record = approval_record(&seeded, &root(), 1).map(|record| PikgInstallRecord { risk_level: PikgRiskLevel::Medium, ..record });
        assert_eq!(set_desired_risk(&plan(vec![imported.clone(), seeded.clone()], vec![]), &none), PikgRiskLevel::Medium);
        assert_eq!(set_desired_risk(&plan(vec![], vec!["gone".to_string()]), &none), PikgRiskLevel::High, "disabling an unknown record");
        let agent = PikgApprover { approved_by: "alice".to_string(), acting_agent: Some("jarvis".to_string()) };
        let state = desired_for(&imported, None, Some(PikgVersionDecision::Install), &agent, 9000).unwrap();
        let record = state.record.unwrap();
        assert_eq!((state.by.as_str(), record.approved_by.as_str(), record.acting_agent.as_deref()), ("alice", "alice", Some("jarvis")));
        let desired = BTreeMap::from([("ext-core".to_string(), desired_for(&seeded, None, None, &root(), 1).unwrap())]);
        assert_eq!(set_desired_risk(&plan(vec![], vec!["ext-core".to_string()]), &desired), PikgRiskLevel::Low);
    }

    #[test]
    fn enabling_keeps_rule_3_and_the_version_to_go_back_to() {
        let mut imported = entry("1.0.0", OFFICIAL, false);
        imported.record = Some(PikgInstallRecord {
            app_id: OFFICIAL.to_string(),
            version: "1.0.0".to_string(),
            app_doc_object_id: imported.app_doc_object_id.clone(),
            pikg_digest: imported.pikg_digest.clone(),
            security_level: PikgSecurityLevel::Unsigned,
            risk_level: buckyos_api::pikg_trust::PikgRiskLevel::High,
            signer_did: None,
            approved_by: "importer".to_string(),
            approved_at: 1,
            acting_agent: None,
            source: PikgSourceRecord { kind: PikgSourceKind::ZoneFile, ..Default::default() },
            dev_overwrite: false,
        });
        let first = desired_for(&imported, None, Some(PikgVersionDecision::Install), &root(), 5000).unwrap();
        let record = first.record.clone().unwrap();
        assert_eq!((record.approved_by.as_str(), record.approved_at, record.source.kind), ("root", 5, PikgSourceKind::ZoneFile));
        assert_eq!(record.risk_level, buckyos_api::pikg_trust::PikgRiskLevel::High);
        assert!(desired_for(&imported, Some(&first), Some(PikgVersionDecision::Satisfied), &root(), 6000).is_none(), "nothing to write");
        let seeded = desired_for(&entry("1.1.0", OFFICIAL, true), Some(&first), Some(PikgVersionDecision::Upgrade), &root(), 7000).unwrap();
        assert!(seeded.seed && seeded.content_id.is_empty());
        assert_eq!(seeded.previous.as_ref().unwrap().version, "1.0.0");
        assert_eq!(seeded.record.unwrap().security_level, PikgSecurityLevel::System);
        let other = desired_for(&entry("2.0.0", OTHER, false), Some(&first), Some(PikgVersionDecision::Install), &root(), 8000).unwrap();
        assert!(other.previous.is_none(), "another publisher's package is no way back");
    }

    #[test]
    fn an_import_says_what_it_would_do() {
        let official = entry("1.0.0", OFFICIAL, false);
        let desired = BTreeMap::from([("ext-core".to_string(), desired_for(&official, None, None, &root(), 1).unwrap())]);
        let trust = PikgTrust {
            security_level: PikgSecurityLevel::Unsigned,
            signer: None,
            content_class: buckyos_api::pikg_trust::PikgContentClass::NodeCode,
            risk_level: buckyos_api::pikg_trust::PikgRiskLevel::High,
            source: PikgSourceKind::Upload,
            risk_items: vec!["executes_on_node".to_string()],
            trusted_by: None,
            counted_as_outside: false,
        };

        let same = import_preview(official.clone(), trust.clone(), std::slice::from_ref(&official), &desired);
        assert!(same.in_repo.is_some() && same.rejection.is_none() && same.conflicts.is_empty());
        assert_eq!(same.enable_plan.decisions["ext-core"], PikgVersionDecision::Satisfied);

        let mut rebuilt = official.clone();
        rebuilt.app_doc_object_id = "appdoc:rebuilt".to_string();
        let refused = import_preview(rebuilt, trust.clone(), std::slice::from_ref(&official), &desired);
        assert!(matches!(refused.rejection, Some(PikgVersionRejection::SameVersionDifferentContent { .. })));

        let theirs = import_preview(entry("2.0.0", OTHER, false), trust.clone(), std::slice::from_ref(&official), &desired);
        assert_eq!(theirs.conflicts, vec![json!({"app_id": OFFICIAL, "versions": ["1.0.0"], "enabled": true})]);
        assert_eq!(theirs.enable_plan.replaces.len(), 1, "enabling it would replace the enabled one");

        let newer = import_preview(entry("1.1.0", OFFICIAL, false), trust, std::slice::from_ref(&official), &desired);
        assert!(newer.in_repo.is_none() && newer.conflicts.is_empty());
        assert_eq!(newer.enable_plan.decisions["ext-core"], PikgVersionDecision::Upgrade);
    }
}
