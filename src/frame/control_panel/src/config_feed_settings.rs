//! Configuration subscription settings (design/arch/config_feed.md §2–§3): the
//! publisher trust table at `system/publisher_trust` and the source list at
//! `system/config_feed/sources`, shared by every service that uses
//! `config_feed`. Both are whole documents whose entries replace the defaults
//! by `did` / `url`; the node-local test file `etc/config_feed/local.json` is
//! shown on top when this node has one. Trust changes take effect at the next
//! pull (or `metadata_feed.check_now` in AICC), never on write.

use crate::agent_mgr::{AgentKv, ZoneKv};
use crate::user_mgr::{require_admin, require_control_panel_admin};
use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use buckyos_kit::KVAction;
use config_feed::{
    default_local_test_file, default_publishers, default_sources, parse_local_test_document,
    parse_sources_document, parse_trust_document, EffectiveSettings, LocalTestDocument,
    PublisherTrust, SettingOrigin, SourceConfig, SourcesDocument, TrustDocument,
    DEFAULT_CHANNEL, DEFAULT_INTERVAL_SECS, MAX_INTERVAL_SECS, MAX_PUBLISHER_TRUST,
    MIN_INTERVAL_SECS, PUBLISHER_TRUST_KEY, SOURCES_KEY,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The node-local test file as read on the node running Control Panel.
#[derive(Debug, Clone, Default)]
pub(crate) struct LocalTestRead {
    path: String,
    document: Option<LocalTestDocument>,
    error: Option<String>,
}

impl LocalTestRead {
    fn read(path: &Path) -> Self {
        let mut read = LocalTestRead {
            path: path.display().to_string(),
            ..Default::default()
        };
        match std::fs::read_to_string(path) {
            Ok(text) => match parse_local_test_document(&text) {
                Ok(document) => read.document = Some(document),
                Err(error) => read.error = Some(error.to_string()),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => read.error = Some(format!("read {}: {error}", path.display())),
        }
        read
    }

    fn this_node() -> Self {
        Self::read(&local_test_path())
    }

    fn value(&self) -> Value {
        json!({
            "path": self.path,
            "present": self.document.is_some(),
            "error": self.error,
        })
    }
}

fn local_test_path() -> PathBuf {
    default_local_test_file(&buckyos_kit::get_buckyos_root_dir())
}

/// A stored document with its system-config version; `None` when the key is missing.
struct Stored<T> {
    document: Option<T>,
    version: Option<u64>,
}

async fn load_stored<T>(
    kv: &dyn AgentKv,
    key: &str,
    parse: impl Fn(&str) -> config_feed::Result<T>,
) -> Result<Stored<T>, RPCErrors> {
    match kv.get(key).await? {
        Some((raw, version)) if !raw.trim().is_empty() => Ok(Stored {
            document: Some(parse(&raw).map_err(|error| {
                RPCErrors::ReasonError(format!("invalid `{key}`: {error}"))
            })?),
            version: Some(version),
        }),
        Some((_, version)) => Ok(Stored {
            document: None,
            version: Some(version),
        }),
        None => Ok(Stored {
            document: None,
            version: None,
        }),
    }
}

fn origin_name(origin: SettingOrigin) -> &'static str {
    match origin {
        SettingOrigin::Default => "default",
        SettingOrigin::System => "system",
        SettingOrigin::LocalTest => "local_test",
    }
}

fn publishers_value(stored: &Stored<TrustDocument>, local: &LocalTestRead) -> Value {
    let defaults = default_publishers();
    let effective = EffectiveSettings::compose(
        defaults.clone(),
        Vec::new(),
        stored.document.as_ref(),
        None,
        local.document.as_ref(),
    );
    let publishers: Vec<Value> = effective
        .publishers
        .iter()
        .map(|publisher| {
            json!({
                "did": publisher.entry.did,
                "keys": publisher.entry.keys,
                "trust": publisher.entry.trust,
                "origin": origin_name(publisher.origin),
                "is_default": defaults.iter().any(|d| d.did == publisher.entry.did),
            })
        })
        .collect();
    json!({
        "publishers": publishers,
        "stored": stored.document,
        "version": stored.version,
        "local_test": local.value(),
        "warnings": effective.trust_table().warnings(),
        "max_trust": MAX_PUBLISHER_TRUST,
    })
}

fn sources_value(stored: &Stored<SourcesDocument>, local: &LocalTestRead) -> Value {
    let defaults = default_sources();
    let effective = EffectiveSettings::compose(
        Vec::new(),
        defaults.clone(),
        None,
        stored.document.as_ref(),
        local.document.as_ref(),
    );
    let sources: Vec<Value> = effective
        .sources
        .iter()
        .map(|source| {
            json!({
                "url": source.config.url,
                "enabled": source.config.enabled,
                "interval_secs": source.config.interval_secs,
                "channel": source.config.channel,
                "origin": origin_name(source.origin),
                "is_default": defaults.iter().any(|d| d.url == source.config.url),
            })
        })
        .collect();
    json!({
        "sources": sources,
        "stored": stored.document,
        "version": stored.version,
        "local_test": local.value(),
        "limits": {
            "min_interval_secs": MIN_INTERVAL_SECS,
            "max_interval_secs": MAX_INTERVAL_SECS,
            "default_interval_secs": DEFAULT_INTERVAL_SECS,
            "default_channel": DEFAULT_CHANNEL,
        },
    })
}

/// `version` left out writes unconditionally; a number (or `null` for "the key
/// does not exist yet") is the version read by `get`, and a mismatch is refused.
fn version_field<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<u64>>, D::Error> {
    Option::<u64>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublishersSetRequest {
    publishers: Vec<PublisherTrust>,
    #[serde(default, deserialize_with = "version_field")]
    version: Option<Option<u64>>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourcesSetRequest {
    sources: Vec<SourceConfig>,
    #[serde(default, deserialize_with = "version_field")]
    version: Option<Option<u64>>,
}

pub(crate) const SETTINGS_CONFLICT: &str = "config_feed_settings_conflict";

/// Validates `raw` with the same parser the services use, then writes it.
async fn write_document(
    kv: &dyn AgentKv,
    key: &str,
    raw: String,
    expected: Option<Option<u64>>,
) -> Result<(), RPCErrors> {
    let current = kv.get(key).await?.map(|(_, version)| version);
    if let Some(expected) = expected {
        if expected != current {
            return Err(RPCErrors::ReasonError(format!(
                "{SETTINGS_CONFLICT}: `{key}` was changed by someone else; reload and try again"
            )));
        }
    }
    let action = match current {
        Some(_) => KVAction::Update(raw),
        None => KVAction::Create(raw),
    };
    kv.exec_tx(
        HashMap::from([(key.to_string(), action)]),
        current.map(|version| (key.to_string(), version)),
    )
    .await
}

pub(crate) async fn load_publishers(
    kv: &dyn AgentKv,
    local: &LocalTestRead,
) -> Result<Value, RPCErrors> {
    let stored = load_stored(kv, PUBLISHER_TRUST_KEY, parse_trust_document).await?;
    Ok(publishers_value(&stored, local))
}

pub(crate) async fn save_publishers(
    kv: &dyn AgentKv,
    request: PublishersSetRequest,
    local: &LocalTestRead,
) -> Result<Value, RPCErrors> {
    let raw = serde_json::to_string(&TrustDocument {
        publishers: request.publishers,
    })
    .map_err(|error| RPCErrors::ReasonError(format!("serialize publishers: {error}")))?;
    let document = parse_trust_document(&raw)
        .map_err(|error| RPCErrors::ParseRequestError(error.to_string()))?;
    let raw = serde_json::to_string(&document)
        .map_err(|error| RPCErrors::ReasonError(format!("serialize publishers: {error}")))?;
    write_document(kv, PUBLISHER_TRUST_KEY, raw, request.version).await?;
    load_publishers(kv, local).await
}

pub(crate) async fn load_sources(
    kv: &dyn AgentKv,
    local: &LocalTestRead,
) -> Result<Value, RPCErrors> {
    let stored = load_stored(kv, SOURCES_KEY, parse_sources_document).await?;
    Ok(sources_value(&stored, local))
}

pub(crate) async fn save_sources(
    kv: &dyn AgentKv,
    request: SourcesSetRequest,
    local: &LocalTestRead,
) -> Result<Value, RPCErrors> {
    let raw = serde_json::to_string(&SourcesDocument {
        sources: request.sources,
    })
    .map_err(|error| RPCErrors::ReasonError(format!("serialize sources: {error}")))?;
    // Normalizes the URLs (no trailing `/`) so entries match the defaults.
    let document = parse_sources_document(&raw)
        .map_err(|error| RPCErrors::ParseRequestError(error.to_string()))?;
    let raw = serde_json::to_string(&document)
        .map_err(|error| RPCErrors::ReasonError(format!("serialize sources: {error}")))?;
    write_document(kv, SOURCES_KEY, raw, request.version).await?;
    load_sources(kv, local).await
}

impl ControlPanelServer {
    /// `config_feed.publishers.get {}` (admin) → `{publishers: [{did, keys, trust,
    /// origin: default|system|local_test, is_default}], stored: TrustDocument|null,
    /// version: u64|null, local_test: {path, present, error}, warnings, max_trust}`.
    pub(crate) async fn handle_config_feed_publishers_get(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        require_admin(Self::require_rpc_principal(principal)?)?;
        let value = load_publishers(&ZoneKv::connect().await?, &LocalTestRead::this_node()).await?;
        Ok(RPCResponse::new(RPCResult::Success(value), req.seq))
    }

    /// `config_feed.publishers.set {publishers: [PublisherTrust], version?}` (admin,
    /// Control Panel session) → same as `get`. Writes the whole document; an entry
    /// replaces the default with the same `did`, a negative trust stops trusting it.
    pub(crate) async fn handle_config_feed_publishers_set(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_control_panel_admin(principal)?;
        let request: PublishersSetRequest = Self::typed_params(&req)?;
        let summary: Vec<(String, Vec<(String, i32)>)> = request
            .publishers
            .iter()
            .map(|p| (p.did.clone(), p.trust.iter().map(|(d, t)| (d.clone(), *t)).collect()))
            .collect();
        let value = save_publishers(&ZoneKv::connect().await?, request, &LocalTestRead::this_node())
            .await?;
        log::info!(
            "publisher trust changed by '{}': {:?}",
            principal.username,
            summary
        );
        Ok(RPCResponse::new(RPCResult::Success(value), req.seq))
    }

    /// `config_feed.sources.get {}` (admin) → `{sources: [{url, enabled,
    /// interval_secs, channel, origin, is_default}], stored: SourcesDocument|null,
    /// version: u64|null, local_test: {path, present, error}, limits}`.
    pub(crate) async fn handle_config_feed_sources_get(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        require_admin(Self::require_rpc_principal(principal)?)?;
        let value = load_sources(&ZoneKv::connect().await?, &LocalTestRead::this_node()).await?;
        Ok(RPCResponse::new(RPCResult::Success(value), req.seq))
    }

    /// `config_feed.sources.set {sources: [SourceConfig], version?}` (admin, Control
    /// Panel session) → same as `get`. Writes the whole document; an entry replaces
    /// the default with the same `url`, `enabled: false` turns a default off.
    pub(crate) async fn handle_config_feed_sources_set(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        require_control_panel_admin(principal)?;
        let request: SourcesSetRequest = Self::typed_params(&req)?;
        let summary: Vec<(String, bool)> = request
            .sources
            .iter()
            .map(|s| (s.url.clone(), s.enabled))
            .collect();
        let value =
            save_sources(&ZoneKv::connect().await?, request, &LocalTestRead::this_node()).await?;
        log::info!(
            "config feed sources changed by '{}': {:?}",
            principal.username,
            summary
        );
        Ok(RPCResponse::new(RPCResult::Success(value), req.seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exclusive_invite::tests::MemKv;

    /// RFC 8032 test vectors 1 and 2 (public keys, base64url).
    const X: &str = "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo";
    const X2: &str = "PUAXw-hDiVqStwqnTRt-vJyYLM8uxJaMwM1V8Sr0Zgw";

    fn key(kid: &str, x: &str) -> Value {
        json!({"kid": kid, "jwk": {"kty": "OKP", "crv": "Ed25519", "x": x}})
    }

    fn publishers(value: Value) -> PublishersSetRequest {
        serde_json::from_value(value).unwrap()
    }

    fn sources(value: Value) -> SourcesSetRequest {
        serde_json::from_value(value).unwrap()
    }

    fn no_local() -> LocalTestRead {
        LocalTestRead {
            path: "/opt/buckyos/etc/config_feed/local.json".into(),
            ..Default::default()
        }
    }

    fn row<'a>(view: &'a Value, list: &str, field: &str, id: &str) -> &'a Value {
        view[list]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[field] == id)
            .unwrap_or_else(|| panic!("{id} missing in {view}"))
    }

    #[tokio::test]
    async fn missing_keys_show_the_defaults() {
        let kv = MemKv::default();
        let view = load_publishers(&kv, &no_local()).await.unwrap();
        assert_eq!(view["stored"], Value::Null);
        assert_eq!(view["version"], Value::Null);
        assert_eq!(view["max_trust"], 899);
        for did in config_feed::OFFICIAL_PUBLISHERS {
            let entry = row(&view, "publishers", "did", did);
            assert_eq!(entry["origin"], "default");
            assert_eq!(entry["is_default"], true);
            assert_eq!(entry["trust"]["*"], 100);
        }
        let view = load_sources(&kv, &no_local()).await.unwrap();
        assert_eq!(view["stored"], Value::Null);
        assert_eq!(view["limits"]["default_interval_secs"], 21600);
        assert_eq!(view["limits"]["default_channel"], "stable");
    }

    #[tokio::test]
    async fn an_entry_overrides_its_default_and_a_negative_trust_stops_trusting() {
        let kv = MemKv::default();
        let view = save_publishers(
            &kv,
            publishers(json!({"publishers": [
                {"did": "did:web:buckyos.org", "trust": {"*": -1}},
                {"did": "did:web:acme.example", "keys": [key("did:web:acme.example#feed", X)],
                 "trust": {"aicc": 50}},
            ], "version": null})),
            &no_local(),
        )
        .await
        .unwrap();
        let official = row(&view, "publishers", "did", "did:web:buckyos.org");
        assert_eq!(official["origin"], "system");
        assert_eq!(official["is_default"], true);
        assert_eq!(official["trust"]["*"], -1);
        assert_eq!(
            row(&view, "publishers", "did", "did:bns:buckyos")["origin"],
            "default"
        );
        let added = row(&view, "publishers", "did", "did:web:acme.example");
        assert_eq!(added["origin"], "system");
        assert_eq!(added["is_default"], false);
        assert_eq!(added["keys"][0]["kid"], "did:web:acme.example#feed");
        assert_eq!(view["stored"]["publishers"].as_array().unwrap().len(), 2);

        // The services parse what was stored.
        let stored: TrustDocument = kv.read(PUBLISHER_TRUST_KEY);
        assert_eq!(stored.publishers.len(), 2);
        assert!(view["version"].is_u64());

        // Dropping the entry restores the default.
        let view = save_publishers(&kv, publishers(json!({"publishers": []})), &no_local())
            .await
            .unwrap();
        assert_eq!(
            row(&view, "publishers", "did", "did:web:buckyos.org")["origin"],
            "default"
        );
    }

    #[tokio::test]
    async fn invalid_trust_tables_are_refused_and_nothing_is_written() {
        let kv = MemKv::default();
        for bad in [
            json!({"publishers": [{"did": "not-a-did", "trust": {"*": 1}}]}),
            json!({"publishers": [{"did": "did:web:a.example", "trust": {"*": 900}}]}),
            json!({"publishers": [{"did": "did:web:a.example", "trust": {"AICC": 1}}]}),
            json!({"publishers": [{"did": "did:web:a.example", "keys": [key("k", "bad")]}]}),
            json!({"publishers": [
                {"did": "did:web:a.example", "keys": [key("k", X)]},
                {"did": "did:web:b.example", "keys": [key("k", X)]},
            ]}),
            json!({"publishers": [
                {"did": "did:web:a.example"}, {"did": "did:web:a.example"},
            ]}),
        ] {
            let error = save_publishers(&kv, publishers(bad.clone()), &no_local())
                .await
                .unwrap_err();
            assert!(matches!(error, RPCErrors::ParseRequestError(_)), "{bad}: {error:?}");
        }
        assert!(!kv.has(PUBLISHER_TRUST_KEY));
        assert!(serde_json::from_value::<PublishersSetRequest>(
            json!({"publishers": [], "extra": 1})
        )
        .is_err());
    }

    #[tokio::test]
    async fn a_stale_version_is_refused() {
        let kv = MemKv::default();
        let first = save_publishers(
            &kv,
            publishers(json!({"publishers": [], "version": null})),
            &no_local(),
        )
        .await
        .unwrap();
        let version = first["version"].as_u64().unwrap();
        // Creating again from "missing" conflicts.
        let error = save_publishers(
            &kv,
            publishers(json!({"publishers": [], "version": null})),
            &no_local(),
        )
        .await
        .unwrap_err();
        assert!(format!("{error:?}").contains(SETTINGS_CONFLICT));
        save_publishers(
            &kv,
            publishers(json!({"publishers": [], "version": version})),
            &no_local(),
        )
        .await
        .unwrap();
        let error = save_publishers(
            &kv,
            publishers(json!({"publishers": [], "version": version})),
            &no_local(),
        )
        .await
        .unwrap_err();
        assert!(format!("{error:?}").contains(SETTINGS_CONFLICT));
        // Without a version the write is unconditional.
        save_publishers(&kv, publishers(json!({"publishers": []})), &no_local())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn sources_are_normalized_validated_and_keyed_by_url() {
        let kv = MemKv::default();
        let view = save_sources(
            &kv,
            sources(json!({"sources": [
                {"url": "https://mirror.example/config_feed/", "interval_secs": 3600},
                {"url": "http://127.0.0.1:8080/feed", "enabled": false, "channel": "beta"},
            ]})),
            &no_local(),
        )
        .await
        .unwrap();
        let mirror = row(&view, "sources", "url", "https://mirror.example/config_feed");
        assert_eq!(mirror["origin"], "system");
        assert_eq!(mirror["enabled"], true);
        assert_eq!(mirror["channel"], "stable");
        assert_eq!(mirror["interval_secs"], 3600);
        let local = row(&view, "sources", "url", "http://127.0.0.1:8080/feed");
        assert_eq!(local["enabled"], false);
        assert_eq!(local["channel"], "beta");
        assert_eq!(local["interval_secs"], 21600);
        let stored: SourcesDocument = kv.read(SOURCES_KEY);
        assert_eq!(stored.sources[0].url, "https://mirror.example/config_feed");

        for bad in [
            json!({"sources": [{"url": "ftp://x.example"}]}),
            json!({"sources": [{"url": "https://u:p@x.example"}]}),
            json!({"sources": [{"url": "https://x.example/?q=1"}]}),
            json!({"sources": [{"url": "https://x.example", "interval_secs": 10}]}),
            json!({"sources": [{"url": "https://x.example", "channel": "Stable"}]}),
            json!({"sources": [{"url": "https://x.example"}, {"url": "https://x.example/"}]}),
        ] {
            let error = save_sources(&kv, sources(bad.clone()), &no_local())
                .await
                .unwrap_err();
            assert!(matches!(error, RPCErrors::ParseRequestError(_)), "{bad}: {error:?}");
        }
        let stored: SourcesDocument = kv.read(SOURCES_KEY);
        assert_eq!(stored.sources.len(), 2);
    }

    #[tokio::test]
    async fn the_local_test_file_shows_on_top_and_a_broken_one_is_reported() {
        let dir = tempfile_dir();
        let path = dir.join("local.json");
        std::fs::write(
            &path,
            json!({
                "publishers": [{"did": "did:web:test.example",
                                "keys": [key("did:web:test.example#feed-1", X)],
                                "trust": {"*": 50}},
                               {"did": "did:bns:buckyos", "trust": {"*": 10}}],
                "sources": [{"url": "http://127.0.0.1:9000/config_feed", "interval_secs": 60}],
            })
            .to_string(),
        )
        .unwrap();
        let local = LocalTestRead::read(&path);
        assert!(local.error.is_none());
        let kv = MemKv::default();
        let view = load_publishers(&kv, &local).await.unwrap();
        assert_eq!(view["local_test"]["present"], true);
        assert_eq!(
            row(&view, "publishers", "did", "did:web:test.example")["origin"],
            "local_test"
        );
        let official = row(&view, "publishers", "did", "did:bns:buckyos");
        assert_eq!(official["origin"], "local_test");
        assert_eq!(official["trust"]["*"], 10);
        let view = load_sources(&kv, &local).await.unwrap();
        assert_eq!(
            row(&view, "sources", "url", "http://127.0.0.1:9000/config_feed")["origin"],
            "local_test"
        );

        std::fs::write(&path, "{\"publishers\": 1}").unwrap();
        let broken = LocalTestRead::read(&path);
        assert!(broken.document.is_none() && broken.error.is_some());
        let view = load_sources(&kv, &broken).await.unwrap();
        assert_eq!(view["local_test"]["present"], false);
        assert!(view["local_test"]["error"].is_string());

        let missing = LocalTestRead::read(&dir.join("none.json"));
        assert!(missing.document.is_none() && missing.error.is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn a_kid_claimed_by_two_publishers_is_a_warning() {
        let kv = MemKv::default();
        kv.put_raw(
            PUBLISHER_TRUST_KEY,
            &json!({"publishers": [
                {"did": "did:web:a.example", "keys": [key("shared", X)], "trust": {"*": 1}},
            ]})
            .to_string(),
        );
        let dir = tempfile_dir();
        let path = dir.join("local.json");
        std::fs::write(
            &path,
            json!({"publishers": [
                {"did": "did:web:b.example", "keys": [key("shared", X2)], "trust": {"*": 1}},
            ]})
            .to_string(),
        )
        .unwrap();
        let view = load_publishers(&kv, &LocalTestRead::read(&path)).await.unwrap();
        let warnings = view["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1, "{view}");
        assert!(warnings[0].as_str().unwrap().contains("shared"));
        std::fs::remove_dir_all(dir).ok();
    }

    fn tempfile_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cp-config-feed-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
