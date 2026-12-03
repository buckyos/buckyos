//! Local model infrastructure (notepads/local-model-runtime-todo.md, doc/aicc/local_models.md).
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
pub const EXT_LLM_PACKAGE_ID: &str = "ext-llm";
/// Weight files: `$BUCKYOS_ROOT/<this>/<cydir hex>/<upstream file name>` (cache partition, re-downloadable).
pub const MODEL_WEIGHTS_CACHE_DIR: &str = "data/cache/local-models/weights";
pub const ENGINE_LLAMA_CPP: &str = "llama.cpp";
pub const ENGINE_TEST: &str = "test-engine";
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
        if !self.files.iter().any(|f| f.role == MODEL_FILE_ROLE_MODEL) {
            return Err("model.files needs a file with role `model`".to_string());
        }
        for file in &self.files {
            if file.name.is_empty()
                || file.name.contains('/')
                || file.name.contains('\\')
                || file.name == "."
                || file.name == ".."
            {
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
    /// `need_mb` and `device` of the spec when this was bound.
    pub need_mb: u64,
    pub device: String,
    /// The spec's `model` section as the node should run it (scheduler copies it with
    /// `requested_at` = 0 so a new request does not rewrite the node config).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<ModelSpecSection>,
}

impl ModelInstanceAlloc {
    pub fn from_placement(placement: &ModelPlacement, need_mb: u64, device: &str) -> Self {
        Self {
            tier: placement.tier,
            reservations: placement.reservations.clone(),
            need_mb,
            device: device.to_string(),
            spec: None,
        }
    }
    pub fn gpu_pool(&self) -> Option<&str> {
        self.reservations.iter().find(|r| r.pool != POOL_MEM).map(|r| r.pool.as_str())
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
}

impl Default for ModelRuntimeSettings {
    fn default() -> Self {
        Self { enabled: true, backends: BTreeMap::new(), pool_limits_mb: BTreeMap::new(), detect_seq: 0 }
    }
}

fn default_true() -> bool {
    true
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
    /// Path under the entry prefix (and on the engine), e.g. `/chat/completions`.
    pub path: &'static str,
    pub mode: ModelMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineBuild {
    pub id: &'static str,
    /// `linux-x86_64`, …
    pub platform: &'static str,
    pub backend: &'static str,
    /// ext-llm online items this build needs; the first one holds the engine binary.
    pub online_items: &'static [&'static str],
    /// Minimum NVIDIA driver (major.minor) for CUDA builds.
    pub min_driver: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineDesc {
    pub id: &'static str,
    pub display_name: &'static str,
    pub formats: &'static [&'static str],
    pub protocols: &'static [EngineProtocol],
    /// JSON body field (or multipart form field) that names the model.
    pub model_field: &'static str,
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
];

const LLAMA_BUILDS: &[EngineBuild] = &[
    EngineBuild { id: "linux-x86_64-cuda13", platform: "linux-x86_64", backend: BACKEND_CUDA, online_items: &["llama-cuda13", "cudart-cuda13"], min_driver: Some("580.65") },
    EngineBuild { id: "linux-x86_64-cuda12", platform: "linux-x86_64", backend: BACKEND_CUDA, online_items: &["llama-cuda12", "cudart-cuda12"], min_driver: Some("570.26") },
    EngineBuild { id: "linux-x86_64-rocm", platform: "linux-x86_64", backend: BACKEND_ROCM, online_items: &["llama-rocm"], min_driver: None },
    EngineBuild { id: "linux-x86_64-vulkan", platform: "linux-x86_64", backend: BACKEND_VULKAN, online_items: &["llama-vulkan"], min_driver: None },
    EngineBuild { id: "linux-x86_64-cpu", platform: "linux-x86_64", backend: BACKEND_CPU, online_items: &["llama-cpu"], min_driver: None },
    EngineBuild { id: "linux-aarch64-cuda13", platform: "linux-aarch64", backend: BACKEND_CUDA, online_items: &["llama-cuda13", "cudart-cuda13"], min_driver: Some("580.65") },
    EngineBuild { id: "linux-aarch64-vulkan", platform: "linux-aarch64", backend: BACKEND_VULKAN, online_items: &["llama-vulkan"], min_driver: None },
    EngineBuild { id: "linux-aarch64-cpu", platform: "linux-aarch64", backend: BACKEND_CPU, online_items: &["llama-cpu"], min_driver: None },
    EngineBuild { id: "windows-x86_64-cuda13", platform: "windows-x86_64", backend: BACKEND_CUDA, online_items: &["llama-cuda13", "cudart-cuda13"], min_driver: Some("580.88") },
    EngineBuild { id: "windows-x86_64-cuda12", platform: "windows-x86_64", backend: BACKEND_CUDA, online_items: &["llama-cuda12", "cudart-cuda12"], min_driver: Some("551.61") },
    EngineBuild { id: "windows-x86_64-rocm", platform: "windows-x86_64", backend: BACKEND_ROCM, online_items: &["llama-rocm"], min_driver: None },
    EngineBuild { id: "windows-x86_64-vulkan", platform: "windows-x86_64", backend: BACKEND_VULKAN, online_items: &["llama-vulkan"], min_driver: None },
    EngineBuild { id: "windows-x86_64-cpu", platform: "windows-x86_64", backend: BACKEND_CPU, online_items: &["llama-cpu"], min_driver: None },
    EngineBuild { id: "darwin-arm64-metal", platform: "darwin-arm64", backend: BACKEND_METAL, online_items: &["llama-metal"], min_driver: None },
    EngineBuild { id: "darwin-x86_64-cpu", platform: "darwin-x86_64", backend: BACKEND_CPU, online_items: &["llama-cpu"], min_driver: None },
];

const TEST_ENGINE_PROTOCOLS: &[EngineProtocol] = &[
    EngineProtocol { client: "legacy-openai-chat-completions", api_type: "llm", path: "/chat/completions", mode: ModelMode::Chat },
    EngineProtocol { client: "legacy-openai-chat-completions", api_type: "llm", path: "/test/echo", mode: ModelMode::Chat },
];

const TEST_ENGINE_BUILDS: &[EngineBuild] = &[
    EngineBuild { id: "test-cpu", platform: "*", backend: BACKEND_CPU, online_items: &[], min_driver: None },
];

pub const ENGINES: &[EngineDesc] = &[
    EngineDesc {
        id: ENGINE_LLAMA_CPP,
        display_name: "llama.cpp",
        formats: &["gguf"],
        protocols: LLAMA_PROTOCOLS,
        model_field: "model",
        version: "b12774",
        builds: LLAMA_BUILDS,
        test_only: false,
    },
    EngineDesc {
        id: ENGINE_TEST,
        display_name: "Test engine",
        formats: &["gguf"],
        protocols: TEST_ENGINE_PROTOCOLS,
        model_field: "model",
        version: "1",
        builds: TEST_ENGINE_BUILDS,
        test_only: true,
    },
];

pub fn engine_desc(id: &str) -> Option<&'static EngineDesc> {
    ENGINES.iter().find(|e| e.id == id)
}

/// Engines that read `format`, production engines first; test engines only when `with_test`.
pub fn engines_for_format(format: &str, with_test: bool) -> Vec<&'static EngineDesc> {
    ENGINES.iter().filter(|e| e.reads_format(format) && (with_test || !e.test_only)).collect()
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

fn place_gpu_first(gpu: &PoolCap, mem: Option<&PoolCap>, need_mb: u64) -> Option<ModelPlacement> {
    if need_mb <= gpu.capacity_mb {
        return Some(ModelPlacement {
            tier: PlacementTier::Gpu,
            reservations: vec![PoolReservation { pool: gpu.name.clone(), mb: need_mb }],
        });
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

/// How a model of `need_mb` goes onto one node, by capacity (not by what is free now).
/// `device` is `auto`, `mem` (CPU only) or a GPU pool name.
pub fn place_on_node(pools: &[PoolCap], need_mb: u64, device: &str) -> Option<ModelPlacement> {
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
        return place_gpu_first(gpu, mem, need_mb);
    }
    if let Some(gpu) = gpu_pools(pools).filter(|g| need_mb <= g.capacity_mb).min_by(|a, b| {
        a.capacity_mb.cmp(&b.capacity_mb).then_with(|| a.name.cmp(&b.name))
    }) {
        return place_gpu_first(gpu, mem, need_mb);
    }
    if let Some(gpu) = gpu_pools(pools)
        .filter(|g| g.capacity_mb > 0)
        .max_by(|a, b| a.capacity_mb.cmp(&b.capacity_mb).then_with(|| b.name.cmp(&a.name)))
    {
        if let Some(p) = place_gpu_first(gpu, mem, need_mb) {
            return Some(p);
        }
    }
    cpu()
}

/// Whether an existing allocation still holds under the current capacities and request.
pub fn alloc_still_valid(pools: &[PoolCap], alloc: &ModelInstanceAlloc, need_mb: u64, device: &str) -> bool {
    if alloc.need_mb != need_mb || alloc.device != device {
        return false;
    }
    let total: u64 = alloc.reservations.iter().map(|r| r.mb).sum();
    if total != need_mb {
        return false;
    }
    alloc.reservations.iter().all(|r| pools.iter().any(|p| p.name == r.pool && r.mb <= p.capacity_mb))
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
pub fn choose_node(nodes: &[NodePools], need_mb: u64, device: &str) -> Option<NodeChoice> {
    nodes
        .iter()
        .filter(|n| n.enabled)
        .filter_map(|n| {
            place_on_node(&n.pools, need_mb, device).map(|placement| NodeChoice { node_id: n.node_id.clone(), placement })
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

pub fn fit_class(pools: &[PoolCap], need_mb: u64, device: &str) -> FitClass {
    match place_on_node(pools, need_mb, device) {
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
}

impl Default for LocalModelsSettings {
    fn default() -> Self {
        Self {
            schema: LOCAL_MODELS_SETTINGS_SCHEMA.to_string(),
            api_key: String::new(),
            defaults: LocalModelsDefaults::default(),
            models: BTreeMap::new(),
        }
    }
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
        assert_eq!(place_on_node(&p, 9_000, DEVICE_AUTO).unwrap().tier, PlacementTier::Gpu);
        let partial = place_on_node(&p, 15_000, DEVICE_AUTO).unwrap();
        assert_eq!(partial.tier, PlacementTier::Partial);
        assert_eq!(
            partial.reservations,
            vec![
                PoolReservation { pool: "gpu0".into(), mb: 10_000 },
                PoolReservation { pool: POOL_MEM.into(), mb: 5_000 }
            ]
        );
        assert!(place_on_node(&p, 40_000, DEVICE_AUTO).is_none());
        assert_eq!(place_on_node(&p, 9_000, POOL_MEM).unwrap().tier, PlacementTier::Cpu);
        assert_eq!(fit_class(&p, 15_000, DEVICE_AUTO), FitClass::Partial);
        assert_eq!(fit_class(&p, 40_000, DEVICE_AUTO), FitClass::NoFit);
    }

    #[test]
    fn unified_memory_nodes_only_book_system_memory() {
        let p = pools(&[], 24_000);
        let placed = place_on_node(&p, 9_000, DEVICE_AUTO).unwrap();
        assert_eq!(placed.tier, PlacementTier::Cpu);
        assert_eq!(placed.reservations, vec![PoolReservation { pool: POOL_MEM.into(), mb: 9_000 }]);
        assert_eq!(fit_class(&p, 9_000, DEVICE_AUTO), FitClass::Cpu);
    }

    #[test]
    fn an_allocation_is_redone_when_need_or_capacity_changes() {
        let p = pools(&[("gpu0", 10_000)], 20_000);
        let placed = place_on_node(&p, 9_000, DEVICE_AUTO).unwrap();
        let alloc = ModelInstanceAlloc::from_placement(&placed, 9_000, DEVICE_AUTO);
        assert!(alloc_still_valid(&p, &alloc, 9_000, DEVICE_AUTO));
        assert!(!alloc_still_valid(&p, &alloc, 11_000, DEVICE_AUTO));
        assert!(!alloc_still_valid(&pools(&[("gpu0", 8_000)], 20_000), &alloc, 9_000, DEVICE_AUTO));
        assert!(!alloc_still_valid(&p, &alloc, 9_000, POOL_MEM));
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
        let choice = choose_node(&[cpu_node.clone(), gpu_node.clone()], 9_000, DEVICE_AUTO).unwrap();
        assert_eq!(choice.node_id, "b");
        let only_cpu_fits = choose_node(&[cpu_node.clone(), gpu_node.clone()], 30_000, DEVICE_AUTO).unwrap();
        assert_eq!(only_cpu_fits.node_id, "a");
        let mut disabled = gpu_node;
        disabled.enabled = false;
        assert_eq!(choose_node(&[cpu_node, disabled], 9_000, DEVICE_AUTO).unwrap().node_id, "a");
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
        assert_eq!(engines_for_format("gguf", false).len(), 1);
        assert_eq!(engines_for_format("gguf", true).len(), 2);
        let llama = engine_desc(ENGINE_LLAMA_CPP).unwrap();
        assert!(llama.protocol_for_path("/chat/completions").is_some());
        assert!(llama.builds_for("linux-x86_64").any(|b| b.backend == BACKEND_CPU));
        assert_eq!(auto_backend_order("darwin-arm64", &[]), vec![BACKEND_METAL, BACKEND_CPU]);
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
