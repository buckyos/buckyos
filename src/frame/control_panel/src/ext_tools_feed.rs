//! ext-model-loader from the `local-models` subscription (notepads/local-model-review-fix-todo.md O12, D3).
//!
//! The feed's `engine_package` item names a release of the official package: `url` and `pikg_digest`. When it is newer
//! than what the Zone has, the release is downloaded, checked like a manual `ext_tools.import`, put into the Repo and
//! enabled, the subscription being the approver: the item is signed by a publisher the trust table trusts for
//! `local-models` and pins the digest. Only that package of the official publisher goes this way (PIKG rule 4). A
//! version the Zone dealt with is not taken up again, so an administrator who went back to an older version stays there
//! until the feed names a newer one. A failure leaves the desired state as it is and is retried on the next feed update
//! or `ext_tools.check_feed`.

use crate::ext_tools_mgr::{desired_for, desired_state_in, enableable_entries, ext_manifest_of_pikg, import_preview, normalize_digest, publish_ext_tools_pikg};
use async_trait::async_trait;
use buckyos_api::ext_tools_install::ext_tools_seed_app_id;
use buckyos_api::pikg::PikgReader;
use buckyos_api::pikg_trust::{assess_reader, PikgInstallRecord, PikgSecurityLevel, PikgSourceKind, PikgSourceRecord, PikgTrust};
use buckyos_api::{
    ext_tools_desired_key, ext_tools_plan_enable, ext_tools_version_newer, get_buckyos_api_runtime, AppId, AppType,
    EnginePackageFeedItem, ExtToolsCatalogEntry, ExtToolsDesired, ExtToolsEnableRequest, PikgActorKind, PikgApprover, SystemConfigClient,
    CONTROL_PANEL_SERVICE_NAME, EXT_MODEL_LOADER_PACKAGE_ID,
};
use local_models::feed::{engine_package_from_merged, EnginePackageEntry};
use log::{info, warn};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// What the subscription did with its item: the last version dealt with and the last failure.
pub(crate) const FEED_STATE_KEY: &str = "system/ext_tools/feed/ext-model-loader";
const FEED_NAMESPACE: &str = "local-models";
/// `desired.by` and `record.approved_by` of what the subscription enabled: this, then the publisher DID or `preinstalled`.
const APPROVER_PREFIX: &str = "config_feed:local-models/";
const MAX_PIKG_BYTES: u64 = 256 << 20;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FeedState {
    #[serde(default)]
    pub handled: Option<HandledVersion>,
    #[serde(default)]
    pub failure: Option<FeedFailure>,
}

/// A feed version the Zone dealt with: installed, or the Zone had it or a newer one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct HandledVersion {
    pub version: String,
    pub pikg_digest: String,
    pub at_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct FeedFailure {
    pub version: String,
    pub message: String,
    pub at_ms: u64,
}

/// What applying the subscription needs from the Zone, apart from system-config.
#[async_trait]
pub(crate) trait EngineFeedHost: Send + Sync {
    async fn download(&self, url: &str, into: &Path) -> Result<(), String>;
    /// The package's security level for the `pikg` domain (`trust_of`).
    async fn trust(&self, reader: &PikgReader) -> Result<PikgTrust, String>;
    /// What can be enabled: the Repo's packages and the seed's.
    async fn catalog(&self) -> Result<Vec<ExtToolsCatalogEntry>, String>;
    /// Puts the checked package into the Repo; returns its content id.
    async fn publish(&self, path: &Path, reader: &PikgReader, entry: &ExtToolsCatalogEntry) -> Result<String, String>;
    fn work_dir(&self) -> PathBuf;
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    /// Dealt with before: nothing to do.
    Handled,
    /// The administrator turned the package off: left alone, taken up again once it is on.
    Disabled,
    /// The Zone has this version or a newer one: noted as dealt with.
    UpToDate,
    Install,
}

fn decide(
    item: &EnginePackageFeedItem,
    desired: Option<&ExtToolsDesired>,
    seed: Option<&ExtToolsCatalogEntry>,
    state: &FeedState,
) -> Result<Decision, String> {
    if state.handled.as_ref().is_some_and(|h| h.version == item.version && h.pikg_digest == item.pikg_digest) {
        return Ok(Decision::Handled);
    }
    let official = ext_tools_seed_app_id(EXT_MODEL_LOADER_PACKAGE_ID);
    if item.id != EXT_MODEL_LOADER_PACKAGE_ID || item.app_id != official {
        return Err(format!("the subscription names {} of {}, not the official {EXT_MODEL_LOADER_PACKAGE_ID} ({official})", item.id, item.app_id));
    }
    let current = match desired {
        Some(desired) if !desired.enabled => return Ok(Decision::Disabled),
        Some(desired) if desired.app_id != item.app_id => {
            return Err(format!(
                "the Zone has another publisher's {EXT_MODEL_LOADER_PACKAGE_ID} ({}): the subscription only upgrades the official one",
                desired.app_id
            ))
        }
        Some(desired) => Some(desired.version.as_str()),
        None => seed.map(|seed| seed.manifest.version.as_str()),
    };
    match current {
        Some(current) if !ext_tools_version_newer(&item.version, current) => Ok(Decision::UpToDate),
        _ => Ok(Decision::Install),
    }
}

/// The approver the subscription stands for: the publisher that signed the snapshot, or the copy built into BuckyOS.
fn approver_of(entry: &EnginePackageEntry) -> String {
    format!("{APPROVER_PREFIX}{}", entry.publisher.as_deref().unwrap_or("preinstalled"))
}

/// Whether `desired` was written by the subscription.
pub(crate) fn applied_by_subscription(desired: &ExtToolsDesired) -> bool {
    desired.by.starts_with(APPROVER_PREFIX)
}

/// A package can come this way unsigned (the item vouches for it) or signed by a publisher trusted for `pikg`.
fn trusted_enough(level: PikgSecurityLevel) -> bool {
    matches!(level, PikgSecurityLevel::Unsigned | PikgSecurityLevel::Trusted | PikgSecurityLevel::System)
}

pub(crate) async fn read_state(client: &SystemConfigClient) -> FeedState {
    match client.get(FEED_STATE_KEY).await {
        Ok(value) => serde_json::from_str(&value.value).unwrap_or_default(),
        Err(_) => FeedState::default(),
    }
}

async fn write_state(client: &SystemConfigClient, state: &FeedState) -> Result<(), String> {
    let raw = serde_json::to_string(state).map_err(|e| e.to_string())?;
    client.set(FEED_STATE_KEY, &raw).await.map(|_| ()).map_err(|e| e.to_string())
}

/// Applies the feed's item: installs it when newer than what the Zone has. A failure is recorded in the state and leaves
/// the desired state as it is.
pub(crate) async fn apply_engine_package(host: &dyn EngineFeedHost, client: &SystemConfigClient, entry: &EnginePackageEntry, now_ms: u64) -> FeedState {
    let mut state = read_state(client).await;
    let handled = HandledVersion { version: entry.item.version.clone(), pikg_digest: entry.item.pikg_digest.clone(), at_ms: now_ms };
    match install_if_newer(host, client, entry, &state, now_ms).await {
        Ok(Decision::Handled | Decision::Disabled) => return state,
        Ok(Decision::UpToDate) => {
            state.handled = Some(handled);
            state.failure = None;
        }
        Ok(Decision::Install) => {
            info!("ext-model-loader {} enabled from the local-models subscription ({})", entry.item.version, entry.origin);
            state.handled = Some(handled);
            state.failure = None;
        }
        Err(message) => {
            warn!("ext-model-loader {} from the local-models subscription: {message}", entry.item.version);
            state.failure = Some(FeedFailure { version: entry.item.version.clone(), message, at_ms: now_ms });
        }
    }
    if let Err(error) = write_state(client, &state).await {
        warn!("record the ext-model-loader subscription state: {error}");
    }
    state
}

async fn install_if_newer(
    host: &dyn EngineFeedHost,
    client: &SystemConfigClient,
    entry: &EnginePackageEntry,
    state: &FeedState,
    now_ms: u64,
) -> Result<Decision, String> {
    let item = &entry.item;
    let desired = desired_state_in(client).await;
    if let Some(error) = desired.errors.get(EXT_MODEL_LOADER_PACKAGE_ID) {
        return Err(format!("the desired state of {EXT_MODEL_LOADER_PACKAGE_ID} does not read: {error}"));
    }
    let catalog = host.catalog().await?;
    let seed = catalog.iter().find(|e| e.seed && e.manifest.id == item.id && e.app_id == item.app_id);
    let decision = decide(item, desired.records.get(&item.id), seed, state)?;
    if decision != Decision::Install {
        return Ok(decision);
    }
    let dir = host.work_dir();
    tokio::fs::create_dir_all(&dir).await.map_err(|e| format!("create {}: {e}", dir.display()))?;
    let path = dir.join(format!("{}-{}.pikg", item.id, item.version));
    let result = match host.download(&item.url, &path).await {
        Ok(()) => install_downloaded(host, client, entry, &path, &catalog, &desired.records, seed, now_ms).await,
        Err(error) => Err(format!("download {}: {error}", item.url)),
    };
    let _ = tokio::fs::remove_file(&path).await;
    result.map(|()| Decision::Install)
}

#[allow(clippy::too_many_arguments)]
async fn install_downloaded(
    host: &dyn EngineFeedHost,
    client: &SystemConfigClient,
    entry: &EnginePackageEntry,
    path: &Path,
    catalog: &[ExtToolsCatalogEntry],
    desired: &std::collections::BTreeMap<String, ExtToolsDesired>,
    seed: Option<&ExtToolsCatalogEntry>,
    now_ms: u64,
) -> Result<(), String> {
    let item = &entry.item;
    let reader = PikgReader::open(path, Some(&item.pikg_digest)).await.map_err(|e| e.to_string())?;
    let app_doc = reader.inspection().app_doc.clone();
    if app_doc.get_app_type() != AppType::ExtTools {
        return Err(format!("{} is not an extension package", app_doc._base.name));
    }
    let manifest = ext_manifest_of_pikg(&reader).await.map_err(|e| e.to_string())?;
    if manifest.id != item.id || manifest.version != item.version {
        return Err(format!("the package is {} {}, the subscription names {} {}", manifest.id, manifest.version, item.id, item.version));
    }
    let app_id = AppId::from_app_did(app_doc.app_did())?.to_string();
    if app_id != item.app_id {
        return Err(format!("the package is {app_id}'s, the subscription names {}", item.app_id));
    }
    let trust = host.trust(&reader).await?;
    if !trusted_enough(trust.security_level) {
        return Err(format!("the package's signature is not trusted for pikg ({:?})", trust.security_level));
    }
    let approver = PikgApprover { approved_by: approver_of(entry), acting_agent: None };
    let approved_at = entry.snapshot_iat.unwrap_or(entry.iat);
    let pikg_digest = normalize_digest(reader.pikg_digest());
    let record = PikgInstallRecord {
        app_id: app_id.clone(),
        version: manifest.version.clone(),
        app_doc_object_id: reader.inspection().app_doc_object_id.to_string(),
        pikg_digest: pikg_digest.clone(),
        security_level: trust.security_level,
        risk_level: trust.risk_level,
        signer_did: trust.signer.as_ref().map(|s| s.signer_did.clone()),
        approved_by: approver.approved_by.clone(),
        approved_at,
        acting_agent: None,
        source: PikgSourceRecord {
            kind: PikgSourceKind::Link,
            referrer: entry.publisher.clone(),
            curator: Some(format!("config_feed:{FEED_NAMESPACE}")),
            note: Some(item.url.clone()),
        },
        dev_overwrite: false,
    };
    let candidate = ExtToolsCatalogEntry {
        manifest,
        pikg_digest,
        content_id: String::new(),
        app_id: app_id.clone(),
        app_doc_object_id: record.app_doc_object_id.clone(),
        seed: false,
        record: Some(record),
    };
    let preview = import_preview(candidate, trust, catalog, desired);
    if let Some(rejection) = &preview.rejection {
        return Err(format!("{} {}: {rejection}", item.id, item.version));
    }
    let mut entry_now = preview.entry.clone();
    entry_now.content_id = match &preview.in_repo {
        Some(existing) => existing.content_id.clone(),
        None => host.publish(path, &reader, &preview.entry).await?,
    };
    let mut offered: Vec<ExtToolsCatalogEntry> =
        catalog.iter().filter(|e| !(e.app_id == app_id && e.manifest.version == item.version && !e.seed)).cloned().collect();
    offered.push(entry_now);
    let request = ExtToolsEnableRequest { id: item.id.clone(), version: Some(item.version.clone()), app_id: Some(app_id), rollback: false, replace: false };
    let plan = ext_tools_plan_enable(&offered, desired, &request);
    if !plan.errors.is_empty() {
        return Err(plan.errors.join("; "));
    }
    if let Some(other) = plan.enable.iter().find(|e| e.manifest.id != item.id) {
        return Err(format!("{} needs {} enabled first", item.id, other.manifest.id));
    }
    let mut tx = std::collections::HashMap::new();
    for enabled in &plan.enable {
        let old = desired.get(&enabled.manifest.id);
        let Some(mut state) = desired_for(enabled, old, plan.decisions.get(&enabled.manifest.id).copied(), &approver, now_ms) else {
            continue;
        };
        if old.is_none() {
            state.previous = seed.map(ExtToolsCatalogEntry::version_ref);
        }
        if let Some(record) = state.record.as_mut() {
            record.approved_at = approved_at;
        }
        let raw = serde_json::to_string(&state).map_err(|e| e.to_string())?;
        tx.insert(ext_tools_desired_key(&enabled.manifest.id), buckyos_kit::KVAction::Update(raw));
    }
    if !tx.is_empty() {
        client.exec_tx(tx, None).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// In the Zone
// ---------------------------------------------------------------------------

static RUNNING: AtomicBool = AtomicBool::new(false);

fn sync_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(Default::default)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

struct ZoneFeedHost;

#[async_trait]
impl EngineFeedHost for ZoneFeedHost {
    async fn download(&self, url: &str, into: &Path) -> Result<(), String> {
        use tokio::io::AsyncWriteExt;
        let client = reqwest::Client::builder().timeout(DOWNLOAD_TIMEOUT).build().map_err(|e| e.to_string())?;
        let mut response = client.get(url).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?;
        let mut file = tokio::fs::File::create(into).await.map_err(|e| e.to_string())?;
        let mut written = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
            written += chunk.len() as u64;
            if written > MAX_PIKG_BYTES {
                return Err(format!("larger than {MAX_PIKG_BYTES} bytes"));
            }
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        }
        file.flush().await.map_err(|e| e.to_string())
    }

    async fn trust(&self, reader: &PikgReader) -> Result<PikgTrust, String> {
        assess_reader(reader, PikgSourceKind::Link, "root", PikgActorKind::Admin).await.map_err(|e| e.to_string())
    }

    async fn catalog(&self) -> Result<Vec<ExtToolsCatalogEntry>, String> {
        enableable_entries().await.map_err(|e| e.to_string())
    }

    async fn publish(&self, path: &Path, reader: &PikgReader, entry: &ExtToolsCatalogEntry) -> Result<String, String> {
        let store = get_buckyos_api_runtime().map_err(|e| e.to_string())?.get_local_named_store().await.map_err(|e| e.to_string())?;
        let staged = crate::app_staging::PikgStagingStore::import_file(&store, path).await.map_err(|e| e.to_string())?;
        let record = entry.record.as_ref().ok_or("the package has no record")?;
        let stored = publish_ext_tools_pikg(&store, &staged, reader, &entry.manifest, record).await.map_err(|e| e.to_string())?;
        Ok(stored.to_string())
    }

    fn work_dir(&self) -> PathBuf {
        buckyos_kit::get_buckyos_service_data_dir(CONTROL_PANEL_SERVICE_NAME).join("ext_tools_feed")
    }
}

/// Applies the subscription's ext-model-loader item now, one run at a time. Returns the state after it.
pub(crate) async fn sync_engine_package() -> Result<FeedState, String> {
    let client = get_buckyos_api_runtime().map_err(|e| e.to_string())?.get_system_config_client().await.map_err(|e| e.to_string())?;
    let _lock = sync_lock().lock().await;
    let Some(entry) = crate::model_apps::model_app_feed().and_then(|feed| engine_package_from_merged(&feed.current())) else {
        return Ok(read_state(&client).await);
    };
    if !crate::model_apps::vouched(&entry.origin) {
        return Err(format!("the ext-model-loader item from `{}` is not vouched for", entry.origin));
    }
    RUNNING.store(true, Ordering::Relaxed);
    let state = apply_engine_package(&ZoneFeedHost, &client, &entry, now_ms()).await;
    RUNNING.store(false, Ordering::Relaxed);
    Ok(state)
}

/// Runs `sync_engine_package` in the background (after a feed update, at startup).
pub(crate) fn spawn_sync() {
    tokio::spawn(async {
        if let Err(error) = sync_engine_package().await {
            warn!("ext-model-loader subscription: {error}");
        }
    });
}

/// `ext_tools.status` `subscription` of ext-model-loader: the feed's latest item, what was dealt with, the last failure.
pub(crate) async fn subscription_status(client: &SystemConfigClient, desired: Option<&ExtToolsDesired>) -> Value {
    let latest = crate::model_apps::model_app_feed().and_then(|feed| engine_package_from_merged(&feed.current()));
    let state = read_state(client).await;
    json!({
        "namespace": FEED_NAMESPACE,
        "latest": latest.map(|entry| json!({
            "version": entry.item.version,
            "pikg_digest": entry.item.pikg_digest,
            "url": entry.item.url,
            "origin": entry.origin,
            "publisher": entry.publisher,
            "snapshot_iat": entry.snapshot_iat,
        })),
        "handled": state.handled,
        "failure": state.failure,
        "running": RUNNING.load(Ordering::Relaxed),
        "applied": desired.is_some_and(applied_by_subscription),
    })
}

/// `ext_tools.check_feed`: checks the subscription now and applies its item.
pub(crate) async fn check_feed_now() -> Result<(), String> {
    if let Some(feed) = crate::model_apps::model_app_feed() {
        feed.check_now().await.map_err(|e| e.to_string())?;
    }
    sync_engine_package().await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pikg::PikgBuilder;
    use crate::test_system_config::TestSystemConfig;
    use buckyos_api::pikg_trust::{PikgContentClass, PikgRiskLevel};
    use buckyos_api::{AppDoc, ExtToolsManifest, SubPkgDesc};
    use name_lib::DID;
    use ndn_lib::{build_named_object_by_json, OBJ_TYPE_PKG};
    use package_lib::PackageMeta;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::sync::Mutex;

    const PUBLISHER: &str = "did:web:buckyos.org";
    const SNAPSHOT_IAT: u64 = 1_765_000_000;

    fn manifest(version: &str) -> Value {
        json!({
            "schema": "buckyos.ext_tools/1",
            "id": EXT_MODEL_LOADER_PACKAGE_ID,
            "version": version,
            "platforms": ["linux-x86_64"],
            "online": [{
                "id": "llama-cpu",
                "version": "b1",
                "platforms": {"linux-x86_64": {"url": "https://example.com/llama.tar.gz", "sha256": "a".repeat(64), "size_bytes": 1, "format": "tar.gz"}}
            }]
        })
    }

    /// An ext-model-loader `.pikg` of `publisher` (`buckyos`: the official one); returns its path and `sha256:` digest.
    async fn loader_pikg(dir: &Path, version: &str, publisher: &str) -> (PathBuf, String) {
        let payload = dir.join(format!("payload-{publisher}-{version}.tar.gz"));
        {
            let file = std::fs::File::create(&payload).unwrap();
            let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(file, flate2::Compression::default()));
            let bytes = serde_json::to_vec(&manifest(version)).unwrap();
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, "ext-manifest.json", bytes.as_slice()).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }
        let payload_bytes = std::fs::read(&payload).unwrap();
        let owner = DID::new("bns", publisher);
        let platform = buckyos_api::ext_tools_platform("linux-x86_64").unwrap();
        let pkg_name = format!("{}.{EXT_MODEL_LOADER_PACKAGE_ID}.{publisher}.bns.did", platform.key);
        let mut meta = PackageMeta::new(&pkg_name, version, publisher, &owner, None);
        meta.size = payload_bytes.len() as u64;
        meta.content = format!("sha256:{}", hex::encode(Sha256::digest(&payload_bytes)));
        let value = serde_json::to_value(&meta).unwrap();
        let (meta_id, _) = build_named_object_by_json(OBJ_TYPE_PKG, &value);
        let mut desc = SubPkgDesc::new(format!("{pkg_name}#{version}"));
        desc.pkg_objid = Some(meta_id);
        let app_doc = AppDoc::builder(AppType::ExtTools, EXT_MODEL_LOADER_PACKAGE_ID, version, publisher, &owner)
            .ext_tools_pkg(platform, desc)
            .build()
            .unwrap();
        let (builder, _) = PikgBuilder::new().app_doc(&app_doc).unwrap().add_package_meta_value(value).unwrap();
        let dest = dir.join(format!("{publisher}-{version}.pikg"));
        builder.add_payload_file(platform.key, &payload).unwrap().write_to(&dest).await.unwrap();
        let digest = format!("sha256:{}", hex::encode(Sha256::digest(std::fs::read(&dest).unwrap())));
        (dest, digest)
    }

    fn entry(version: &str, digest: &str) -> EnginePackageEntry {
        EnginePackageEntry {
            item: EnginePackageFeedItem {
                schema_version: 1,
                id: EXT_MODEL_LOADER_PACKAGE_ID.to_string(),
                app_id: ext_tools_seed_app_id(EXT_MODEL_LOADER_PACKAGE_ID),
                version: version.to_string(),
                url: format!("https://r2.example/ext-model-loader-{version}.pikg"),
                pikg_digest: digest.to_string(),
                platforms: vec!["linux-x86_64".to_string()],
            },
            iat: SNAPSHOT_IAT - 100,
            origin: format!("publisher:{PUBLISHER}"),
            publisher: Some(PUBLISHER.to_string()),
            snapshot_iat: Some(SNAPSHOT_IAT),
        }
    }

    fn seed(version: &str) -> ExtToolsCatalogEntry {
        ExtToolsCatalogEntry {
            manifest: ExtToolsManifest::parse(&manifest(version).to_string()).unwrap(),
            pikg_digest: "sha256:seed".to_string(),
            content_id: String::new(),
            app_id: ext_tools_seed_app_id(EXT_MODEL_LOADER_PACKAGE_ID),
            app_doc_object_id: String::new(),
            seed: true,
            record: None,
        }
    }

    /// The Repo and the network of a test: `served` by URL, packages published into `catalog`.
    struct FakeHost {
        dir: PathBuf,
        served: Mutex<HashMap<String, PathBuf>>,
        level: Mutex<PikgSecurityLevel>,
        catalog: Mutex<Vec<ExtToolsCatalogEntry>>,
        downloads: Mutex<Vec<String>>,
    }

    impl FakeHost {
        fn new(dir: &Path, catalog: Vec<ExtToolsCatalogEntry>) -> Self {
            Self {
                dir: dir.to_path_buf(),
                served: Default::default(),
                level: Mutex::new(PikgSecurityLevel::Unsigned),
                catalog: Mutex::new(catalog),
                downloads: Default::default(),
            }
        }

        fn serve(&self, entry: &EnginePackageEntry, file: &Path) {
            self.served.lock().unwrap().insert(entry.item.url.clone(), file.to_path_buf());
        }
    }

    #[async_trait]
    impl EngineFeedHost for FakeHost {
        async fn download(&self, url: &str, into: &Path) -> Result<(), String> {
            self.downloads.lock().unwrap().push(url.to_string());
            let source = self.served.lock().unwrap().get(url).cloned().ok_or("404 Not Found")?;
            tokio::fs::copy(source, into).await.map(|_| ()).map_err(|e| e.to_string())
        }

        async fn trust(&self, _reader: &PikgReader) -> Result<PikgTrust, String> {
            Ok(PikgTrust {
                security_level: *self.level.lock().unwrap(),
                signer: None,
                content_class: PikgContentClass::NodeCode,
                risk_level: PikgRiskLevel::High,
                source: PikgSourceKind::Link,
                risk_items: Vec::new(),
                trusted_by: None,
                counted_as_outside: false,
            })
        }

        async fn catalog(&self) -> Result<Vec<ExtToolsCatalogEntry>, String> {
            Ok(self.catalog.lock().unwrap().clone())
        }

        async fn publish(&self, _path: &Path, _reader: &PikgReader, entry: &ExtToolsCatalogEntry) -> Result<String, String> {
            let mut stored = entry.clone();
            stored.content_id = format!("content-{}", entry.manifest.version);
            self.catalog.lock().unwrap().push(stored.clone());
            Ok(stored.content_id)
        }

        fn work_dir(&self) -> PathBuf {
            self.dir.join("work")
        }
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cp-engine-feed-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn desired(config: &TestSystemConfig) -> Option<ExtToolsDesired> {
        config.read(&ext_tools_desired_key(EXT_MODEL_LOADER_PACKAGE_ID))
    }

    #[tokio::test]
    async fn a_newer_version_from_the_subscription_is_enabled_and_a_rollback_stays() {
        let dir = temp_dir();
        let config = TestSystemConfig::start().await;
        let client = config.client();
        let host = FakeHost::new(&dir, vec![seed("1.0.0")]);
        let (file, digest) = loader_pikg(&dir, "1.0.1", "buckyos").await;
        let newer = entry("1.0.1", &digest);
        host.serve(&newer, &file);

        // the Zone runs the seed's 1.0.0: 1.0.1 is downloaded, put into the Repo and enabled by the subscription
        let state = apply_engine_package(&host, &client, &newer, 5_000).await;
        assert_eq!(state.failure, None);
        assert_eq!(state.handled.as_ref().map(|h| h.version.as_str()), Some("1.0.1"));
        let enabled = desired(&config).unwrap();
        assert_eq!((enabled.version.as_str(), enabled.content_id.as_str(), enabled.enabled), ("1.0.1", "content-1.0.1", true));
        assert_eq!(enabled.by, format!("config_feed:local-models/{PUBLISHER}"));
        assert!(applied_by_subscription(&enabled));
        assert_eq!(enabled.previous.as_ref().map(|p| (p.version.as_str(), p.seed)), Some(("1.0.0", true)));
        let record = enabled.record.as_ref().unwrap();
        assert_eq!((record.approved_by.as_str(), record.approved_at), (enabled.by.as_str(), SNAPSHOT_IAT));
        assert_eq!(record.pikg_digest, digest);
        assert_eq!(record.source.kind, PikgSourceKind::Link);
        assert_eq!(config.read::<FeedState>(FEED_STATE_KEY), Some(state));

        // the administrator goes back to 1.0.0: the same item is not taken up again
        let mut rolled_back = enabled.clone();
        rolled_back.version = "1.0.0".to_string();
        rolled_back.by = "root".to_string();
        config.put(&ext_tools_desired_key(EXT_MODEL_LOADER_PACKAGE_ID), &rolled_back);
        apply_engine_package(&host, &client, &newer, 6_000).await;
        assert_eq!(desired(&config), Some(rolled_back.clone()));
        assert_eq!(host.downloads.lock().unwrap().len(), 1);

        // a newer item is
        let (file, digest) = loader_pikg(&dir, "1.0.2", "buckyos").await;
        let newest = entry("1.0.2", &digest);
        host.serve(&newest, &file);
        apply_engine_package(&host, &client, &newest, 7_000).await;
        let enabled = desired(&config).unwrap();
        assert_eq!(enabled.version, "1.0.2");
        assert_eq!(enabled.previous.map(|p| p.version), Some("1.0.0".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_same_or_a_newer_version_in_the_zone_is_left_alone() {
        let dir = temp_dir();
        let config = TestSystemConfig::start().await;
        let client = config.client();
        let host = FakeHost::new(&dir, vec![seed("1.0.1")]);
        let item = entry("1.0.1", &format!("sha256:{}", "b".repeat(64)));

        // nothing enabled: the seed already is 1.0.1
        let state = apply_engine_package(&host, &client, &item, 1_000).await;
        assert_eq!(state.handled.map(|h| h.version), Some("1.0.1".to_string()));
        assert_eq!(desired(&config), None);

        // the administrator installed 1.0.2 by hand
        let config = TestSystemConfig::start().await;
        let client = config.client();
        let mut manual = seed("1.0.2").version_ref();
        manual.seed = false;
        let by_hand = ExtToolsDesired {
            schema: buckyos_api::EXT_TOOLS_DESIRED_SCHEMA.to_string(),
            app_id: ext_tools_seed_app_id(EXT_MODEL_LOADER_PACKAGE_ID),
            version: "1.0.2".to_string(),
            pikg_digest: manual.pikg_digest,
            content_id: "content-manual".to_string(),
            app_doc_object_id: String::new(),
            seed: false,
            enabled: true,
            platforms: vec!["linux-x86_64".to_string()],
            requires: Vec::new(),
            by: "root".to_string(),
            at_ms: 1,
            previous: None,
            record: None,
        };
        config.put(&ext_tools_desired_key(EXT_MODEL_LOADER_PACKAGE_ID), &by_hand);
        let state = apply_engine_package(&host, &client, &item, 2_000).await;
        assert_eq!(state.failure, None);
        assert_eq!(desired(&config), Some(by_hand));
        assert!(host.downloads.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_package_that_does_not_check_out_changes_nothing_and_says_why() {
        let dir = temp_dir();
        let (official, digest) = loader_pikg(&dir, "1.0.1", "buckyos").await;
        let (other, other_digest) = loader_pikg(&dir, "1.0.1", "mallory").await;
        let cases: Vec<(&str, EnginePackageEntry, PathBuf, PikgSecurityLevel, Option<ExtToolsDesired>)> = vec![
            ("digest mismatch", entry("1.0.1", &format!("sha256:{}", "c".repeat(64))), official.clone(), PikgSecurityLevel::Unsigned, None),
            ("not trusted", entry("1.0.1", &digest), official.clone(), PikgSecurityLevel::Stranger, None),
            ("mallory", entry("1.0.1", &other_digest), other, PikgSecurityLevel::Unsigned, None),
            ("not the official", {
                let mut wrong = entry("1.0.1", &digest);
                wrong.item.app_id = "ext-model-loader.mallory.bns.did".to_string();
                wrong
            }, official.clone(), PikgSecurityLevel::Unsigned, None),
            ("another publisher", entry("1.0.1", &digest), official.clone(), PikgSecurityLevel::Unsigned, Some(ExtToolsDesired {
                schema: buckyos_api::EXT_TOOLS_DESIRED_SCHEMA.to_string(),
                app_id: "ext-model-loader.mallory.bns.did".to_string(),
                version: "0.9.0".to_string(),
                pikg_digest: "sha256:mallory".to_string(),
                content_id: "content-mallory".to_string(),
                app_doc_object_id: String::new(),
                seed: false,
                enabled: true,
                platforms: vec!["linux-x86_64".to_string()],
                requires: Vec::new(),
                by: "root".to_string(),
                at_ms: 1,
                previous: None,
                record: None,
            })),
            ("404", entry("1.0.1", &digest), PathBuf::new(), PikgSecurityLevel::Unsigned, None),
        ];
        for (name, item, file, level, before) in cases {
            let config = TestSystemConfig::start().await;
            let client = config.client();
            let host = FakeHost::new(&dir, vec![seed("1.0.0")]);
            *host.level.lock().unwrap() = level;
            if !file.as_os_str().is_empty() {
                host.serve(&item, &file);
            }
            if let Some(before) = &before {
                config.put(&ext_tools_desired_key(EXT_MODEL_LOADER_PACKAGE_ID), before);
            }
            let state = apply_engine_package(&host, &client, &item, 3_000).await;
            let failure = state.failure.unwrap_or_else(|| panic!("{name}: no failure recorded"));
            assert_eq!(failure.version, "1.0.1", "{name}");
            assert!(!failure.message.is_empty(), "{name}");
            assert_eq!(state.handled, None, "{name}: retried on the next update");
            assert_eq!(desired(&config), before, "{name}: {}", failure.message);
            assert_eq!(host.catalog.lock().unwrap().len(), 1, "{name}: nothing put into the Repo");
        }

        // the next try, once the release is there, goes through
        let config = TestSystemConfig::start().await;
        let client = config.client();
        let host = FakeHost::new(&dir, vec![seed("1.0.0")]);
        let item = entry("1.0.1", &digest);
        assert!(apply_engine_package(&host, &client, &item, 4_000).await.failure.is_some());
        host.serve(&item, &official);
        let state = apply_engine_package(&host, &client, &item, 5_000).await;
        assert_eq!(state.failure, None);
        assert_eq!(desired(&config).map(|d| d.version), Some("1.0.1".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
