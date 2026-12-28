#[cfg(test)]
use crate::catalog::{CatalogBuildOptions, CurrentCatalogFile};
use crate::catalog::{
    CatalogKind, CatalogSnapshot, KnownProviderCatalog, LogicalTreeCatalog,
    ModelDriverCatalog, ProviderPricingCatalog, ProviderRulesCatalog,
};
use crate::error::SettingsError;
use async_trait::async_trait;
use buckyos_api::{
    AiccRouteOverlay, ProviderAuthSettings, ProviderCredential, ProviderCredentialKind,
    ProviderCredentials, ProviderDiscoverySettings, ProviderInstanceRules, ProviderInstanceType,
    ProviderProtocolAdapter,
};

mod feed_check;
pub(crate) use feed_check::check_feed_command;
mod metadata_feed;
pub(crate) use metadata_feed::{
    feed_compat_version, preinstalled_items, validate_local_metadata_dir, AiccFeedConsumer,
    FeedRuntimeInputs,
    LocalDirectoryLayer, RegistryCheck, SystemConfigFeedSettings, SystemConfigLayer,
    FEED_NAMESPACE,
};
#[cfg(test)]
pub(crate) use metadata_feed::{local_item, FEED_LAYOUT_JSON, FEED_LOCK_JSON};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::Arc;

pub(crate) const AICC_SETTINGS_KEY: &str = "services/aicc/settings";
pub(crate) const SYSTEM_CONFIG_METADATA_KEY: &str = "services/aicc/driver_metadata";
pub(crate) const LOCAL_METADATA_RELATIVE_DIR: &str = "etc/aicc/driver_metadata/local";
#[cfg(test)]
pub(crate) const BUILTIN_CATALOG_REVISION_SEQ: u64 = 27;
const SYSTEM_CONFIG_METADATA_SCHEMA_VERSION: u32 = 1;

include!(concat!(env!("OUT_DIR"), "/builtin_metadata.rs"));

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AiccSettings {
    #[serde(default)]
    pub providers: Vec<ProviderSettings>,
    /// The administrator's routing: the usecase layer, weights and
    /// commands (design/aicc/aicc_router.md §11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<AiccRouteOverlay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_named_object_base_url: Option<String>,
    /// AICC's own guard on the input bytes of one call, which it holds in
    /// memory to inline them: no single resource and no call's total exceeds
    /// it, whatever the model takes. Omitted: ten times the largest input
    /// ceiling (`*.max_input_bytes`) any loaded model states
    /// ([`crate::catalog::CatalogSnapshot::default_resource_guard_bytes`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_call_resource_bytes: Option<u64>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderSettings {
    pub provider_instance_name: String,
    pub provider_type: ProviderInstanceType,
    pub provider_profile_id: String,
    /// A custom instance's protocol clients, the default one first. A Known
    /// Provider's clients come from its catalog entry, so it has none here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocol_adapters: Vec<ProviderProtocolAdapter>,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub operation_base_urls: BTreeMap<String, String>,
    pub credentials: ProviderCredentials,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_rules_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<ProviderAuthSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<ProviderDiscoverySettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_rules: Option<ProviderInstanceRules>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_sync_models: Option<bool>,
    #[serde(default)]
    pub lifecycle: ProviderLifecyclePolicy,
    /// Marked faulty by an administrator: still routed, never called.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marked_faulty: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderLifecyclePolicy {
    #[serde(default)]
    pub non_deletable: bool,
}

impl fmt::Debug for ProviderSettings {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProviderSettings")
            .field("provider_instance_name", &self.provider_instance_name)
            .field("provider_type", &self.provider_type)
            .field("provider_profile_id", &self.provider_profile_id)
            .field("protocol_adapters", &self.protocol_adapters)
            .field("base_url", &self.base_url)
            .field("operation_base_urls", &self.operation_base_urls)
            .field("credentials", &"<redacted>")
            .field("enabled", &self.enabled)
            .field("region", &self.region)
            .field("workspace", &self.workspace)
            .field("account", &self.account)
            .field("provider_rules_id", &self.provider_rules_id)
            .field("auth", &self.auth.as_ref().map(|_| "<redacted>"))
            .field(
                "discovery",
                &self.discovery.as_ref().map(|_| "<configured>"),
            )
            .field(
                "instance_rules",
                &self.instance_rules.as_ref().map(|_| "<configured>"),
            )
            .field("timeout_ms", &self.timeout_ms)
            .field("auto_sync_models", &self.auto_sync_models)
            .field("lifecycle", &self.lifecycle)
            .field("marked_faulty", &self.marked_faulty)
            .finish()
    }
}

fn default_enabled() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SettingsDocument {
    pub revision: u64,
    pub settings: Arc<AiccSettings>,
}

impl SettingsDocument {
    pub(crate) fn parse(revision: u64, contents: &str) -> Result<Self, SettingsError> {
        let buckyos_api::StoredAiccSettings::V1(settings) =
            serde_json::from_str::<buckyos_api::StoredAiccSettings<AiccSettings>>(contents)?;
        settings.validate()?;
        Ok(Self {
            revision,
            settings: Arc::new(settings),
        })
    }

    pub(crate) fn new(revision: u64, settings: AiccSettings) -> Result<Self, SettingsError> {
        settings.validate()?;
        Ok(Self {
            revision,
            settings: Arc::new(settings),
        })
    }
}

impl AiccSettings {
    pub(crate) fn validate(&self) -> Result<(), SettingsError> {
        if let Some(base_url) = self.public_named_object_base_url.as_deref() {
            let url = reqwest::Url::parse(base_url).map_err(|_| SettingsError::InvalidField {
                field: "public_named_object_base_url",
                reason: "must be an absolute HTTPS URL".to_string(),
            })?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(SettingsError::InvalidField {
                    field: "public_named_object_base_url",
                    reason: "must be an absolute HTTPS URL without credentials, query, or fragment"
                        .to_string(),
                });
            }
        }
        if self.max_call_resource_bytes == Some(0) {
            return Err(SettingsError::InvalidField {
                field: "max_call_resource_bytes",
                reason: "must be a positive byte count".to_string(),
            });
        }
        let mut names = BTreeSet::new();
        for provider in &self.providers {
            provider.validate()?;
            if !names.insert(provider.provider_instance_name.clone()) {
                return Err(SettingsError::DuplicateProvider(
                    provider.provider_instance_name.clone(),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn enabled_provider_names(&self) -> BTreeSet<String> {
        self.providers
            .iter()
            .filter(|provider| provider.enabled)
            .map(|provider| provider.provider_instance_name.clone())
            .collect()
    }
}

impl ProviderSettings {
    fn validate(&self) -> Result<(), SettingsError> {
        validate_id("provider_instance_name", &self.provider_instance_name)?;
        validate_id("provider_profile_id", &self.provider_profile_id)?;
        validate_protocol_adapters(&self.provider_profile_id, &self.protocol_adapters)?;
        if let Some(provider_rules_id) = &self.provider_rules_id {
            validate_id("provider_rules_id", provider_rules_id)?;
        }
        validate_optional_nonempty("region", self.region.as_deref())?;
        validate_optional_nonempty("workspace", self.workspace.as_deref())?;
        validate_optional_nonempty("account", self.account.as_deref())?;
        let url = reqwest::Url::parse(&self.base_url).map_err(|_| SettingsError::InvalidField {
            field: "base_url",
            reason: "must be an absolute URL".into(),
        })?;
        if !matches!(url.scheme(), "http" | "https") || url.cannot_be_a_base() {
            return Err(SettingsError::InvalidField {
                field: "base_url",
                reason: "must use http or https and support relative paths".into(),
            });
        }
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(SettingsError::InvalidField {
                field: "base_url",
                reason: "must not contain credentials, query, or fragment".into(),
            });
        }
        self.validate_credentials()?;
        if self.timeout_ms == Some(0) {
            return Err(SettingsError::InvalidField {
                field: "timeout_ms",
                reason: "must be greater than zero".into(),
            });
        }
        Ok(())
    }

    /// No credential at all (and no `auth`) is an anonymous instance; whether
    /// its Provider allows that is checked when it starts.
    fn validate_credentials(&self) -> Result<(), SettingsError> {
        if self.credentials.is_empty() {
            if self.auth.is_some() {
                return Err(SettingsError::InvalidField {
                    field: "credentials",
                    reason: "must not be empty when auth is configured".into(),
                });
            }
            return Ok(());
        }
        if self
            .credentials
            .values()
            .all(|credential| credential.value().trim().is_empty())
        {
            return Err(SettingsError::InvalidField {
                field: "credentials",
                reason: "must contain a non-empty credential value or reference".into(),
            });
        }
        match self.auth.as_ref() {
            Some(ProviderAuthSettings::DynamicLogin { .. }) => {
                if !self
                    .credentials
                    .values()
                    .any(|credential| matches!(credential, ProviderCredential::RuntimeRef(_)))
                {
                    return Err(SettingsError::InvalidField {
                        field: "credentials",
                        reason: "dynamic_login requires a runtime_ref credential".into(),
                    });
                }
            }
            Some(ProviderAuthSettings::ApiKey { .. }) | None => {
                if !self.credentials.values().any(|credential| {
                    matches!(
                        credential,
                        ProviderCredential::InlineSecret(_) | ProviderCredential::SecretRef(_)
                    )
                }) {
                    return Err(SettingsError::InvalidField {
                        field: "credentials",
                        reason: "api_key authentication requires an inline_secret or secret_ref credential"
                            .into(),
                    });
                }
            }
        }
        Ok(())
    }
}

fn validate_nonempty(field: &'static str, value: &str) -> Result<(), SettingsError> {
    if value.trim().is_empty() {
        return Err(SettingsError::InvalidField {
            field,
            reason: "must not be empty".into(),
        });
    }
    Ok(())
}

fn validate_protocol_adapters(
    provider_profile_id: &str,
    protocol_adapters: &[ProviderProtocolAdapter],
) -> Result<(), SettingsError> {
    let custom = provider_profile_id == crate::provider::CUSTOM_PROVIDER_PROFILE_ID;
    if custom && protocol_adapters.is_empty() {
        return Err(SettingsError::InvalidField {
            field: "protocol_adapters",
            reason: "custom providers require at least one protocol client".into(),
        });
    }
    if !custom && !protocol_adapters.is_empty() {
        return Err(SettingsError::InvalidField {
            field: "protocol_adapters",
            reason: "only custom providers list their protocol clients".into(),
        });
    }
    let mut ids = BTreeSet::new();
    for client in protocol_adapters {
        validate_id("protocol_adapters", &client.id)?;
        if !ids.insert(client.id.as_str()) {
            return Err(SettingsError::InvalidField {
                field: "protocol_adapters",
                reason: format!("protocol client `{}` is listed twice", client.id),
            });
        }
        if let Some(template) = &client.base_url {
            crate::protocol::validate_client_base_url_template(template).map_err(|error| {
                SettingsError::InvalidField {
                    field: "protocol_adapters",
                    reason: error.to_string(),
                }
            })?;
        }
        if let Some(credential) = &client.credential {
            let named = credential.kind == ProviderCredentialKind::NamedHeader;
            if named != credential.header_name.as_deref().is_some_and(|name| !name.trim().is_empty()) {
                return Err(SettingsError::InvalidField {
                    field: "protocol_adapters",
                    reason: "a header name is required for, and only valid for, named_header credentials"
                        .into(),
                });
            }
        }
    }
    Ok(())
}

fn validate_optional_nonempty(
    field: &'static str,
    value: Option<&str>,
) -> Result<(), SettingsError> {
    if let Some(value) = value {
        validate_nonempty(field, value)?;
    }
    Ok(())
}

fn validate_id(field: &'static str, value: &str) -> Result<(), SettingsError> {
    validate_nonempty(field, value)?;
    if value.contains('@') || value.chars().any(char::is_whitespace) {
        return Err(SettingsError::InvalidField {
            field,
            reason: "must not contain `@` or whitespace".into(),
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum MetadataSource {
    Builtin,
    Local,
    SystemConfig,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MetadataFile {
    pub source: MetadataSource,
    pub kind: CatalogKind,
    pub catalog_id: String,
    pub contents: Vec<u8>,
}

fn parse_metadata(contents: &str) -> Result<Vec<MetadataFile>, SettingsError> {
    let document: SystemConfigMetadataDocument = serde_json::from_str(contents)?;
    if document.schema_version != SYSTEM_CONFIG_METADATA_SCHEMA_VERSION {
        return Err(SettingsError::UnsupportedMetadataSchema(
            document.schema_version,
        ));
    }
    document.into_files()
}

pub(crate) fn validate_persisted(key: &str, contents: &str) -> Result<(), SettingsError> {
    if key == SYSTEM_CONFIG_METADATA_KEY {
        parse_metadata(contents).map(drop)
    } else {
        SettingsDocument::parse(0, contents).map(drop)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SystemConfigMetadataDocument {
    pub schema_version: u32,
    #[serde(default)]
    pub model_drivers: Vec<Value>,
    #[serde(default)]
    pub provider_rules: Vec<Value>,
    #[serde(default)]
    pub provider_pricing: Vec<Value>,
    #[serde(default)]
    pub known_providers: Vec<Value>,
    #[serde(default)]
    pub logical_trees: Vec<Value>,
}

impl SystemConfigMetadataDocument {
    fn into_files(self) -> Result<Vec<MetadataFile>, SettingsError> {
        let mut files = Vec::new();
        for (kind, documents) in [
            (CatalogKind::ModelDriver, self.model_drivers),
            (CatalogKind::ProviderRules, self.provider_rules),
            (CatalogKind::ProviderPricing, self.provider_pricing),
            (CatalogKind::KnownProvider, self.known_providers),
            (CatalogKind::LogicalTree, self.logical_trees),
        ] {
            for document in documents {
                files.push(MetadataFile::parse(
                    MetadataSource::SystemConfig,
                    kind,
                    serde_json::to_vec(&document)?,
                )?);
            }
        }
        Ok(files)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DiskMetadataDocument {
    relative_path: String,
    kind: CatalogKind,
    contents: Vec<u8>,
}

#[cfg(test)]
pub(crate) fn load_builtin_metadata() -> Result<Vec<MetadataFile>, SettingsError> {
    let mut identities = BTreeSet::new();
    let mut files = Vec::with_capacity(BUILTIN_METADATA_DOCUMENTS.len());
    for (kind, _, contents) in BUILTIN_METADATA_DOCUMENTS {
        let file = MetadataFile::parse(MetadataSource::Builtin, *kind, contents.to_vec())?;
        let identity = file.identity();
        if !identities.insert(identity.clone()) {
            return Err(SettingsError::DuplicateMetadataFile {
                metadata_source: MetadataSource::Builtin,
                kind: identity.0,
                catalog_id: identity.1,
            });
        }
        files.push(file);
    }
    Ok(files)
}

fn read_metadata_directory(
    root: &Path,
    require_all_directories: bool,
) -> Result<Vec<DiskMetadataDocument>, SettingsError> {
    let mut documents = Vec::new();
    for (directory, kind) in [
        ("models", CatalogKind::ModelDriver),
        ("providers", CatalogKind::ProviderRules),
        ("pricing", CatalogKind::ProviderPricing),
        ("known-providers", CatalogKind::KnownProvider),
        ("logical-tree", CatalogKind::LogicalTree),
    ] {
        let path = root.join(directory);
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound && !require_all_directories =>
            {
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SettingsError::InvalidMetadataPath {
                    path,
                    reason: "required metadata directory is missing".to_string(),
                });
            }
            Err(error) => return Err(SettingsError::MetadataIo(error)),
        };
        for entry in entries {
            let entry = entry.map_err(SettingsError::MetadataIo)?;
            let file_type = entry.file_type().map_err(SettingsError::MetadataIo)?;
            let file_name = entry.file_name();
            let file_name =
                file_name
                    .to_str()
                    .ok_or_else(|| SettingsError::InvalidMetadataPath {
                        path: entry.path(),
                        reason: "filename is not valid UTF-8".to_string(),
                    })?;
            if file_name.starts_with('.') {
                continue;
            }
            if !file_type.is_file()
                || Path::new(file_name)
                    .extension()
                    .and_then(|value| value.to_str())
                    != Some("json")
            {
                return Err(SettingsError::InvalidMetadataPath {
                    path: entry.path(),
                    reason: "only direct .json files are allowed".to_string(),
                });
            }
            documents.push(DiskMetadataDocument {
                relative_path: format!("{directory}/{file_name}"),
                kind,
                contents: std::fs::read(entry.path()).map_err(SettingsError::MetadataIo)?,
            });
        }
    }
    documents.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    Ok(documents)
}

fn parse_disk_metadata(
    documents: Vec<DiskMetadataDocument>,
    source: MetadataSource,
) -> Result<Vec<MetadataFile>, SettingsError> {
    let mut identities = BTreeSet::new();
    documents
        .into_iter()
        .map(|document| {
            let file = MetadataFile::parse(source, document.kind, document.contents)?;
            if !identities.insert(file.identity()) {
                return Err(SettingsError::DuplicateMetadataFile {
                    metadata_source: source,
                    kind: file.kind,
                    catalog_id: file.catalog_id,
                });
            }
            Ok(file)
        })
        .collect()
}

fn metadata_content_revision(documents: &[DiskMetadataDocument]) -> String {
    let mut digest = Sha256::new();
    for document in documents {
        digest.update((document.relative_path.len() as u64).to_be_bytes());
        digest.update(document.relative_path.as_bytes());
        digest.update((document.contents.len() as u64).to_be_bytes());
        digest.update(&document.contents);
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl MetadataFile {
    pub(crate) fn parse(
        source: MetadataSource,
        kind: CatalogKind,
        contents: impl Into<Vec<u8>>,
    ) -> Result<Self, SettingsError> {
        let contents = contents.into();
        let catalog_id = match kind {
            CatalogKind::ModelDriver => {
                serde_json::from_slice::<ModelDriverCatalog>(&contents)?.model_driver_id
            }
            CatalogKind::ProviderRules => {
                serde_json::from_slice::<ProviderRulesCatalog>(&contents)?.provider_profile_id
            }
            CatalogKind::ProviderPricing => {
                serde_json::from_slice::<ProviderPricingCatalog>(&contents)?.provider_profile_id
            }
            CatalogKind::KnownProvider => {
                serde_json::from_slice::<KnownProviderCatalog>(&contents)?.catalog_id
            }
            CatalogKind::LogicalTree => {
                serde_json::from_slice::<LogicalTreeCatalog>(&contents)?.catalog_id
            }
        };
        validate_id("catalog_id", &catalog_id)?;
        Ok(Self {
            source,
            kind,
            catalog_id,
            contents,
        })
    }

    fn identity(&self) -> (CatalogKind, String) {
        (self.kind, self.catalog_id.clone())
    }

    #[cfg(test)]
    fn into_current_file(self) -> CurrentCatalogFile {
        CurrentCatalogFile {
            kind: self.kind,
            contents: self.contents,
        }
    }
}

/// Whole-file selection by fixed priority, for tests that assemble a
/// catalog from preinstalled files and local overrides without a feed.
#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct MetadataSources {
    pub builtin: Vec<MetadataFile>,
    pub local: Vec<MetadataFile>,
    pub system_config: Vec<MetadataFile>,
}

#[cfg(test)]
impl MetadataSources {
    pub(crate) fn resolve(self) -> Result<Vec<CurrentCatalogFile>, SettingsError> {
        let mut selected = BTreeMap::new();
        for (source, files) in [
            (MetadataSource::Builtin, self.builtin),
            (MetadataSource::Local, self.local),
            (MetadataSource::SystemConfig, self.system_config),
        ] {
            let mut identities = BTreeSet::new();
            for file in files {
                let identity = file.identity();
                if !identities.insert(identity.clone()) {
                    return Err(SettingsError::DuplicateMetadataFile {
                        metadata_source: source,
                        kind: identity.0,
                        catalog_id: identity.1,
                    });
                }
                selected.insert(identity, file);
            }
        }
        Ok(selected
            .into_values()
            .map(MetadataFile::into_current_file)
            .collect())
    }

    pub(crate) fn build_snapshot(
        self,
        target_seq: u64,
        options: &CatalogBuildOptions,
    ) -> Result<Arc<CatalogSnapshot>, SettingsError> {
        Ok(Arc::new(CatalogSnapshot::from_current_files(
            target_seq,
            self.resolve()?,
            options,
        )?))
    }
}

/// The metadata the runtime converges to.
#[async_trait]
pub(crate) trait RuntimeInputs: Send + Sync {
    /// The effective catalog; its target revision is the feed `generation`.
    async fn load_catalog(&self) -> Result<Arc<CatalogSnapshot>, SettingsError>;

    /// Re-reads the local directory and system-config overrides.
    async fn reload_local(&self) -> Result<(), SettingsError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn provider(name: &str) -> Value {
        json!({
            "provider_instance_name": name,
            "provider_type": "cloud_api",
            "provider_profile_id": "openai",
            "base_url": "https://api.example/v1",
            "credentials": {
                "api_token": {"inline_secret": "opaque"}
            }
        })
    }

    fn parse_payload(revision: u64, payload: Value) -> Result<SettingsDocument, SettingsError> {
        let stored = serde_json::to_string(&buckyos_api::StoredAiccSettings::V1(payload)).unwrap();
        SettingsDocument::parse(revision, &stored)
    }

    #[test]
    fn requires_the_persisted_schema() {
        for raw in [
            r#"{"providers":[]}"#,
            r#"{"schema":"buckyos.aicc.settings.v2","providers":[]}"#,
        ] {
            assert!(SettingsDocument::parse(1, raw).is_err());
        }
    }

    #[test]
    fn parses_only_unified_provider_array() {
        let document = parse_payload(
            12,
            json!({"providers": [provider("primary")], "routing": {}}),
        )
        .unwrap();
        assert_eq!(document.revision, 12);
        assert_eq!(
            document.settings.providers[0].provider_instance_name,
            "primary"
        );
        assert!(document.settings.providers[0].enabled);

        assert!(parse_payload(1, json!({"openai": {"instances": []}})).is_err());
        for legacy_field in [
            "provider_driver",
            "endpoint",
            "instance_id",
            "api_key",
            "protocol_family_id",
            "protocol_adapter_id",
        ] {
            let mut legacy_provider = provider("legacy");
            legacy_provider[legacy_field] = json!("old-value");
            let legacy = json!({"providers": [legacy_provider]});
            assert!(parse_payload(1, legacy).is_err());
        }
    }

    #[test]
    fn rejects_duplicate_names_invalid_urls_and_bad_credentials() {
        let duplicate = json!({"providers": [provider("same"), provider("same")]});
        assert!(matches!(
            parse_payload(1, duplicate),
            Err(SettingsError::DuplicateProvider(name)) if name == "same"
        ));

        let mut invalid = provider("invalid");
        invalid["base_url"] = json!("file:///tmp/models");
        assert!(parse_payload(1, json!({"providers": [invalid]})).is_err());

        let mut empty = provider("empty");
        empty["credentials"] = json!({});
        assert!(parse_payload(1, json!({"providers": [empty.clone()]})).is_ok());
        empty["auth"] = json!({"mode": "api_key", "credential_ref": "secret://x"});
        assert!(parse_payload(1, json!({"providers": [empty]})).is_err());

        let mut plaintext = provider("plaintext");
        plaintext["credentials"] = json!({"api_key": "not-allowed"});
        assert!(parse_payload(1, json!({"providers": [plaintext]})).is_err());

        let mut legacy_locked = provider("legacy-locked");
        legacy_locked["credentials"] = json!({"api_token": {"locked": "not-allowed"}});
        assert!(parse_payload(1, json!({"providers": [legacy_locked]})).is_err());

        let mut dynamic = provider("dynamic");
        dynamic["credentials"] = json!({"device_token": {"runtime_ref": "runtime://device-jwt"}});
        dynamic["auth"] = json!({
            "mode": "dynamic_login",
            "login_profile": "device_jwt",
            "login_endpoint": "https://sn.example/kapi/ai"
        });
        assert!(parse_payload(1, json!({"providers": [dynamic.clone()]})).is_ok());

        dynamic["credentials"] = json!({"api_token": {"inline_secret": "wrong-source"}});
        assert!(parse_payload(1, json!({"providers": [dynamic]})).is_err());

        let mut static_with_runtime_ref = provider("static-runtime");
        static_with_runtime_ref["credentials"] =
            json!({"device_token": {"runtime_ref": "runtime://device-jwt"}});
        assert!(parse_payload(1, json!({"providers": [static_with_runtime_ref]})).is_err());
    }

    #[test]
    fn only_custom_providers_list_valid_protocol_clients() {
        let parse = |profile: &str, clients: Value| {
            let mut value = provider("p");
            value["provider_profile_id"] = json!(profile);
            value["protocol_adapters"] = clients;
            parse_payload(1, json!({"providers": [value]}))
        };
        let parsed = parse(
            "custom",
            json!([
                {"id": "openai-responses"},
                {"id": "claude-messages", "base_url": "{origin}",
                 "credential": {"kind": "named_header", "header_name": "x-api-key"}}
            ]),
        )
        .unwrap();
        let clients = &parsed.settings.providers[0].protocol_adapters;
        assert_eq!(clients[0].id, "openai-responses");
        assert_eq!(clients[1].base_url.as_deref(), Some("{origin}"));
        assert!(parse("custom", json!([])).is_err());
        assert!(parse("openai", json!([{"id": "openai-responses"}])).is_err());
        assert!(parse("custom", json!([{"id": "a"}, {"id": "a"}])).is_err());
        assert!(parse("custom", json!([{"id": "a", "base_url": "/v1"}])).is_err());
        assert!(parse("custom", json!([{"id": "a", "credential": {"kind": "named_header"}}])).is_err());
        assert!(parse(
            "custom",
            json!([{"id": "a", "credential": {"kind": "bearer", "header_name": "x"}}])
        )
        .is_err());
        assert!(parse("custom", json!([{"id": "a", "family": "openai"}])).is_err());
    }

    #[test]
    fn public_named_object_base_url_is_explicit_and_https_only() {
        let parsed = parse_payload(
            1,
            json!({
                "providers": [],
                "public_named_object_base_url": "https://zone.example/ndn"
            }),
        )
        .unwrap();
        assert_eq!(
            parsed.settings.public_named_object_base_url.as_deref(),
            Some("https://zone.example/ndn")
        );
        for invalid in [
            "http://zone.example/ndn",
            "https://user@zone.example/ndn",
            "https://zone.example/ndn?token=secret",
        ] {
            assert!(parse_payload(
                1,
                json!({
                    "providers": [],
                    "public_named_object_base_url": invalid
                }),
            )
            .is_err());
        }
    }

    #[test]
    fn settings_debug_redacts_credentials_and_private_auth() {
        let secret = "must-not-appear";
        let mut value = provider("primary");
        value["workspace"] = json!("engineering");
        value["credentials"] = json!({"api_token": {"inline_secret": secret}});
        value["auth"] = json!({"mode": "api_key", "credential_ref": secret});
        let document = parse_payload(1, json!({"providers": [value]})).unwrap();
        let debug = format!("{document:?}");
        assert!(!debug.contains(secret));
        assert!(debug.contains("engineering"));

        let mut unsafe_url = provider("unsafe-url");
        unsafe_url["base_url"] = json!("https://token@example.test/v1?api_key=secret");
        assert!(parse_payload(1, json!({"providers": [unsafe_url]})).is_err());
    }

    #[test]
    fn provider_settings_workspace_round_trips_and_rejects_empty_values() {
        let mut value = provider("primary");
        value["region"] = json!("us-west");
        value["workspace"] = json!("engineering");
        value["account"] = json!("production");
        let document = parse_payload(7, json!({"providers": [value]})).unwrap();
        assert_eq!(
            document.settings.providers[0].workspace.as_deref(),
            Some("engineering")
        );

        let serialized = serde_json::to_string(&buckyos_api::StoredAiccSettings::V1(
            document.settings.as_ref(),
        ))
        .unwrap();
        let round_tripped = SettingsDocument::parse(7, &serialized).unwrap();
        assert_eq!(round_tripped, document);

        let mut invalid = provider("invalid");
        invalid["workspace"] = json!("  ");
        assert!(matches!(
            parse_payload(1, json!({"providers": [invalid]})),
            Err(SettingsError::InvalidField {
                field: "workspace",
                ..
            })
        ));
    }

    fn model_driver_document(id: &str, revision: u64) -> Value {
        json!({
            "format": "buckyos.aicc.model-driver-catalog",
            "schema_version": 2,
            "schema_revision": 0,
            "model_driver_id": id,
            "required_features": [],
            "models": [],
            "patterns": [],
            "defaults": {"parameter_scale": format!("r{revision}")},
            "specs": []
        })
    }

    #[tokio::test]
    async fn local_metadata_loader_enumerates_three_fixed_directories() {
        let temp = tempfile::tempdir().unwrap();
        let local_root = temp.path().join(LOCAL_METADATA_RELATIVE_DIR);
        tokio::fs::create_dir_all(local_root.join("models"))
            .await
            .unwrap();
        tokio::fs::create_dir_all(local_root.join("providers"))
            .await
            .unwrap();
        tokio::fs::create_dir_all(local_root.join("known-providers"))
            .await
            .unwrap();
        tokio::fs::write(
            local_root.join("models/vendor.json"),
            serde_json::to_vec(&model_driver_document("vendor", 1)).unwrap(),
        )
        .await
        .unwrap();
        tokio::fs::write(
            local_root.join("providers/vendor.json"),
            serde_json::to_vec(&json!({
                "format": "buckyos.aicc.provider-rules-catalog",
                "schema_version": 1,
                "schema_revision": 0,
                "provider_profile_id": "vendor",
                "models": [],
                "patterns": [],
                "variants": []
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        tokio::fs::write(
            local_root.join("known-providers/vendor.json"),
            serde_json::to_vec(&json!({
                "format": "buckyos.aicc.known-provider-catalog",
                "schema_version": 1,
                "schema_revision": 0,
                "catalog_id": "vendor",
                "providers": []
            }))
            .unwrap(),
        )
        .await
        .unwrap();

        use config_feed::LocalLayer;
        let loader = LocalDirectoryLayer::new(temp.path());
        let (first_revision, files) = loader.load().await.unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(
            files
                .iter()
                .map(|file| file.header.kind.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["model_driver", "provider_rules", "known_provider"])
        );

        tokio::fs::write(
            local_root.join("models/vendor.json"),
            serde_json::to_vec(&model_driver_document("vendor", 2)).unwrap(),
        )
        .await
        .unwrap();
        let (second_revision, _) = loader.load().await.unwrap();
        assert_ne!(first_revision, second_revision);

        validate_local_metadata_dir(&local_root).unwrap();
        validate_local_metadata_dir(&temp.path().join("absent")).unwrap();
        tokio::fs::write(
            local_root.join("providers/vendor.json"),
            br#"{"schema_version":1}"#,
        )
        .await
        .unwrap();
        assert!(loader.load().await.is_err());
        assert!(validate_local_metadata_dir(&local_root).is_err());
    }

    #[test]
    fn builtin_metadata_loader_reads_and_validates_embedded_catalogs() {
        let files = load_builtin_metadata().unwrap();
        assert_eq!(files.len(), BUILTIN_METADATA_DOCUMENTS.len());
        let source_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("driver_metadata");
        let mut source_documents = BTreeSet::new();
        for (directory, kind) in [
            ("models", CatalogKind::ModelDriver),
            ("providers", CatalogKind::ProviderRules),
            ("known-providers", CatalogKind::KnownProvider),
            ("logical-tree", CatalogKind::LogicalTree),
        ] {
            for entry in std::fs::read_dir(source_root.join(directory)).unwrap() {
                let path = entry.unwrap().path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    source_documents.insert((kind, std::fs::read(path).unwrap()));
                }
            }
        }
        assert_eq!(
            files
                .iter()
                .map(|file| (file.kind, file.contents.clone()))
                .collect::<BTreeSet<_>>(),
            source_documents
        );
        assert!(files
            .iter()
            .all(|file| file.source == MetadataSource::Builtin));
        assert_eq!(
            files.iter().map(|file| file.kind).collect::<BTreeSet<_>>(),
            BTreeSet::from([
                CatalogKind::ModelDriver,
                CatalogKind::ProviderRules,
                CatalogKind::KnownProvider,
                CatalogKind::LogicalTree,
            ])
        );
        let catalog = MetadataSources {
            builtin: files,
            ..Default::default()
        }
        .build_snapshot(
            BUILTIN_CATALOG_REVISION_SEQ,
            &CatalogBuildOptions::default(),
        )
        .unwrap();
        assert!(catalog.model_driver("openai").is_some());
        assert!(catalog.provider_rules("openai").is_some());
        assert!(catalog.known_provider("openai").is_some());
        assert!(catalog.logical_tasks().is_some_and(|tasks| !tasks.is_empty()));
    }

    #[tokio::test]
    async fn local_metadata_loader_rejects_non_document_entries() {
        let temp = tempfile::tempdir().unwrap();
        let local_root = temp.path().join(LOCAL_METADATA_RELATIVE_DIR).join("models");
        tokio::fs::create_dir_all(local_root.join("nested"))
            .await
            .unwrap();
        use config_feed::LocalLayer;
        let error = LocalDirectoryLayer::new(temp.path()).load().await.unwrap_err();
        assert!(error.contains("invalid metadata path"), "{error}");
        let error = validate_local_metadata_dir(local_root.parent().unwrap()).unwrap_err();
        assert!(error.contains("invalid metadata path"), "{error}");
    }

    #[test]
    fn system_config_metadata_document_enumerates_all_catalog_kinds() {
        let document: SystemConfigMetadataDocument = serde_json::from_value(json!({
            "schema_version": 1,
            "model_drivers": [model_driver_document("vendor", 1)],
            "provider_rules": [{
                "format": "buckyos.aicc.provider-rules-catalog",
                "schema_version": 1,
                "schema_revision": 0,
                "provider_profile_id": "vendor",
                "models": [],
                "patterns": [],
                "variants": []
            }],
            "known_providers": [{
                "format": "buckyos.aicc.known-provider-catalog",
                "schema_version": 1,
                "schema_revision": 0,
                "catalog_id": "vendor",
                "providers": []
            }]
        }))
        .unwrap();
        let files = document.into_files().unwrap();
        assert_eq!(files.len(), 3);
        assert!(files
            .iter()
            .all(|file| file.source == MetadataSource::SystemConfig));
    }

    fn model_driver(source: MetadataSource, id: &str, revision: u64, marker: &str) -> MetadataFile {
        MetadataFile::parse(
            source,
            CatalogKind::ModelDriver,
            serde_json::to_vec(&json!({
                "format": "buckyos.aicc.model-driver-catalog",
                "schema_version": 2,
                "schema_revision": 0,
                "model_driver_id": id,
                "required_features": [],
                "models": [],
                "patterns": [],
                "defaults": {"parameter_scale": marker},
                "specs": []
            }))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn metadata_resolution_selects_whole_file_by_identity_and_priority() {
        let sources = MetadataSources {
            builtin: vec![
                model_driver(MetadataSource::Builtin, "openai", 1, "builtin"),
                model_driver(MetadataSource::Builtin, "claude", 1, "builtin"),
            ],
            local: vec![model_driver(MetadataSource::Local, "openai", 3, "local")],
            system_config: vec![model_driver(
                MetadataSource::SystemConfig,
                "openai",
                4,
                "system-config",
            )],
        };
        let snapshot = sources
            .build_snapshot(4, &CatalogBuildOptions::default())
            .unwrap();
        assert_eq!(
            snapshot
                .model_driver("openai")
                .unwrap()
                .defaults
                .parameter_scale
                .as_deref(),
            Some("system-config")
        );
        assert!(snapshot.model_driver("claude").is_some());
    }

    #[test]
    fn duplicate_identity_inside_one_source_is_rejected() {
        let sources = MetadataSources {
            builtin: vec![
                model_driver(MetadataSource::Builtin, "openai", 1, "one"),
                model_driver(MetadataSource::Builtin, "openai", 1, "two"),
            ],
            ..MetadataSources::default()
        };
        assert!(matches!(
            sources.resolve(),
            Err(SettingsError::DuplicateMetadataFile { catalog_id, .. }) if catalog_id == "openai"
        ));
    }
}
