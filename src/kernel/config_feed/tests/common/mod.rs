#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use config_feed::*;
use jsonwebtoken::EncodingKey;
use serde_json::{json, Value};
use std::result::Result;
use tempfile::TempDir;

pub const NS: &str = "aicc";
pub const T0: u64 = 1_800_000_000;
pub const SRC_A: &str = "https://feed-a.example/config_feed";
pub const SRC_B: &str = "https://mirror-b.example/cf";

pub struct TestKey {
    pub did: String,
    pub kid: String,
    pub pem: String,
    pub jwk: Value,
    pub enc: EncodingKey,
}

impl TestKey {
    pub fn new(did: &str) -> Self {
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let enc = EncodingKey::from_ed_pem(pem.as_bytes()).unwrap();
        TestKey {
            did: did.to_string(),
            kid: format!("{did}#feed-1"),
            pem,
            jwk,
            enc,
        }
    }

    pub fn entry(&self, trust: i32) -> PublisherTrust {
        PublisherTrust {
            did: self.did.clone(),
            keys: vec![PublisherKey {
                kid: self.kid.clone(),
                jwk: serde_json::from_value(self.jwk.clone()).unwrap(),
            }],
            trust: BTreeMap::from([("*".to_string(), trust)]),
        }
    }

    pub fn sign(&self, channel: &str, iat: u64, items: &[FeedItem]) -> String {
        self.sign_claims(self.claims(channel, iat, items))
    }

    pub fn claims(&self, channel: &str, iat: u64, items: &[FeedItem]) -> SnapshotClaims {
        build_snapshot(&self.did, NS, channel, iat, iat + 30 * 86400, items).unwrap()
    }

    pub fn sign_claims(&self, claims: SnapshotClaims) -> String {
        sign_snapshot(&claims, &self.enc, &self.kid).unwrap()
    }
}

pub fn item(kind: &str, id: &str, iat: u64, content: Value) -> FeedItem {
    build_item(NS, kind, id, iat, 1, content).unwrap()
}

pub fn item_v(kind: &str, id: &str, iat: u64, schema_version: u32, content: Value) -> FeedItem {
    build_item(NS, kind, id, iat, schema_version, content).unwrap()
}

/// In-memory HTTP: URL -> response, with a request log.
#[derive(Default)]
pub struct MapFetcher {
    files: Mutex<HashMap<String, FetchResponse>>,
    pub log: Mutex<Vec<String>>,
    pub fail: AtomicBool,
}

impl MapFetcher {
    pub fn put(&self, url: &str, body: &[u8]) {
        self.files.lock().unwrap().insert(
            url.to_string(),
            FetchResponse {
                status: 200,
                body: body.to_vec(),
            },
        );
    }

    pub fn remove(&self, url: &str) {
        self.files.lock().unwrap().remove(url);
    }

    pub fn snapshot_url(base: &str, channel: &str) -> String {
        format!("{base}/{NS}/{channel}/snapshot.jwt")
    }

    pub fn stream_url(base: &str, compat_version: u32, channel: &str) -> String {
        format!("{base}/{NS}/{}/snapshot.jwt", stream_path(compat_version, channel))
    }

    pub fn publish_stream(
        &self,
        base: &str,
        compat_version: u32,
        channel: &str,
        jwt: &str,
        items: &[FeedItem],
    ) {
        for item in items {
            self.put(
                &Self::item_url(base, item),
                item.canonical_json().unwrap().as_bytes(),
            );
        }
        self.put(&Self::stream_url(base, compat_version, channel), jwt.as_bytes());
    }

    pub fn item_url(base: &str, item: &FeedItem) -> String {
        format!("{base}/{NS}/{}", item_path(&item.obj_id))
    }

    pub fn publish(&self, base: &str, channel: &str, jwt: &str, items: &[FeedItem]) {
        for item in items {
            self.put(
                &Self::item_url(base, item),
                item.canonical_json().unwrap().as_bytes(),
            );
        }
        self.put(&Self::snapshot_url(base, channel), jwt.as_bytes());
    }

    pub fn requests(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    pub fn count(&self, url: &str) -> usize {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|u| *u == url)
            .count()
    }
}

#[async_trait]
impl Fetcher for MapFetcher {
    async fn get(&self, url: &str) -> Result<FetchResponse, String> {
        self.log.lock().unwrap().push(url.to_string());
        if self.fail.load(Ordering::SeqCst) {
            return Err(format!("GET {url}: network down"));
        }
        Ok(self
            .files
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .unwrap_or(FetchResponse {
                status: 404,
                body: Vec::new(),
            }))
    }
}

#[derive(Default)]
pub struct MemSettings {
    values: Mutex<HashMap<String, String>>,
    pub fail: AtomicBool,
}

impl MemSettings {
    pub fn set_publishers(&self, list: &[PublisherTrust]) {
        let doc = json!({ "publishers": list });
        self.values
            .lock()
            .unwrap()
            .insert(PUBLISHER_TRUST_KEY.to_string(), doc.to_string());
    }

    pub fn set_sources(&self, urls: &[&str]) {
        let list: Vec<SourceConfig> = urls.iter().map(|u| SourceConfig::new(u)).collect();
        self.set_source_configs(&list);
    }

    pub fn set_source_configs(&self, list: &[SourceConfig]) {
        let mut sources = default_sources();
        for source in &mut sources {
            source.enabled = false;
        }
        sources.extend_from_slice(list);
        let doc = json!({ "sources": sources });
        self.values
            .lock()
            .unwrap()
            .insert(SOURCES_KEY.to_string(), doc.to_string());
    }
}

#[async_trait]
impl SystemSettingsSource for MemSettings {
    async fn get(&self, key: &str) -> Result<Option<String>, String> {
        if self.fail.load(Ordering::SeqCst) {
            return Err("system-config unreachable".to_string());
        }
        Ok(self.values.lock().unwrap().get(key).cloned())
    }
}

/// Supports schema_version <= 1; `{"invalid": true}` fails validate_item;
/// a merged set containing `{"bad_merged": true}` fails validate_merged.
#[derive(Default)]
pub struct TestConsumer {
    pub merged_calls: AtomicUsize,
}

#[async_trait]
impl FeedConsumer for TestConsumer {
    fn supports(&self, header: &ItemHeader) -> bool {
        header.schema_version <= 1
    }

    fn validate_item(&self, item: &FeedItem) -> Result<(), String> {
        if item.content.get("invalid") == Some(&Value::Bool(true)) {
            return Err("content marked invalid".to_string());
        }
        Ok(())
    }

    async fn validate_merged(&self, merged: &MergedSet) -> Result<(), String> {
        self.merged_calls.fetch_add(1, Ordering::SeqCst);
        for selected in merged.items.values() {
            if selected.item.content.get("bad_merged") == Some(&Value::Bool(true)) {
                return Err(format!("{} breaks the registry", selected.item.key()));
            }
        }
        Ok(())
    }
}

pub struct TestLayer {
    id: String,
    trust: i32,
    state: Mutex<(String, Vec<FeedItem>)>,
    pub fail: AtomicBool,
}

impl TestLayer {
    pub fn new(id: &str, trust: i32) -> Arc<Self> {
        Arc::new(TestLayer {
            id: id.to_string(),
            trust,
            state: Mutex::new(("r0".to_string(), Vec::new())),
            fail: AtomicBool::new(false),
        })
    }

    pub fn set(&self, revision: &str, items: Vec<FeedItem>) {
        *self.state.lock().unwrap() = (revision.to_string(), items);
    }
}

#[async_trait]
impl LocalLayer for TestLayer {
    fn layer_id(&self) -> &str {
        &self.id
    }

    fn trust_level(&self) -> i32 {
        self.trust
    }

    async fn load(&self) -> Result<(String, Vec<FeedItem>), String> {
        if self.fail.load(Ordering::SeqCst) {
            return Err("local dir unreadable".to_string());
        }
        Ok(self.state.lock().unwrap().clone())
    }
}

pub struct Env {
    pub dir: TempDir,
    pub fetcher: Arc<MapFetcher>,
    pub settings: Arc<MemSettings>,
    pub consumer: Arc<TestConsumer>,
    pub now: Arc<AtomicU64>,
    pub layers: Vec<Arc<TestLayer>>,
    pub preinstalled: Vec<FeedItem>,
    pub floor: u64,
    pub local_test_file: Option<PathBuf>,
    pub compat_version: u32,
}

impl Env {
    pub fn new(preinstalled: Vec<FeedItem>) -> Self {
        let settings = Arc::new(MemSettings::default());
        settings.set_sources(&[]);
        Env {
            dir: tempfile::tempdir().unwrap(),
            fetcher: Arc::new(MapFetcher::default()),
            settings,
            consumer: Arc::new(TestConsumer::default()),
            now: Arc::new(AtomicU64::new(T0)),
            layers: Vec::new(),
            preinstalled,
            floor: 0,
            local_test_file: None,
            compat_version: BASE_COMPAT_VERSION,
        }
    }

    pub fn set_now(&self, now: u64) {
        self.now.store(now, Ordering::SeqCst);
    }

    pub fn options(&self) -> FeedOptions {
        let now = self.now.clone();
        FeedOptions {
            namespace: NS.to_string(),
            compat_version: self.compat_version,
            data_dir: self.dir.path().to_path_buf(),
            preinstalled: self.preinstalled.clone(),
            local_layers: self
                .layers
                .iter()
                .map(|l| l.clone() as Arc<dyn LocalLayer>)
                .collect(),
            consumer: self.consumer.clone(),
            system_settings: self.settings.clone(),
            local_test_file: self.local_test_file.clone(),
            fetcher: self.fetcher.clone(),
            generation_floor: self.floor,
            clock: Arc::new(move || now.load(Ordering::SeqCst)),
        }
    }

    pub async fn open(&self) -> Arc<ConfigFeed> {
        ConfigFeed::open(self.options()).await.unwrap()
    }

    pub fn feed_root(&self) -> PathBuf {
        self.dir
            .path()
            .join("config_feed")
            .join(store_dir_name(NS, self.compat_version))
    }
}

pub fn selected_id(merged: &MergedSet, kind: &str, id: &str) -> Option<ndn_lib::ObjId> {
    merged.get(kind, id).map(|s| s.item.obj_id.clone())
}

pub fn outcome(report: &CheckReport, index: usize) -> &SourceOutcome {
    &report.sources[index].outcome
}
