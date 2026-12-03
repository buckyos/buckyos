//! The `local-models` config_feed namespace: one item per model App (AppDoc +
//! weight PackageMeta), officially signed, preinstalled copy built from
//! `model_apps/`. Used by the `local-models` service (catalog) and by Control
//! Panel (resolving a model App's identifier). No local layer: an admin cannot
//! add an unsigned model App; development uses config_feed's local test file.

use async_trait::async_trait;
use buckyos_api::{
    get_buckyos_api_runtime, AppDoc, AppType, ModelAppFeedItem, ModelPackageInfo, SystemConfigClient,
    SystemConfigError, LOCAL_MODELS_FEED_NAMESPACE, MODEL_APP_FEED_KIND, MODEL_APP_FEED_SCHEMA_VERSION,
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
    build_preinstalled(FEED_LAYOUT_JSON, FEED_LOCK_JSON, PREINSTALLED_MODEL_APPS).map_err(|e| e.to_string())
}

#[derive(Default)]
pub struct ModelAppConsumer;

#[async_trait]
impl FeedConsumer for ModelAppConsumer {
    fn supports(&self, header: &ItemHeader) -> bool {
        header.kind == MODEL_APP_FEED_KIND && header.schema_version == MODEL_APP_FEED_SCHEMA_VERSION
    }

    fn validate_item(&self, item: &FeedItem) -> Result<(), String> {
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
    fn preinstalled_items_are_valid_model_apps() {
        let items = preinstalled_items().unwrap();
        assert_eq!(items.len(), PREINSTALLED_MODEL_APPS.len());
        for item in &items {
            ModelAppConsumer.validate_item(item).unwrap();
        }
    }
}
