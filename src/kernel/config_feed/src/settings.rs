use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::{invalid, FeedError, Result};
use crate::item::validate_name;
use crate::trust::{default_publishers, PublisherTrust, TrustTable};

pub const PUBLISHER_TRUST_KEY: &str = "system/publisher_trust";
pub const SOURCES_KEY: &str = "system/config_feed/sources";
pub const LOCAL_TEST_RELATIVE_PATH: &str = "etc/config_feed/local.json";

pub const DEFAULT_CHANNEL: &str = "stable";
pub const DEFAULT_INTERVAL_SECS: u64 = 6 * 3600;
pub const MIN_INTERVAL_SECS: u64 = 60;
pub const MAX_INTERVAL_SECS: u64 = 30 * 86400;

/// Built-in subscription addresses. The buckyos.org `cyfs-dir` address goes
/// here once it is deployed.
const DEFAULT_SOURCE_URLS: &[&str] = &[];

fn default_true() -> bool {
    true
}

fn default_interval() -> u64 {
    DEFAULT_INTERVAL_SECS
}

fn default_channel() -> String {
    DEFAULT_CHANNEL.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    #[serde(default = "default_channel")]
    pub channel: String,
}

impl SourceConfig {
    pub fn new(url: &str) -> Self {
        Self {
            url: url.trim_end_matches('/').to_string(),
            enabled: true,
            interval_secs: DEFAULT_INTERVAL_SECS,
            channel: DEFAULT_CHANNEL.to_string(),
        }
    }

    /// Validates and returns the entry with its URL normalized (no trailing `/`).
    pub fn normalized(&self) -> Result<SourceConfig> {
        let url = normalize_source_url(&self.url)?;
        validate_name("channel", &self.channel)?;
        if !(MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&self.interval_secs) {
            return Err(invalid(format!(
                "{url}: interval_secs must be within {MIN_INTERVAL_SECS}..={MAX_INTERVAL_SECS}"
            )));
        }
        Ok(SourceConfig {
            url,
            ..self.clone()
        })
    }
}

/// http(s) only, no credentials, query or fragment; the trailing `/` is dropped.
pub fn normalize_source_url(raw: &str) -> Result<String> {
    let parsed = reqwest::Url::parse(raw.trim())
        .map_err(|e| invalid(format!("source url `{raw}` is invalid: {e}")))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(invalid(format!("source url `{raw}` must be http or https")));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(invalid(format!(
            "source url `{raw}` must not carry credentials"
        )));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(invalid(format!(
            "source url `{raw}` must not have a query or fragment"
        )));
    }
    if parsed.host_str().is_none_or(|h| h.is_empty()) {
        return Err(invalid(format!("source url `{raw}` has no host")));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

pub fn default_sources() -> Vec<SourceConfig> {
    DEFAULT_SOURCE_URLS
        .iter()
        .map(|url| SourceConfig::new(url))
        .collect()
}

pub fn default_local_test_file(buckyos_root: &Path) -> PathBuf {
    buckyos_root.join(LOCAL_TEST_RELATIVE_PATH)
}

/// Read access to Zone system-config; `Ok(None)` means the key is missing.
#[async_trait]
pub trait SystemSettingsSource: Send + Sync {
    async fn get(&self, key: &str) -> std::result::Result<Option<String>, String>;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct TrustDocument {
    pub publishers: Vec<PublisherTrust>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SourcesDocument {
    pub sources: Vec<SourceConfig>,
}

/// `etc/config_feed/local.json`: node-local overrides for testing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct LocalTestDocument {
    #[serde(default)]
    pub publishers: Vec<PublisherTrust>,
    #[serde(default)]
    pub sources: Vec<SourceConfig>,
}

fn validate_publishers(publishers: &[PublisherTrust]) -> Result<()> {
    let mut dids = BTreeSet::new();
    let mut kids = BTreeSet::new();
    for entry in publishers {
        entry.validate()?;
        if !dids.insert(entry.did.as_str()) {
            return Err(invalid(format!("duplicate publisher `{}`", entry.did)));
        }
        for key in &entry.keys {
            if !kids.insert(key.kid.as_str()) {
                return Err(invalid(format!("kid `{}` is used more than once", key.kid)));
            }
        }
    }
    Ok(())
}

fn normalize_sources(sources: &[SourceConfig]) -> Result<Vec<SourceConfig>> {
    let mut urls = BTreeSet::new();
    let mut out = Vec::with_capacity(sources.len());
    for source in sources {
        let source = source.normalized()?;
        if !urls.insert(source.url.clone()) {
            return Err(invalid(format!("duplicate source `{}`", source.url)));
        }
        out.push(source);
    }
    Ok(out)
}

pub fn parse_trust_document(text: &str) -> Result<TrustDocument> {
    let doc: TrustDocument = serde_json::from_str(text)
        .map_err(|e| invalid(format!("publisher trust document: {e}")))?;
    validate_publishers(&doc.publishers)?;
    Ok(doc)
}

pub fn parse_sources_document(text: &str) -> Result<SourcesDocument> {
    let doc: SourcesDocument =
        serde_json::from_str(text).map_err(|e| invalid(format!("sources document: {e}")))?;
    Ok(SourcesDocument {
        sources: normalize_sources(&doc.sources)?,
    })
}

pub fn parse_local_test_document(text: &str) -> Result<LocalTestDocument> {
    let doc: LocalTestDocument =
        serde_json::from_str(text).map_err(|e| invalid(format!("local test document: {e}")))?;
    validate_publishers(&doc.publishers)?;
    Ok(LocalTestDocument {
        publishers: doc.publishers,
        sources: normalize_sources(&doc.sources)?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingOrigin {
    Default,
    System,
    LocalTest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectivePublisher {
    pub entry: PublisherTrust,
    pub origin: SettingOrigin,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectiveSource {
    pub config: SourceConfig,
    pub origin: SettingOrigin,
}

/// Defaults, then system-config, then the node-local test file; each layer
/// replaces whole entries by `did` / `url`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EffectiveSettings {
    pub publishers: Vec<EffectivePublisher>,
    pub sources: Vec<EffectiveSource>,
}

impl EffectiveSettings {
    pub fn compose(
        default_publishers: Vec<PublisherTrust>,
        default_sources: Vec<SourceConfig>,
        system_trust: Option<&TrustDocument>,
        system_sources: Option<&SourcesDocument>,
        local_test: Option<&LocalTestDocument>,
    ) -> Self {
        let mut publishers: Vec<EffectivePublisher> = default_publishers
            .into_iter()
            .map(|entry| EffectivePublisher {
                entry,
                origin: SettingOrigin::Default,
            })
            .collect();
        let mut sources: Vec<EffectiveSource> = default_sources
            .into_iter()
            .map(|config| EffectiveSource {
                config,
                origin: SettingOrigin::Default,
            })
            .collect();

        let mut apply_publishers = |list: &[PublisherTrust], origin: SettingOrigin| {
            for entry in list {
                let replacement = EffectivePublisher {
                    entry: entry.clone(),
                    origin,
                };
                match publishers.iter_mut().find(|p| p.entry.did == entry.did) {
                    Some(slot) => *slot = replacement,
                    None => publishers.push(replacement),
                }
            }
        };
        if let Some(doc) = system_trust {
            apply_publishers(&doc.publishers, SettingOrigin::System);
        }
        if let Some(doc) = local_test {
            apply_publishers(&doc.publishers, SettingOrigin::LocalTest);
        }

        let mut apply_sources = |list: &[SourceConfig], origin: SettingOrigin| {
            for config in list {
                let replacement = EffectiveSource {
                    config: config.clone(),
                    origin,
                };
                match sources.iter_mut().find(|s| s.config.url == config.url) {
                    Some(slot) => *slot = replacement,
                    None => sources.push(replacement),
                }
            }
        };
        if let Some(doc) = system_sources {
            apply_sources(&doc.sources, SettingOrigin::System);
        }
        if let Some(doc) = local_test {
            apply_sources(&doc.sources, SettingOrigin::LocalTest);
        }

        EffectiveSettings {
            publishers,
            sources,
        }
    }

    pub fn defaults() -> Self {
        Self::compose(default_publishers(), default_sources(), None, None, None)
    }

    pub fn trust_table(&self) -> TrustTable {
        TrustTable::new(self.publishers.iter().map(|p| p.entry.clone()))
    }

    pub fn publisher_origin(&self, did: &str) -> Option<SettingOrigin> {
        self.publishers
            .iter()
            .find(|p| p.entry.did == did)
            .map(|p| p.origin)
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty())
}

/// Reads both system-config documents and the local test file. Any failure
/// (unreachable, unparsable, invalid) is returned as `FeedError::Settings`.
pub async fn read_settings(
    system: &dyn SystemSettingsSource,
    local_test_file: Option<&Path>,
) -> Result<EffectiveSettings> {
    let settings_err = |e: String| FeedError::Settings(e);
    let trust_text = system
        .get(PUBLISHER_TRUST_KEY)
        .await
        .map_err(|e| settings_err(format!("read {PUBLISHER_TRUST_KEY}: {e}")))?;
    let sources_text = system
        .get(SOURCES_KEY)
        .await
        .map_err(|e| settings_err(format!("read {SOURCES_KEY}: {e}")))?;
    let system_trust = non_empty(trust_text)
        .map(|t| parse_trust_document(&t))
        .transpose()
        .map_err(|e| settings_err(format!("{PUBLISHER_TRUST_KEY}: {e}")))?;
    let system_sources = non_empty(sources_text)
        .map(|t| parse_sources_document(&t))
        .transpose()
        .map_err(|e| settings_err(format!("{SOURCES_KEY}: {e}")))?;
    let local_test = match local_test_file {
        None => None,
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => Some(
                parse_local_test_document(&text)
                    .map_err(|e| settings_err(format!("{}: {e}", path.display())))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(settings_err(format!("read {}: {e}", path.display()))),
        },
    };
    Ok(EffectiveSettings::compose(
        default_publishers(),
        default_sources(),
        system_trust.as_ref(),
        system_sources.as_ref(),
        local_test.as_ref(),
    ))
}
