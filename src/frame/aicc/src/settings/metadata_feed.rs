//! AICC's metadata is a `config_feed` namespace (design/arch/config_feed.md):
//! the files under `driver_metadata/` are the preinstalled items, the local
//! directory (900) and system-config (1000) are local layers, and the merged
//! set becomes the `CatalogSnapshot` whose target revision is the feed's
//! `generation`.

use super::{
    parse_disk_metadata, parse_metadata, read_metadata_directory, MetadataFile, MetadataSource,
    RuntimeInputs, LOCAL_METADATA_RELATIVE_DIR, SYSTEM_CONFIG_METADATA_KEY,
};
use crate::catalog::{
    supported_schema_version, validate_logical_tree, CatalogBuildOptions, CatalogItemProvenance, CatalogKind,
    CatalogSnapshot, CurrentCatalogFile,
};
use crate::error::SettingsError;
use async_trait::async_trait;
use buckyos_api::{get_buckyos_api_runtime, SystemConfigClient, SystemConfigError};
use config_feed::{
    build_item, build_preinstalled, ConfigFeed, FeedConsumer, FeedItem, ItemHeader, LocalLayer,
    MergedSet, SystemSettingsSource,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex;

pub(crate) const FEED_NAMESPACE: &str = "aicc";
pub(crate) const LOCAL_LAYER_TRUST: i32 = 900;
pub(crate) const SYSTEM_CONFIG_LAYER_TRUST: i32 = 1000;
pub(crate) const FEED_LAYOUT_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/driver_metadata/feed.layout.json"
));
pub(crate) const FEED_LOCK_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/driver_metadata/feed.lock.json"
));

/// The compatibility version of the stream this binary subscribes to: the
/// one its embedded layout file declares.
pub(crate) fn feed_compat_version() -> Result<u32, SettingsError> {
    config_feed::layout_compat_version(FEED_LAYOUT_JSON)
        .map_err(|error| SettingsError::Feed(error.to_string()))
}

/// The preinstalled configuration: the embedded files with the `iat` the
/// lock file gives them. Price items are never preinstalled.
pub(crate) fn preinstalled_items() -> Result<Vec<FeedItem>, SettingsError> {
    let files = super::BUILTIN_METADATA_DOCUMENTS
        .iter()
        .map(|(_, path, contents)| (*path, *contents))
        .collect::<Vec<_>>();
    build_preinstalled(FEED_LAYOUT_JSON, FEED_LOCK_JSON, &files)
        .map_err(|error| SettingsError::Feed(error.to_string()))
}

/// A local override as a feed item. Local items are never compared by
/// `iat`, so they carry 0.
pub(crate) fn local_item(file: &MetadataFile) -> Result<FeedItem, SettingsError> {
    let content: serde_json::Value = serde_json::from_slice(&file.contents)?;
    let schema_version = content
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or(SettingsError::InvalidField {
            field: "schema_version",
            reason: format!("{} `{}` has no schema_version", file.kind, file.catalog_id),
        })?;
    build_item(
        FEED_NAMESPACE,
        &file.kind.to_string(),
        &file.catalog_id,
        0,
        schema_version,
        content,
    )
    .map_err(|error| SettingsError::Feed(error.to_string()))
}

fn local_items(files: &[MetadataFile]) -> Result<Vec<FeedItem>, String> {
    files
        .iter()
        .map(local_item)
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())
}

/// `etc/aicc/driver_metadata/local` on this node.
pub(crate) struct LocalDirectoryLayer {
    root: PathBuf,
}

impl LocalDirectoryLayer {
    pub(crate) fn new(buckyos_root: impl AsRef<Path>) -> Self {
        Self {
            root: buckyos_root.as_ref().join(LOCAL_METADATA_RELATIVE_DIR),
        }
    }
}

#[async_trait]
impl LocalLayer for LocalDirectoryLayer {
    fn layer_id(&self) -> &str {
        "local"
    }

    fn trust_level(&self) -> i32 {
        LOCAL_LAYER_TRUST
    }

    async fn load(&self) -> Result<(String, Vec<FeedItem>), String> {
        let first =
            read_metadata_directory(&self.root, false).map_err(|error| error.to_string())?;
        let second =
            read_metadata_directory(&self.root, false).map_err(|error| error.to_string())?;
        if first != second {
            return Err(SettingsError::MetadataSourceChanged(MetadataSource::Local).to_string());
        }
        let revision = super::metadata_content_revision(&first);
        let files = parse_disk_metadata(first, MetadataSource::Local).map_err(|e| e.to_string())?;
        Ok((revision, local_items(&files)?))
    }
}

/// The files [`LocalDirectoryLayer`] loads from `dir`, each checked as the feed checks an item.
pub(crate) fn validate_local_metadata_dir(dir: &Path) -> Result<(), String> {
    let documents = read_metadata_directory(dir, false).map_err(|error| error.to_string())?;
    let files = parse_disk_metadata(documents, MetadataSource::Local).map_err(|e| e.to_string())?;
    let consumer = AiccFeedConsumer::default();
    for item in local_items(&files)? {
        if consumer.supports(&item.header) {
            consumer.validate_item(&item)?;
        }
    }
    Ok(())
}

/// `services/aicc/driver_metadata` in system-config.
pub(crate) struct SystemConfigLayer {
    system_config_url: String,
}

impl SystemConfigLayer {
    pub(crate) fn new(system_config_url: impl Into<String>) -> Self {
        Self {
            system_config_url: system_config_url.into(),
        }
    }
}

async fn service_system_config(url: &str) -> Result<SystemConfigClient, String> {
    let token = get_buckyos_api_runtime()
        .map_err(|error| error.to_string())?
        .get_session_token()
        .await;
    if token.is_empty() {
        return Err("AICC service credential is unavailable".to_string());
    }
    Ok(SystemConfigClient::new(Some(url), Some(&token)))
}

#[async_trait]
impl LocalLayer for SystemConfigLayer {
    fn layer_id(&self) -> &str {
        "system_config"
    }

    fn trust_level(&self) -> i32 {
        SYSTEM_CONFIG_LAYER_TRUST
    }

    async fn load(&self) -> Result<(String, Vec<FeedItem>), String> {
        let client = service_system_config(&self.system_config_url).await?;
        match client.get(SYSTEM_CONFIG_METADATA_KEY).await {
            Ok(value) => {
                let files = parse_metadata(&value.value).map_err(|error| error.to_string())?;
                Ok((value.version.to_string(), local_items(&files)?))
            }
            Err(SystemConfigError::KeyNotFound(_)) => Ok(("0".to_string(), Vec::new())),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// The trust table and source list are Zone-wide system-config keys.
pub(crate) struct SystemConfigFeedSettings {
    system_config_url: String,
}

impl SystemConfigFeedSettings {
    pub(crate) fn new(system_config_url: impl Into<String>) -> Self {
        Self {
            system_config_url: system_config_url.into(),
        }
    }
}

#[async_trait]
impl SystemSettingsSource for SystemConfigFeedSettings {
    async fn get(&self, key: &str) -> Result<Option<String>, String> {
        let client = service_system_config(&self.system_config_url).await?;
        match client.get(key).await {
            Ok(value) => Ok(Some(value.value)),
            Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// Builds the registry a candidate catalog would produce with the current
/// inventories (`validate_merged`); installed once the runtime exists.
#[async_trait]
pub(crate) trait RegistryCheck: Send + Sync {
    async fn check(&self, catalog: Arc<CatalogSnapshot>) -> Result<(), String>;
}

#[derive(Default)]
pub(crate) struct AiccFeedConsumer {
    registry: OnceLock<Arc<dyn RegistryCheck>>,
}

impl AiccFeedConsumer {
    pub(crate) fn install_registry_check(&self, check: Arc<dyn RegistryCheck>) {
        let _ = self.registry.set(check);
    }
}

#[async_trait]
impl FeedConsumer for AiccFeedConsumer {
    fn supports(&self, header: &ItemHeader) -> bool {
        CatalogKind::from_feed_kind(&header.kind)
            .is_some_and(|kind| supported_schema_version(kind) == header.schema_version)
    }

    fn validate_item(&self, item: &FeedItem) -> Result<(), String> {
        let kind = CatalogKind::from_feed_kind(&item.header.kind)
            .ok_or_else(|| format!("unknown kind `{}`", item.header.kind))?;
        let contents = serde_json::to_vec(&item.content).map_err(|error| error.to_string())?;
        let file = MetadataFile::parse(MetadataSource::Builtin, kind, contents)
            .map_err(|error| error.to_string())?;
        if file.catalog_id != item.header.id {
            return Err(format!(
                "{kind} item `{}` contains catalog `{}`",
                item.header.id, file.catalog_id
            ));
        }
        if kind == CatalogKind::LogicalTree {
            let tree = serde_json::from_value(item.content.clone()).map_err(|e| e.to_string())?;
            validate_logical_tree(&tree).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    async fn validate_merged(&self, merged: &MergedSet) -> Result<(), String> {
        let catalog = catalog_from_merged(merged).map_err(|error| error.to_string())?;
        match self.registry.get() {
            Some(check) => check.check(catalog).await,
            None => Ok(()),
        }
    }
}

/// The effective catalog of a merged set; its target revision is the
/// set's `generation`.
pub(crate) fn catalog_from_merged(merged: &MergedSet) -> Result<Arc<CatalogSnapshot>, SettingsError> {
    let mut files = Vec::with_capacity(merged.items.len());
    let mut provenance = BTreeMap::new();
    for selected in merged.items.values() {
        let header = &selected.item.header;
        let kind = CatalogKind::from_feed_kind(&header.kind).ok_or_else(|| {
            SettingsError::Feed(format!("effective set has unknown kind `{}`", header.kind))
        })?;
        files.push(CurrentCatalogFile {
            kind,
            contents: serde_json::to_vec(&selected.item.content)?,
        });
        provenance.insert(
            (kind, header.id.clone()),
            CatalogItemProvenance {
                iat: header.iat,
                obj_id: selected.item.obj_id.to_string(),
                origin: selected.origin.clone(),
            },
        );
    }
    Ok(Arc::new(
        CatalogSnapshot::from_current_files(
            merged.generation,
            files,
            &CatalogBuildOptions::default(),
        )?
        .with_provenance(provenance),
    ))
}

/// The runtime reads the feed's effective set; the catalog is built once
/// per generation.
pub(crate) struct FeedRuntimeInputs {
    feed: Arc<ConfigFeed>,
    catalog: Mutex<Option<Arc<CatalogSnapshot>>>,
}

impl FeedRuntimeInputs {
    pub(crate) fn new(feed: Arc<ConfigFeed>) -> Arc<Self> {
        Arc::new(Self {
            feed,
            catalog: Mutex::new(None),
        })
    }
}

#[async_trait]
impl RuntimeInputs for FeedRuntimeInputs {
    async fn load_catalog(&self) -> Result<Arc<CatalogSnapshot>, SettingsError> {
        let merged = self.feed.current();
        let mut cached = self.catalog.lock().await;
        if let Some(catalog) = cached.as_ref() {
            if catalog.target_revision_seq() == merged.generation {
                return Ok(catalog.clone());
            }
        }
        let catalog = catalog_from_merged(&merged)?;
        *cached = Some(catalog.clone());
        Ok(catalog)
    }

    async fn reload_local(&self) -> Result<(), SettingsError> {
        self.feed
            .reload_local()
            .await
            .map_err(|error| SettingsError::Feed(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::load_builtin_metadata;
    use config_feed::{FeedOptions, FetchResponse, Fetcher};
    use std::collections::BTreeSet;
    use std::sync::Mutex as StdMutex;

    fn metadata_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("driver_metadata")
    }

    /// `driver_metadata_compat/v<N>`: the frozen source directories of the
    /// older compatibility versions that are still published.
    fn frozen_metadata_dirs() -> Vec<(u32, PathBuf)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("driver_metadata_compat");
        let mut dirs: Vec<(u32, PathBuf)> = std::fs::read_dir(&root)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.path().is_dir())
                    .map(|entry| {
                        let name = entry.file_name().to_string_lossy().to_string();
                        let version = config_feed::compat_dir_version(&name)
                            .unwrap_or_else(|| panic!("driver_metadata_compat/{name} is not named v<N>"));
                        (version, entry.path())
                    })
                    .collect()
            })
            .unwrap_or_default();
        dirs.sort();
        dirs
    }

    #[test]
    fn the_lock_file_matches_the_metadata_directory() {
        let mut dirs = vec![metadata_dir()];
        dirs.extend(frozen_metadata_dirs().into_iter().map(|(_, dir)| dir));
        for dir in dirs {
            if let Err(problems) = config_feed::check_lock(&dir) {
                panic!(
                    "{} changed without `config-feed lock` \
                     (cargo run -p config_feed --bin config-feed -- lock <that directory>):\n{}",
                    dir.display(),
                    problems.join("\n")
                );
            }
        }
    }

    #[test]
    fn frozen_metadata_directories_are_older_compat_versions_of_this_namespace() {
        let current = feed_compat_version().unwrap();
        for (version, dir) in frozen_metadata_dirs() {
            let layout = config_feed::Layout::load(&dir).unwrap();
            assert_eq!(layout.namespace, FEED_NAMESPACE, "{}", dir.display());
            assert_eq!(layout.compat_version, version, "{}", dir.display());
            assert!(version < current, "{} is not older than compat version {current}", dir.display());
        }
    }

    #[test]
    fn preinstalled_items_are_the_embedded_files_without_prices() {
        let items = preinstalled_items().unwrap();
        let layout = config_feed::Layout::parse(FEED_LAYOUT_JSON).unwrap();
        let mut on_disk = 0;
        for kind in &layout.kinds {
            let dir = metadata_dir().join(&kind.dir);
            let count = std::fs::read_dir(&dir)
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .filter(|entry| entry.file_name().to_string_lossy().ends_with(&kind.suffix))
                        .count()
                })
                .unwrap_or(0);
            if kind.preinstall {
                on_disk += count;
            } else {
                assert_eq!(kind.kind, "provider_pricing");
                assert!(count > 0, "the published price items live in {}", kind.dir);
            }
        }
        assert_eq!(items.len(), on_disk);
        assert_eq!(items.len(), crate::settings::BUILTIN_METADATA_DOCUMENTS.len());
        assert!(items.iter().all(|item| item.header.kind != "provider_pricing"));
        assert!(items.iter().all(|item| item.header.iat > 0));
    }

    struct Offline;

    #[async_trait]
    impl Fetcher for Offline {
        async fn get(&self, _url: &str) -> Result<FetchResponse, String> {
            Ok(FetchResponse {
                status: 404,
                body: Vec::new(),
            })
        }
    }

    struct NoSystemSettings;

    #[async_trait]
    impl SystemSettingsSource for NoSystemSettings {
        async fn get(&self, _key: &str) -> Result<Option<String>, String> {
            Ok(None)
        }
    }

    #[derive(Default)]
    struct StaticLayer {
        items: StdMutex<(u32, Vec<FeedItem>)>,
    }

    #[async_trait]
    impl LocalLayer for StaticLayer {
        fn layer_id(&self) -> &str {
            "system_config"
        }

        fn trust_level(&self) -> i32 {
            SYSTEM_CONFIG_LAYER_TRUST
        }

        async fn load(&self) -> Result<(String, Vec<FeedItem>), String> {
            let items = self.items.lock().unwrap();
            Ok((items.0.to_string(), items.1.clone()))
        }
    }

    fn builtin_items() -> Vec<FeedItem> {
        load_builtin_metadata()
            .unwrap()
            .iter()
            .map(|file| {
                let mut item = local_item(file).unwrap();
                item = build_item(
                    FEED_NAMESPACE,
                    &item.header.kind,
                    &item.header.id,
                    1,
                    item.header.schema_version,
                    item.content,
                )
                .unwrap();
                item
            })
            .collect()
    }

    async fn open_feed(
        data_dir: &Path,
        layer: Arc<StaticLayer>,
        generation_floor: u64,
    ) -> (Arc<ConfigFeed>, Arc<AiccFeedConsumer>) {
        let consumer = Arc::new(AiccFeedConsumer::default());
        let feed = ConfigFeed::open(FeedOptions {
            namespace: FEED_NAMESPACE.into(),
            compat_version: feed_compat_version().unwrap(),
            data_dir: data_dir.to_path_buf(),
            preinstalled: builtin_items(),
            local_layers: vec![layer],
            consumer: consumer.clone(),
            system_settings: Arc::new(NoSystemSettings),
            local_test_file: None,
            fetcher: Arc::new(Offline),
            generation_floor,
            clock: config_feed::system_clock(),
        })
        .await
        .unwrap();
        (feed, consumer)
    }

    fn openai_override(marker: &str) -> FeedItem {
        let file = load_builtin_metadata()
            .unwrap()
            .into_iter()
            .find(|file| file.kind == CatalogKind::ModelDriver && file.catalog_id == "openai")
            .unwrap();
        let mut content: serde_json::Value = serde_json::from_slice(&file.contents).unwrap();
        content["defaults"]["parameter_scale"] = serde_json::json!(marker);
        build_item(FEED_NAMESPACE, "model_driver", "openai", 0, 2, content).unwrap()
    }

    #[tokio::test]
    async fn the_catalog_follows_the_feed_generation_and_local_overrides() {
        let temp = tempfile::tempdir().unwrap();
        let layer = Arc::new(StaticLayer::default());
        let (feed, _) = open_feed(temp.path(), layer.clone(), 27).await;
        let inputs = FeedRuntimeInputs::new(feed.clone());

        let first = inputs.load_catalog().await.unwrap();
        assert_eq!(first.target_revision_seq(), 27);
        assert!(first.model_driver("openai").is_some());
        assert!(first.provider_pricing("openai").is_none());
        let provenance = first.provenance(CatalogKind::ModelDriver, "openai").unwrap();
        assert_eq!(provenance.origin, config_feed::ItemOrigin::Preinstalled);
        assert_eq!(provenance.iat, 1);
        assert!(Arc::ptr_eq(&first, &inputs.load_catalog().await.unwrap()));

        *layer.items.lock().unwrap() = (1, vec![openai_override("system")]);
        inputs.reload_local().await.unwrap();
        let second = inputs.load_catalog().await.unwrap();
        assert_eq!(second.target_revision_seq(), 28);
        assert_eq!(
            second
                .model_driver("openai")
                .unwrap()
                .defaults
                .parameter_scale
                .as_deref(),
            Some("system")
        );
        assert_eq!(
            second
                .provenance(CatalogKind::ModelDriver, "openai")
                .unwrap()
                .origin,
            config_feed::ItemOrigin::Local {
                layer_id: "system_config".into()
            }
        );
        assert_ne!(first.inventory_fingerprint(), second.inventory_fingerprint());
        feed.shutdown().await;

        let (reopened, _) = open_feed(temp.path(), layer, 1).await;
        assert_eq!(reopened.current().generation, 28);
        reopened.shutdown().await;
    }

    #[test]
    fn an_item_with_a_revision_seq_is_rejected() {
        let consumer = AiccFeedConsumer::default();
        let mut content = openai_override("x").content;
        assert!(consumer
            .validate_item(&build_item(FEED_NAMESPACE, "model_driver", "openai", 1, 2, content.clone()).unwrap())
            .is_ok());
        content["revision_seq"] = serde_json::json!(10);
        let item = build_item(FEED_NAMESPACE, "model_driver", "openai", 1, 2, content).unwrap();
        assert!(consumer.validate_item(&item).is_err());
    }

    #[tokio::test]
    async fn an_override_that_breaks_the_catalog_is_not_adopted() {
        let temp = tempfile::tempdir().unwrap();
        let layer = Arc::new(StaticLayer::default());
        let (feed, _) = open_feed(temp.path(), layer.clone(), 1).await;
        let inputs = FeedRuntimeInputs::new(feed.clone());
        let before = inputs.load_catalog().await.unwrap();

        let mut broken = openai_override("broken");
        broken.content["specs"] = serde_json::json!([]);
        let broken = build_item(
            FEED_NAMESPACE,
            "model_driver",
            "openai",
            0,
            2,
            broken.content,
        )
        .unwrap();
        *layer.items.lock().unwrap() = (1, vec![broken]);
        assert!(inputs.reload_local().await.is_err());
        let after = inputs.load_catalog().await.unwrap();
        assert_eq!(after.target_revision_seq(), before.target_revision_seq());
        let kinds = feed
            .current()
            .items
            .keys()
            .map(|key| key.kind.clone())
            .collect::<BTreeSet<_>>();
        assert!(kinds.contains("logical_tree"));
        feed.shutdown().await;
    }
}
