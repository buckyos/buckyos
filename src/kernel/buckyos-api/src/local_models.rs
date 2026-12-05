//! Local model infrastructure (notepads/local-model-runtime-todo.md, design/aicc/local_models.md).
//!
//! A weight model is a standard App of type `model`. This module holds what the
//! `local-models` service, the scheduler, node_daemon and Control Panel share:
//! names and keys, the `model` sections of PackageMeta / AppServiceSpec /
//! AppServiceInstanceConfig, the node `model_runtime` documents, the engine table,
//! and the placement arithmetic both the scheduler and `local-models` run.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const LOCAL_MODELS_UNIQUE_ID: &str = "local-models";
pub const LOCAL_MODELS_SERVICE_NAME: &str = "local-models";
pub const LOCAL_MODELS_SERVICE_PORT: u16 = 4140;
pub const LOCAL_MODELS_HTTP_PATH: &str = "/kapi/local-models";
/// Inference entry path prefix (OpenAI-compatible, Bearer key).
pub const LOCAL_MODELS_INFER_PATH: &str = "/kapi/local-models/v1";
pub const LOCAL_MODELS_AICC_BASE_URL: &str = "http://127.0.0.1:3180/kapi/local-models/v1";
pub const LOCAL_MODELS_AICC_INSTANCE: &str = "local";
pub const LOCAL_MODELS_KNOWN_PROVIDER: &str = "buckyos-local";
pub const LOCAL_MODELS_FEED_NAMESPACE: &str = "local-models";
pub const LOCAL_MODELS_SETTINGS_KEY: &str = "services/local-models/settings";
pub const LOCAL_MODELS_SETTINGS_SCHEMA: &str = "buckyos.local_models.settings.v1";
/// `pkg_list` key of a model App's weight sub-package.
pub const MODEL_SUB_PKG_KEY: &str = "model";
/// Schema of the `model` section of the weight PackageMeta.
pub const MODEL_PACKAGE_SCHEMA: &str = "buckyos.model/1";
/// Schema of a `local-models` config_feed item.
pub const MODEL_APP_FEED_KIND: &str = "model_app";
pub const MODEL_APP_FEED_SCHEMA_VERSION: u32 = 1;
pub const MODEL_RUNTIME_STATUS_SCHEMA: &str = "buckyos.model_runtime.status/1";
/// Service name of the engine port in `service_ports_config`.
pub const MODEL_ENGINE_SERVICE_NAME: &str = "engine";
pub const MODEL_IDLE_EXIT_MIN_SECS: u64 = 60;
pub const MODEL_IDLE_EXIT_DEFAULT_SECS: u64 = 300;
pub const MODEL_START_DEADLINE_DEFAULT_SECS: u64 = 840;
pub const MODEL_LOAD_TIMEOUT_DEFAULT_SECS: u64 = 600;
pub const EXT_MODEL_LOADER_PACKAGE_ID: &str = "ext-model-loader";
/// What every build of the engine table needs at least; a build that needs a newer package says so itself.
pub const EXT_MODEL_LOADER_MIN_VERSION: &str = "1.0.0";
/// Weight files: `$BUCKYOS_ROOT/<this>/<cydir hex>/<upstream file name>` (cache partition, re-downloadable).
pub const MODEL_WEIGHTS_CACHE_DIR: &str = "data/cache/local-models/weights";
pub const ENGINE_LLAMA_CPP: &str = "llama.cpp";
pub const ENGINE_MLX: &str = "mlx";
pub const ENGINE_TEST: &str = "test-engine";
pub const MODEL_FORMAT_GGUF: &str = "gguf";
/// An MLX safetensors directory: the engine gets the whole weight directory.
pub const MODEL_FORMAT_MLX: &str = "mlx";
/// What the entry reports in `/models` for every local model.
pub const FEATURE_WEB_SEARCH: &str = "web_search";
/// AICC capability names the entry reports as unsupported.
pub const FEATURE_VISION: &str = "vision";
pub const FEATURE_JSON_SCHEMA: &str = "json_schema";
pub const POOL_MEM: &str = "mem";
pub const DEVICE_AUTO: &str = "auto";
const BASE_APP_PORT: u32 = 10000;

pub fn model_runtime_prefix(node_id: &str) -> String {
    format!("nodes/{node_id}/model_runtime")
}
pub fn model_runtime_settings_key(node_id: &str) -> String {
    format!("nodes/{node_id}/model_runtime/settings")
}
pub fn model_runtime_status_key(node_id: &str) -> String {
    format!("nodes/{node_id}/model_runtime/status")
}
pub fn model_runtime_models_prefix(node_id: &str) -> String {
    format!("nodes/{node_id}/model_runtime/models/")
}
pub fn model_runtime_model_key(node_id: &str, app_id: &str) -> String {
    format!("nodes/{node_id}/model_runtime/models/{app_id}")
}

/// Engine port of a model App instance: inside the App's 16-port block, away from `www`.
pub fn model_engine_port(app_index: u16) -> u16 {
    let port = BASE_APP_PORT + u32::from(app_index) * 16 + 8;
    u16::try_from(port).unwrap_or(0)
}

pub fn weights_dir_name(content: &str) -> String {
    content
        .split_once(':')
        .map(|(_, hex)| hex.to_string())
        .unwrap_or_else(|| content.to_string())
}

// ---------------------------------------------------------------------------
// PackageMeta `model` section (immutable, pinned by the AppDoc's pkg_objid)
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ModelMode {
    #[default]
    Chat,
    Embedding,
    Rerank,
    Tts,
}

/// Formats an engine reads as a whole directory, not one `model` file.
pub fn format_is_directory(format: &str) -> bool {
    format == MODEL_FORMAT_MLX
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelCatalogRef {
    pub driver: String,
    pub id: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelFile {
    /// `model`, `mmproj`
    pub role: String,
    pub name: String,
}

pub const MODEL_FILE_ROLE_MODEL: &str = "model";
pub const MODEL_FILE_ROLE_MMPROJ: &str = "mmproj";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelMemEstimate {
    pub base: u64,
    #[serde(default)]
    pub per_1k_ctx: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelRunDefaults {
    #[serde(default = "default_ctx_size")]
    pub ctx_size: u32,
    #[serde(default = "default_parallel")]
    pub parallel: u32,
}

impl Default for ModelRunDefaults {
    fn default() -> Self {
        Self { ctx_size: default_ctx_size(), parallel: default_parallel() }
    }
}

fn default_ctx_size() -> u32 {
    16384
}
fn default_parallel() -> u32 {
    1
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelLicense {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelUpstreamFile {
    pub name: String,
    pub url: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// The `model` field of the weight sub-package's PackageMeta.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ModelPackageInfo {
    pub schema: String,
    pub catalog: ModelCatalogRef,
    pub variant: String,
    pub format: String,
    #[serde(default)]
    pub mode: ModelMode,
    pub files: Vec<ModelFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_mb: Option<ModelMemEstimate>,
    #[serde(default)]
    pub defaults: ModelRunDefaults,
    pub license: ModelLicense,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upstream: Vec<ModelUpstreamFile>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
}

impl ModelPackageInfo {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != MODEL_PACKAGE_SCHEMA {
            return Err(format!("model.schema must be {MODEL_PACKAGE_SCHEMA}"));
        }
        if self.catalog.driver.trim().is_empty() || self.catalog.id.trim().is_empty() {
            return Err("model.catalog needs driver and id".to_string());
        }
        if self.variant.trim().is_empty() || self.format.trim().is_empty() {
            return Err("model.variant and model.format are required".to_string());
        }
        let directory = format_is_directory(&self.format);
        if !directory && !self.files.iter().any(|f| f.role == MODEL_FILE_ROLE_MODEL) {
            return Err("model.files needs a file with role `model`".to_string());
        }
        for file in &self.files {
            let invalid_part = |part: &str| part.is_empty() || part == "." || part == ".." || part.contains('\\');
            let invalid = if directory { file.name.split('/').any(invalid_part) } else { file.name.contains('/') || invalid_part(&file.name) };
            if invalid {
                return Err(format!("model.files has an invalid name `{}`", file.name));
            }
        }
        if self.license.name.trim().is_empty() {
            return Err("model.license.name is required".to_string());
        }
        if self.defaults.ctx_size == 0 || self.defaults.parallel == 0 {
            return Err("model.defaults ctx_size and parallel must be positive".to_string());
        }
        Ok(())
    }

    pub fn file_for_role(&self, role: &str) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.role == role)
    }
}

/// Estimated memory in MiB: `base + per_1k_ctx × ctx/1000`; without an estimate,
/// `size × 1.2 + 1 GiB`.
pub fn estimate_need_mb(mem: Option<&ModelMemEstimate>, total_bytes: u64, ctx_size: u32) -> u64 {
    match mem {
        Some(m) if m.base > 0 => m.base + (m.per_1k_ctx * u64::from(ctx_size)).div_ceil(1000),
        _ => {
            let mib = total_bytes.div_ceil(1024 * 1024);
            mib + mib / 5 + 1024
        }
    }
}

/// A `local-models` config_feed item: one model App (AppDoc + weight PackageMeta).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ModelAppFeedItem {
    pub schema_version: u32,
    /// The App DID, e.g. `did:bns:qwen3-5-4b-q4-k-m.buckyos`.
    pub app_did: String,
    pub app_doc: serde_json::Value,
    /// The weight sub-package's PackageMeta JSON (its ObjId must equal `pkg_list.model.pkg_objid`).
    pub package_meta: serde_json::Value,
}

pub const ENGINE_PACKAGE_FEED_KIND: &str = "engine_package";
pub const ENGINE_PACKAGE_FEED_SCHEMA_VERSION: u32 = 1;

/// A `local-models` config_feed item: an ext-model-loader release (D3). Its id is the package's manifest id
/// (`ext-model-loader`); Control Panel installs it when it is newer than the Zone's desired version.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EnginePackageFeedItem {
    pub schema_version: u32,
    /// The package's manifest id, the item id.
    pub id: String,
    /// The official package's AppId (`ext_tools_seed_app_id`).
    pub app_id: String,
    pub version: String,
    /// Where the `.pikg` is downloaded from (R2).
    pub url: String,
    /// `sha256:<hex>` of the `.pikg`.
    pub pikg_digest: String,
    pub platforms: Vec<String>,
}

// ---------------------------------------------------------------------------
// spec `model` section (mutable run settings, written by local-models)
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelSpecSection {
    /// `cydir:<hex>` of the weight directory.
    pub content: String,
    pub format: String,
    #[serde(default)]
    pub mode: ModelMode,
    pub files: Vec<ModelFile>,
    #[serde(default)]
    pub catalog: ModelCatalogRef,
    #[serde(default)]
    pub variant: String,
    pub engine: String,
    /// `auto` or a pool name (`mem`, `gpu0`, …).
    pub device: String,
    /// Model name on the inference entry; fixed at install, never changes.
    pub served_name: String,
    pub need_mb: u64,
    /// The part of `need_mb` that stays in system memory when the model runs wholly on a GPU (measured on such a run).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub need_host_mb: u64,
    pub ctx_size: u32,
    pub parallel: u32,
    pub api_key: String,
    /// When local-models last set the spec to `running` (unix secs); FIFO order.
    #[serde(default)]
    pub requested_at: u64,
}

// ---------------------------------------------------------------------------
// instance config `model` section (allocation, written by the scheduler)
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PlacementTier {
    /// Fits entirely in one GPU pool.
    Gpu,
    /// Fills a GPU pool, the rest in system memory.
    Partial,
    /// System memory only.
    Cpu,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PoolReservation {
    pub pool: String,
    pub mb: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelPlacement {
    pub tier: PlacementTier,
    pub reservations: Vec<PoolReservation>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelInstanceAlloc {
    pub tier: PlacementTier,
    pub reservations: Vec<PoolReservation>,
    /// `need_mb`, `need_host_mb` and `device` of the spec when this was bound.
    pub need_mb: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub need_host_mb: u64,
    pub device: String,
    /// The spec's `model` section as the node should run it (scheduler copies it with
    /// `requested_at` = 0 so a new request does not rewrite the node config).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<ModelSpecSection>,
}

impl ModelInstanceAlloc {
    pub fn from_placement(placement: &ModelPlacement, need_mb: u64, need_host_mb: u64, device: &str) -> Self {
        Self {
            tier: placement.tier,
            reservations: placement.reservations.clone(),
            need_mb,
            need_host_mb,
            device: device.to_string(),
            spec: None,
        }
    }
    pub fn gpu_pool(&self) -> Option<&str> {
        self.reservations.iter().find(|r| r.pool != POOL_MEM).map(|r| r.pool.as_str())
    }
    /// What a running instance holds: its reservations, or its current need when that grew past them. On `gpu` each
    /// part grows on its own pool (`need_mb − need_host_mb` on the GPU, `need_host_mb` in memory); on `partial` and
    /// `cpu` the growth of `need_mb` goes on the last pool (memory).
    pub fn held_reservations(&self, need_mb: u64, need_host_mb: u64) -> Vec<PoolReservation> {
        let mut held = self.reservations.clone();
        if self.tier == PlacementTier::Gpu {
            let on_gpu = on_gpu_mb(need_mb, need_host_mb);
            let host_mb = need_mb - on_gpu;
            for r in held.iter_mut() {
                r.mb = r.mb.max(if r.pool == POOL_MEM { host_mb } else { on_gpu });
            }
            if host_mb > 0 && !held.iter().any(|r| r.pool == POOL_MEM) {
                held.push(PoolReservation { pool: POOL_MEM.to_string(), mb: host_mb });
            }
            return held;
        }
        let reserved: u64 = held.iter().map(|r| r.mb).sum();
        if let Some(last) = held.last_mut() {
            last.mb += need_mb.saturating_sub(reserved);
        }
        held
    }
}

// ---------------------------------------------------------------------------
// nodes/<node>/model_runtime/{settings,status,models/<AppId>}
// ---------------------------------------------------------------------------

/// Written by local-models (`engine.select`, `device.set`). Detection runs only when it exists.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelRuntimeSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// engine id → `auto` or a backend (`cuda`, `rocm`, `vulkan`, `metal`, `cpu`).
    #[serde(default)]
    pub backends: BTreeMap<String, String>,
    /// pool name → the most local models may use there (MiB).
    #[serde(default)]
    pub pool_limits_mb: BTreeMap<String, u64>,
    /// Bump to ask the node to re-detect and verify the selected builds with the engine.
    #[serde(default)]
    pub detect_seq: u64,
    /// The engine the last `detect_seq` bump was for: only its builds may be downloaded for the check; the other
    /// engines are checked again only where their builds are already on the node. None: every engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detect_engine: Option<String>,
}

impl Default for ModelRuntimeSettings {
    fn default() -> Self {
        Self { enabled: true, backends: BTreeMap::new(), pool_limits_mb: BTreeMap::new(), detect_seq: 0, detect_engine: None }
    }
}

fn default_true() -> bool {
    true
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl ModelRuntimeSettings {
    pub fn backend_for(&self, engine: &str) -> &str {
        self.backends.get(engine).map(|s| s.as_str()).unwrap_or(DEVICE_AUTO)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Other,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelDevice {
    /// `gpu0`, `gpu1`, …
    pub id: String,
    pub vendor: GpuVendor,
    pub name: String,
    /// Dedicated memory; None for unified-memory GPUs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_mb: Option<u64>,
    /// Uses system memory (Apple Silicon, integrated GPUs): no pool of its own.
    #[serde(default)]
    pub unified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PoolKind {
    Mem,
    Gpu,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelPool {
    pub name: String,
    pub kind: PoolKind,
    pub total_mb: u64,
    /// Kept for the system.
    pub reserved_mb: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_mb: Option<u64>,
    /// min(total − reserved, limit): what the ledger uses.
    pub capacity_mb: u64,
    /// The device behind a GPU pool (`gpu0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

/// Default reserve kept for the system: memory max(2 GiB, 25 %), dedicated GPU 512 MiB.
pub fn default_pool_reserve_mb(kind: PoolKind, total_mb: u64) -> u64 {
    match kind {
        PoolKind::Mem => (total_mb / 4).max(2048).min(total_mb),
        PoolKind::Gpu => 512u64.min(total_mb),
    }
}

pub fn make_pool(name: &str, kind: PoolKind, total_mb: u64, limit_mb: Option<u64>, device: Option<String>) -> ModelPool {
    let reserved_mb = default_pool_reserve_mb(kind, total_mb);
    let mut capacity_mb = total_mb.saturating_sub(reserved_mb);
    if let Some(limit) = limit_mb {
        capacity_mb = capacity_mb.min(limit);
    }
    ModelPool { name: name.to_string(), kind, total_mb, reserved_mb, limit_mb, capacity_mb, device }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BuildState {
    #[default]
    NotDownloaded,
    Downloading,
    Ready,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProbeState {
    /// Level 1 only: looks usable, not verified with the engine.
    #[default]
    Candidate,
    Usable,
    Unusable,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BackendStatus {
    pub backend: String,
    pub build: String,
    #[serde(default)]
    pub build_state: BuildState,
    #[serde(default)]
    pub probe: ProbeState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Devices the engine listed (`--list-devices`), e.g. `CUDA0`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub engine_devices: Vec<String>,
    /// Bytes the build's online items still need to download here; 0 once ready.
    #[serde(default)]
    pub download_bytes: u64,
    /// Why the build cannot be had here whatever the hardware (`engine_outdated`, `not_in_package`); probe is
    /// `unusable` then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<LmUnavailable>,
    /// With `engine_outdated`: the ext-model-loader version the build needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineNodeStatus {
    /// `auto` or the backend the admin picked.
    pub requested: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// In auto order (first usable wins).
    #[serde(default)]
    pub backends: Vec<BackendStatus>,
}

impl EngineNodeStatus {
    pub fn selected_backend(&self) -> Option<&BackendStatus> {
        let selected = self.selected.as_deref()?;
        self.backends.iter().find(|b| b.backend == selected)
    }
}

/// Written by node_daemon. The scheduler reads only `pools`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelRuntimeStatus {
    pub schema: String,
    /// ext-tools platform name: `linux-x86_64`, `windows-x86_64`, `darwin-arm64`, …
    pub platform: String,
    /// The OS version builds check `min_os` against (macOS `26.2`); None where unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(default)]
    pub devices: Vec<ModelDevice>,
    #[serde(default)]
    pub pools: Vec<ModelPool>,
    #[serde(default)]
    pub engines: BTreeMap<String, EngineNodeStatus>,
    /// The settings `detect_seq` this status answers.
    #[serde(default)]
    pub detect_seq: u64,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelNodeState {
    #[default]
    Deploying,
    Deployed,
    Starting,
    Ready,
    Stopped,
    Failed,
}

/// `nodes/<node>/model_runtime/models/<AppId>`, written by node_daemon.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelNodeReport {
    pub state: ModelNodeState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    /// Measured after the first ready: memory the instance took (MiB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_mb: Option<u64>,
    #[serde(default)]
    pub last_start_at: u64,
    #[serde(default)]
    pub last_ready_at: u64,
    #[serde(default)]
    pub last_exit_at: u64,
    #[serde(default)]
    pub failures: u32,
    #[serde(default)]
    pub updated_at: u64,
    /// With `Failed`: what failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ModelFailure>,
    /// With `Deploying`: the engine build being downloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploying: Option<ModelDeployProgress>,
    /// When `measured_mb` was read (unix secs); 0 without a reading.
    #[serde(default)]
    pub measured_at: u64,
    /// The part of `measured_mb` held on the GPU; None for a CPU build, on unified memory (Apple), or when it cannot
    /// be told apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_gpu_mb: Option<u64>,
}

/// What a `Failed` node report is about.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelFailure {
    /// The deploy failed (engine build, weights): the node tries again after a backoff; a start cannot succeed
    /// before that, whenever it was asked for.
    Deploy,
    /// The engine did not get ready (exited, port taken): not started again until the target leaves `Started`.
    Start,
    /// The engine exited after it was ready: the node restarts it after a backoff.
    Exited,
}

/// A deploy under way: the engine build it downloads.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelDeployProgress {
    /// Engine build id (`linux-x86_64-cuda13`).
    pub build: String,
    pub size_bytes: u64,
    pub downloaded_bytes: u64,
}

// ---------------------------------------------------------------------------
// engine table
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineProtocol {
    /// AICC protocol client id.
    pub client: &'static str,
    /// AICC api type.
    pub api_type: &'static str,
    /// Path under the entry prefix, e.g. `/chat/completions`; on the engine it is `path_prefix + path`.
    pub path: &'static str,
    pub mode: ModelMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineBuild {
    pub id: &'static str,
    /// `linux-x86_64`, …
    pub platform: &'static str,
    pub backend: &'static str,
    /// ext-model-loader online items this build needs; the first one holds the engine binary.
    pub online_items: &'static [&'static str],
    /// Minimum NVIDIA driver (major.minor) for CUDA builds.
    pub min_driver: Option<&'static str>,
    /// Minimum OS version (`26.2` = macOS 26.2) the build's binaries load on.
    pub min_os: Option<&'static str>,
    /// The oldest ext-model-loader whose online items this build's launch arguments work with.
    pub min_package: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineDesc {
    pub id: &'static str,
    pub display_name: &'static str,
    pub formats: &'static [&'static str],
    pub protocols: &'static [EngineProtocol],
    /// JSON body field (or multipart form field) that names the model.
    pub model_field: &'static str,
    /// Prepended to a protocol path on the engine (an address only: the body is forwarded unchanged).
    pub path_prefix: &'static str,
    /// AICC capability names (`vision`, `json_schema`, …) no model on this engine has.
    pub unsupported_features: &'static [&'static str],
    /// Platforms where this engine measured faster than the others for the same model (§4.8 rule 3).
    pub preferred_on: &'static [&'static str],
    /// Pinned upstream version.
    pub version: &'static str,
    pub builds: &'static [EngineBuild],
    /// Registered only where a test build installed it; never offered by default.
    pub test_only: bool,
}

impl EngineDesc {
    pub fn reads_format(&self, format: &str) -> bool {
        self.formats.iter().any(|f| *f == format)
    }
    pub fn protocol_for_path(&self, path: &str) -> Option<&EngineProtocol> {
        self.protocols.iter().find(|p| p.path == path)
    }
    pub fn protocols_for_mode(&self, mode: ModelMode) -> impl Iterator<Item = &EngineProtocol> + '_ {
        self.protocols.iter().filter(move |p| p.mode == mode)
    }
    pub fn serves(&self, format: &str, mode: ModelMode) -> bool {
        self.reads_format(format) && self.protocols_for_mode(mode).next().is_some()
    }
    /// The path on the engine for an entry path.
    pub fn engine_path(&self, path: &str) -> String {
        format!("{}{path}", self.path_prefix)
    }
    pub fn builds_for<'a>(&'a self, platform: &'a str) -> impl Iterator<Item = &'a EngineBuild> + 'a {
        self.builds.iter().filter(move |b| b.platform == platform || b.platform == "*")
    }
    pub fn build(&self, id: &str) -> Option<&EngineBuild> {
        self.builds.iter().find(|b| b.id == id)
    }
}

pub const BACKEND_CUDA: &str = "cuda";
pub const BACKEND_ROCM: &str = "rocm";
pub const BACKEND_VULKAN: &str = "vulkan";
pub const BACKEND_METAL: &str = "metal";
pub const BACKEND_CPU: &str = "cpu";

const LLAMA_PROTOCOLS: &[EngineProtocol] = &[
    EngineProtocol { client: "legacy-openai-chat-completions", api_type: "llm", path: "/chat/completions", mode: ModelMode::Chat },
    EngineProtocol { client: "openai-embeddings", api_type: "embedding", path: "/embeddings", mode: ModelMode::Embedding },
    EngineProtocol { client: "rerank", api_type: "rerank", path: "/rerank", mode: ModelMode::Rerank },
    EngineProtocol { client: "llama-server-tts", api_type: "audio.tts", path: "/audio/speech", mode: ModelMode::Tts },
];

const LLAMA_BUILDS: &[EngineBuild] = &[
    EngineBuild { id: "linux-x86_64-cuda13", platform: "linux-x86_64", backend: BACKEND_CUDA, online_items: &["llama-cuda13", "cudart-cuda13"], min_driver: Some("580.65"), min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "linux-x86_64-cuda12", platform: "linux-x86_64", backend: BACKEND_CUDA, online_items: &["llama-cuda12", "cudart-cuda12"], min_driver: Some("570.26"), min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "linux-x86_64-rocm", platform: "linux-x86_64", backend: BACKEND_ROCM, online_items: &["llama-rocm"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "linux-x86_64-vulkan", platform: "linux-x86_64", backend: BACKEND_VULKAN, online_items: &["llama-vulkan"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "linux-x86_64-cpu", platform: "linux-x86_64", backend: BACKEND_CPU, online_items: &["llama-cpu"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "linux-aarch64-cuda13", platform: "linux-aarch64", backend: BACKEND_CUDA, online_items: &["llama-cuda13", "cudart-cuda13"], min_driver: Some("580.65"), min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "linux-aarch64-vulkan", platform: "linux-aarch64", backend: BACKEND_VULKAN, online_items: &["llama-vulkan"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "linux-aarch64-cpu", platform: "linux-aarch64", backend: BACKEND_CPU, online_items: &["llama-cpu"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "windows-x86_64-cuda13", platform: "windows-x86_64", backend: BACKEND_CUDA, online_items: &["llama-cuda13", "cudart-cuda13"], min_driver: Some("580.88"), min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "windows-x86_64-cuda12", platform: "windows-x86_64", backend: BACKEND_CUDA, online_items: &["llama-cuda12", "cudart-cuda12"], min_driver: Some("551.61"), min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "windows-x86_64-rocm", platform: "windows-x86_64", backend: BACKEND_ROCM, online_items: &["llama-rocm"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "windows-x86_64-vulkan", platform: "windows-x86_64", backend: BACKEND_VULKAN, online_items: &["llama-vulkan"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "windows-x86_64-cpu", platform: "windows-x86_64", backend: BACKEND_CPU, online_items: &["llama-cpu"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "darwin-arm64-metal", platform: "darwin-arm64", backend: BACKEND_METAL, online_items: &["llama-metal"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
    EngineBuild { id: "darwin-x86_64-cpu", platform: "darwin-x86_64", backend: BACKEND_CPU, online_items: &["llama-cpu"], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
];

const MLX_PROTOCOLS: &[EngineProtocol] = &[
    EngineProtocol { client: "legacy-openai-chat-completions", api_type: "llm", path: "/chat/completions", mode: ModelMode::Chat },
];

const MLX_BUILDS: &[EngineBuild] = &[
    EngineBuild { id: "darwin-arm64-metal", platform: "darwin-arm64", backend: BACKEND_METAL, online_items: &["mlx-serve"], min_driver: None, min_os: Some("26.2"), min_package: EXT_MODEL_LOADER_MIN_VERSION },
];

const TEST_ENGINE_PROTOCOLS: &[EngineProtocol] = &[
    EngineProtocol { client: "legacy-openai-chat-completions", api_type: "llm", path: "/chat/completions", mode: ModelMode::Chat },
    EngineProtocol { client: "legacy-openai-chat-completions", api_type: "llm", path: "/test/echo", mode: ModelMode::Chat },
];

const TEST_ENGINE_BUILDS: &[EngineBuild] = &[
    EngineBuild { id: "test-cpu", platform: "*", backend: BACKEND_CPU, online_items: &[], min_driver: None, min_os: None, min_package: EXT_MODEL_LOADER_MIN_VERSION },
];

pub const ENGINES: &[EngineDesc] = &[
    EngineDesc {
        id: ENGINE_LLAMA_CPP,
        display_name: "llama.cpp",
        formats: &["gguf"],
        protocols: LLAMA_PROTOCOLS,
        model_field: "model",
        path_prefix: "/v1",
        unsupported_features: &[],
        preferred_on: &[],
        version: "b12774",
        builds: LLAMA_BUILDS,
        test_only: false,
    },
    EngineDesc {
        id: ENGINE_MLX,
        display_name: "MLX (mlx-serve)",
        formats: &[MODEL_FORMAT_MLX],
        protocols: MLX_PROTOCOLS,
        model_field: "model",
        path_prefix: "/v1",
        unsupported_features: &[],
        // W0-3: Qwen3.5 4B generates about 38% faster than llama.cpp Metal on an M4.
        preferred_on: &["darwin-arm64"],
        version: "v26.11.4",
        builds: MLX_BUILDS,
        test_only: false,
    },
    EngineDesc {
        id: ENGINE_TEST,
        display_name: "Test engine",
        formats: &["gguf"],
        protocols: TEST_ENGINE_PROTOCOLS,
        model_field: "model",
        path_prefix: "",
        unsupported_features: &[],
        preferred_on: &[],
        version: "1",
        builds: TEST_ENGINE_BUILDS,
        test_only: true,
    },
];

pub fn engine_desc(id: &str) -> Option<&'static EngineDesc> {
    ENGINES.iter().find(|e| e.id == id)
}

/// Engines that read `format` and speak a protocol of `mode`, in table order; test engines only when `with_test`.
pub fn engines_for(format: &str, mode: ModelMode, with_test: bool) -> Vec<&'static EngineDesc> {
    ENGINES.iter().filter(|e| e.serves(format, mode) && (with_test || !e.test_only)).collect()
}

/// What a model cannot do on `engine`, for the entry's `/models` (AICC drops these capabilities):
/// web search everywhere, what the engine lacks, and image input for a file-format chat model
/// without an `mmproj` file.
pub fn model_unsupported_features(engine: &EngineDesc, format: &str, mode: ModelMode, files: &[ModelFile]) -> Vec<String> {
    let mut features: Vec<String> = std::iter::once(FEATURE_WEB_SEARCH)
        .chain(engine.unsupported_features.iter().copied())
        .map(str::to_string)
        .collect();
    if mode == ModelMode::Chat && !format_is_directory(format) && !files.iter().any(|f| f.role == MODEL_FILE_ROLE_MMPROJ) {
        features.push(FEATURE_VISION.to_string());
    }
    features.sort();
    features.dedup();
    features
}

/// `26.2` ≥ `26.2.0`; numeric components, missing ones are 0.
pub fn os_version_at_least(version: &str, min: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (have, want) = (parts(version), parts(min));
    for i in 0..have.len().max(want.len()) {
        let (h, w) = (have.get(i).copied().unwrap_or(0), want.get(i).copied().unwrap_or(0));
        if h != w {
            return h > w;
        }
    }
    true
}

/// Auto order of backends for a node's hardware (level-1 detection).
pub fn auto_backend_order(platform: &str, devices: &[ModelDevice]) -> Vec<&'static str> {
    let mut order = Vec::new();
    let has = |v: GpuVendor| devices.iter().any(|d| d.vendor == v);
    if platform == "darwin-arm64" {
        order.push(BACKEND_METAL);
    }
    if has(GpuVendor::Nvidia) {
        order.push(BACKEND_CUDA);
    }
    if has(GpuVendor::Amd) || has(GpuVendor::Intel) || has(GpuVendor::Nvidia) {
        order.push(BACKEND_VULKAN);
    }
    order.push(BACKEND_CPU);
    order
}

/// This machine's ext-tools platform name (`linux-x86_64`, `darwin-arm64`, …).
pub fn current_platform() -> String {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    crate::EXT_TOOLS_PLATFORMS
        .iter()
        .find(|p| p.os == os && p.arch == arch)
        .map(|p| p.name.to_string())
        .unwrap_or_else(|| format!("{os}-{arch}"))
}

// ---------------------------------------------------------------------------
// placement arithmetic — the one function the scheduler and local-models share
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolCap {
    pub name: String,
    pub kind: PoolKind,
    pub capacity_mb: u64,
}

impl From<&ModelPool> for PoolCap {
    fn from(p: &ModelPool) -> Self {
        Self { name: p.name.clone(), kind: p.kind, capacity_mb: p.capacity_mb }
    }
}

pub fn pool_caps(status: &ModelRuntimeStatus) -> Vec<PoolCap> {
    status.pools.iter().map(PoolCap::from).collect()
}

fn mem_pool(pools: &[PoolCap]) -> Option<&PoolCap> {
    pools.iter().find(|p| p.kind == PoolKind::Mem)
}

fn gpu_pools(pools: &[PoolCap]) -> impl Iterator<Item = &PoolCap> {
    pools.iter().filter(|p| p.kind == PoolKind::Gpu)
}

/// The part of `need_mb` a wholly-on-GPU run keeps on the card: all of it but `need_host_mb`.
fn on_gpu_mb(need_mb: u64, need_host_mb: u64) -> u64 {
    need_mb - need_host_mb.min(need_mb)
}

fn place_gpu_first(gpu: &PoolCap, mem: Option<&PoolCap>, need_mb: u64, need_host_mb: u64) -> Option<ModelPlacement> {
    let on_gpu = on_gpu_mb(need_mb, need_host_mb);
    if on_gpu <= gpu.capacity_mb {
        let host_mb = need_mb - on_gpu;
        let mut reservations = vec![PoolReservation { pool: gpu.name.clone(), mb: on_gpu }];
        if host_mb > 0 {
            let mem = mem.filter(|m| host_mb <= m.capacity_mb)?;
            reservations.push(PoolReservation { pool: mem.name.clone(), mb: host_mb });
        }
        return Some(ModelPlacement { tier: PlacementTier::Gpu, reservations });
    }
    let mem = mem?;
    if gpu.capacity_mb > 0 && need_mb <= gpu.capacity_mb + mem.capacity_mb {
        return Some(ModelPlacement {
            tier: PlacementTier::Partial,
            reservations: vec![
                PoolReservation { pool: gpu.name.clone(), mb: gpu.capacity_mb },
                PoolReservation { pool: mem.name.clone(), mb: need_mb - gpu.capacity_mb },
            ],
        });
    }
    None
}

/// How a model of `need_mb` goes onto one node, by capacity (not by what is free now). On a GPU (`gpu` tier) its
/// `need_host_mb` goes in system memory and the rest on the card; `partial` and `cpu` book `need_mb` as one number.
/// `device` is `auto`, `mem` (CPU only) or a GPU pool name.
pub fn place_on_node(pools: &[PoolCap], need_mb: u64, need_host_mb: u64, device: &str) -> Option<ModelPlacement> {
    let mem = mem_pool(pools);
    let cpu = || {
        let mem = mem?;
        (need_mb <= mem.capacity_mb).then(|| ModelPlacement {
            tier: PlacementTier::Cpu,
            reservations: vec![PoolReservation { pool: mem.name.clone(), mb: need_mb }],
        })
    };
    if device == POOL_MEM || device == BACKEND_CPU {
        return cpu();
    }
    if device != DEVICE_AUTO {
        let gpu = gpu_pools(pools).find(|p| p.name == device)?;
        return place_gpu_first(gpu, mem, need_mb, need_host_mb);
    }
    let on_gpu = on_gpu_mb(need_mb, need_host_mb);
    if let Some(gpu) = gpu_pools(pools).filter(|g| on_gpu <= g.capacity_mb).min_by(|a, b| {
        a.capacity_mb.cmp(&b.capacity_mb).then_with(|| a.name.cmp(&b.name))
    }) {
        if let Some(p) = place_gpu_first(gpu, mem, need_mb, need_host_mb) {
            return Some(p);
        }
    }
    if let Some(gpu) = gpu_pools(pools)
        .filter(|g| g.capacity_mb > 0)
        .max_by(|a, b| a.capacity_mb.cmp(&b.capacity_mb).then_with(|| b.name.cmp(&a.name)))
    {
        if let Some(p) = place_gpu_first(gpu, mem, need_mb, need_host_mb) {
            return Some(p);
        }
    }
    cpu()
}

/// Whether an existing allocation still holds under the current capacities and request.
pub fn alloc_still_valid(pools: &[PoolCap], alloc: &ModelInstanceAlloc, need_mb: u64, need_host_mb: u64, device: &str) -> bool {
    if alloc.need_mb != need_mb || alloc.need_host_mb != need_host_mb || alloc.device != device {
        return false;
    }
    let total: u64 = alloc.reservations.iter().map(|r| r.mb).sum();
    if total != need_mb {
        return false;
    }
    alloc.reservations.iter().all(|r| pools.iter().any(|p| p.name == r.pool && r.mb <= p.capacity_mb))
}

/// Whether model Apps may go on a node, for the scheduler and local-models alike: the administrator did not turn local
/// models off there (its settings, not the status the node wrote last; no settings counts as on) and the device says
/// it is Ready (`devices/<node>/info` `state`, Ready when absent).
pub fn model_node_usable(settings: Option<&ModelRuntimeSettings>, device_state: Option<&str>) -> bool {
    settings.is_none_or(|s| s.enabled) && device_state.is_none_or(|state| state == "Ready")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodePools {
    pub node_id: String,
    /// The node has a status and the admin did not turn local models off there.
    pub enabled: bool,
    pub pools: Vec<PoolCap>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeChoice {
    pub node_id: String,
    pub placement: ModelPlacement,
}

/// Picks a node that can hold the model by capacity: a full GPU fit first, then partial, then CPU.
pub fn choose_node(nodes: &[NodePools], need_mb: u64, need_host_mb: u64, device: &str) -> Option<NodeChoice> {
    nodes
        .iter()
        .filter(|n| n.enabled)
        .filter_map(|n| {
            place_on_node(&n.pools, need_mb, need_host_mb, device).map(|placement| NodeChoice { node_id: n.node_id.clone(), placement })
        })
        .min_by(|a, b| a.placement.tier.cmp(&b.placement.tier).then_with(|| a.node_id.cmp(&b.node_id)))
}

/// One model App on a node, as the ledger sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerApp {
    pub app_id: String,
    pub reservations: Vec<PoolReservation>,
    /// The instance is running now (target state started).
    pub running: bool,
    /// The spec asks for running.
    pub wants_running: bool,
    pub requested_at: u64,
}

/// Which waiting instances on one node to activate this round.
/// Running instances that stay running hold their reservations; waiting ones are taken
/// first come first served; a waiting app that does not fit blocks later apps on the
/// same pools; unrelated pools do not affect each other; nothing is preempted.
pub fn plan_activations(pools: &[PoolCap], apps: &[LedgerApp]) -> Vec<String> {
    let mut used: BTreeMap<&str, u64> = BTreeMap::new();
    for app in apps.iter().filter(|a| a.running && a.wants_running) {
        for r in &app.reservations {
            *used.entry(r.pool.as_str()).or_default() += r.mb;
        }
    }
    let mut waiting: Vec<&LedgerApp> = apps.iter().filter(|a| !a.running && a.wants_running).collect();
    waiting.sort_by(|a, b| a.requested_at.cmp(&b.requested_at).then_with(|| a.app_id.cmp(&b.app_id)));
    let mut blocked: Vec<&str> = Vec::new();
    let mut activate = Vec::new();
    for app in waiting {
        if app.reservations.iter().any(|r| blocked.contains(&r.pool.as_str())) {
            for r in &app.reservations {
                blocked.push(r.pool.as_str());
            }
            continue;
        }
        let fits = app.reservations.iter().all(|r| {
            let cap = pools.iter().find(|p| p.name == r.pool).map(|p| p.capacity_mb).unwrap_or(0);
            used.get(r.pool.as_str()).copied().unwrap_or(0) + r.mb <= cap
        });
        if fits {
            for r in &app.reservations {
                *used.entry(r.pool.as_str()).or_default() += r.mb;
            }
            activate.push(app.app_id.clone());
        } else {
            for r in &app.reservations {
                blocked.push(r.pool.as_str());
            }
        }
    }
    activate
}

/// Something holding pool memory, and when it will give it back (None: never, e.g. keep_loaded).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occupant {
    pub app_id: String,
    pub reservations: Vec<PoolReservation>,
    pub release_at: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    Now,
    At(u64),
    Never,
}

/// The earliest time `wanted` fits, given who occupies the pools and when they leave.
pub fn earliest_available(pools: &[PoolCap], wanted: &[PoolReservation], occupants: &[Occupant], now: u64) -> Availability {
    let cap = |pool: &str| pools.iter().find(|p| p.name == pool).map(|p| p.capacity_mb).unwrap_or(0);
    if wanted.iter().any(|r| r.mb > cap(&r.pool)) {
        return Availability::Never;
    }
    let relevant: Vec<&Occupant> = occupants
        .iter()
        .filter(|o| o.reservations.iter().any(|r| wanted.iter().any(|w| w.pool == r.pool)))
        .collect();
    let fits = |gone: &dyn Fn(&Occupant) -> bool| {
        wanted.iter().all(|w| {
            let used: u64 = relevant
                .iter()
                .filter(|o| !gone(o))
                .flat_map(|o| o.reservations.iter())
                .filter(|r| r.pool == w.pool)
                .map(|r| r.mb)
                .sum();
            used + w.mb <= cap(&w.pool)
        })
    };
    if fits(&|_| false) {
        return Availability::Now;
    }
    let mut times: Vec<u64> = relevant.iter().filter_map(|o| o.release_at).map(|t| t.max(now)).collect();
    times.sort_unstable();
    times.dedup();
    for t in times {
        if fits(&|o: &Occupant| o.release_at.map(|r| r.max(now) <= t).unwrap_or(false)) {
            return Availability::At(t);
        }
    }
    Availability::Never
}

/// The install-time fit judgement for one node (§4.6).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FitClass {
    /// Fits entirely in one GPU pool.
    Gpu,
    /// Runs, partly on the CPU (slower).
    Partial,
    /// Runs on the CPU (node has no dedicated GPU pool that helps).
    Cpu,
    /// Not enough memory even with both pools.
    NoFit,
}

/// At install time the need is the estimate, one number with no host part known yet.
pub fn fit_class(pools: &[PoolCap], need_mb: u64, device: &str) -> FitClass {
    match place_on_node(pools, need_mb, 0, device) {
        Some(p) => match p.tier {
            PlacementTier::Gpu => FitClass::Gpu,
            PlacementTier::Partial => FitClass::Partial,
            PlacementTier::Cpu => FitClass::Cpu,
        },
        None => FitClass::NoFit,
    }
}

// ---------------------------------------------------------------------------
// local-models settings, kRPC and entry errors
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LoadPolicy {
    #[default]
    OnDemand,
    KeepLoaded,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalModelsDefaults {
    pub idle_exit_secs: u64,
    pub start_deadline_secs: u64,
    pub load_timeout_secs: u64,
}

impl Default for LocalModelsDefaults {
    fn default() -> Self {
        Self {
            idle_exit_secs: MODEL_IDLE_EXIT_DEFAULT_SECS,
            start_deadline_secs: MODEL_START_DEADLINE_DEFAULT_SECS,
            load_timeout_secs: MODEL_LOAD_TIMEOUT_DEFAULT_SECS,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelEntrySettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_exit_secs: Option<u64>,
    #[serde(default)]
    pub load_policy: LoadPolicy,
    /// The engine chosen at deploy time (`deploy.prepare`); used when the model's spec is filled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
}

/// `services/local-models/settings`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LocalModelsSettings {
    pub schema: String,
    /// Bearer key AICC uses on the entry; generated on first start.
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub defaults: LocalModelsDefaults,
    /// AppId → per-model entry settings.
    #[serde(default)]
    pub models: BTreeMap<String, ModelEntrySettings>,
    /// What local-models set up in AICC so that installed models can be used.
    #[serde(default)]
    pub aicc_grants: LmAiccGrants,
}

impl Default for LocalModelsSettings {
    fn default() -> Self {
        Self {
            schema: LOCAL_MODELS_SETTINGS_SCHEMA.to_string(),
            api_key: String::new(),
            defaults: LocalModelsDefaults::default(),
            models: BTreeMap::new(),
            aicc_grants: LmAiccGrants::default(),
        }
    }
}

/// Price entries and visibility local-models wrote into AICC for installed models (design/aicc/local_models.md §10).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LmAiccGrants {
    /// `exact:<served_name>@local` entries it wrote at 0; deleted with the model while they are still 0.
    #[serde(default)]
    pub prices: std::collections::BTreeSet<String>,
    /// Users whose `user:<id>` policy it made `local` visible in, or found already deciding about `local`.
    #[serde(default)]
    pub visibility: std::collections::BTreeSet<String>,
}

pub const LM_METHOD_HARDWARE_GET: &str = "hardware.get";
pub const LM_METHOD_ENGINE_LIST: &str = "engine.list";
pub const LM_METHOD_ENGINE_SELECT: &str = "engine.select";
pub const LM_METHOD_DEVICE_SET: &str = "device.set";
pub const LM_METHOD_CATALOG_LIST: &str = "catalog.list";
pub const LM_METHOD_MODEL_LIST: &str = "model.list";
pub const LM_METHOD_MODEL_SET: &str = "model.set";
pub const LM_METHOD_MODEL_LOAD: &str = "model.load";
pub const LM_METHOD_MODEL_UNLOAD: &str = "model.unload";
pub const LM_METHOD_DEPLOY_OPTIONS: &str = "deploy.options";
pub const LM_METHOD_DEPLOY_PREPARE: &str = "deploy.prepare";

/// Params of methods that may target one node; None = every node.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LmNodeQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LmNodeHardware {
    pub node_id: String,
    /// None until node_daemon wrote a status (settings exist but no detection yet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ModelRuntimeStatus>,
    pub settings: ModelRuntimeSettings,
}

/// `hardware.get` result.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LmHardwareResult {
    pub nodes: Vec<LmNodeHardware>,
    /// The node model Apps run on (where `local-models` runs); the others are read only.
    pub model_node: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmEngineProtocolView {
    pub client: String,
    pub api_type: String,
    pub path: String,
    pub mode: ModelMode,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmEngineView {
    pub id: String,
    pub display_name: String,
    pub version: String,
    pub formats: Vec<String>,
    pub protocols: Vec<LmEngineProtocolView>,
    /// From the node status; None when the node has not reported this engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<EngineNodeStatus>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmNodeEngines {
    pub node_id: String,
    pub engines: Vec<LmEngineView>,
}

/// `engine.list` result.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LmEngineListResult {
    pub nodes: Vec<LmNodeEngines>,
}

/// `engine.select` params. `backend` is `auto` or a backend id; `detect` asks the node to verify again.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmEngineSelectRequest {
    pub node_id: String,
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default)]
    pub detect: bool,
}

/// `device.set` params: the most local models may use in one pool; None clears the limit.
/// `enabled` turns local models on/off for the node.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmDeviceSetRequest {
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmNodeFit {
    pub node_id: String,
    pub fit: FitClass,
    pub need_mb: u64,
}

/// One installable model App from the `local-models` feed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LmCatalogEntry {
    pub app_did: String,
    pub app_id: String,
    pub show_name: String,
    pub version: String,
    pub catalog: ModelCatalogRef,
    pub variant: String,
    pub format: String,
    pub mode: ModelMode,
    /// Total bytes of the weight directory.
    pub size_bytes: u64,
    pub license: ModelLicense,
    /// Engines that read this format (test engine only where a node reports it).
    pub engines: Vec<String>,
    pub fits: Vec<LmNodeFit>,
    /// Installed model App ids (any owner) for this app_did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installed_app_instances: Vec<String>,
    /// Another variant of the same catalog model is installed (UI allows one per catalog model, P6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sibling_installed: Option<String>,
    /// Origin of the feed item: preinstalled | publisher:<did> | local:<layer>.
    pub origin: String,
    /// Deploy options of this model App (`deploy_options`), one per engine × node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<LmDeployOption>,
}

/// `catalog.list` result.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LmCatalogResult {
    pub items: Vec<LmCatalogEntry>,
    pub feed_generation: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LmModelState {
    #[default]
    Stopped,
    /// Requested, the scheduler has not activated it.
    Waiting,
    /// Activated, the engine is not ready.
    Starting,
    Ready,
    Busy,
    Stopping,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmBlocker {
    pub served_name: String,
    pub app_id: String,
    /// Unix secs when it is expected to give the memory back; None = never (keep_loaded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_at: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LmWaitInfo {
    #[serde(default)]
    pub blockers: Vec<LmBlocker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_at: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmModelSettingsView {
    pub engine: String,
    pub device: String,
    pub ctx_size: u32,
    pub parallel: u32,
    pub idle_exit_secs: u64,
    pub load_policy: LoadPolicy,
}

/// One installed model App (`model.list`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmModelEntry {
    pub app_id: String,
    pub app_instance_id: String,
    pub owner_user_id: String,
    pub app_did: String,
    pub show_name: String,
    pub served_name: String,
    /// `<served_name>@local`, the AICC exact model name.
    pub exact_model: String,
    pub catalog: ModelCatalogRef,
    pub variant: String,
    pub mode: ModelMode,
    pub size_bytes: u64,
    pub state: LmModelState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default)]
    pub reservations: Vec<PoolReservation>,
    pub need_mb: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<u64>,
    #[serde(default)]
    pub in_flight: u32,
    pub settings: LmModelSettingsView,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<LmWaitInfo>,
    /// A second install of the same App (P6 / §4.3): listed, not served.
    #[serde(default)]
    pub shadowed: bool,
    /// The node's deploy of this model, while it is under way or after it failed (from the node report), whatever
    /// the model's state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy: Option<LmDeployView>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LmDeployState {
    /// The node is deploying it: downloading an engine build (`progress`) or waiting for the weights.
    Deploying,
    /// The deploy failed (`reason`); the node tries again after a backoff, `engine.select` with `detect` asks now.
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmDeployView {
    pub node_id: String,
    pub state: LmDeployState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<ModelDeployProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `model.list` result.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LmModelListResult {
    pub models: Vec<LmModelEntry>,
}

/// `model.set` params; only the given fields change. `idle_exit_secs` < 60 is rejected.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LmModelSetRequest {
    pub app_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_exit_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_policy: Option<LoadPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctx_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel: Option<u32>,
}

/// `model.set` result. When the new engine cannot read the installed weights, nothing changes and
/// `needs_format` names the format the engine reads (the UI guides to another model App).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmModelSetResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_format: Option<Vec<String>>,
    pub model: Option<LmModelEntry>,
}

/// `model.load` / `model.unload` params.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmModelRef {
    pub app_id: String,
}

/// The `model` addition to `apps.inspect`'s plan status for model Apps (Control Panel).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ModelInspectInfo {
    pub size_bytes: u64,
    /// Bytes of the weights not yet on this Zone's disk: what the disk check compares.
    #[serde(default)]
    pub download_bytes: u64,
    /// The engine the model will run on: chosen at deploy time, else the recommended one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<LmEngineChoice>,
    /// Free space where the weights land (`data/cache`); None if unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_free_bytes: Option<u64>,
    pub catalog: ModelCatalogRef,
    pub variant: String,
    pub license: ModelLicense,
    pub need_mb: u64,
    /// Per node, by capacity. Empty when no node has reported model hardware yet.
    #[serde(default)]
    pub fits: Vec<LmNodeFit>,
    /// Set when no engine can run this variant on any node (the blocker `no_engine`): every engine and node, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_engine: Vec<LmDeployOption>,
    /// Another variant of the same catalog model is installed (the blocker `model_variant_installed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_installed: Option<LmInstalledVariant>,
}

/// A model App installed in the Zone that another variant of its catalog model may not be installed beside.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmInstalledVariant {
    pub catalog_id: String,
    pub app_id: String,
    pub variant: String,
}

/// The engine shown in the install dialog.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmEngineChoice {
    pub engine: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    /// Chosen in the model page (`deploy.prepare`) rather than recommended.
    #[serde(default)]
    pub chosen: bool,
}

// ---------------------------------------------------------------------------
// deploy options and the recommendation (§4.8)
// ---------------------------------------------------------------------------

/// One model App (variant) of a catalog model, as `deploy_options` needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct DeployVariant {
    pub app_did: String,
    pub app_id: String,
    pub variant: String,
    pub format: String,
    pub mode: ModelMode,
    pub size_bytes: u64,
    pub need_mb: u64,
}

/// Why an option cannot be used.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LmUnavailable {
    /// The engine has no build for this node's platform (`requires`: the platforms it has).
    Platform,
    /// The node's OS is older than the build needs (`requires`: the version).
    OsVersion,
    /// The node turned local models off.
    NodeDisabled,
    /// The node has not reported its hardware yet.
    NotDetected,
    /// Every build was probed and none works here (`detail`: the engine's reason).
    EngineUnusable,
    /// The node's ext-model-loader is older than the build needs (`requires`: the version).
    EngineOutdated,
    /// The node's ext-model-loader does not carry the build's online items.
    NotInPackage,
}

/// Why the recommended option won.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LmRecommendReason {
    /// No other engine can run it here.
    OnlyChoice,
    /// More of it fits on the GPU than with the other engines.
    BetterFit,
    /// The engine measured faster on this platform.
    FasterHere,
    /// Fewer unsupported features (images, JSON Schema, …).
    MoreFeatures,
    /// Even on all counts; the first engine of the table.
    Default,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmDeployOption {
    pub engine: String,
    pub engine_name: String,
    pub app_did: String,
    pub app_id: String,
    pub variant: String,
    pub format: String,
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    pub fit: FitClass,
    pub need_mb: u64,
    pub size_bytes: u64,
    /// Engine bytes still to download on this node before the first start; 0 when present.
    pub engine_download_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsupported_features: Vec<String>,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<LmUnavailable>,
    /// Platforms (`Platform`) or OS version (`OsVersion`) the option requires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<LmRecommendReason>,
}

/// `deploy.options` params: the catalog model whose variants to compare.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmDeployOptionsRequest {
    pub catalog: ModelCatalogRef,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LmDeployOptionsResult {
    pub options: Vec<LmDeployOption>,
}

/// `deploy.prepare` params: remember `engine` for the model App before it is installed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmDeployPrepareRequest {
    pub app_did: String,
    pub engine: String,
}

/// What the system install dialog is opened with.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LmDeployPrepareResult {
    pub app_did: String,
    pub app_id: String,
    pub engine: String,
}

fn fit_rank(fit: FitClass) -> u8 {
    match fit {
        FitClass::Gpu => 0,
        FitClass::Partial => 1,
        FitClass::Cpu => 2,
        FitClass::NoFit => 3,
    }
}

/// The backend an engine would use on a node: the selected one, else the first not known unusable.
fn engine_backend(status: &EngineNodeStatus) -> Option<&BackendStatus> {
    let usable = |b: &&BackendStatus| b.probe != ProbeState::Unusable && b.unavailable.is_none();
    status.selected_backend().filter(usable).or_else(|| status.backends.iter().find(usable))
}

/// Every engine × variant × node, unusable ones with the reason, and exactly one recommended per
/// catalog model when anything is usable (§4.8). `nodes` are the nodes' `model_runtime` status
/// (None before the first detection) and whether local models are enabled there.
pub fn deploy_options(variants: &[DeployVariant], nodes: &[(String, Option<ModelRuntimeStatus>)], with_test: bool) -> Vec<LmDeployOption> {
    let mut options = Vec::new();
    for variant in variants {
        for engine in engines_for(&variant.format, variant.mode, with_test) {
            for (node_id, status) in nodes {
                let mut option = LmDeployOption {
                    engine: engine.id.to_string(),
                    engine_name: engine.display_name.to_string(),
                    app_did: variant.app_did.clone(),
                    app_id: variant.app_id.clone(),
                    variant: variant.variant.clone(),
                    format: variant.format.clone(),
                    node_id: node_id.clone(),
                    backend: None,
                    fit: FitClass::NoFit,
                    need_mb: variant.need_mb,
                    size_bytes: variant.size_bytes,
                    engine_download_bytes: 0,
                    unsupported_features: engine.unsupported_features.iter().map(|f| f.to_string()).collect(),
                    available: false,
                    unavailable: None,
                    requires: None,
                    detail: None,
                    recommended: false,
                    reason: None,
                };
                let Some(status) = status else {
                    option.unavailable = Some(LmUnavailable::NotDetected);
                    options.push(option);
                    continue;
                };
                option.fit = fit_class(&pool_caps(status), variant.need_mb, DEVICE_AUTO);
                let builds: Vec<&EngineBuild> = engine.builds_for(&status.platform).collect();
                if builds.is_empty() {
                    let mut platforms: Vec<&str> = engine.builds.iter().map(|b| b.platform).collect();
                    platforms.dedup();
                    option.unavailable = Some(LmUnavailable::Platform);
                    option.requires = Some(platforms.join(","));
                } else if let Some(min) = builds.iter().filter_map(|b| b.min_os).find(|min| {
                    status.os_version.as_deref().is_some_and(|v| !os_version_at_least(v, min))
                }) {
                    option.unavailable = Some(LmUnavailable::OsVersion);
                    option.requires = Some(min.to_string());
                } else if !status.enabled {
                    option.unavailable = Some(LmUnavailable::NodeDisabled);
                } else {
                    match status.engines.get(engine.id) {
                        Some(engine_status) => match engine_backend(engine_status) {
                            Some(backend) => {
                                option.available = true;
                                option.backend = Some(backend.backend.clone());
                                option.engine_download_bytes =
                                    if backend.build_state == BuildState::Ready { 0 } else { backend.download_bytes };
                            }
                            None => {
                                // A package problem says what to do about it (upgrade ext-model-loader); otherwise the
                                // engine's own reason.
                                let package = engine_status.backends.iter().find(|b| b.unavailable.is_some());
                                option.unavailable = Some(package.and_then(|b| b.unavailable).unwrap_or(LmUnavailable::EngineUnusable));
                                option.requires = package.and_then(|b| b.requires.clone());
                                option.detail = package
                                    .and_then(|b| b.reason.clone())
                                    .or_else(|| engine_status.reason.clone())
                                    .or_else(|| engine_status.backends.iter().find_map(|b| b.reason.clone()));
                            }
                        },
                        None => option.unavailable = Some(LmUnavailable::NotDetected),
                    }
                }
                options.push(option);
            }
        }
    }
    let platforms: BTreeMap<&str, &str> = nodes
        .iter()
        .filter_map(|(node, status)| status.as_ref().map(|s| (node.as_str(), s.platform.as_str())))
        .collect();
    recommend(&mut options, &platforms);
    options
}

fn engine_order(id: &str) -> usize {
    ENGINES.iter().position(|e| e.id == id).unwrap_or(usize::MAX)
}

fn preferred_here(option: &LmDeployOption, nodes_platform: &BTreeMap<&str, &str>) -> bool {
    let platform = nodes_platform.get(option.node_id.as_str()).copied().unwrap_or_default();
    engine_desc(&option.engine).is_some_and(|e| e.preferred_on.contains(&platform))
}

fn recommend(options: &mut [LmDeployOption], platforms: &BTreeMap<&str, &str>) {
    let best_of = |filter: &dyn Fn(&LmDeployOption) -> bool| {
        (0..options.len())
            .filter(|&i| options[i].available && filter(&options[i]))
            .min_by(|&a, &b| compare_options(&options[a], &options[b], platforms))
    };
    let Some(best) = best_of(&|_| true) else {
        return;
    };
    let engine = options[best].engine.clone();
    let reason = match best_of(&|o| o.engine != engine) {
        None => LmRecommendReason::OnlyChoice,
        Some(rival) => {
            let (a, b) = (&options[best], &options[rival]);
            if fit_rank(a.fit) != fit_rank(b.fit) {
                LmRecommendReason::BetterFit
            } else if preferred_here(a, platforms) != preferred_here(b, platforms) {
                LmRecommendReason::FasterHere
            } else if a.unsupported_features.len() != b.unsupported_features.len() {
                LmRecommendReason::MoreFeatures
            } else {
                LmRecommendReason::Default
            }
        }
    };
    options[best].recommended = true;
    options[best].reason = Some(reason);
}

/// The engine to fill a model's spec with when nothing was chosen (§4.8): the recommended option
/// for this variant, else the first engine that serves it.
pub fn default_engine_for(options: &[LmDeployOption], app_did: &str, format: &str, mode: ModelMode) -> Option<String> {
    let mine: Vec<&LmDeployOption> = options.iter().filter(|o| o.app_did == app_did).collect();
    mine.iter()
        .find(|o| o.recommended)
        .or_else(|| mine.iter().find(|o| o.available))
        .map(|o| o.engine.clone())
        .or_else(|| engines_for(format, mode, false).first().map(|e| e.id.to_string()))
}

/// Orders options best first by §4.8: usable, fit, the engine's platform preference, fewer
/// unsupported features, the engine table order, then the bigger variant.
fn compare_options(a: &LmDeployOption, b: &LmDeployOption, platforms: &BTreeMap<&str, &str>) -> std::cmp::Ordering {
    b.available
        .cmp(&a.available)
        .then(fit_rank(a.fit).cmp(&fit_rank(b.fit)))
        .then(preferred_here(b, platforms).cmp(&preferred_here(a, platforms)))
        .then(a.unsupported_features.len().cmp(&b.unsupported_features.len()))
        .then(engine_order(&a.engine).cmp(&engine_order(&b.engine)))
        .then(b.size_bytes.cmp(&a.size_bytes))
}

// entry error codes (OpenAI error body `{"error":{"code","message","type"}}`)
pub const LM_ERR_INVALID_API_KEY: &str = "invalid_api_key"; // 401
pub const LM_ERR_MODEL_NOT_INSTALLED: &str = "model_not_installed"; // 404
pub const LM_ERR_UNSUPPORTED_ENDPOINT: &str = "unsupported_endpoint"; // 404
pub const LM_ERR_RESOURCE_BUSY: &str = "resource_busy"; // 503 + Retry-After
pub const LM_ERR_INSUFFICIENT_MEMORY: &str = "insufficient_memory"; // 503
pub const LM_ERR_MODEL_LOAD_TIMEOUT: &str = "model_load_timeout"; // 503
pub const LM_ERR_ENGINE_FAILED: &str = "engine_failed"; // 502
/// Request body cap on the entry.
pub const LM_MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

/// Served name for a newly installed model App: the catalog id for the first variant of a
/// catalog model, `<catalog id>-<variant>` when another App already uses the catalog id.
pub fn served_name_for(catalog_id: &str, variant: &str, taken: &[&str]) -> String {
    if !taken.contains(&catalog_id) {
        return catalog_id.to_string();
    }
    let base = format!("{catalog_id}-{}", variant.to_ascii_lowercase());
    if !taken.contains(&base.as_str()) {
        return base;
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if !taken.contains(&candidate.as_str()) {
            return candidate;
        }
        n += 1;
    }
}

/// App name (DID label) of an official model App: `<catalog id>-<variant>` with `.`/`_` → `-`.
/// The App DID is `did:bns:<this>.buckyos`.
pub fn model_app_name(catalog_id: &str, variant: &str) -> String {
    format!("{catalog_id}-{variant}")
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pools(gpu: &[(&str, u64)], mem: u64) -> Vec<PoolCap> {
        let mut out: Vec<PoolCap> =
            gpu.iter().map(|(n, c)| PoolCap { name: n.to_string(), kind: PoolKind::Gpu, capacity_mb: *c }).collect();
        out.push(PoolCap { name: POOL_MEM.to_string(), kind: PoolKind::Mem, capacity_mb: mem });
        out
    }

    fn app(id: &str, pool: &str, mb: u64, running: bool, wants: bool, at: u64) -> LedgerApp {
        LedgerApp {
            app_id: id.to_string(),
            reservations: vec![PoolReservation { pool: pool.to_string(), mb }],
            running,
            wants_running: wants,
            requested_at: at,
        }
    }

    #[test]
    fn a_running_model_is_not_suspended_for_a_newcomer() {
        let p = pools(&[("gpu0", 10_000)], 4_000);
        let apps = vec![app("a", "gpu0", 8_000, true, true, 1), app("b", "gpu0", 8_000, false, true, 2)];
        assert!(plan_activations(&p, &apps).is_empty());
    }

    #[test]
    fn releasing_a_frees_the_pool_for_b() {
        let p = pools(&[("gpu0", 10_000)], 4_000);
        let apps = vec![app("a", "gpu0", 8_000, true, false, 1), app("b", "gpu0", 8_000, false, true, 2)];
        assert_eq!(plan_activations(&p, &apps), vec!["b".to_string()]);
    }

    #[test]
    fn waiting_requests_are_first_come_first_served() {
        let p = pools(&[("gpu0", 10_000)], 4_000);
        let apps = vec![
            app("a", "gpu0", 6_000, true, true, 1),
            app("b", "gpu0", 6_000, false, true, 2),
            app("c", "gpu0", 3_000, false, true, 3),
        ];
        assert!(plan_activations(&p, &apps).is_empty(), "c fits but must not pass b");
        let apps = vec![app("b", "gpu0", 6_000, false, true, 2), app("c", "gpu0", 3_000, false, true, 3)];
        assert_eq!(plan_activations(&p, &apps), vec!["b".to_string(), "c".to_string()]);
    }

    #[test]
    fn unrelated_pools_do_not_block_each_other() {
        let p = pools(&[("gpu0", 10_000), ("gpu1", 10_000)], 4_000);
        let apps = vec![
            app("a", "gpu0", 8_000, true, true, 1),
            app("b", "gpu0", 8_000, false, true, 2),
            app("c", "gpu1", 8_000, false, true, 3),
        ];
        assert_eq!(plan_activations(&p, &apps), vec!["c".to_string()]);
    }

    #[test]
    fn auto_prefers_full_gpu_then_partial_then_cpu() {
        let p = pools(&[("gpu0", 10_000)], 20_000);
        assert_eq!(place_on_node(&p, 9_000, 0, DEVICE_AUTO).unwrap().tier, PlacementTier::Gpu);
        let partial = place_on_node(&p, 15_000, 0, DEVICE_AUTO).unwrap();
        assert_eq!(partial.tier, PlacementTier::Partial);
        assert_eq!(
            partial.reservations,
            vec![
                PoolReservation { pool: "gpu0".into(), mb: 10_000 },
                PoolReservation { pool: POOL_MEM.into(), mb: 5_000 }
            ]
        );
        assert!(place_on_node(&p, 40_000, 0, DEVICE_AUTO).is_none());
        assert_eq!(place_on_node(&p, 9_000, 0, POOL_MEM).unwrap().tier, PlacementTier::Cpu);
        assert_eq!(fit_class(&p, 15_000, DEVICE_AUTO), FitClass::Partial);
        assert_eq!(fit_class(&p, 40_000, DEVICE_AUTO), FitClass::NoFit);
    }

    #[test]
    fn unified_memory_nodes_only_book_system_memory() {
        let p = pools(&[], 24_000);
        let placed = place_on_node(&p, 9_000, 0, DEVICE_AUTO).unwrap();
        assert_eq!(placed.tier, PlacementTier::Cpu);
        assert_eq!(placed.reservations, vec![PoolReservation { pool: POOL_MEM.into(), mb: 9_000 }]);
        assert_eq!(fit_class(&p, 9_000, DEVICE_AUTO), FitClass::Cpu);
    }

    #[test]
    fn an_allocation_is_redone_when_need_or_capacity_changes() {
        let p = pools(&[("gpu0", 10_000)], 20_000);
        let placed = place_on_node(&p, 9_000, 0, DEVICE_AUTO).unwrap();
        let alloc = ModelInstanceAlloc::from_placement(&placed, 9_000, 0, DEVICE_AUTO);
        assert!(alloc_still_valid(&p, &alloc, 9_000, 0, DEVICE_AUTO));
        assert!(!alloc_still_valid(&p, &alloc, 11_000, 0, DEVICE_AUTO));
        assert!(!alloc_still_valid(&pools(&[("gpu0", 8_000)], 20_000), &alloc, 9_000, 0, DEVICE_AUTO));
        assert!(!alloc_still_valid(&p, &alloc, 9_000, 0, POOL_MEM));
    }

    /// K5: a GPU model's reading is its resident memory plus what it holds on the card. The part that stays in system
    /// memory is booked there, so a model read a little over the card (800 + 11100 on 11776) stays `gpu`.
    #[test]
    fn a_gpu_model_books_its_host_part_in_memory() {
        let p = pools(&[("gpu0", 11_776)], 16_000);
        let placed = place_on_node(&p, 11_900, 800, DEVICE_AUTO).unwrap();
        assert_eq!(placed.tier, PlacementTier::Gpu);
        assert_eq!(
            placed.reservations,
            vec![PoolReservation { pool: "gpu0".into(), mb: 11_100 }, PoolReservation { pool: POOL_MEM.into(), mb: 800 }]
        );
        assert_eq!(place_on_node(&p, 11_900, 0, DEVICE_AUTO).unwrap().tier, PlacementTier::Partial);
        assert_eq!(place_on_node(&p, 11_900, 800, "gpu0").unwrap().reservations, placed.reservations);
        assert_eq!(place_on_node(&p, 11_900, 800, POOL_MEM).unwrap().reservations, vec![PoolReservation { pool: POOL_MEM.into(), mb: 11_900 }]);
        assert!(place_on_node(&pools(&[("gpu0", 11_776)], 500), 11_900, 800, DEVICE_AUTO).is_none(), "the host part fits no memory");
        let partial = place_on_node(&p, 14_000, 800, DEVICE_AUTO).unwrap();
        assert_eq!(
            (partial.tier, partial.reservations),
            (PlacementTier::Partial, vec![PoolReservation { pool: "gpu0".into(), mb: 11_776 }, PoolReservation { pool: POOL_MEM.into(), mb: 2_224 }])
        );
        let small_first = pools(&[("gpu0", 24_000), ("gpu1", 11_776)], 16_000);
        assert_eq!(place_on_node(&small_first, 11_900, 800, DEVICE_AUTO).unwrap().reservations[0].pool, "gpu1");
        let choice = choose_node(&[NodePools { node_id: "n".into(), enabled: true, pools: p.clone() }], 11_900, 800, DEVICE_AUTO).unwrap();
        assert_eq!(choice.placement, placed);

        let alloc = ModelInstanceAlloc::from_placement(&placed, 11_900, 800, DEVICE_AUTO);
        assert!(alloc_still_valid(&p, &alloc, 11_900, 800, DEVICE_AUTO));
        assert!(!alloc_still_valid(&p, &alloc, 11_900, 600, DEVICE_AUTO), "a new host part rebinds");
        // Running: each part grows on its own pool.
        assert_eq!(alloc.held_reservations(11_900, 800), placed.reservations);
        assert_eq!(
            alloc.held_reservations(12_500, 1_000),
            vec![PoolReservation { pool: "gpu0".into(), mb: 11_500 }, PoolReservation { pool: POOL_MEM.into(), mb: 1_000 }]
        );
        let bound_whole = ModelInstanceAlloc::from_placement(&place_on_node(&p, 9_000, 0, DEVICE_AUTO).unwrap(), 9_000, 0, DEVICE_AUTO);
        assert_eq!(
            bound_whole.held_reservations(9_600, 700),
            vec![PoolReservation { pool: "gpu0".into(), mb: 9_000 }, PoolReservation { pool: POOL_MEM.into(), mb: 700 }]
        );
        assert_eq!(bound_whole.held_reservations(9_600, 0), vec![PoolReservation { pool: "gpu0".into(), mb: 9_600 }]);
    }

    #[test]
    fn earliest_available_follows_idle_release_times() {
        let p = pools(&[("gpu0", 10_000)], 4_000);
        let wanted = vec![PoolReservation { pool: "gpu0".into(), mb: 8_000 }];
        let resident = Occupant { app_id: "a".into(), reservations: wanted.clone(), release_at: None };
        assert_eq!(earliest_available(&p, &wanted, &[resident], 100), Availability::Never);
        let idle = Occupant { app_id: "a".into(), reservations: wanted.clone(), release_at: Some(400) };
        assert_eq!(earliest_available(&p, &wanted, &[idle], 100), Availability::At(400));
        assert_eq!(earliest_available(&p, &wanted, &[], 100), Availability::Now);
        let too_big = vec![PoolReservation { pool: "gpu0".into(), mb: 12_000 }];
        assert_eq!(earliest_available(&p, &too_big, &[], 100), Availability::Never);
        let two = vec![
            Occupant { app_id: "a".into(), reservations: vec![PoolReservation { pool: "gpu0".into(), mb: 5_000 }], release_at: Some(300) },
            Occupant { app_id: "b".into(), reservations: vec![PoolReservation { pool: "gpu0".into(), mb: 5_000 }], release_at: Some(200) },
        ];
        let small = vec![PoolReservation { pool: "gpu0".into(), mb: 4_000 }];
        assert_eq!(earliest_available(&p, &small, &two, 100), Availability::At(200));
    }

    #[test]
    fn choose_node_prefers_a_full_gpu_fit_and_skips_disabled_nodes() {
        let gpu_node = NodePools { node_id: "b".into(), enabled: true, pools: pools(&[("gpu0", 12_000)], 8_000) };
        let cpu_node = NodePools { node_id: "a".into(), enabled: true, pools: pools(&[], 64_000) };
        let choice = choose_node(&[cpu_node.clone(), gpu_node.clone()], 9_000, 0, DEVICE_AUTO).unwrap();
        assert_eq!(choice.node_id, "b");
        let only_cpu_fits = choose_node(&[cpu_node.clone(), gpu_node.clone()], 30_000, 0, DEVICE_AUTO).unwrap();
        assert_eq!(only_cpu_fits.node_id, "a");
        let mut disabled = gpu_node;
        disabled.enabled = false;
        assert_eq!(choose_node(&[cpu_node, disabled], 9_000, 0, DEVICE_AUTO).unwrap().node_id, "a");
    }

    #[test]
    fn need_estimates() {
        assert_eq!(estimate_need_mb(Some(&ModelMemEstimate { base: 3200, per_1k_ctx: 40 }), 0, 16384), 3200 + 656);
        assert_eq!(estimate_need_mb(None, 10 * 1024 * 1024 * 1024, 16384), 10240 + 2048 + 1024);
    }

    #[test]
    fn engine_ports_stay_inside_the_app_block() {
        assert_eq!(model_engine_port(1), 10024);
        assert_ne!(model_engine_port(5) as u32, 10000 + 5 * 16);
    }

    #[test]
    fn the_engine_table_reads_gguf() {
        assert_eq!(engines_for("gguf", ModelMode::Chat, false).len(), 1);
        assert_eq!(engines_for("gguf", ModelMode::Chat, true).len(), 2);
        let llama = engine_desc(ENGINE_LLAMA_CPP).unwrap();
        assert!(llama.protocol_for_path("/chat/completions").is_some());
        assert_eq!(llama.engine_path("/embeddings"), "/v1/embeddings");
        assert!(llama.builds_for("linux-x86_64").any(|b| b.backend == BACKEND_CPU));
        assert_eq!(auto_backend_order("darwin-arm64", &[]), vec![BACKEND_METAL, BACKEND_CPU]);
    }

    #[test]
    fn engines_are_chosen_by_format_and_mode() {
        let ids = |format, mode| engines_for(format, mode, false).iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids("gguf", ModelMode::Tts), vec![ENGINE_LLAMA_CPP]);
        assert!(ids("gguf", ModelMode::Tts).iter().all(|id| *id != ENGINE_TEST));
        assert_eq!(engines_for("gguf", ModelMode::Tts, true).len(), 1, "the test engine has no tts protocol");
        assert_eq!(ids("mlx", ModelMode::Chat), vec![ENGINE_MLX]);
        assert!(ids("mlx", ModelMode::Embedding).is_empty());
        let tts = engine_desc(ENGINE_LLAMA_CPP).unwrap().protocol_for_path("/audio/speech").unwrap();
        assert_eq!((tts.mode, tts.client), (ModelMode::Tts, "llama-server-tts"));
        assert!(engine_desc(ENGINE_MLX).unwrap().protocol_for_path("/load-model").is_none());
    }

    fn info(format: &str, files: &[(&str, &str)]) -> ModelPackageInfo {
        ModelPackageInfo {
            schema: MODEL_PACKAGE_SCHEMA.into(),
            catalog: ModelCatalogRef { driver: "qwen".into(), id: "qwen3.5-4b".into() },
            variant: "4bit".into(),
            format: format.into(),
            mode: ModelMode::Chat,
            files: files.iter().map(|(role, name)| ModelFile { role: role.to_string(), name: name.to_string() }).collect(),
            mem_mb: None,
            defaults: ModelRunDefaults::default(),
            license: ModelLicense { name: "Apache-2.0".into(), url: String::new() },
            upstream: Vec::new(),
            origin: String::new(),
        }
    }

    #[test]
    fn a_directory_format_needs_no_model_file_and_may_nest() {
        assert!(info("mlx", &[]).validate().is_ok());
        assert!(info("mlx", &[("file", "sub/config.json")]).validate().is_ok());
        assert!(info("mlx", &[("file", "../x")]).validate().is_err());
        assert!(info("gguf", &[]).validate().is_err());
        assert!(info("gguf", &[("model", "a/b.gguf")]).validate().is_err());
    }

    #[test]
    fn unsupported_features_follow_the_engine_and_the_files() {
        let llama = engine_desc(ENGINE_LLAMA_CPP).unwrap();
        let with = [ModelFile { role: "model".into(), name: "m.gguf".into() }, ModelFile { role: "mmproj".into(), name: "p.gguf".into() }];
        assert_eq!(model_unsupported_features(llama, "gguf", ModelMode::Chat, &with), vec!["web_search"]);
        assert_eq!(model_unsupported_features(llama, "gguf", ModelMode::Chat, &with[..1]), vec!["vision", "web_search"]);
        assert_eq!(model_unsupported_features(engine_desc(ENGINE_MLX).unwrap(), "mlx", ModelMode::Chat, &[]), vec!["web_search"]);
        assert!(os_version_at_least("27.2.1", "26.2") && os_version_at_least("26.2", "26.2.0"));
        assert!(!os_version_at_least("15.7", "26.2") && !os_version_at_least("26.1.9", "26.2"));
    }

    fn backend(id: &str, ready: bool, download: u64) -> BackendStatus {
        BackendStatus {
            backend: id.into(),
            build: id.into(),
            build_state: if ready { BuildState::Ready } else { BuildState::NotDownloaded },
            probe: ProbeState::Candidate,
            reason: None,
            engine_devices: Vec::new(),
            download_bytes: download,
            unavailable: None,
            requires: None,
        }
    }

    fn node_status(platform: &str, os: Option<&str>, pools: Vec<ModelPool>, engines: &[(&str, Vec<BackendStatus>)]) -> ModelRuntimeStatus {
        ModelRuntimeStatus {
            schema: MODEL_RUNTIME_STATUS_SCHEMA.into(),
            platform: platform.into(),
            os_version: os.map(str::to_string),
            devices: Vec::new(),
            pools,
            engines: engines
                .iter()
                .map(|(id, backends)| (id.to_string(), EngineNodeStatus { requested: DEVICE_AUTO.into(), selected: None, reason: None, backends: backends.clone() }))
                .collect(),
            detect_seq: 0,
            enabled: true,
        }
    }

    fn variant(app: &str, format: &str, mode: ModelMode, size_gb: u64, need_mb: u64) -> DeployVariant {
        DeployVariant {
            app_did: format!("did:bns:{app}"),
            app_id: app.into(),
            variant: app.into(),
            format: format.into(),
            mode,
            size_bytes: size_gb << 30,
            need_mb,
        }
    }

    fn mac(os: &str, mlx_ready: bool) -> (String, Option<ModelRuntimeStatus>) {
        let status = node_status(
            "darwin-arm64",
            Some(os),
            vec![make_pool(POOL_MEM, PoolKind::Mem, 16384, None, None)],
            &[(ENGINE_LLAMA_CPP, vec![backend(BACKEND_METAL, true, 0)]), (ENGINE_MLX, vec![backend(BACKEND_METAL, mlx_ready, 98_362_127)])],
        );
        ("mac".to_string(), Some(status))
    }

    fn recommended(options: &[LmDeployOption]) -> &LmDeployOption {
        let picked: Vec<&LmDeployOption> = options.iter().filter(|o| o.recommended).collect();
        assert_eq!(picked.len(), 1, "{options:#?}");
        picked[0]
    }

    #[test]
    fn on_apple_silicon_mlx_is_recommended_for_being_faster() {
        let variants = [variant("q4", "gguf", ModelMode::Chat, 3, 4500), variant("mlx4", "mlx", ModelMode::Chat, 3, 4800)];
        let options = deploy_options(&variants, &[mac("27.2.1", false)], false);
        assert_eq!(options.len(), 2);
        assert!(options.iter().all(|o| o.available && o.fit == FitClass::Cpu));
        let best = recommended(&options);
        assert_eq!((best.engine.as_str(), best.reason), (ENGINE_MLX, Some(LmRecommendReason::FasterHere)));
        assert_eq!(best.engine_download_bytes, 98_362_127, "mlx-serve is not downloaded yet");
        let gguf = options.iter().find(|o| o.engine == ENGINE_LLAMA_CPP).unwrap();
        assert_eq!(gguf.engine_download_bytes, 0);
        let options = deploy_options(&variants, &[mac("27.2.1", true)], false);
        assert_eq!(options.iter().find(|o| o.engine == ENGINE_MLX).unwrap().engine_download_bytes, 0);
    }

    #[test]
    fn without_a_platform_preference_the_engine_with_fewer_gaps_wins() {
        let mut a = LmDeployOption {
            engine: ENGINE_MLX.into(), engine_name: String::new(), app_did: "a".into(), app_id: "a".into(), variant: "a".into(), format: "mlx".into(),
            node_id: "n".into(), backend: None, fit: FitClass::Cpu, need_mb: 1, size_bytes: 1, engine_download_bytes: 0,
            unsupported_features: vec!["vision".into()], available: true, unavailable: None, requires: None, detail: None, recommended: false, reason: None,
        };
        let mut b = a.clone();
        b.engine = ENGINE_LLAMA_CPP.into();
        b.unsupported_features.clear();
        let mut options = vec![a.clone(), b.clone()];
        recommend(&mut options, &BTreeMap::from([("n", "linux-x86_64")]));
        assert_eq!((recommended(&options).engine.as_str(), recommended(&options).reason), (ENGINE_LLAMA_CPP, Some(LmRecommendReason::MoreFeatures)));
        a.unsupported_features.clear();
        b.unsupported_features.clear();
        let mut options = vec![a, b];
        recommend(&mut options, &BTreeMap::from([("n", "linux-x86_64")]));
        assert_eq!((recommended(&options).engine.as_str(), recommended(&options).reason), (ENGINE_LLAMA_CPP, Some(LmRecommendReason::Default)));
    }

    #[test]
    fn on_nvidia_llama_cpp_cuda_is_recommended_and_mlx_needs_apple_silicon() {
        let status = node_status(
            "linux-x86_64",
            None,
            vec![make_pool(POOL_MEM, PoolKind::Mem, 65536, None, None), make_pool("gpu0", PoolKind::Gpu, 12288, None, Some("gpu0".into()))],
            &[(ENGINE_LLAMA_CPP, vec![backend(BACKEND_CUDA, false, 600_000_000), backend(BACKEND_CPU, true, 0)])],
        );
        let variants = [variant("q4", "gguf", ModelMode::Chat, 3, 4500), variant("mlx4", "mlx", ModelMode::Chat, 3, 4800)];
        let options = deploy_options(&variants, &[("n".into(), Some(status))], false);
        let best = recommended(&options);
        assert_eq!((best.engine.as_str(), best.backend.as_deref(), best.fit), (ENGINE_LLAMA_CPP, Some(BACKEND_CUDA), FitClass::Gpu));
        assert_eq!(best.reason, Some(LmRecommendReason::OnlyChoice));
        assert_eq!(best.engine_download_bytes, 600_000_000);
        let mlx = options.iter().find(|o| o.engine == ENGINE_MLX).unwrap();
        assert_eq!((mlx.available, mlx.unavailable, mlx.requires.as_deref()), (false, Some(LmUnavailable::Platform), Some("darwin-arm64")));
    }

    #[test]
    fn an_old_macos_has_no_mlx() {
        let variants = [variant("q4", "gguf", ModelMode::Chat, 3, 4500), variant("mlx4", "mlx", ModelMode::Chat, 3, 4800)];
        let options = deploy_options(&variants, &[mac("15.7.1", false)], false);
        let mlx = options.iter().find(|o| o.engine == ENGINE_MLX).unwrap();
        assert_eq!((mlx.available, mlx.unavailable, mlx.requires.as_deref()), (false, Some(LmUnavailable::OsVersion), Some("26.2")));
        assert_eq!(recommended(&options).engine, ENGINE_LLAMA_CPP);
    }

    #[test]
    fn the_biggest_variant_that_fits_and_tts_only_on_llama_cpp() {
        let variants = [variant("small", "gguf", ModelMode::Chat, 1, 2000), variant("big", "gguf", ModelMode::Chat, 5, 7000), variant("huge", "gguf", ModelMode::Chat, 30, 40000)];
        let options = deploy_options(&variants, &[mac("27.2.1", true)], false);
        assert_eq!(recommended(&options).app_id, "big");
        let tts = [variant("tts", "gguf", ModelMode::Tts, 2, 4400)];
        let options = deploy_options(&tts, &[mac("27.2.1", true)], true);
        assert_eq!(options.iter().map(|o| o.engine.as_str()).collect::<Vec<_>>(), vec![ENGINE_LLAMA_CPP]);
        assert_eq!(default_engine_for(&options, "did:bns:tts", "gguf", ModelMode::Tts).as_deref(), Some(ENGINE_LLAMA_CPP));
        assert_eq!(default_engine_for(&[], "did:bns:x", "mlx", ModelMode::Chat).as_deref(), Some(ENGINE_MLX));
        let undetected = deploy_options(&tts, &[("n".into(), None)], false);
        assert_eq!((undetected[0].available, undetected[0].unavailable), (false, Some(LmUnavailable::NotDetected)));
        assert!(undetected.iter().all(|o| !o.recommended));
    }

    #[test]
    fn an_outdated_engine_package_is_not_recommended_and_says_what_it_needs() {
        let outdated = BackendStatus {
            probe: ProbeState::Unusable,
            unavailable: Some(LmUnavailable::EngineOutdated),
            requires: Some("1.2.0".into()),
            reason: Some("ext-model-loader 1.0.0 is older than the 1.2.0 darwin-arm64-metal needs".into()),
            ..backend(BACKEND_METAL, true, 0)
        };
        let status = node_status(
            "darwin-arm64",
            Some("27.2.1"),
            vec![make_pool(POOL_MEM, PoolKind::Mem, 16384, None, None)],
            &[(ENGINE_LLAMA_CPP, vec![backend(BACKEND_METAL, true, 0)]), (ENGINE_MLX, vec![outdated])],
        );
        let variants = [variant("q4", "gguf", ModelMode::Chat, 3, 4500), variant("mlx4", "mlx", ModelMode::Chat, 3, 4800)];
        let options = deploy_options(&variants, &[("mac".into(), Some(status.clone()))], false);
        let mlx = options.iter().find(|o| o.engine == ENGINE_MLX).unwrap();
        assert_eq!((mlx.available, mlx.unavailable, mlx.requires.as_deref()), (false, Some(LmUnavailable::EngineOutdated), Some("1.2.0")));
        assert_eq!(recommended(&options).engine, ENGINE_LLAMA_CPP, "MLX is faster here, but cannot run");

        let mut missing = status;
        let mlx_status = missing.engines.get_mut(ENGINE_MLX).unwrap();
        mlx_status.backends[0].unavailable = Some(LmUnavailable::NotInPackage);
        mlx_status.backends[0].requires = None;
        mlx_status.selected = Some(BACKEND_METAL.into());
        let options = deploy_options(&variants, &[("mac".into(), Some(missing))], false);
        let mlx = options.iter().find(|o| o.engine == ENGINE_MLX).unwrap();
        assert_eq!((mlx.available, mlx.unavailable), (false, Some(LmUnavailable::NotInPackage)), "a selected backend the package lacks is not used");
    }

    #[test]
    fn a_node_takes_models_when_enabled_and_ready() {
        let on = ModelRuntimeSettings::default();
        let off = ModelRuntimeSettings { enabled: false, ..ModelRuntimeSettings::default() };
        assert!(model_node_usable(None, None));
        assert!(model_node_usable(Some(&on), Some("Ready")));
        assert!(!model_node_usable(Some(&off), Some("Ready")));
        assert!(!model_node_usable(Some(&on), Some("Unavailable")));
    }

    #[test]
    fn served_names_and_app_names() {
        assert_eq!(served_name_for("qwen3.5-4b", "q4_k_m", &[]), "qwen3.5-4b");
        assert_eq!(served_name_for("qwen3.5-4b", "Q8_0", &["qwen3.5-4b"]), "qwen3.5-4b-q8_0");
        assert_eq!(served_name_for("qwen3.5-4b", "q8_0", &["qwen3.5-4b", "qwen3.5-4b-q8_0"]), "qwen3.5-4b-q8_0-2");
        assert_eq!(model_app_name("qwen3.5-4b", "q4_k_m"), "qwen3-5-4b-q4-k-m");
        let did = name_lib::DID::new("bns", &format!("{}.buckyos", model_app_name("qwen3.5-4b", "q4_k_m")));
        assert_eq!(crate::AppId::from_app_did(&did).unwrap().as_str(), "qwen3-5-4b-q4-k-m.buckyos.bns.did");
    }
}
