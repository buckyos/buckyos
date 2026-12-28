//! The `local-models` config_feed namespace: one item per model App (AppDoc +
//! weight PackageMeta) and one for the ext-model-loader release (D3), officially
//! signed, preinstalled copy built from `model_apps/`. Used by the `local-models`
//! service (catalog) and by Control Panel (resolving a model App's identifier,
//! installing a newer ext-model-loader). No local layer: an admin cannot add an
//! unsigned item; development uses config_feed's local test file.

use async_trait::async_trait;
use buckyos_api::ext_tools_install::ext_tools_seed_app_id;
use buckyos_api::{
    get_buckyos_api_runtime, AppDoc, AppType, EnginePackageFeedItem, ModelAppFeedItem, ModelPackageInfo,
    SystemConfigClient, SystemConfigError, ENGINE_PACKAGE_FEED_KIND, ENGINE_PACKAGE_FEED_SCHEMA_VERSION,
    EXT_MODEL_LOADER_PACKAGE_ID, LOCAL_MODELS_FEED_NAMESPACE, MODEL_APP_FEED_KIND, MODEL_APP_FEED_SCHEMA_VERSION,
    MODEL_SUB_PKG_KEY,
};
use config_feed::{
    build_preinstalled, ConfigFeed, FeedConsumer, FeedItem, FeedOptions, ItemHeader, ItemOrigin, MergedSet,
    SystemSettingsSource,
};
use name_lib::DID;
use ndn_lib::{build_named_object_by_json, ObjId, OBJ_TYPE_PKG};
use std::path::{Path, PathBuf};
use std::sync::Arc;

include!(concat!(env!("OUT_DIR"), "/model_apps.rs"));

pub const FEED_LAYOUT_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/model_apps/feed.layout.json"));
pub const FEED_LOCK_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/model_apps/feed.lock.json"));

/// A model App item, parsed and checked.
#[derive(Clone, Debug)]
pub struct ModelAppEntry {
    pub item: ModelAppFeedItem,
    pub app_did: DID,
    pub app_doc: AppDoc,
    pub app_doc_object_id: ObjId,
    pub package_meta_id: ObjId,
    pub model: ModelPackageInfo,
    /// `cydir:<hex>` of the weight directory.
    pub content: String,
    pub size_bytes: u64,
    pub source_url: Option<String>,
    /// preinstalled | publisher:<did> | local:<layer>
    pub origin: String,
}

/// Parses and checks one feed item: the AppDoc is a valid `model` App whose
/// `pkg_list.model.pkg_objid` pins exactly the PackageMeta that comes with it.
pub fn parse_model_app(content: &serde_json::Value) -> Result<ModelAppEntry, String> {
    let item: ModelAppFeedItem = serde_json::from_value(content.clone()).map_err(|e| format!("model_app item: {e}"))?;
    if item.schema_version != MODEL_APP_FEED_SCHEMA_VERSION {
        return Err(format!("unsupported model_app schema_version {}", item.schema_version));
    }
    let app_doc: AppDoc = serde_json::from_value(item.app_doc.clone()).map_err(|e| format!("app_doc: {e}"))?;
    app_doc.validate().map_err(|e| format!("app_doc: {e}"))?;
    if app_doc.app_type != AppType::Model {
        return Err(format!("app_doc type is `{}`, not `model`", app_doc.app_type));
    }
    let app_did = app_doc.did.clone().ok_or("app_doc has no did")?;
    let declared = DID::from_str(&item.app_did).map_err(|e| format!("app_did: {e}"))?;
    if declared != app_did {
        return Err(format!("item app_did `{}` does not match the AppDoc `{}`", item.app_did, app_did.to_string()));
    }
    let sub = app_doc.pkg_list.get(MODEL_SUB_PKG_KEY).ok_or("app_doc has no `model` sub-package")?;
    let pinned = sub.pkg_objid.clone().ok_or("pkg_list.model has no pkg_objid")?;
    let (package_meta_id, _) = build_named_object_by_json(OBJ_TYPE_PKG, &item.package_meta);
    if package_meta_id != pinned {
        return Err(format!(
            "package_meta id {} does not match pkg_list.model.pkg_objid {}",
            package_meta_id.to_string(),
            pinned.to_string()
        ));
    }
    let model_value = item.package_meta.get("model").ok_or("package_meta has no `model` section")?;
    let model: ModelPackageInfo =
        serde_json::from_value(model_value.clone()).map_err(|e| format!("package_meta.model: {e}"))?;
    model.validate()?;
    let content_id = item
        .package_meta
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or("package_meta has no content")?
        .to_string();
    let content_obj = ObjId::new(&content_id).map_err(|e| format!("package_meta.content: {e}"))?;
    if content_obj.obj_type != ndn_lib::OBJ_TYPE_DIR {
        return Err(format!("package_meta.content must be a cydir, got {content_id}"));
    }
    let size_bytes = item.package_meta.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    let (app_doc_object_id, _) = build_named_object_by_json(buckyos_api::OBJ_TYPE_APP_DOC, &item.app_doc);
    Ok(ModelAppEntry {
        source_url: sub.source_url.clone(),
        item,
        app_did,
        app_doc,
        app_doc_object_id,
        package_meta_id,
        model,
        content: content_id,
        size_bytes,
        origin: String::new(),
    })
}

/// The ext-model-loader release of a merged set, parsed and checked.
#[derive(Clone, Debug)]
pub struct EnginePackageEntry {
    pub item: EnginePackageFeedItem,
    /// The item's `iat`.
    pub iat: u64,
    /// preinstalled | publisher:<did> | local:<layer>
    pub origin: String,
    /// The DID that signed the snapshot the item came from (none when preinstalled).
    pub publisher: Option<String>,
    /// That snapshot's `iat`.
    pub snapshot_iat: Option<u64>,
}

/// Parses and checks an `engine_package` item: only the official ext-model-loader, a
/// `sha256:<hex>` digest of the `.pikg`, an https address and a dotted numeric version.
pub fn parse_engine_package(content: &serde_json::Value) -> Result<EnginePackageFeedItem, String> {
    let item: EnginePackageFeedItem =
        serde_json::from_value(content.clone()).map_err(|e| format!("engine_package item: {e}"))?;
    if item.schema_version != ENGINE_PACKAGE_FEED_SCHEMA_VERSION {
        return Err(format!("unsupported engine_package schema_version {}", item.schema_version));
    }
    if item.id != EXT_MODEL_LOADER_PACKAGE_ID {
        return Err(format!("engine_package `{}` is not {EXT_MODEL_LOADER_PACKAGE_ID}", item.id));
    }
    let official = ext_tools_seed_app_id(EXT_MODEL_LOADER_PACKAGE_ID);
    if item.app_id != official {
        return Err(format!("engine_package app_id `{}` is not the official `{official}`", item.app_id));
    }
    if item.version.is_empty() || !item.version.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        return Err(format!("engine_package version `{}` is not dotted numeric", item.version));
    }
    let hex = item.pikg_digest.strip_prefix("sha256:").unwrap_or_default();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(format!("engine_package pikg_digest `{}` is not sha256:<64 hex>", item.pikg_digest));
    }
    let rest = item.url.strip_prefix("https://").unwrap_or_default();
    if rest.is_empty() || rest.starts_with('/') || item.url.chars().any(|c| c.is_whitespace()) {
        return Err(format!("engine_package url `{}` is not an https address", item.url));
    }
    if item.platforms.is_empty() || item.platforms.iter().any(|p| p.is_empty()) {
        return Err("engine_package lists no platform".to_string());
    }
    Ok(item)
}

/// The ext-model-loader release of a merged set, if it has a valid one (an invalid one is logged).
pub fn engine_package_from_merged(merged: &MergedSet) -> Option<EnginePackageEntry> {
    let selected = merged.items.values().find(|s| {
        s.item.header.kind == ENGINE_PACKAGE_FEED_KIND && s.item.header.id == EXT_MODEL_LOADER_PACKAGE_ID
    })?;
    match parse_engine_package(&selected.item.content) {
        Ok(item) => {
            let (publisher, snapshot_iat) = match &selected.origin {
                ItemOrigin::Publisher { did, snapshot_iat } => (Some(did.clone()), Some(*snapshot_iat)),
                _ => (None, None),
            };
            Some(EnginePackageEntry {
                item,
                iat: selected.item.header.iat,
                origin: origin_label(&selected.origin),
                publisher,
                snapshot_iat,
            })
        }
        Err(error) => {
            log::warn!("local-models feed item `{}` skipped: {error}", selected.item.header.id);
            None
        }
    }
}

fn origin_label(origin: &ItemOrigin) -> String {
    match origin {
        ItemOrigin::Preinstalled => "preinstalled".to_string(),
        ItemOrigin::Publisher { did, .. } => format!("publisher:{did}"),
        ItemOrigin::Local { layer_id } => format!("local:{layer_id}"),
    }
}

/// Every valid model App of a merged set (invalid ones are logged and skipped).
pub fn model_apps_from_merged(merged: &MergedSet) -> Vec<ModelAppEntry> {
    let mut out = Vec::new();
    for selected in merged.items.values() {
        if selected.item.header.kind != MODEL_APP_FEED_KIND {
            continue;
        }
        match parse_model_app(&selected.item.content) {
            Ok(mut entry) => {
                entry.origin = origin_label(&selected.origin);
                out.push(entry);
            }
            Err(error) => log::warn!("local-models feed item `{}` skipped: {error}", selected.item.header.id),
        }
    }
    out
}

pub fn preinstalled_items() -> Result<Vec<FeedItem>, String> {
    build_preinstalled(FEED_LAYOUT_JSON, FEED_LOCK_JSON, PREINSTALLED_FEED_FILES).map_err(|e| e.to_string())
}

#[derive(Default)]
pub struct ModelAppConsumer;

#[async_trait]
impl FeedConsumer for ModelAppConsumer {
    fn supports(&self, header: &ItemHeader) -> bool {
        (header.kind == MODEL_APP_FEED_KIND && header.schema_version == MODEL_APP_FEED_SCHEMA_VERSION)
            || (header.kind == ENGINE_PACKAGE_FEED_KIND && header.schema_version == ENGINE_PACKAGE_FEED_SCHEMA_VERSION)
    }

    fn validate_item(&self, item: &FeedItem) -> Result<(), String> {
        if item.header.kind == ENGINE_PACKAGE_FEED_KIND {
            let package = parse_engine_package(&item.content)?;
            if package.id != item.header.id {
                return Err(format!("item `{}` contains package `{}`", item.header.id, package.id));
            }
            return Ok(());
        }
        let entry = parse_model_app(&item.content)?;
        if entry.item.app_did != item.header.id {
            return Err(format!("item `{}` contains app `{}`", item.header.id, entry.item.app_did));
        }
        Ok(())
    }

    async fn validate_merged(&self, _merged: &MergedSet) -> Result<(), String> {
        Ok(())
    }
}

/// Publisher trust and sources are Zone-wide system-config keys, read with the service's own token.
pub struct SystemConfigFeedSettings {
    system_config_url: String,
}

impl SystemConfigFeedSettings {
    pub fn new(system_config_url: impl Into<String>) -> Self {
        Self { system_config_url: system_config_url.into() }
    }
}

#[async_trait]
impl SystemSettingsSource for SystemConfigFeedSettings {
    async fn get(&self, key: &str) -> Result<Option<String>, String> {
        let token = get_buckyos_api_runtime().map_err(|e| e.to_string())?.get_session_token().await;
        if token.is_empty() {
            return Err("service credential is unavailable".to_string());
        }
        let client = SystemConfigClient::new(Some(&self.system_config_url), Some(&token));
        match client.get(key).await {
            Ok(value) => Ok(Some(value.value)),
            Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// Opens the namespace. `data_dir` holds config_feed's own cache (one per using service).
pub async fn open_model_app_feed(
    data_dir: PathBuf,
    buckyos_root: &Path,
    system_config_url: &str,
) -> anyhow::Result<Arc<ConfigFeed>> {
    let feed = ConfigFeed::open(FeedOptions {
        namespace: LOCAL_MODELS_FEED_NAMESPACE.to_string(),
        compat_version: config_feed::layout_compat_version(FEED_LAYOUT_JSON)?,
        data_dir,
        preinstalled: preinstalled_items().map_err(anyhow::Error::msg)?,
        local_layers: Vec::new(),
        consumer: Arc::new(ModelAppConsumer),
        system_settings: Arc::new(SystemConfigFeedSettings::new(system_config_url)),
        local_test_file: Some(config_feed::default_local_test_file(buckyos_root)),
        fetcher: Arc::new(config_feed::HttpFetcher::new()?),
        generation_floor: 0,
        clock: config_feed::system_clock(),
    })
    .await?;
    Ok(feed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("model_apps")
    }

    #[test]
    fn the_lock_file_matches_the_model_apps_directory() {
        if let Err(problems) = config_feed::check_lock(&feed_dir()) {
            panic!(
                "model_apps changed without `config-feed lock` \
                 (cargo run -p config_feed --bin config-feed -- lock frame/local_models/model_apps):\n{}",
                problems.join("\n")
            );
        }
    }

    /// The shared model App sample (`test/app_installer_test/pikg_samples/vectors/model_apps.json`, made by
    /// websdk `buckyos pikg build --kind model`): the item parses, and the closure rebuilt here from the weight
    /// folder (`PikgDirContent`, root name `model`) is the one the websdk builder wrote, object for object.
    #[test]
    fn shared_model_app_sample() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../test/app_installer_test/pikg_samples/vectors");
        let read = |name: &str| -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(base.join(name)).unwrap()).unwrap()
        };
        let samples = read("model_apps.json");
        let samples = samples.as_array().unwrap();
        assert!(!samples.is_empty());
        for sample in samples {
            let entry = parse_model_app(&read(sample["feed_item"].as_str().unwrap())).unwrap();
            assert_eq!(entry.app_did.to_string(), sample["app_did"].as_str().unwrap());
            assert_eq!(entry.app_doc_object_id.to_string(), sample["app_doc_object_id"].as_str().unwrap());
            assert_eq!(entry.package_meta_id.to_string(), sample["package_meta_id"].as_str().unwrap());
            assert_eq!(entry.content, sample["content"].as_str().unwrap());
            assert_eq!(entry.size_bytes, sample["size"].as_u64().unwrap());
            let rebuilt = buckyos_api::pikg::PikgDirContent::from_local_dir(
                &base.join(sample["weights_dir"].as_str().unwrap()),
                "model",
            )
            .unwrap();
            assert_eq!(rebuilt.root.to_string(), entry.content);
            assert_eq!(rebuilt.total_size, entry.size_bytes);
            let closure = read(sample["closure"].as_str().unwrap());
            assert_eq!(closure["root"].as_str().unwrap(), entry.content);
            let objects = closure["objects"].as_object().unwrap();
            assert_eq!(
                objects.keys().cloned().collect::<Vec<_>>(),
                rebuilt.objects.keys().cloned().collect::<Vec<_>>()
            );
            for (id, json) in &rebuilt.objects {
                let ours: serde_json::Value = serde_json::from_str(json).unwrap();
                assert_eq!(&ours, &objects[id], "{id}");
            }
        }
    }

    #[test]
    fn preinstalled_items_are_every_locked_item_and_valid() {
        let items = preinstalled_items().unwrap();
        assert_eq!(items.len(), PREINSTALLED_FEED_FILES.len());
        let lock = config_feed::LockFile::parse(FEED_LOCK_JSON).unwrap();
        assert_eq!(items.len(), lock.items.len(), "every kind of the layout is preinstalled (build.rs KINDS)");
        for item in &items {
            assert!(ModelAppConsumer.supports(&item.header), "{}", item.header.id);
            ModelAppConsumer.validate_item(item).unwrap();
        }
    }

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn engine_package() -> serde_json::Value {
        serde_json::json!({
            "schema_version": ENGINE_PACKAGE_FEED_SCHEMA_VERSION,
            "id": "ext-model-loader",
            "app_id": ext_tools_seed_app_id("ext-model-loader"),
            "version": "1.0.1",
            "url": "https://buckyos-installer.tbudr.top/ext-tools/ext-model-loader/1.0.1/ext-model-loader-1.0.1.pikg",
            "pikg_digest": format!("sha256:{}", "ab".repeat(32)),
            "platforms": ["linux-x86_64", "darwin-arm64"],
        })
    }

    fn feed_item(kind: &str, id: &str, schema_version: u32, content: serde_json::Value) -> FeedItem {
        config_feed::build_item(LOCAL_MODELS_FEED_NAMESPACE, kind, id, 1_800_000_000, schema_version, content).unwrap()
    }

    #[test]
    fn an_engine_package_is_only_the_official_ext_model_loader() {
        assert_eq!(parse_engine_package(&engine_package()).unwrap().version, "1.0.1");
        for (field, value, message) in [
            ("schema_version", serde_json::json!(2), "schema_version"),
            ("id", serde_json::json!("ext-core"), "is not ext-model-loader"),
            ("app_id", serde_json::json!("ext-model-loader.someone.bns.did"), "is not the official"),
            ("version", serde_json::json!("1.0.x"), "dotted numeric"),
            ("version", serde_json::json!(""), "dotted numeric"),
            ("pikg_digest", serde_json::json!(format!("sha256:{}", "AB".repeat(32))), "sha256:<64 hex>"),
            ("pikg_digest", serde_json::json!("sha256:abc"), "sha256:<64 hex>"),
            ("url", serde_json::json!("http://127.0.0.1:8000/ext-model-loader-1.0.1.pikg"), "https"),
            ("url", serde_json::json!("https://"), "https"),
            ("platforms", serde_json::json!([]), "no platform"),
        ] {
            let mut content = engine_package();
            content[field] = value;
            let error = parse_engine_package(&content).unwrap_err();
            assert!(error.contains(message), "{field}: {error}");
        }

        let consumer = ModelAppConsumer;
        let item = feed_item(ENGINE_PACKAGE_FEED_KIND, "ext-model-loader", 1, engine_package());
        assert!(consumer.supports(&item.header));
        consumer.validate_item(&item).unwrap();
        let newer = feed_item(ENGINE_PACKAGE_FEED_KIND, "ext-model-loader", 2, engine_package());
        assert!(!consumer.supports(&newer.header));
        let renamed = feed_item(ENGINE_PACKAGE_FEED_KIND, "ext-core", 1, engine_package());
        assert!(consumer.validate_item(&renamed).unwrap_err().contains("contains package"));
    }

    /// An `engine_package` file under `model_apps/engine_packages/` is preinstalled like a model App.
    #[test]
    fn an_engine_package_file_is_preinstalled_by_the_layout() {
        let content = engine_package();
        let bytes = serde_json::to_vec_pretty(&content).unwrap();
        let mut lock: serde_json::Value = serde_json::from_str(FEED_LOCK_JSON).unwrap();
        lock["items"].as_array_mut().unwrap().retain(|entry| entry["kind"] == MODEL_APP_FEED_KIND);
        lock["items"].as_array_mut().unwrap().push(serde_json::json!({
            "kind": ENGINE_PACKAGE_FEED_KIND,
            "id": "ext-model-loader",
            "content_obj_id": config_feed::content_obj_id(&content).unwrap().to_string(),
            "iat": 1_800_000_000u64,
        }));
        let mut files: Vec<(&str, &[u8])> =
            PREINSTALLED_FEED_FILES.iter().copied().filter(|(path, _)| path.starts_with("apps/")).collect();
        let model_apps = files.len();
        files.push(("engine_packages/ext-model-loader.engine_package.json", &bytes));
        let items = build_preinstalled(FEED_LAYOUT_JSON, &lock.to_string(), &files).unwrap();
        let package = items.iter().find(|item| item.header.kind == ENGINE_PACKAGE_FEED_KIND).unwrap();
        assert_eq!(package.header.id, "ext-model-loader");
        assert_eq!(package.header.schema_version, ENGINE_PACKAGE_FEED_SCHEMA_VERSION);
        ModelAppConsumer.validate_item(package).unwrap();
        let set = merged(items.into_iter().map(|item| (item, ItemOrigin::Preinstalled)).collect());
        let entry = engine_package_from_merged(&set).unwrap();
        assert_eq!((entry.origin.as_str(), entry.publisher, entry.snapshot_iat), ("preinstalled", None, None));
        assert_eq!(model_apps_from_merged(&set).len(), model_apps);
    }

    fn merged(items: Vec<(FeedItem, ItemOrigin)>) -> MergedSet {
        MergedSet {
            generation: 1,
            digest: String::new(),
            items: items
                .into_iter()
                .map(|(item, origin)| {
                    let key = item.key();
                    (key, config_feed::SelectedItem { item: Arc::new(item), origin, trust: 0, shadowed: Vec::new() })
                })
                .collect(),
            conflicts: Vec::new(),
            unselected: Default::default(),
        }
    }

    #[test]
    fn the_engine_package_of_a_merged_set_names_its_publisher_and_is_not_a_model_app() {
        let model = preinstalled_items()
            .unwrap()
            .into_iter()
            .find(|item| item.header.kind == MODEL_APP_FEED_KIND)
            .unwrap();
        let package = feed_item(ENGINE_PACKAGE_FEED_KIND, "ext-model-loader", 1, engine_package());
        let publisher = ItemOrigin::Publisher { did: "did:web:buckyos.org".to_string(), snapshot_iat: 1_800_000_100 };
        let set = merged(vec![(model.clone(), ItemOrigin::Preinstalled), (package, publisher)]);
        let entry = engine_package_from_merged(&set).unwrap();
        assert_eq!(entry.item.version, "1.0.1");
        assert_eq!(entry.iat, 1_800_000_000);
        assert_eq!(entry.origin, "publisher:did:web:buckyos.org");
        assert_eq!(entry.publisher.as_deref(), Some("did:web:buckyos.org"));
        assert_eq!(entry.snapshot_iat, Some(1_800_000_100));
        let apps = model_apps_from_merged(&set);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].item.app_did, model.header.id);

        let mut bad = engine_package();
        bad["pikg_digest"] = serde_json::json!("sha256:0");
        let bad = feed_item(ENGINE_PACKAGE_FEED_KIND, "ext-model-loader", 1, bad);
        assert!(engine_package_from_merged(&merged(vec![(bad, ItemOrigin::Preinstalled)])).is_none());
        assert!(engine_package_from_merged(&merged(vec![(model, ItemOrigin::Preinstalled)])).is_none());
    }

    /// The official items only point at the official download service (O5); a node does not check the address,
    /// the `cydir` pins the content (D4).
    #[test]
    fn the_official_model_apps_are_on_the_official_download_service() {
        for item in preinstalled_items().unwrap().iter().filter(|item| item.header.kind == MODEL_APP_FEED_KIND) {
            let entry = parse_model_app(&item.content).unwrap();
            let expected = format!("https://aimeta.buckyos.org/ndn/{}", entry.package_meta_id.to_string());
            assert_eq!(entry.source_url.as_deref(), Some(expected.as_str()), "{}", item.header.id);
        }
    }

    /// `apps/` holds exactly the models `models.json` marks `published` (uploaded to the download service).
    #[test]
    fn the_model_apps_are_the_published_models() {
        let spec: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(feed_dir().join("models.json")).unwrap()).unwrap();
        let mut published: Vec<(String, serde_json::Value)> = spec["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["published"].as_bool().unwrap_or(false))
            .map(|m| (m["show_name"].as_str().unwrap().to_string(), m["model"].clone()))
            .collect();
        let mut installed: Vec<(String, serde_json::Value)> = preinstalled_items()
            .unwrap()
            .iter()
            .filter(|item| item.header.kind == MODEL_APP_FEED_KIND)
            .map(|item| {
                let entry = parse_model_app(&item.content).unwrap();
                (entry.app_doc.show_name.clone(), entry.item.package_meta["model"].clone())
            })
            .collect();
        published.sort_by(|a, b| a.0.cmp(&b.0));
        installed.sort_by(|a, b| a.0.cmp(&b.0));
        let names = |list: &[(String, serde_json::Value)]| list.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&installed), names(&published), "apps/ against the `published` models of models.json");
        for ((name, ours), (_, theirs)) in installed.iter().zip(&published) {
            assert_eq!(ours, theirs, "{name}: the model App was built from another `model` section");
        }
    }

    /// The preinstalled ext-model-loader is the one a release seeds: the version of
    /// `publish/exttool/ext-model-loader/ext-manifest.json`, which `.github/scripts/ext_tools.py resolve` pins (and
    /// there checks the digest against the release on R2).
    #[test]
    fn the_preinstalled_engine_package_is_the_seeded_version() {
        let manifest: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(repo_root().join("publish/exttool/ext-model-loader/ext-manifest.json")).unwrap(),
        )
        .unwrap();
        let version = manifest["version"].as_str().unwrap();
        for item in preinstalled_items().unwrap().iter().filter(|item| item.header.kind == ENGINE_PACKAGE_FEED_KIND) {
            let package = parse_engine_package(&item.content).unwrap();
            assert_eq!(package.version, version, "regenerate {} (build.py feed-item)", item.header.id);
            assert_eq!(
                package.url,
                format!(
                    "https://buckyos-installer.tbudr.top/ext-tools/ext-model-loader/{version}/ext-model-loader-{version}.pikg"
                )
            );
            assert_eq!(package.platforms, serde_json::from_value::<Vec<String>>(manifest["platforms"].clone()).unwrap());
        }
    }
}
