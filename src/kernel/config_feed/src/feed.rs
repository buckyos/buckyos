use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ndn_lib::ObjId;
use rand::Rng;
use serde::{Deserialize, Serialize};
use tokio::sync::{watch, Mutex};

use crate::consumer::{FeedConsumer, LocalLayer};
use crate::error::{invalid, FeedError, Result};
use crate::fetch::Fetcher;
use crate::item::{parse_item, validate_name, FeedItem, ItemKey};
use crate::merge::{
    compose, items_digest, selection_digest, ComposeInput, Composition, ItemOrigin, LocalInput,
    MergeConflict, MergedSet, RemoteEntry, RemoteInput, SelectedItem, ShadowedCandidate,
};
use crate::settings::{
    read_settings, EffectiveSettings, SettingOrigin, SourceConfig, SystemSettingsSource,
};
use crate::snapshot::{
    decode_snapshot_unverified, default_compat_version, stream_path, verify_snapshot,
    SnapshotClaims, SnapshotRejection, BASE_COMPAT_VERSION, SNAPSHOT_FILE,
};
use crate::store::{
    atomic_write, did_file_name, read_json, FeedPaths, Rejection, StoredItem, StoredPublisherState,
    StoredSourceState, StoredSources, StoredState, StoredUnselected, STATE_FORMAT,
};
use crate::trust::{TrustStore, TrustTable, UNKNOWN_PUBLISHER_TRUST};

/// Unix seconds.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    })
}

pub const BACKOFF_START_SECS: u64 = 60;
/// How often the scheduler re-reads the settings when no source is due, so
/// newly added sources are noticed.
pub const SETTINGS_POLL_SECS: u64 = 15 * 60;

pub struct FeedOptions {
    pub namespace: String,
    /// The compatibility version of the stream this binary reads
    /// (`compat_version` of its `feed.layout.json`).
    pub compat_version: u32,
    /// The consumer's data directory; the crate uses `<data_dir>/config_feed/<namespace>/`
    /// (`<namespace>.v<N>/` above compatibility version 1).
    pub data_dir: PathBuf,
    pub preinstalled: Vec<FeedItem>,
    pub local_layers: Vec<Arc<dyn LocalLayer>>,
    pub consumer: Arc<dyn FeedConsumer>,
    pub system_settings: Arc<dyn SystemSettingsSource>,
    pub local_test_file: Option<PathBuf>,
    pub fetcher: Arc<dyn Fetcher>,
    pub generation_floor: u64,
    pub clock: Clock,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedError {
    pub at: u64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeFailure {
    pub at: u64,
    pub message: String,
    /// The publisher whose new snapshot made the merged set fail; `None`
    /// when the failure came from the trust table or local layers.
    pub publisher: Option<String>,
    pub snapshot_iat: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupMode {
    /// `merged/state.json` was reused without network or validation.
    SavedState,
    /// Recomposed from cached snapshots, preinstalled and local items.
    Recomposed,
    /// Cached snapshots failed validation; only preinstalled + local are in effect.
    PreinstalledAndLocal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceStatus {
    pub url: String,
    pub origin: SettingOrigin,
    pub enabled: bool,
    pub channel: String,
    pub interval_secs: u64,
    pub last_success_at: Option<u64>,
    pub last_failure_at: Option<u64>,
    /// The error recorded at `last_failure_at`.
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    pub next_check_at: Option<u64>,
    pub last_result: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedSnapshotStatus {
    pub iat: u64,
    pub exp: u64,
    pub obj_id: ObjId,
    pub items: usize,
    pub accepted_at: Option<u64>,
    pub fetched_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublisherStatus {
    pub did: String,
    /// `None` when the publisher is no longer in the trust table.
    pub origin: Option<SettingOrigin>,
    /// Trust in this namespace according to the last-read settings.
    pub trust: i32,
    /// Trust the effective set was composed with; differs from `trust`
    /// until the next pull or `check_now`.
    pub trust_in_effect: Option<i32>,
    pub key_ids: Vec<String>,
    pub snapshot: Option<AcceptedSnapshotStatus>,
    pub expired: bool,
    pub last_rejection: Option<Rejection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnselectedStatus {
    pub key: ItemKey,
    pub candidates: Vec<ShadowedCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedStatus {
    pub namespace: String,
    #[serde(default = "default_compat_version")]
    pub compat_version: u32,
    pub generation: u64,
    pub digest: String,
    pub item_count: usize,
    pub sources: Vec<SourceStatus>,
    pub publishers: Vec<PublisherStatus>,
    pub conflicts: Vec<MergeConflict>,
    pub unselected: Vec<UnselectedStatus>,
    pub last_compose_at: Option<u64>,
    pub last_compose_error: Option<ComposeFailure>,
    pub settings_read_at: Option<u64>,
    pub settings_error: Option<TimedError>,
    pub settings_warnings: Vec<String>,
    pub local_error: Option<TimedError>,
    pub startup: StartupMode,
    pub startup_note: Option<String>,
    pub scheduler_running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum SourceOutcome {
    /// 404: the source does not publish this namespace.
    NotPublished,
    /// Same snapshot as already accepted (e.g. from a mirror).
    Unchanged {
        publisher: String,
        snapshot_iat: u64,
        repaired_items: usize,
    },
    Accepted {
        publisher: String,
        snapshot_iat: u64,
        new_items: usize,
    },
    Rejected {
        publisher: Option<String>,
        snapshot_iat: Option<u64>,
        reason: String,
    },
    /// The snapshot verified but the merged set failed `validate_merged`.
    MergeRejected {
        publisher: String,
        snapshot_iat: u64,
        reason: String,
    },
    FetchFailed {
        error: String,
    },
    StoreFailed {
        error: String,
    },
}

impl SourceOutcome {
    pub fn is_success(&self) -> bool {
        matches!(
            self,
            SourceOutcome::NotPublished
                | SourceOutcome::Unchanged { .. }
                | SourceOutcome::Accepted { .. }
        )
    }

    fn label(&self) -> &'static str {
        match self {
            SourceOutcome::NotPublished => "not_published",
            SourceOutcome::Unchanged { .. } => "unchanged",
            SourceOutcome::Accepted { .. } => "accepted",
            SourceOutcome::Rejected { .. } => "rejected",
            SourceOutcome::MergeRejected { .. } => "merge_rejected",
            SourceOutcome::FetchFailed { .. } => "fetch_failed",
            SourceOutcome::StoreFailed { .. } => "store_failed",
        }
    }

    fn error_text(&self) -> Option<String> {
        match self {
            SourceOutcome::Rejected {
                publisher, reason, ..
            } => Some(match publisher {
                Some(did) => format!("{did}: {reason}"),
                None => reason.clone(),
            }),
            SourceOutcome::MergeRejected {
                publisher, reason, ..
            } => Some(format!("{publisher}: merged set rejected: {reason}")),
            SourceOutcome::FetchFailed { error } | SourceOutcome::StoreFailed { error } => {
                Some(error.clone())
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceCheck {
    pub url: String,
    pub channel: String,
    pub outcome: SourceOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReport {
    pub started_at: u64,
    pub sources: Vec<SourceCheck>,
    pub generation_before: u64,
    pub generation: u64,
    pub digest_changed: bool,
    /// Set when the closing compose (current trust table) failed validation
    /// or could not be stored; the effective set is then unchanged.
    pub compose_error: Option<String>,
}

#[derive(Clone)]
struct CachedSnapshot {
    claims: SnapshotClaims,
    obj_id: ObjId,
}

struct LoadedLayer {
    layer: Arc<dyn LocalLayer>,
    revision: String,
    digest: String,
    items: Vec<Arc<FeedItem>>,
}

struct OpState {
    snapshots: BTreeMap<String, CachedSnapshot>,
    objects: HashMap<ObjId, Arc<FeedItem>>,
    local: Vec<LoadedLayer>,
    compose_trust: BTreeMap<String, i32>,
    last_state_json: Option<String>,
    last_sources_json: Option<String>,
}

struct StatusState {
    settings: Option<EffectiveSettings>,
    settings_read_at: Option<u64>,
    settings_error: Option<TimedError>,
    settings_failures: u32,
    settings_retry_at: Option<u64>,
    sources: BTreeMap<String, StoredSourceState>,
    next_check: BTreeMap<String, u64>,
    publishers: BTreeMap<String, StoredPublisherState>,
    accepted: BTreeMap<String, AcceptedSnapshotStatus>,
    compose_trust: BTreeMap<String, i32>,
    last_compose_at: Option<u64>,
    last_compose_error: Option<ComposeFailure>,
    local_error: Option<TimedError>,
    startup: StartupMode,
    startup_note: Option<String>,
    running: bool,
}

type SchedulerHandle = (watch::Sender<bool>, tokio::task::JoinHandle<()>);

pub struct ConfigFeed {
    namespace: String,
    compat_version: u32,
    paths: FeedPaths,
    preinstalled: Vec<Arc<FeedItem>>,
    preinstalled_fingerprint: String,
    consumer: Arc<dyn FeedConsumer>,
    system_settings: Arc<dyn SystemSettingsSource>,
    local_test_file: Option<PathBuf>,
    fetcher: Arc<dyn Fetcher>,
    clock: Clock,
    op: Mutex<OpState>,
    current: RwLock<Arc<MergedSet>>,
    generation_tx: watch::Sender<u64>,
    status: StdMutex<StatusState>,
    scheduler: StdMutex<Option<SchedulerHandle>>,
}

fn jittered(interval: u64) -> u64 {
    let factor: f64 = rand::thread_rng().gen_range(0.9..=1.1);
    ((interval as f64) * factor).round() as u64
}

fn backoff_secs(failures: u32, cap: u64) -> u64 {
    let shift = failures.saturating_sub(1).min(20);
    BACKOFF_START_SECS
        .saturating_mul(1u64 << shift)
        .min(cap.max(BACKOFF_START_SECS))
}

fn check_layer_items(namespace: &str, layer_id: &str, items: &[FeedItem]) -> Result<()> {
    let mut keys = BTreeSet::new();
    for item in items {
        if item.header.namespace != namespace {
            return Err(FeedError::LocalLayer(format!(
                "{layer_id}: {} is in namespace `{}`",
                item.key(),
                item.header.namespace
            )));
        }
        if !keys.insert(item.key()) {
            return Err(FeedError::LocalLayer(format!(
                "{layer_id}: {} appears twice",
                item.key()
            )));
        }
    }
    Ok(())
}

async fn load_layer(namespace: &str, layer: &Arc<dyn LocalLayer>) -> Result<LoadedLayer> {
    let (revision, items) = layer
        .load()
        .await
        .map_err(|e| FeedError::LocalLayer(format!("{}: {e}", layer.layer_id())))?;
    check_layer_items(namespace, layer.layer_id(), &items)?;
    let items: Vec<Arc<FeedItem>> = items.into_iter().map(Arc::new).collect();
    Ok(LoadedLayer {
        layer: layer.clone(),
        revision,
        digest: items_digest(&items),
        items,
    })
}

impl ConfigFeed {
    pub async fn open(opts: FeedOptions) -> Result<Arc<Self>> {
        let namespace = opts.namespace.clone();
        validate_name("namespace", &namespace)?;
        let compat_version = opts.compat_version;
        if compat_version < BASE_COMPAT_VERSION {
            return Err(invalid(format!(
                "compat version {compat_version} is below {BASE_COMPAT_VERSION}"
            )));
        }
        let now = (opts.clock)();

        let mut keys = BTreeSet::new();
        let mut preinstalled = Vec::with_capacity(opts.preinstalled.len());
        for item in opts.preinstalled {
            if item.header.namespace != namespace {
                return Err(invalid(format!(
                    "preinstalled {} is in namespace `{}`",
                    item.key(),
                    item.header.namespace
                )));
            }
            if !keys.insert(item.key()) {
                return Err(invalid(format!(
                    "preinstalled {} appears twice",
                    item.key()
                )));
            }
            preinstalled.push(Arc::new(item));
        }
        let preinstalled_fingerprint = items_digest(&preinstalled);

        let paths = FeedPaths::new(&opts.data_dir, &namespace, compat_version);
        std::fs::create_dir_all(paths.objects_dir())?;
        std::fs::create_dir_all(paths.publishers_dir())?;

        let mut layer_ids = BTreeSet::new();
        let mut local = Vec::with_capacity(opts.local_layers.len());
        for layer in &opts.local_layers {
            if !layer_ids.insert(layer.layer_id().to_string()) {
                return Err(invalid(format!(
                    "local layer `{}` appears twice",
                    layer.layer_id()
                )));
            }
            local.push(load_layer(&namespace, layer).await?);
        }

        let snapshots = load_cached_snapshots(&paths, &namespace, compat_version);
        let mut referenced: std::collections::HashSet<ObjId> = snapshots
            .values()
            .flat_map(|s| s.claims.items.iter().map(|e| e.obj_id.clone()))
            .collect();
        let state_text = std::fs::read_to_string(paths.state_file()).ok();
        let stored: Option<StoredState> = state_text
            .as_deref()
            .and_then(|t| serde_json::from_str::<StoredState>(t).ok())
            .filter(|s| s.format == STATE_FORMAT && s.namespace == namespace);
        if let Some(stored) = &stored {
            for item in &stored.items {
                if matches!(item.origin, ItemOrigin::Publisher { .. }) {
                    referenced.insert(item.obj_id.clone());
                }
            }
        }
        let objects = load_objects(&paths, referenced.iter());
        let stored_sources: StoredSources = read_json(&paths.sources_file()).unwrap_or_default();

        let mut op = OpState {
            snapshots,
            objects,
            local,
            compose_trust: BTreeMap::new(),
            last_state_json: state_text,
            last_sources_json: None,
        };

        let mut accepted = BTreeMap::new();
        for (did, snap) in &op.snapshots {
            let publisher_state = stored_sources.publishers.get(did);
            accepted.insert(
                did.clone(),
                AcceptedSnapshotStatus {
                    iat: snap.claims.iat,
                    exp: snap.claims.exp,
                    obj_id: snap.obj_id.clone(),
                    items: snap.claims.items.len(),
                    accepted_at: publisher_state.and_then(|p| p.accepted_at),
                    fetched_from: publisher_state.and_then(|p| p.fetched_from.clone()),
                },
            );
        }
        let mut status = StatusState {
            settings: None,
            settings_read_at: None,
            settings_error: None,
            settings_failures: 0,
            settings_retry_at: None,
            sources: stored_sources.sources.clone(),
            next_check: BTreeMap::new(),
            publishers: stored_sources.publishers.clone(),
            accepted,
            compose_trust: BTreeMap::new(),
            last_compose_at: None,
            last_compose_error: None,
            local_error: None,
            startup: StartupMode::SavedState,
            startup_note: None,
            running: false,
        };

        let floor = opts.generation_floor;
        let restored = stored
            .as_ref()
            .and_then(|s| restore_state(s, &preinstalled, &preinstalled_fingerprint, &op));
        let merged = match restored {
            Some(mut merged) => {
                merged.generation = merged.generation.max(floor).max(1);
                op.compose_trust = stored.as_ref().map(|s| s.trust.clone()).unwrap_or_default();
                merged
            }
            None => {
                let trust_map = match &stored {
                    Some(s) => Some(s.trust.clone()),
                    None => match read_settings(
                        opts.system_settings.as_ref(),
                        opts.local_test_file.as_deref(),
                    )
                    .await
                    {
                        Ok(settings) => {
                            let table = settings.trust_table();
                            let map = trust_map_for(&table, &namespace, op.snapshots.keys());
                            status.settings = Some(settings);
                            status.settings_read_at = Some(now);
                            Some(map)
                        }
                        Err(e) => {
                            status.settings_error = Some(TimedError {
                                at: now,
                                message: e.to_string(),
                            });
                            status.settings_failures = 1;
                            None
                        }
                    },
                };
                let previous = stored.as_ref().map(|s| {
                    s.items
                        .iter()
                        .map(|i| (i.key(), i.obj_id.clone()))
                        .collect::<BTreeMap<_, _>>()
                });
                let remote = match &trust_map {
                    Some(map) => remote_inputs(&op.snapshots, &op.objects, &HashMap::new(), map),
                    None => Vec::new(),
                };
                let local_inputs = local_inputs(&op.local);
                let composition = compose(
                    &ComposeInput {
                        preinstalled: &preinstalled,
                        remote: &remote,
                        local: &local_inputs,
                        previous: previous.as_ref(),
                    },
                    opts.consumer.as_ref(),
                );
                let generation = initial_generation(stored.as_ref(), &composition.digest, floor);
                let candidate = composition.into_merged(generation);
                match opts.consumer.validate_merged(&candidate).await {
                    Ok(()) => {
                        status.startup = StartupMode::Recomposed;
                        op.compose_trust = trust_map.unwrap_or_default();
                        candidate
                    }
                    Err(first) if !remote.is_empty() => {
                        let composition = compose(
                            &ComposeInput {
                                preinstalled: &preinstalled,
                                remote: &[],
                                local: &local_inputs,
                                previous: previous.as_ref(),
                            },
                            opts.consumer.as_ref(),
                        );
                        let generation =
                            initial_generation(stored.as_ref(), &composition.digest, floor);
                        let fallback = composition.into_merged(generation);
                        opts.consumer
                            .validate_merged(&fallback)
                            .await
                            .map_err(|second| {
                                FeedError::Validation(format!(
                                    "cached snapshots: {first}; preinstalled + local: {second}"
                                ))
                            })?;
                        status.startup = StartupMode::PreinstalledAndLocal;
                        status.startup_note =
                            Some(format!("cached snapshots were not used: {first}"));
                        status.last_compose_error = Some(ComposeFailure {
                            at: now,
                            message: first,
                            publisher: None,
                            snapshot_iat: None,
                        });
                        op.compose_trust = trust_map.unwrap_or_default();
                        fallback
                    }
                    Err(e) => {
                        return Err(FeedError::Validation(format!("preinstalled + local: {e}")))
                    }
                }
            }
        };
        status.compose_trust = op.compose_trust.clone();
        status.last_compose_at = Some(now);

        let (generation_tx, _) = watch::channel(merged.generation);
        let feed = Arc::new(ConfigFeed {
            namespace,
            compat_version,
            paths,
            preinstalled,
            preinstalled_fingerprint,
            consumer: opts.consumer,
            system_settings: opts.system_settings,
            local_test_file: opts.local_test_file,
            fetcher: opts.fetcher,
            clock: opts.clock,
            op: Mutex::new(OpState {
                snapshots: BTreeMap::new(),
                objects: HashMap::new(),
                local: Vec::new(),
                compose_trust: BTreeMap::new(),
                last_state_json: None,
                last_sources_json: None,
            }),
            current: RwLock::new(Arc::new(merged.clone())),
            generation_tx,
            status: StdMutex::new(status),
            scheduler: StdMutex::new(None),
        });
        feed.persist_state(&mut op, &merged)?;
        feed.gc_objects(&mut op, &merged);
        *feed.op.lock().await = op;
        Ok(feed)
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn current(&self) -> Arc<MergedSet> {
        self.current.read().unwrap().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.generation_tx.subscribe()
    }

    /// Pulls every enabled source, then composes once with the current trust
    /// table (this is also how a trust change takes effect).
    pub async fn check_now(&self) -> Result<CheckReport> {
        let mut op = self.op.lock().await;
        let now = (self.clock)();
        let settings = self.read_settings_recorded(now).await?;
        let sources: Vec<SourceConfig> = settings
            .sources
            .iter()
            .filter(|s| s.config.enabled)
            .map(|s| s.config.clone())
            .collect();
        Ok(self.run_cycle(&mut op, &settings, &sources, now).await)
    }

    /// Reloads every local layer and recomposes from cached snapshots with
    /// the trust the effective set was composed with.
    pub async fn reload_local(&self) -> Result<()> {
        let mut op = self.op.lock().await;
        let now = (self.clock)();
        let mut loaded = Vec::with_capacity(op.local.len());
        for layer in op.local.iter().map(|l| l.layer.clone()).collect::<Vec<_>>() {
            match load_layer(&self.namespace, &layer).await {
                Ok(l) => loaded.push(l),
                Err(e) => {
                    self.status.lock().unwrap().local_error = Some(TimedError {
                        at: now,
                        message: e.to_string(),
                    });
                    return Err(e);
                }
            }
        }
        let unchanged = loaded.len() == op.local.len()
            && loaded
                .iter()
                .zip(op.local.iter())
                .all(|(a, b)| a.revision == b.revision && a.digest == b.digest);
        if unchanged {
            self.status.lock().unwrap().local_error = None;
            return Ok(());
        }
        let previous_layers = std::mem::replace(&mut op.local, loaded);
        let trust = op.compose_trust.clone();
        let composition = self.compose_current(&op, &HashMap::new(), &op.snapshots, &trust);
        let current = self.current();
        if composition.digest != current.digest {
            let candidate = composition.clone().into_merged(current.generation + 1);
            if let Err(e) = self.consumer.validate_merged(&candidate).await {
                op.local = previous_layers;
                let message = format!("local layers rejected: {e}");
                self.status.lock().unwrap().local_error = Some(TimedError {
                    at: now,
                    message: message.clone(),
                });
                return Err(FeedError::Validation(message));
            }
        }
        if let Err(e) = self.commit(&mut op, composition, now) {
            op.local = previous_layers;
            return Err(e);
        }
        self.status.lock().unwrap().local_error = None;
        Ok(())
    }

    pub async fn status(&self) -> FeedStatus {
        let current = self.current();
        let now = (self.clock)();
        let st = self.status.lock().unwrap();
        let settings = st
            .settings
            .clone()
            .unwrap_or_else(EffectiveSettings::defaults);
        let table = settings.trust_table();

        let sources = settings
            .sources
            .iter()
            .map(|s| {
                let runtime = st.sources.get(&s.config.url).cloned().unwrap_or_default();
                SourceStatus {
                    url: s.config.url.clone(),
                    origin: s.origin,
                    enabled: s.config.enabled,
                    channel: s.config.channel.clone(),
                    interval_secs: s.config.interval_secs,
                    last_success_at: runtime.last_success_at,
                    last_failure_at: runtime.last_failure_at,
                    last_error: runtime.last_error,
                    consecutive_failures: runtime.consecutive_failures,
                    next_check_at: if s.config.enabled {
                        st.next_check.get(&s.config.url).copied()
                    } else {
                        None
                    },
                    last_result: runtime.last_result,
                }
            })
            .collect();

        let mut dids: BTreeSet<String> = settings
            .publishers
            .iter()
            .map(|p| p.entry.did.clone())
            .collect();
        dids.extend(st.accepted.keys().cloned());
        dids.extend(
            st.publishers
                .iter()
                .filter(|(_, p)| p.last_rejection.is_some())
                .map(|(d, _)| d.clone()),
        );
        let publishers = dids
            .into_iter()
            .map(|did| {
                let entry = table.publisher(&did);
                let snapshot = st.accepted.get(&did).cloned();
                PublisherStatus {
                    origin: settings.publisher_origin(&did),
                    trust: table.trust(&did, &self.namespace),
                    trust_in_effect: st.compose_trust.get(&did).copied(),
                    key_ids: entry
                        .map(|e| e.keys.iter().map(|k| k.kid.clone()).collect())
                        .unwrap_or_default(),
                    expired: snapshot.as_ref().is_some_and(|s| s.exp <= now),
                    snapshot,
                    last_rejection: st
                        .publishers
                        .get(&did)
                        .and_then(|p| p.last_rejection.clone()),
                    did,
                }
            })
            .collect();

        FeedStatus {
            namespace: self.namespace.clone(),
            compat_version: self.compat_version,
            generation: current.generation,
            digest: current.digest.clone(),
            item_count: current.items.len(),
            sources,
            publishers,
            conflicts: current.conflicts.clone(),
            unselected: current
                .unselected
                .iter()
                .map(|(key, candidates)| UnselectedStatus {
                    key: key.clone(),
                    candidates: candidates.clone(),
                })
                .collect(),
            last_compose_at: st.last_compose_at,
            last_compose_error: st.last_compose_error.clone(),
            settings_read_at: st.settings_read_at,
            settings_error: st.settings_error.clone(),
            settings_warnings: table.warnings().to_vec(),
            local_error: st.local_error.clone(),
            startup: st.startup,
            startup_note: st.startup_note.clone(),
            scheduler_running: st.running,
        }
    }

    /// Starts the periodic pulls (interval +-10 % jitter, exponential backoff
    /// from 60 s capped at the interval). Calling it twice is a no-op.
    pub async fn start(self: &Arc<Self>) {
        let mut guard = self.scheduler.lock().unwrap();
        if guard.is_some() {
            return;
        }
        let (stop_tx, stop_rx) = watch::channel(false);
        let feed = self.clone();
        let handle = tokio::spawn(async move { feed.scheduler_loop(stop_rx).await });
        *guard = Some((stop_tx, handle));
        self.status.lock().unwrap().running = true;
    }

    pub async fn shutdown(&self) {
        let taken = self.scheduler.lock().unwrap().take();
        if let Some((stop_tx, handle)) = taken {
            let _ = stop_tx.send(true);
            let _ = handle.await;
        }
        self.status.lock().unwrap().running = false;
    }

    async fn scheduler_loop(self: Arc<Self>, mut stop: watch::Receiver<bool>) {
        loop {
            let delay = self.next_wake_delay();
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = stop.changed() => return,
            }
            tokio::select! {
                _ = self.run_due() => {}
                _ = stop.changed() => return,
            }
        }
    }

    fn next_wake_delay(&self) -> Duration {
        let now = (self.clock)();
        let mut st = self.status.lock().unwrap();
        if let Some(retry_at) = st.settings_retry_at {
            return Duration::from_secs(retry_at.saturating_sub(now));
        }
        let Some(settings) = st.settings.clone() else {
            return Duration::ZERO;
        };
        let mut wake = now + SETTINGS_POLL_SECS;
        for source in settings.sources.iter().filter(|s| s.config.enabled) {
            let next = Self::scheduled_at(&mut st, &source.config, now);
            wake = wake.min(next);
        }
        Duration::from_secs(wake.saturating_sub(now))
    }

    fn scheduled_at(st: &mut StatusState, source: &SourceConfig, now: u64) -> u64 {
        if let Some(next) = st.next_check.get(&source.url) {
            return *next;
        }
        let runtime = st.sources.get(&source.url).cloned().unwrap_or_default();
        let next = if runtime.consecutive_failures > 0 {
            runtime.last_failure_at.unwrap_or(now)
                + backoff_secs(runtime.consecutive_failures, source.interval_secs)
        } else if let Some(success) = runtime.last_success_at {
            success + jittered(source.interval_secs)
        } else {
            now
        };
        st.next_check.insert(source.url.clone(), next);
        next
    }

    async fn run_due(&self) {
        let mut op = self.op.lock().await;
        let now = (self.clock)();
        let Ok(settings) = self.read_settings_recorded(now).await else {
            return;
        };
        let due: Vec<SourceConfig> = {
            let mut st = self.status.lock().unwrap();
            settings
                .sources
                .iter()
                .filter(|s| s.config.enabled)
                .filter(|s| Self::scheduled_at(&mut st, &s.config, now) <= now)
                .map(|s| s.config.clone())
                .collect()
        };
        if due.is_empty() {
            return;
        }
        self.run_cycle(&mut op, &settings, &due, now).await;
    }

    async fn read_settings_recorded(&self, now: u64) -> Result<EffectiveSettings> {
        match read_settings(
            self.system_settings.as_ref(),
            self.local_test_file.as_deref(),
        )
        .await
        {
            Ok(settings) => {
                let mut st = self.status.lock().unwrap();
                st.settings = Some(settings.clone());
                st.settings_read_at = Some(now);
                st.settings_error = None;
                st.settings_failures = 0;
                st.settings_retry_at = None;
                Ok(settings)
            }
            Err(e) => {
                let mut st = self.status.lock().unwrap();
                st.settings_failures += 1;
                st.settings_error = Some(TimedError {
                    at: now,
                    message: e.to_string(),
                });
                st.settings_retry_at =
                    Some(now + backoff_secs(st.settings_failures, SETTINGS_POLL_SECS));
                Err(e)
            }
        }
    }

    async fn run_cycle(
        &self,
        op: &mut OpState,
        settings: &EffectiveSettings,
        sources: &[SourceConfig],
        now: u64,
    ) -> CheckReport {
        let table = settings.trust_table();
        let before = self.current();
        let mut validated: BTreeSet<String> = BTreeSet::from([before.digest.clone()]);
        let mut compose_failed = false;
        let mut checks = Vec::with_capacity(sources.len());
        for source in sources {
            let outcome = self
                .pull_source(op, &table, source, &mut validated, now)
                .await;
            if matches!(outcome, SourceOutcome::MergeRejected { .. }) {
                compose_failed = true;
            }
            self.record_source_outcome(source, &outcome, now);
            checks.push(SourceCheck {
                url: source.url.clone(),
                channel: source.channel.clone(),
                outcome,
            });
        }

        self.forget_untrusted_publishers(op, &table);
        let trust = trust_map_for(&table, &self.namespace, op.snapshots.keys());
        let composition = self.compose_current(op, &HashMap::new(), &op.snapshots, &trust);
        let mut compose_error = None;
        if !validated.contains(&composition.digest) {
            let candidate = composition
                .clone()
                .into_merged(self.current().generation + 1);
            if let Err(e) = self.consumer.validate_merged(&candidate).await {
                compose_error = Some(format!("compose with the current trust table failed: {e}"));
            }
        }
        if compose_error.is_none() {
            let previous_trust = std::mem::replace(&mut op.compose_trust, trust);
            if let Err(e) = self.commit(op, composition, now) {
                op.compose_trust = previous_trust;
                compose_error = Some(format!("store merged state: {e}"));
            }
        }
        {
            let mut st = self.status.lock().unwrap();
            st.compose_trust = op.compose_trust.clone();
            if let Some(message) = &compose_error {
                st.last_compose_error = Some(ComposeFailure {
                    at: now,
                    message: message.clone(),
                    publisher: None,
                    snapshot_iat: None,
                });
            } else if !compose_failed {
                st.last_compose_error = None;
            }
        }
        self.persist_sources(op);

        let after = self.current();
        CheckReport {
            started_at: now,
            sources: checks,
            generation_before: before.generation,
            generation: after.generation,
            digest_changed: after.digest != before.digest,
            compose_error,
        }
    }

    /// A publisher no longer in the trust table at all is forgotten at the
    /// pull: its cached snapshot goes (its objects with the next GC). One
    /// with an explicit negative trust keeps its cache and high-water mark,
    /// so trusting it again needs no download and still refuses rollbacks.
    fn forget_untrusted_publishers(&self, op: &mut OpState, table: &TrustTable) {
        let forgotten = op
            .snapshots
            .keys()
            .filter(|did| table.publisher(did).is_none())
            .cloned()
            .collect::<Vec<_>>();
        if forgotten.is_empty() {
            return;
        }
        let mut st = self.status.lock().unwrap();
        for did in forgotten {
            op.snapshots.remove(&did);
            st.accepted.remove(&did);
            st.publishers.remove(&did);
            let dir = self.paths.publishers_dir().join(did_file_name(&did));
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                log::warn!("config_feed: remove {}: {e}", dir.display());
            }
        }
    }

    async fn pull_source(
        &self,
        op: &mut OpState,
        table: &TrustTable,
        source: &SourceConfig,
        validated: &mut BTreeSet<String>,
        now: u64,
    ) -> SourceOutcome {
        let ns = self.namespace.clone();
        let snapshot_url = format!(
            "{}/{}/{}/{}",
            source.url,
            ns,
            stream_path(self.compat_version, &source.channel),
            SNAPSHOT_FILE
        );
        let response = match self.fetcher.get(&snapshot_url).await {
            Ok(r) => r,
            Err(error) => return SourceOutcome::FetchFailed { error },
        };
        match response.status {
            200 => {}
            404 => return SourceOutcome::NotPublished,
            status => {
                return SourceOutcome::FetchFailed {
                    error: format!("GET {snapshot_url}: HTTP {status}"),
                }
            }
        }
        let Ok(jwt) = String::from_utf8(response.body) else {
            return SourceOutcome::Rejected {
                publisher: None,
                snapshot_iat: None,
                reason: "snapshot is not UTF-8".to_string(),
            };
        };
        let verified = match verify_snapshot(
            &jwt,
            table,
            &ns,
            Some(&source.channel),
            self.compat_version,
            now,
        ) {
            Ok(v) => v,
            Err(rejection) => return self.rejected(rejection, &source.url, now),
        };
        let did = verified.claims.publisher.clone();
        let iat = verified.claims.iat;
        let reject = |reason: String| SnapshotRejection {
            publisher: Some(did.clone()),
            snapshot_iat: Some(iat),
            reason,
        };

        let mut repairing = false;
        if let Some(current) = op.snapshots.get(&did) {
            if iat < current.claims.iat {
                return self.rejected(
                    reject(format!(
                        "rollback: snapshot iat {iat} is older than the accepted {}",
                        current.claims.iat
                    )),
                    &source.url,
                    now,
                );
            }
            if iat == current.claims.iat && verified.obj_id != current.obj_id {
                return self.rejected(
                    reject(format!(
                        "conflict: a different snapshot with the accepted iat {iat} ({} vs {})",
                        verified.obj_id, current.obj_id
                    )),
                    &source.url,
                    now,
                );
            }
            if verified.obj_id == current.obj_id {
                let missing = current
                    .claims
                    .items
                    .iter()
                    .any(|e| !op.objects.contains_key(&e.obj_id));
                if !missing {
                    return SourceOutcome::Unchanged {
                        publisher: did,
                        snapshot_iat: iat,
                        repaired_items: 0,
                    };
                }
                repairing = true;
            }
        }

        let mut new_items: HashMap<ObjId, Arc<FeedItem>> = HashMap::new();
        for entry in &verified.claims.items {
            let key = entry.key();
            if let Some(existing) = op
                .objects
                .get(&entry.obj_id)
                .or_else(|| new_items.get(&entry.obj_id))
            {
                if !entry.matches_header(&existing.header) {
                    return self.rejected(
                        reject(format!("{key}: object header does not match the snapshot")),
                        &source.url,
                        now,
                    );
                }
                continue;
            }
            let item_url = format!("{}/{}/{}", source.url, ns, entry.path);
            let response = match self.fetcher.get(&item_url).await {
                Ok(r) => r,
                Err(error) => return SourceOutcome::FetchFailed { error },
            };
            if response.status != 200 {
                return SourceOutcome::FetchFailed {
                    error: format!("GET {item_url}: HTTP {}", response.status),
                };
            }
            let item = match parse_item(&response.body) {
                Ok(item) => item,
                Err(e) => return self.rejected(reject(format!("{key}: {e}")), &source.url, now),
            };
            if item.obj_id != entry.obj_id {
                return self.rejected(
                    reject(format!(
                        "{key}: ObjId mismatch, snapshot says {} but the content is {}",
                        entry.obj_id, item.obj_id
                    )),
                    &source.url,
                    now,
                );
            }
            if item.header.namespace != ns || !entry.matches_header(&item.header) {
                return self.rejected(
                    reject(format!("{key}: object header does not match the snapshot")),
                    &source.url,
                    now,
                );
            }
            if self.consumer.supports(&item.header) {
                if let Err(e) = self.consumer.validate_item(&item) {
                    return self.rejected(reject(format!("{key}: {e}")), &source.url, now);
                }
            }
            new_items.insert(item.obj_id.clone(), Arc::new(item));
        }

        let cached = CachedSnapshot {
            claims: verified.claims.clone(),
            obj_id: verified.obj_id.clone(),
        };
        let mut trial_snapshots = op.snapshots.clone();
        trial_snapshots.insert(did.clone(), cached.clone());
        let trust = trust_map_for(table, &ns, trial_snapshots.keys());
        let composition = self.compose_current(op, &new_items, &trial_snapshots, &trust);
        if !validated.contains(&composition.digest) {
            let candidate = composition
                .clone()
                .into_merged(self.current().generation + 1);
            if let Err(reason) = self.consumer.validate_merged(&candidate).await {
                self.status.lock().unwrap().last_compose_error = Some(ComposeFailure {
                    at: now,
                    message: reason.clone(),
                    publisher: Some(did.clone()),
                    snapshot_iat: Some(iat),
                });
                return SourceOutcome::MergeRejected {
                    publisher: did,
                    snapshot_iat: iat,
                    reason,
                };
            }
            validated.insert(composition.digest.clone());
        }

        for item in new_items.values() {
            let stored = item.canonical_json().and_then(|text| {
                atomic_write(&self.paths.object_file(&item.obj_id), text.as_bytes())
            });
            if let Err(e) = stored {
                return SourceOutcome::StoreFailed {
                    error: format!("store {}: {e}", item.key()),
                };
            }
        }
        if !repairing {
            if let Err(e) = atomic_write(&self.paths.snapshot_file(&did), verified.jwt.as_bytes()) {
                return SourceOutcome::StoreFailed {
                    error: format!("store snapshot of {did}: {e}"),
                };
            }
        }
        let added = new_items.len();
        op.objects.extend(new_items);
        op.snapshots.insert(did.clone(), cached);
        {
            let mut st = self.status.lock().unwrap();
            let publisher = st.publishers.entry(did.clone()).or_default();
            if !repairing {
                publisher.accepted_at = Some(now);
                publisher.fetched_from = Some(source.url.clone());
            }
            let accepted_at = publisher.accepted_at;
            let fetched_from = publisher.fetched_from.clone();
            st.accepted.insert(
                did.clone(),
                AcceptedSnapshotStatus {
                    iat,
                    exp: verified.claims.exp,
                    obj_id: verified.obj_id.clone(),
                    items: verified.claims.items.len(),
                    accepted_at,
                    fetched_from,
                },
            );
        }
        if repairing {
            SourceOutcome::Unchanged {
                publisher: did,
                snapshot_iat: iat,
                repaired_items: added,
            }
        } else {
            SourceOutcome::Accepted {
                publisher: did,
                snapshot_iat: iat,
                new_items: added,
            }
        }
    }

    fn rejected(&self, rejection: SnapshotRejection, url: &str, now: u64) -> SourceOutcome {
        if let Some(did) = &rejection.publisher {
            let mut st = self.status.lock().unwrap();
            st.publishers.entry(did.clone()).or_default().last_rejection = Some(Rejection {
                at: now,
                url: Some(url.to_string()),
                snapshot_iat: rejection.snapshot_iat,
                reason: rejection.reason.clone(),
            });
        }
        SourceOutcome::Rejected {
            publisher: rejection.publisher,
            snapshot_iat: rejection.snapshot_iat,
            reason: rejection.reason,
        }
    }

    fn record_source_outcome(&self, source: &SourceConfig, outcome: &SourceOutcome, now: u64) {
        let mut st = self.status.lock().unwrap();
        let runtime = st.sources.entry(source.url.clone()).or_default();
        runtime.last_result = Some(outcome.label().to_string());
        let next = if outcome.is_success() {
            runtime.last_success_at = Some(now);
            runtime.consecutive_failures = 0;
            now + jittered(source.interval_secs)
        } else {
            runtime.last_failure_at = Some(now);
            runtime.last_error = outcome.error_text();
            runtime.consecutive_failures = runtime.consecutive_failures.saturating_add(1);
            now + backoff_secs(runtime.consecutive_failures, source.interval_secs)
        };
        st.next_check.insert(source.url.clone(), next);
    }

    fn compose_current(
        &self,
        op: &OpState,
        extra_objects: &HashMap<ObjId, Arc<FeedItem>>,
        snapshots: &BTreeMap<String, CachedSnapshot>,
        trust: &BTreeMap<String, i32>,
    ) -> Composition {
        let remote = remote_inputs(snapshots, &op.objects, extra_objects, trust);
        let local = local_inputs(&op.local);
        let previous = self.current().selection();
        compose(
            &ComposeInput {
                preinstalled: &self.preinstalled,
                remote: &remote,
                local: &local,
                previous: Some(&previous),
            },
            self.consumer.as_ref(),
        )
    }

    /// Stores the composition and makes it effective; `generation` moves
    /// only when the digest changes.
    fn commit(&self, op: &mut OpState, composition: Composition, now: u64) -> Result<()> {
        let current = self.current();
        let changed = composition.digest != current.digest;
        let generation = if changed {
            current.generation + 1
        } else {
            current.generation
        };
        let merged = composition.into_merged(generation);
        self.persist_state(op, &merged)?;
        *self.current.write().unwrap() = Arc::new(merged.clone());
        if changed {
            self.generation_tx.send_replace(generation);
        }
        self.status.lock().unwrap().last_compose_at = Some(now);
        self.gc_objects(op, &merged);
        Ok(())
    }

    fn persist_state(&self, op: &mut OpState, merged: &MergedSet) -> Result<()> {
        let state = StoredState {
            format: STATE_FORMAT.to_string(),
            namespace: self.namespace.clone(),
            generation: merged.generation,
            digest: merged.digest.clone(),
            preinstalled_fingerprint: self.preinstalled_fingerprint.clone(),
            local_revisions: op
                .local
                .iter()
                .map(|l| (l.layer.layer_id().to_string(), l.revision.clone()))
                .collect(),
            local_digests: op
                .local
                .iter()
                .map(|l| (l.layer.layer_id().to_string(), l.digest.clone()))
                .collect(),
            snapshots: op
                .snapshots
                .iter()
                .map(|(did, s)| (did.clone(), s.obj_id.clone()))
                .collect(),
            trust: op.compose_trust.clone(),
            items: merged
                .items
                .values()
                .map(|s| StoredItem {
                    kind: s.item.header.kind.clone(),
                    id: s.item.header.id.clone(),
                    obj_id: s.item.obj_id.clone(),
                    iat: s.item.header.iat,
                    schema_version: s.item.header.schema_version,
                    origin: s.origin.clone(),
                    trust: s.trust,
                    shadowed: s.shadowed.clone(),
                })
                .collect(),
            unselected: merged
                .unselected
                .iter()
                .map(|(key, candidates)| StoredUnselected {
                    kind: key.kind.clone(),
                    id: key.id.clone(),
                    candidates: candidates.clone(),
                })
                .collect(),
            conflicts: merged.conflicts.clone(),
        };
        let mut text = serde_json::to_string_pretty(&state).map_err(|e| invalid(e.to_string()))?;
        text.push('\n');
        if op.last_state_json.as_deref() == Some(text.as_str()) {
            return Ok(());
        }
        atomic_write(&self.paths.state_file(), text.as_bytes())?;
        op.last_state_json = Some(text);
        Ok(())
    }

    fn persist_sources(&self, op: &mut OpState) {
        let stored = {
            let st = self.status.lock().unwrap();
            StoredSources {
                sources: st.sources.clone(),
                publishers: st.publishers.clone(),
            }
        };
        let Ok(mut text) = serde_json::to_string_pretty(&stored) else {
            return;
        };
        text.push('\n');
        if op.last_sources_json.as_deref() == Some(text.as_str()) {
            return;
        }
        match atomic_write(&self.paths.sources_file(), text.as_bytes()) {
            Ok(()) => op.last_sources_json = Some(text),
            Err(e) => log::warn!("config_feed {}: store sources.json: {e}", self.namespace),
        }
    }

    /// Keeps only objects referenced by the effective set or a cached snapshot.
    fn gc_objects(&self, op: &mut OpState, merged: &MergedSet) {
        let mut keep: BTreeSet<String> = op
            .snapshots
            .values()
            .flat_map(|s| s.claims.items.iter().map(|e| e.obj_id.to_string()))
            .collect();
        for selected in merged.items.values() {
            if matches!(selected.origin, ItemOrigin::Publisher { .. }) {
                keep.insert(selected.item.obj_id.to_string());
            }
        }
        op.objects.retain(|id, _| keep.contains(&id.to_string()));
        let keep_files: BTreeSet<PathBuf> = op
            .objects
            .keys()
            .map(|id| self.paths.object_file(id))
            .collect();
        let Ok(entries) = std::fs::read_dir(self.paths.objects_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && !keep_files.contains(&path) {
                if let Err(e) = std::fs::remove_file(&path) {
                    log::warn!("config_feed: remove {}: {e}", path.display());
                }
            }
        }
    }
}

fn trust_map_for<'a>(
    table: &TrustTable,
    namespace: &str,
    dids: impl Iterator<Item = &'a String>,
) -> BTreeMap<String, i32> {
    dids.map(|did| (did.clone(), table.trust(did, namespace)))
        .collect()
}

fn remote_inputs(
    snapshots: &BTreeMap<String, CachedSnapshot>,
    objects: &HashMap<ObjId, Arc<FeedItem>>,
    extra: &HashMap<ObjId, Arc<FeedItem>>,
    trust: &BTreeMap<String, i32>,
) -> Vec<RemoteInput> {
    snapshots
        .iter()
        .map(|(did, snap)| RemoteInput {
            did: did.clone(),
            snapshot_iat: snap.claims.iat,
            trust: trust.get(did).copied().unwrap_or(UNKNOWN_PUBLISHER_TRUST),
            entries: snap
                .claims
                .items
                .iter()
                .map(|entry| RemoteEntry {
                    entry: entry.clone(),
                    item: objects
                        .get(&entry.obj_id)
                        .or_else(|| extra.get(&entry.obj_id))
                        .filter(|item| entry.matches_header(&item.header))
                        .cloned(),
                })
                .collect(),
        })
        .collect()
}

fn local_inputs(layers: &[LoadedLayer]) -> Vec<LocalInput> {
    layers
        .iter()
        .map(|l| LocalInput {
            layer_id: l.layer.layer_id().to_string(),
            trust_level: l.layer.trust_level(),
            items: l.items.clone(),
        })
        .collect()
}

fn initial_generation(stored: Option<&StoredState>, digest: &str, floor: u64) -> u64 {
    match stored {
        None => floor.max(1),
        Some(s) if s.digest == digest => s.generation.max(floor).max(1),
        Some(s) => (s.generation + 1).max(floor),
    }
}

fn load_cached_snapshots(
    paths: &FeedPaths,
    namespace: &str,
    compat_version: u32,
) -> BTreeMap<String, CachedSnapshot> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(paths.publishers_dir()) else {
        return out;
    };
    for entry in entries.flatten() {
        let dir_name = entry.file_name().to_string_lossy().to_string();
        let file = entry.path().join(SNAPSHOT_FILE);
        let Ok(jwt) = std::fs::read_to_string(&file) else {
            continue;
        };
        match decode_snapshot_unverified(&jwt) {
            Ok((claims, obj_id))
                if claims.namespace == namespace
                    && claims.compat_version() == compat_version
                    && did_file_name(&claims.publisher) == dir_name =>
            {
                out.insert(claims.publisher.clone(), CachedSnapshot { claims, obj_id });
            }
            Ok(_) => log::warn!(
                "config_feed: {} does not belong here, ignored",
                file.display()
            ),
            Err(e) => log::warn!("config_feed: ignore {}: {e}", file.display()),
        }
    }
    out
}

fn load_objects<'a>(
    paths: &FeedPaths,
    ids: impl Iterator<Item = &'a ObjId>,
) -> HashMap<ObjId, Arc<FeedItem>> {
    let mut out = HashMap::new();
    for id in ids {
        let path = paths.object_file(id);
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        match parse_item(&bytes) {
            Ok(item) if &item.obj_id == id => {
                out.insert(id.clone(), Arc::new(item));
            }
            _ => {
                log::warn!("config_feed: drop corrupt object {}", path.display());
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    out
}

/// Rebuilds the effective set from `merged/state.json` when nothing it
/// depends on has changed.
fn restore_state(
    stored: &StoredState,
    preinstalled: &[Arc<FeedItem>],
    fingerprint: &str,
    op: &OpState,
) -> Option<MergedSet> {
    if stored.preinstalled_fingerprint != fingerprint {
        return None;
    }
    let revisions: BTreeMap<String, String> = op
        .local
        .iter()
        .map(|l| (l.layer.layer_id().to_string(), l.revision.clone()))
        .collect();
    let digests: BTreeMap<String, String> = op
        .local
        .iter()
        .map(|l| (l.layer.layer_id().to_string(), l.digest.clone()))
        .collect();
    if stored.local_revisions != revisions || stored.local_digests != digests {
        return None;
    }
    let snapshots: BTreeMap<String, ObjId> = op
        .snapshots
        .iter()
        .map(|(did, s)| (did.clone(), s.obj_id.clone()))
        .collect();
    if stored.snapshots != snapshots {
        return None;
    }
    let pre: BTreeMap<ItemKey, &Arc<FeedItem>> =
        preinstalled.iter().map(|i| (i.key(), i)).collect();
    let mut items = BTreeMap::new();
    for si in &stored.items {
        let key = si.key();
        let item = match &si.origin {
            ItemOrigin::Preinstalled => pre.get(&key).map(|i| (*i).clone()),
            ItemOrigin::Publisher { .. } => op.objects.get(&si.obj_id).cloned(),
            ItemOrigin::Local { layer_id } => op
                .local
                .iter()
                .find(|l| l.layer.layer_id() == layer_id)
                .and_then(|l| l.items.iter().find(|i| i.key() == key).cloned()),
        }?;
        if item.obj_id != si.obj_id || item.key() != key {
            return None;
        }
        items.insert(
            key,
            SelectedItem {
                item,
                origin: si.origin.clone(),
                trust: si.trust,
                shadowed: si.shadowed.clone(),
            },
        );
    }
    let digest = selection_digest(items.iter().map(|(k, s)| (k, &s.item.obj_id)));
    if digest != stored.digest {
        return None;
    }
    Some(MergedSet {
        generation: stored.generation,
        digest,
        items,
        conflicts: stored.conflicts.clone(),
        unselected: stored
            .unselected
            .iter()
            .map(|u| {
                (
                    ItemKey::new(u.kind.clone(), u.id.clone()),
                    u.candidates.clone(),
                )
            })
            .collect(),
    })
}
