//! The `Model` runtime (notepads/local-model-runtime-todo.md §4.8, L6): a model App instance is an inference engine
//! process this node runs natively, beside `native_app.rs` and not through package-lib.
//!
//! - Deploy runs in the background (the engine build may be hundreds of MB of online items) and also when the target is
//!   stopped; the weights come from the named store's Local Links, never fetched. Its result is kept in
//!   `local/model_runtime/models/<key>.json`. A stopped instance is `Stopped` while it deploys; a removal cancels the
//!   deploy. A deployed instance is deployed again, once stopped, when its engine build's versions change or, with
//!   `auto`, a better build has been found to work here.
//! - Start does not wait for the load: the instance is `Started` with unknown health and the node report says
//!   `starting` until the engine's own readiness says ready.
//! - A start failure (the engine exits before it is ready, the port is taken) is reported and not retried until the
//!   target leaves `Started` or the model is asked for again (`requested_at` of its spec); a crash after ready backs off
//!   and restarts like a native app.
//! - Every change of what this node says about a model goes to `nodes/<node>/model_runtime/models/<AppId>`.
//!
//! State lives under `local/model_runtime/`, apart from `local/app_native/`, so the native orphan sweep never sees it.

mod detect;
#[cfg(windows)]
mod dxcore;
mod engine;
mod llama;
mod mlx;
mod process;
mod test_engine;
mod weights;
#[cfg(test)]
mod tests;

use crate::app_loader::AppDeploymentObservation;
use crate::native_app::{deployment_key, exec_error, log_tail, port_free, NativeProcess, ERR_EXITED, ERR_PORT_CONFIG, ERR_PORT_CONFLICT, ERR_SPAWN};
use crate::run_item::Result;
use buckyos_api::*;
use buckyos_kit::{buckyos_get_unix_timestamp, get_buckyos_root_dir};
use engine::{EngineDeviceArg, EngineLauncher, LaunchSpec, Readiness};
use log::{info, warn};
use named_store::NamedDataMgr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

/// Names the test engine's program; without it the test engine is not offered.
pub(crate) const TEST_ENGINE_ENV: &str = "BUCKYOS_MODEL_TEST_ENGINE";
const STATE_DIR: &str = "local/model_runtime";
const LOG_DIR: &str = "logs/model_runtime";
const LOG_CAP_BYTES: u64 = 8 << 20;
const DEPLOY_RETRY_MIN_SECS: u64 = 30;
const DEPLOY_RETRY_MAX_SECS: u64 = 600;
/// A GPU engine's memory is read through `nvidia-smi`, which starts a process: read it again at most this often.
const GPU_RESAMPLE_SECS: u64 = 60;
/// A reading that changes nothing moves `measured_at` at most this often.
const MEASURED_REFRESH_SECS: u64 = 60;

pub(crate) const ERR_DEPLOY: &str = "model_deploy_failed";
pub(crate) const ERR_START: &str = "model_start_failed";

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> std::result::Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let body = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, body).and_then(|_| fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// What the runtime reads and writes in the Zone.
#[async_trait::async_trait]
pub(crate) trait ModelZone: Send + Sync {
    async fn get(&self, key: &str) -> Option<String>;
    async fn set(&self, key: &str, value: &str) -> std::result::Result<(), String>;
    async fn delete(&self, key: &str) -> std::result::Result<(), String>;
    async fn named_store(&self) -> std::result::Result<NamedDataMgr, String>;
}

struct RuntimeZone;

#[async_trait::async_trait]
impl ModelZone for RuntimeZone {
    async fn get(&self, key: &str) -> Option<String> {
        let client = get_buckyos_api_runtime().ok()?.get_system_config_client().await.ok()?;
        client.get(key).await.ok().map(|v| v.value)
    }
    async fn set(&self, key: &str, value: &str) -> std::result::Result<(), String> {
        let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        let client = runtime.get_system_config_client().await.map_err(|e| e.to_string())?;
        client.set(key, value).await.map(|_| ()).map_err(|e| e.to_string())
    }
    async fn delete(&self, key: &str) -> std::result::Result<(), String> {
        let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        let client = runtime.get_system_config_client().await.map_err(|e| e.to_string())?;
        client.delete(key).await.map(|_| ()).map_err(|e| e.to_string())
    }
    async fn named_store(&self) -> std::result::Result<NamedDataMgr, String> {
        let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        runtime.get_local_named_store().await.map_err(|e| format!("named store: {e}"))
    }
}

enum DeployTask {
    /// `abort` cancels it (a removal).
    Running { key: String, abort: Option<tokio::task::AbortHandle> },
    /// `waiting_for_weights`: the weights were not complete in the named store. The backoff still holds the deploy
    /// back, but every round looks at the store and deploys as soon as they are there. A `detect_seq` past the one it
    /// failed under (the administrator asked to detect again) ends the backoff, and so does another ext-model-loader than
    /// `loader` (installed, upgraded or removed since: `loader_install`).
    Failed { key: String, reason: String, at: u64, attempts: u32, waiting_for_weights: bool, detect_seq: u64, loader: Option<String> },
}

/// The node's model runtime: where it keeps things, the Zone, and what it remembers between rounds.
pub(crate) struct ModelEnv {
    pub(crate) root: PathBuf,
    pub(crate) zone: Arc<dyn ModelZone>,
    pub(crate) test_engine: Option<PathBuf>,
    pub(crate) settings: Mutex<Option<ModelRuntimeSettings>>,
    fixed_hardware: Option<detect::Hardware>,
    hardware: tokio::sync::Mutex<Option<(u64, detect::Hardware)>>,
    pub(crate) last_status: Mutex<Option<ModelRuntimeStatus>>,
    pub(crate) detecting: AtomicBool,
    pub(crate) file_lock: Mutex<()>,
    engine_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    deploys: Mutex<HashMap<String, DeployTask>>,
    published: Mutex<HashMap<String, ModelNodeReport>>,
    /// When each GPU engine's memory was last read through nvidia-smi (`GPU_RESAMPLE_SECS`).
    sampled_at: Mutex<HashMap<String, u64>>,
}

impl ModelEnv {
    pub(crate) fn new(root: PathBuf, zone: Arc<dyn ModelZone>, test_engine: Option<PathBuf>, fixed_hardware: Option<detect::Hardware>) -> Arc<Self> {
        Arc::new(Self {
            root,
            zone,
            test_engine,
            settings: Mutex::new(None),
            fixed_hardware,
            hardware: tokio::sync::Mutex::new(None),
            last_status: Mutex::new(None),
            detecting: AtomicBool::new(false),
            file_lock: Mutex::new(()),
            engine_locks: Mutex::new(HashMap::new()),
            deploys: Mutex::new(HashMap::new()),
            published: Mutex::new(HashMap::new()),
            sampled_at: Mutex::new(HashMap::new()),
        })
    }

    pub(crate) fn production() -> Arc<Self> {
        static ENV: OnceLock<Arc<ModelEnv>> = OnceLock::new();
        ENV.get_or_init(|| {
            let test_engine = std::env::var_os(TEST_ENGINE_ENV).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
            if let Some(path) = &test_engine {
                warn!("model runtime: the test engine is offered ({TEST_ENGINE_ENV}={})", path.display());
            }
            Self::new(get_buckyos_root_dir(), Arc::new(RuntimeZone), test_engine, None)
        })
        .clone()
    }

    pub(crate) fn state_dir(&self) -> PathBuf {
        self.root.join(STATE_DIR)
    }
    pub(crate) fn tools_root(&self) -> PathBuf {
        self.root.join("tools")
    }
    fn engines_dir(&self) -> PathBuf {
        self.state_dir().join("engines")
    }
    fn models_dir(&self) -> PathBuf {
        self.state_dir().join("models")
    }
    fn keys_dir(&self) -> PathBuf {
        self.state_dir().join("keys")
    }
    /// `$HOME` of an engine that writes under it, one empty directory per instance.
    fn homes_dir(&self) -> PathBuf {
        self.state_dir().join("homes")
    }
    fn log_dir(&self) -> PathBuf {
        self.root.join(LOG_DIR)
    }

    pub(crate) fn launcher(&self, engine_id: &str) -> Option<Arc<dyn EngineLauncher>> {
        match engine_id {
            ENGINE_LLAMA_CPP => Some(Arc::new(llama::LlamaCpp)),
            ENGINE_MLX => Some(Arc::new(mlx::MlxServe)),
            ENGINE_TEST => self.test_engine.clone().map(|program| Arc::new(test_engine::TestEngine { program }) as Arc<dyn EngineLauncher>),
            _ => None,
        }
    }

    pub(crate) fn engine_lock(&self, engine_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.engine_locks.lock().unwrap().entry(engine_id.to_string()).or_default().clone()
    }

    pub(crate) async fn settings(&self, node_id: &str) -> std::result::Result<ModelRuntimeSettings, String> {
        if let Some(settings) = self.settings.lock().unwrap().clone() {
            return Ok(settings);
        }
        let Some(raw) = self.zone.get(&model_runtime_settings_key(node_id)).await else {
            return Ok(ModelRuntimeSettings::default());
        };
        let settings = ModelRuntimeSettings::parse(node_id, &raw)?;
        *self.settings.lock().unwrap() = Some(settings.clone());
        Ok(settings)
    }

    fn cached_settings(&self) -> ModelRuntimeSettings {
        self.settings.lock().unwrap().clone().unwrap_or_default()
    }

    /// Level 1, again when `detect_seq` changes.
    pub(crate) async fn hardware(&self, detect_seq: u64) -> detect::Hardware {
        if let Some(fixed) = &self.fixed_hardware {
            return fixed.clone();
        }
        let mut cached = self.hardware.lock().await;
        if let Some((seq, hardware)) = cached.as_ref() {
            if *seq == detect_seq {
                return hardware.clone();
            }
        }
        let hardware = detect::detect_hardware().await;
        info!("model runtime: {} with {} MiB of memory and {} GPU(s)", hardware.platform, hardware.mem_mb, hardware.devices.len());
        *cached = Some((detect_seq, hardware.clone()));
        hardware
    }
}

/// Detection for the life of the node (only while `model_runtime/settings` exists).
pub(crate) fn spawn_detector(node_id: String) {
    detect::spawn_detector(ModelEnv::production(), node_id);
}

/// What deploy found, kept until the spec or the engine choice changes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Deployed {
    pub key: String,
    #[serde(default)]
    pub engine: String,
    pub requested: String,
    pub detect_seq: u64,
    pub build: String,
    /// `build_versions` of the build when deployed: its online items and ext-model-loader.
    #[serde(default)]
    pub build_versions: Vec<String>,
    pub backend: String,
    pub binary: PathBuf,
    #[serde(default)]
    pub lib_dirs: Vec<PathBuf>,
    pub model: PathBuf,
    #[serde(default)]
    pub mmproj: Option<PathBuf>,
    /// Pool → engine device (`gpu0` → `CUDA0`).
    #[serde(default)]
    pub devices: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalModel {
    pub app_id: String,
    #[serde(default)]
    pub deployed: Option<Deployed>,
    #[serde(default)]
    pub report: ModelNodeReport,
    /// Why the last start failed; no new start while the target stays `Started`, unless asked for since.
    #[serde(default)]
    pub start_failed: Option<DeploymentError>,
    /// When it failed (unix secs).
    #[serde(default)]
    pub start_failed_at: u64,
}

/// The `model` section of a model App spec, only as far as a start failure needs it.
#[derive(Deserialize, Default)]
struct SpecRequest {
    #[serde(default)]
    model: Option<SpecRequestModel>,
}

#[derive(Deserialize, Default)]
struct SpecRequestModel {
    #[serde(default)]
    requested_at: u64,
}

/// Backends models of `engine` are deployed with here under the current choice: what they really run with.
pub(crate) fn deployed_backends(env: &ModelEnv, engine: &str, requested: &str, detect_seq: u64) -> HashSet<String> {
    fs::read_dir(env.models_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| serde_json::from_str::<LocalModel>(&fs::read_to_string(entry.path()).ok()?).ok()?.deployed)
        .filter(|d| d.engine == engine && d.requested == requested && d.detect_seq == detect_seq)
        .map(|d| d.backend)
        .collect()
}

fn deploy_key(spec: &ModelSpecSection) -> String {
    let mut files: Vec<String> = spec.files.iter().map(|f| format!("{}={}", f.role, f.name)).collect();
    files.sort();
    format!("{}|{}|{}|{:?}|{}", spec.content, spec.format, spec.engine, spec.mode, files.join(","))
}

/// A reading replaces the run's measurement only when it is clearly larger (by 5%, at least 64 MiB), so the small
/// drift of a running engine does not rewrite the model's `need_mb` again and again.
fn grew(measured: Option<u64>, reading: u64) -> bool {
    measured.is_none_or(|mb| reading >= mb + (mb / 20).max(64))
}

/// A later reading of a ready run: it replaces the measurement, its GPU part with it, when the sum `grew`; one that
/// changes nothing moves `measured_at` at most every `MEASURED_REFRESH_SECS`.
fn take_reading(report: &mut ModelNodeReport, reading: detect::Measured, now: u64) {
    if grew(report.measured_mb, reading.mb) {
        report.measured_mb = Some(reading.mb);
        report.measured_gpu_mb = reading.gpu_mb;
        report.measured_at = now;
    } else if now >= report.measured_at + MEASURED_REFRESH_SECS {
        report.measured_at = now;
    }
}

/// The ext-model-loader installed on this node (version and payload), if any.
fn loader_install(env: &ModelEnv) -> Option<String> {
    let record = buckyos_api::ext_tools_install::ToolsRoot::new(env.tools_root()).install_record(EXT_MODEL_LOADER_PACKAGE_ID)?;
    Some(format!("{} {}", record.version, record.payload_digest))
}

fn deploy_retry_secs(attempts: u32) -> u64 {
    DEPLOY_RETRY_MIN_SECS.saturating_mul(1u64 << attempts.saturating_sub(1).min(10)).min(DEPLOY_RETRY_MAX_SECS)
}

fn error(code: &str, message: impl Into<String>) -> DeploymentError {
    DeploymentError { code: code.to_string(), message: message.into(), detail: None }
}

/// One model App instance on this node.
pub(crate) struct ModelInstance<'a> {
    env: &'a Arc<ModelEnv>,
    config: &'a AppServiceInstanceConfig,
    key: String,
    app_id: String,
}

impl<'a> ModelInstance<'a> {
    pub(crate) fn new(env: &'a Arc<ModelEnv>, config: &'a AppServiceInstanceConfig) -> Self {
        let identity = &config.node_execution_spec.app_instance_id;
        Self { env, config, key: identity.runtime_key(), app_id: identity.app_id().to_string() }
    }

    fn spec(&self) -> Option<&ModelSpecSection> {
        self.config.model.as_ref().and_then(|alloc| alloc.spec.as_ref())
    }

    fn need_spec(&self, step: &str) -> Result<&ModelSpecSection> {
        self.spec().ok_or_else(|| exec_error(step, format!("the instance of {} has no model section", self.app_id)))
    }

    fn local_path(&self) -> PathBuf {
        self.env.models_dir().join(format!("{}.json", self.key))
    }

    fn key_file(&self) -> PathBuf {
        self.env.keys_dir().join(format!("{}.key", self.key))
    }

    fn home_dir(&self) -> PathBuf {
        self.env.homes_dir().join(&self.key)
    }

    fn log_path(&self) -> PathBuf {
        self.env.log_dir().join(format!("{}.log", self.app_id))
    }

    fn failures(&self) -> NativeProcess {
        NativeProcess::new(self.env.engines_dir(), self.key.clone())
    }

    /// The deployment a crash counts for: another one does not wait out its backoff (#976).
    fn deployment_key(&self) -> String {
        deployment_key(&self.config.deployment)
    }

    pub(crate) fn load(&self) -> LocalModel {
        let mut local: LocalModel = fs::read_to_string(self.local_path()).ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
        local.app_id = self.app_id.clone();
        local
    }

    fn update(&self, change: impl FnOnce(&mut LocalModel)) -> LocalModel {
        let _guard = self.env.file_lock.lock().unwrap();
        let mut local = self.load();
        let before = local.clone();
        change(&mut local);
        if local.report.state != ModelNodeState::Failed {
            local.report.failure = None;
        }
        if local.report.state != ModelNodeState::Deploying {
            local.report.deploying = None;
        }
        if local != before {
            if let Err(error) = write_json(&self.local_path(), &local) {
                warn!("model runtime {}: {error}", self.app_id);
            }
        }
        local
    }

    /// `nodes/<node>/model_runtime/models/<AppId>`, when it says something new.
    async fn publish(&self, report: &ModelNodeReport) {
        let key = model_runtime_model_key(&self.config.node_id, &self.app_id);
        let mut same = report.clone();
        same.updated_at = 0;
        if self.env.published.lock().unwrap().get(&key) == Some(&same) {
            return;
        }
        let mut out = report.clone();
        out.updated_at = buckyos_get_unix_timestamp();
        let Ok(body) = serde_json::to_string(&out) else {
            return;
        };
        match self.env.zone.set(&key, &body).await {
            Ok(()) => {
                self.env.published.lock().unwrap().insert(key, same);
            }
            Err(error) => warn!("model runtime {}: report: {error}", self.app_id),
        }
    }

    async fn report(&self, change: impl FnOnce(&mut LocalModel)) -> LocalModel {
        let local = self.update(change);
        self.publish(&local.report).await;
        local
    }

    async fn is_current(&self, deployed: &Deployed, spec: &ModelSpecSection) -> bool {
        let settings = self.env.cached_settings();
        deployed.key == deploy_key(spec)
            && deployed.requested == settings.backend_for(&spec.engine)
            && deployed.detect_seq == settings.detect_seq
            && detect::deployed_build_holds(self.env, &spec.engine, deployed, &settings).await
    }

    /// Cancels a deploy under way; whether there was one.
    fn cancel_deploy(&self) -> bool {
        let mut deploys = self.env.deploys.lock().unwrap();
        if !matches!(deploys.get(&self.key), Some(DeployTask::Running { .. })) {
            return false;
        }
        if let Some(DeployTask::Running { abort: Some(abort), .. }) = deploys.remove(&self.key) {
            abort.abort();
        }
        true
    }

    /// Starts the background deploy unless it is done, under way, or failed a moment ago (then its reason).
    pub(crate) async fn deploy(&self) -> Result<()> {
        // Uninstalled: the entry stays in the node config (target stopped, `removal` set) after its weights are
        // deleted, so deploying it again would fail every round and publish a report for a model that is gone.
        // A reinstall writes a new entry without `removal`.
        if self.config.removal.is_some() {
            self.cancelled_deploy().await;
            return Ok(());
        }
        let spec = self.need_spec("deploy")?.clone();
        let local = self.load();
        let deployed = match local.deployed.as_ref() {
            Some(deployed) => self.is_current(deployed, &spec).await,
            None => false,
        };
        if deployed {
            return Ok(());
        }
        let want = deploy_key(&spec);
        let failed = match self.env.deploys.lock().unwrap().get(&self.key) {
            Some(DeployTask::Running { key, .. }) if *key == want => return Ok(()),
            Some(DeployTask::Failed { key, reason, at, attempts, waiting_for_weights, detect_seq, loader }) if *key == want => {
                Some((reason.clone(), *at, *attempts, *waiting_for_weights, *detect_seq, loader.clone()))
            }
            _ => None,
        };
        let mut attempts = 0;
        if let Some((reason, at, tried, waiting_for_weights, failed_seq, failed_loader)) = failed {
            let backing_off = buckyos_get_unix_timestamp() < at + deploy_retry_secs(tried)
                && self.env.cached_settings().detect_seq <= failed_seq
                && loader_install(&self.env) == failed_loader;
            if backing_off && !(waiting_for_weights && self.weights_complete(&spec).await) {
                self.report(|m| {
                    m.report.state = ModelNodeState::Failed;
                    m.report.failure = Some(ModelFailure::Deploy);
                    m.report.reason = Some(reason.clone());
                })
                .await;
                return Err(exec_error("deploy", reason));
            }
            attempts = tried;
        }
        {
            let mut deploys = self.env.deploys.lock().unwrap();
            if matches!(deploys.get(&self.key), Some(DeployTask::Running { key, .. }) if *key == want) {
                return Ok(());
            }
            deploys.insert(self.key.clone(), DeployTask::Running { key: want.clone(), abort: None });
        }
        info!("model runtime {}: deploying in the background ({} {})", self.app_id, spec.engine, spec.content);
        self.report(|m| {
            m.report.state = ModelNodeState::Deploying;
            m.report.reason = None;
            m.report.engine = spec.engine.clone();
        })
        .await;
        let (env, config, task_want) = (self.env.clone(), self.config.clone(), want.clone());
        let task = tokio::spawn(async move {
            let want = task_want;
            let instance = ModelInstance::new(&env, &config);
            let outcome = instance.deploy_now(&spec).await;
            {
                let mut deploys = env.deploys.lock().unwrap();
                if !matches!(deploys.get(&instance.key), Some(DeployTask::Running { key, .. }) if *key == want) {
                    // The instance left this node (or the spec changed) meanwhile.
                    return;
                }
                deploys.remove(&instance.key);
            }
            let local = match outcome {
                Ok(deployed) => {
                    info!("model runtime {}: deployed with {} ({})", instance.app_id, deployed.build, deployed.model.display());
                    instance.update(|m| {
                        m.report.backend = Some(deployed.backend.clone());
                        m.deployed = Some(deployed);
                        m.report.state = ModelNodeState::Deployed;
                        m.report.reason = None;
                    })
                }
                Err(reason) => {
                    warn!("model runtime {}: deploy failed: {reason}", instance.app_id);
                    let at = buckyos_get_unix_timestamp();
                    let waiting_for_weights = !instance.weights_complete(&spec).await;
                    let detect_seq = env.cached_settings().detect_seq;
                    let loader = loader_install(&env);
                    let failed =
                        DeployTask::Failed { key: want, reason: reason.clone(), at, attempts: attempts + 1, waiting_for_weights, detect_seq, loader };
                    env.deploys.lock().unwrap().insert(instance.key.clone(), failed);
                    instance.update(|m| {
                        m.report.state = ModelNodeState::Failed;
                        m.report.failure = Some(ModelFailure::Deploy);
                        m.report.reason = Some(reason);
                    })
                }
            };
            instance.publish(&local.report).await;
        });
        if let Some(DeployTask::Running { key, abort }) = self.env.deploys.lock().unwrap().get_mut(&self.key) {
            if *key == want {
                *abort = Some(task.abort_handle());
            }
        }
        Ok(())
    }

    /// A removal: the deploy under way is cancelled, and the instance is stopped, not deploying.
    async fn cancelled_deploy(&self) {
        if self.cancel_deploy() {
            info!("model runtime {}: removed, deploy cancelled", self.app_id);
            self.report(|m| {
                if m.report.state == ModelNodeState::Deploying {
                    m.report.state = ModelNodeState::Stopped;
                }
            })
            .await;
        }
    }

    /// Whether the model was asked for (its spec set running) after `at`.
    async fn asked_since(&self, at: u64) -> bool {
        let identity = &self.config.node_execution_spec.app_instance_id;
        let key = user_app_spec_key(identity.owner_user_id(), identity.app_id());
        let Some(raw) = self.env.zone.get(&key).await else {
            return false;
        };
        serde_json::from_str::<SpecRequest>(&raw).ok().and_then(|s| s.model).is_some_and(|m| m.requested_at > at)
    }

    async fn weights_complete(&self, spec: &ModelSpecSection) -> bool {
        match self.env.zone.named_store().await {
            Ok(store) => weights::complete(&store, spec).await,
            Err(_) => false,
        }
    }

    async fn deploy_now(&self, spec: &ModelSpecSection) -> std::result::Result<Deployed, String> {
        let engine = engine_desc(&spec.engine).ok_or_else(|| format!("unknown engine `{}`", spec.engine))?;
        if self.env.launcher(engine.id).is_none() {
            return Err(format!("the engine `{}` is not offered on this node", engine.id));
        }
        if !engine.serves(&spec.format, spec.mode) {
            return Err(format!("{} does not serve {} weights as a {:?} model", engine.id, spec.format, spec.mode));
        }
        let want = deploy_key(spec);
        let progress = |progress: ModelDeployProgress| -> futures::future::BoxFuture<'static, ()> {
            let (env, config, want) = (self.env.clone(), self.config.clone(), want.clone());
            Box::pin(async move {
                let instance = ModelInstance::new(&env, &config);
                let mine = matches!(env.deploys.lock().unwrap().get(&instance.key), Some(DeployTask::Running { key, .. }) if *key == want);
                if mine {
                    instance
                        .report(|m| {
                            if m.report.state == ModelNodeState::Deploying {
                                m.report.deploying = Some(progress);
                            }
                        })
                        .await;
                }
            })
        };
        let build = detect::ensure_engine_build(self.env, &self.config.node_id, engine.id, true, Some(&progress)).await?;
        let store = self.env.zone.named_store().await?;
        let files = weights::locate(&store, spec).await?;
        Ok(Deployed {
            key: want,
            engine: engine.id.to_string(),
            requested: build.requested,
            detect_seq: build.detect_seq,
            build_versions: build.versions,
            build: build.build,
            backend: build.backend,
            binary: build.binary,
            lib_dirs: build.lib_dirs,
            model: files.model,
            mmproj: files.mmproj,
            devices: build.devices,
        })
    }

    /// The device of the scheduler's placement, as the engine names it.
    fn device_arg(&self, deployed: &Deployed, hardware: &detect::Hardware) -> EngineDeviceArg {
        let alloc = self.config.model.as_ref();
        if let Some(pool) = alloc.filter(|a| a.tier != PlacementTier::Cpu).and_then(|a| a.gpu_pool()) {
            if let Some(device) = deployed.devices.get(pool) {
                return EngineDeviceArg::Named(device.clone());
            }
            warn!("model runtime {}: no engine device for pool {pool}; the engine picks", self.app_id);
            return EngineDeviceArg::EngineDefault;
        }
        let cpu_only = deployed.backend == BACKEND_CPU || alloc.is_some_and(|a| a.device == POOL_MEM || a.device == BACKEND_CPU);
        if !cpu_only && unified_gpu(&hardware.devices).is_some() {
            EngineDeviceArg::EngineDefault
        } else {
            EngineDeviceArg::None
        }
    }

    async fn fail_start(&self, code: &str, message: String) -> crate::run_item::ControlRuntItemErrors {
        warn!("model runtime {}: start failed: {message}", self.app_id);
        let failure = error(code, message.clone());
        let now = buckyos_get_unix_timestamp();
        self.report(|m| {
            m.start_failed = Some(failure);
            m.start_failed_at = now;
            m.report.state = ModelNodeState::Failed;
            m.report.failure = Some(ModelFailure::Start);
            m.report.reason = Some(message.clone());
            m.report.failures += 1;
        })
        .await;
        exec_error("start", message)
    }

    fn write_key(&self, key: &str) -> std::result::Result<PathBuf, String> {
        let dir = self.env.keys_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = self.key_file();
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            options.mode(0o600);
        }
        use std::io::Write;
        let mut file = options.open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        file.write_all(key.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }

    /// Starts the engine and returns; the load goes on without us.
    pub(crate) async fn start(&self) -> Result<()> {
        let spec = self.need_spec("start")?.clone();
        if process::load_record(&self.env.engines_dir(), &self.key).is_some_and(|r| r.owned() && r.alive()) {
            return Ok(());
        }
        let local = self.load();
        let current = match local.deployed.clone() {
            Some(deployed) if self.is_current(&deployed, &spec).await => Some(deployed),
            _ => None,
        };
        let Some(deployed) = current else {
            // Deploying (the report says so) or failed to deploy (its reason): the start waits for the deploy.
            self.deploy().await?;
            return Err(exec_error("start", format!("{} is not deployed on this node yet", self.app_id)));
        };
        if let Some(failure) = &local.start_failed {
            if !self.asked_since(local.start_failed_at).await {
                return Err(exec_error("start", format!("{} failed to start and is not started again until it is stopped: {}", self.app_id, failure.message)));
            }
            info!("model runtime {}: asked for again since its start failed; starting it", self.app_id);
            self.update(|m| m.start_failed = None);
        }
        if let Some((wait, failure)) = self.failures().backoff(&self.deployment_key(), buckyos_get_unix_timestamp()) {
            return Err(exec_error("start", format!("{} starts again in {wait}s; last failure: {} ({})", self.app_id, failure.error.message, failure.error.code)));
        }
        let Some(port) = self.config.service_ports_config.get(MODEL_ENGINE_SERVICE_NAME).copied() else {
            return Err(self.fail_start(ERR_PORT_CONFIG, format!("the instance has no `{MODEL_ENGINE_SERVICE_NAME}` port")).await);
        };
        if !port_free(port) {
            return Err(self.fail_start(ERR_PORT_CONFLICT, format!("the engine port 127.0.0.1:{port} is in use")).await);
        }
        let directory = format_is_directory(&spec.format);
        let missing = std::iter::once(&deployed.model).chain(deployed.mmproj.as_ref()).find(|p| if directory { !p.is_dir() } else { !p.is_file() });
        if let Some(missing) = missing {
            let message = format!("the weights {} are gone; deploying again", missing.display());
            self.update(|m| m.deployed = None);
            return Err(exec_error("start", message));
        }
        let Some(launcher) = self.env.launcher(&spec.engine) else {
            return Err(self.fail_start(ERR_START, format!("the engine `{}` is not offered on this node", spec.engine)).await);
        };
        let key_file = match self.write_key(&spec.api_key) {
            Ok(path) => path,
            Err(message) => return Err(self.fail_start(ERR_START, message).await),
        };
        let home = self.home_dir();
        let _ = fs::remove_dir_all(&home);
        if let Err(e) = fs::create_dir_all(&home) {
            return Err(self.fail_start(ERR_START, format!("create {}: {e}", home.display())).await);
        }
        let detect_seq = self.env.settings(&self.config.node_id).await.map(|s| s.detect_seq).unwrap_or(deployed.detect_seq);
        let hardware = self.env.hardware(detect_seq).await;
        let command = launcher.command(&LaunchSpec {
            binary: &deployed.binary,
            lib_dirs: &deployed.lib_dirs,
            model: &deployed.model,
            mmproj: deployed.mmproj.as_deref(),
            port,
            api_key_file: &key_file,
            api_key: &spec.api_key,
            home: &home,
            alias: &spec.served_name,
            ctx_size: spec.ctx_size,
            parallel: spec.parallel,
            device: self.device_arg(&deployed, &hardware),
            mode: spec.mode,
            root: &self.env.root,
        });
        let log = self.log_path();
        rotate_log(&log);
        let identity = match process::spawn_bound(&command, &log) {
            Ok(identity) => identity,
            Err(message) => return Err(self.fail_start(ERR_SPAWN, message).await),
        };
        let now = buckyos_get_unix_timestamp();
        let owner = process::owner();
        let record = process::EngineRecord {
            pid: identity.pid,
            start_time: identity.start_time,
            owner_pid: owner.pid,
            owner_start: owner.start_time,
            app_id: self.app_id.clone(),
            engine: spec.engine.clone(),
            backend: deployed.backend.clone(),
            port,
            started_at: now,
            ready_at: 0,
            log: log.clone(),
        };
        if let Err(message) = process::save_record(&self.env.engines_dir(), &self.key, &record) {
            let _ = crate::service_pkg::stop_process_tree_bounded(identity.pid, launcher.stop_grace()).await;
            return Err(self.fail_start(ERR_START, message).await);
        }
        info!("model runtime {}: {} started on 127.0.0.1:{port} (pid {}, {}, log {})", self.app_id, spec.engine, identity.pid, deployed.build, log.display());
        self.report(|m| {
            m.report.state = ModelNodeState::Starting;
            m.report.reason = None;
            m.report.engine = spec.engine.clone();
            m.report.backend = Some(deployed.backend.clone());
            m.report.last_start_at = now;
            // Only this run's measurement counts: the last run may have had another context size.
            m.report.measured_mb = None;
            m.report.measured_gpu_mb = None;
            m.report.measured_at = 0;
        })
        .await;
        Ok(())
    }

    /// An engine takes more memory after its first requests: the TTS codec and the vision encoder make their buffers
    /// on first use, so the reading at ready can be well under what the model needs. A ready engine is read again on
    /// every observation (a GPU build off macOS, which nvidia-smi reads, at most every `GPU_RESAMPLE_SECS`), and the run
    /// keeps its largest reading, which is what the next run reserves.
    async fn sample_again(&self, record: &process::EngineRecord) -> Option<detect::Measured> {
        if cfg!(not(target_os = "macos")) && record.backend != BACKEND_CPU {
            let now = buckyos_get_unix_timestamp();
            let mut sampled = self.env.sampled_at.lock().unwrap();
            let last = sampled.entry(self.key.clone()).or_insert(record.ready_at);
            if now.saturating_sub(*last) < GPU_RESAMPLE_SECS {
                return None;
            }
            *last = now;
        }
        detect::measure_process_mb(record.pid, &record.backend).await
    }

    pub(crate) async fn stop(&self) -> Result<()> {
        let dir = self.env.engines_dir();
        if let Some(record) = process::load_record(&dir, &self.key) {
            if record.alive() {
                let grace = self.env.launcher(&record.engine).map(|l| l.stop_grace()).unwrap_or(crate::native_app::STOP_GRACE);
                crate::service_pkg::stop_process_tree_bounded(record.pid, grace).await.map_err(|e| exec_error("stop", e.to_string()))?;
                info!("model runtime {}: engine stopped (pid {})", self.app_id, record.pid);
            }
            process::remove_record(&dir, &self.key);
            let now = buckyos_get_unix_timestamp();
            self.update(|m| {
                m.report.state = ModelNodeState::Stopped;
                m.report.reason = None;
                m.report.last_exit_at = now;
            });
        }
        let _ = fs::remove_file(self.key_file());
        let _ = fs::remove_dir_all(self.home_dir());
        self.failures().clear_failure();
        let local = self.update(|m| m.start_failed = None);
        self.publish(&local.report).await;
        Ok(())
    }

    /// Why it does not run, while that holds.
    pub(crate) fn failure(&self) -> Option<DeploymentError> {
        self.load().start_failed.or_else(|| self.failures().failure(&self.deployment_key()).map(|f| f.error))
    }

    pub(crate) async fn observe(&self) -> Result<AppDeploymentObservation> {
        let dir = self.env.engines_dir();
        let started = self.config.target_state == ServiceInstanceState::Started;
        if let Some(mut record) = process::load_record(&dir, &self.key) {
            if !record.owned() {
                if record.alive() {
                    warn!("model runtime {}: an engine of an earlier node_daemon still runs (pid {}), stopping it", self.app_id, record.pid);
                    crate::service_pkg::stop_process_tree_bounded(record.pid, crate::native_app::STOP_GRACE).await.map_err(|e| exec_error("observe", e.to_string()))?;
                }
                process::remove_record(&dir, &self.key);
            } else if record.alive() {
                cap_log(&record.log);
                let readiness = match self.env.launcher(&record.engine) {
                    Some(launcher) => launcher.readiness(record.port).await,
                    None => engine::health_readiness(record.port).await,
                };
                if readiness != Readiness::Ready {
                    self.report(|m| {
                        m.report.state = ModelNodeState::Starting;
                        m.report.reason = None;
                    })
                    .await;
                    return Ok(AppDeploymentObservation::native(ServiceInstanceState::Started, DeploymentHealth::Unknown, None));
                }
                if record.ready_at == 0 {
                    let now = buckyos_get_unix_timestamp();
                    record.ready_at = now;
                    let _ = process::save_record(&dir, &self.key, &record);
                    let measured = detect::measure_process_mb(record.pid, &record.backend).await;
                    self.failures().clear_failure();
                    info!("model runtime {}: ready after {}s, {} MiB", self.app_id, now.saturating_sub(record.started_at), measured.map(|r| r.mb).unwrap_or(0));
                    self.report(|m| {
                        m.report.state = ModelNodeState::Ready;
                        m.report.reason = None;
                        m.report.last_ready_at = now;
                        m.report.measured_mb = measured.map(|r| r.mb);
                        m.report.measured_gpu_mb = measured.and_then(|r| r.gpu_mb);
                        m.report.measured_at = if measured.is_some() { now } else { 0 };
                        m.report.failures = 0;
                    })
                    .await;
                } else {
                    let sampled = self.sample_again(&record).await;
                    let now = buckyos_get_unix_timestamp();
                    self.report(|m| {
                        m.report.state = ModelNodeState::Ready;
                        if let Some(reading) = sampled {
                            take_reading(&mut m.report, reading, now);
                        }
                    })
                    .await;
                }
                return Ok(AppDeploymentObservation::native(ServiceInstanceState::Started, DeploymentHealth::Healthy, None));
            } else {
                return Ok(self.exited(record).await);
            }
        }
        if !started {
            self.update(|m| m.start_failed = None);
            self.failures().clear_failure();
        }
        if self.config.removal.is_some() {
            self.cancelled_deploy().await;
        }
        match self.env.deploys.lock().unwrap().get(&self.key) {
            // A stopped instance whose deploy runs in the background does not run: whoever waits for it to stop
            // (an uninstall) does not wait for the download.
            Some(DeployTask::Running { .. }) if !started => return Ok(AppDeploymentObservation::without_container(ServiceInstanceState::Stopped)),
            Some(DeployTask::Running { .. }) => return Ok(AppDeploymentObservation::native(ServiceInstanceState::Deploying, DeploymentHealth::Unknown, None)),
            Some(DeployTask::Failed { reason, .. }) => {
                return Ok(AppDeploymentObservation::native(ServiceInstanceState::NotExist, DeploymentHealth::Unhealthy, Some(error(ERR_DEPLOY, reason.clone()))))
            }
            None => {}
        }
        let Some(spec) = self.spec() else {
            return Ok(AppDeploymentObservation::native(ServiceInstanceState::NotExist, DeploymentHealth::Unhealthy, Some(error(ERR_DEPLOY, "the instance has no model section"))));
        };
        let local = self.load();
        let current = match local.deployed.as_ref() {
            Some(deployed) => self.is_current(deployed, spec).await,
            None => false,
        };
        if !current {
            return Ok(AppDeploymentObservation::without_container(ServiceInstanceState::NotExist));
        }
        if let Some(failure) = local.start_failed.clone() {
            return Ok(AppDeploymentObservation::native(ServiceInstanceState::Exited, DeploymentHealth::Unhealthy, Some(failure)));
        }
        if let Some(failure) = self.failures().failure(&self.deployment_key()) {
            return Ok(AppDeploymentObservation::native(ServiceInstanceState::Exited, DeploymentHealth::Unhealthy, Some(failure.error)));
        }
        self.report(|m| {
            m.report.state = match m.report.state {
                ModelNodeState::Starting | ModelNodeState::Ready => ModelNodeState::Stopped,
                ModelNodeState::Deploying => ModelNodeState::Deployed,
                state => state,
            }
        })
        .await;
        Ok(AppDeploymentObservation::without_container(ServiceInstanceState::Stopped))
    }

    /// The engine went away on its own: before it was ready a start failure, after that a crash.
    async fn exited(&self, record: process::EngineRecord) -> AppDeploymentObservation {
        process::remove_record(&self.env.engines_dir(), &self.key);
        let _ = fs::remove_file(self.key_file());
        let tail = log_tail(&record.log);
        let tail = if tail.is_empty() { "<empty>".to_string() } else { tail };
        let now = buckyos_get_unix_timestamp();
        let (failure, kind) = if record.ready_at == 0 {
            let failure = error(ERR_START, format!("the engine (pid {}) exited before it was ready; last log lines: {tail}", record.pid));
            let failure2 = failure.clone();
            self.update(|m| {
                m.start_failed = Some(failure2);
                m.start_failed_at = now;
            });
            (failure, ModelFailure::Start)
        } else {
            (self.failures().record_failure(&self.deployment_key(), ERR_EXITED, format!("the engine (pid {}) exited; last log lines: {tail}", record.pid)).error, ModelFailure::Exited)
        };
        warn!("model runtime {}: {}", self.app_id, failure.message);
        self.report(|m| {
            m.report.state = ModelNodeState::Failed;
            m.report.failure = Some(kind);
            m.report.reason = Some(failure.message.clone());
            m.report.last_exit_at = now;
            m.report.failures += 1;
        })
        .await;
        AppDeploymentObservation::native(ServiceInstanceState::Exited, DeploymentHealth::Unhealthy, Some(failure))
    }

    /// Uninstall (L6-3): the engine stops and everything this node kept about the instance goes, its report too. The
    /// weights and the engine builds stay: the installer and the extension package own them.
    pub(crate) async fn remove(&self) -> Vec<String> {
        let mut errors = Vec::new();
        if let Err(error) = self.stop().await {
            errors.push(format!("stop: {error}"));
        }
        forget(self.env, &self.key, &self.config.node_id, &self.app_id).await;
        errors
    }
}

async fn forget(env: &Arc<ModelEnv>, key: &str, node_id: &str, app_id: &str) {
    if let Some(DeployTask::Running { abort: Some(abort), .. }) = env.deploys.lock().unwrap().remove(key) {
        abort.abort();
    }
    NativeProcess::new(env.engines_dir(), key).clear_failure();
    process::remove_record(&env.engines_dir(), key);
    let _ = fs::remove_file(env.models_dir().join(format!("{key}.json")));
    let _ = fs::remove_file(env.keys_dir().join(format!("{key}.key")));
    if !app_id.is_empty() {
        let report_key = model_runtime_model_key(node_id, app_id);
        env.published.lock().unwrap().remove(&report_key);
        if let Err(error) = env.zone.delete(&report_key).await {
            warn!("model runtime {app_id}: remove its report: {error}");
        }
    }
}

/// Engines and state of model instances this node no longer has (uninstalled while node_daemon was down): stopped
/// and forgotten. Instances still in the node config, whatever their target, are left to their own round.
pub(crate) async fn sweep(env: &Arc<ModelEnv>, node_id: &str, apps: &[AppServiceInstanceConfig]) {
    let wanted: HashSet<String> = apps
        .iter()
        .filter(|app| app.node_execution_spec.app_type == AppType::Model)
        .map(|app| app.node_execution_spec.app_instance_id.runtime_key())
        .collect();
    let mut keys = HashSet::new();
    for (dir, suffix) in [(env.engines_dir(), ".engine.json"), (env.models_dir(), ".json")] {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if let Some(key) = entry.file_name().to_string_lossy().strip_suffix(suffix) {
                keys.insert(key.to_string());
            }
        }
    }
    for key in keys.into_iter().filter(|k| !wanted.contains(k)) {
        let app_id = process::load_record(&env.engines_dir(), &key)
            .map(|r| r.app_id)
            .or_else(|| fs::read_to_string(env.models_dir().join(format!("{key}.json"))).ok().and_then(|raw| serde_json::from_str::<LocalModel>(&raw).ok()).map(|m| m.app_id))
            .unwrap_or_default();
        if let Some(record) = process::load_record(&env.engines_dir(), &key).filter(|r| r.alive()) {
            warn!("model runtime: {app_id} is no longer on this node, stopping its engine (pid {})", record.pid);
            if let Err(error) = crate::service_pkg::stop_process_tree_bounded(record.pid, crate::native_app::STOP_GRACE).await {
                warn!("model runtime: stop the engine of {app_id}: {error}");
                continue;
            }
        }
        forget(env, &key, node_id, &app_id).await;
    }
}

fn rotate_log(log: &Path) {
    if fs::metadata(log).map(|m| m.len() > LOG_CAP_BYTES).unwrap_or(false) {
        let mut rotated = log.as_os_str().to_owned();
        rotated.push(".1");
        let _ = fs::rename(log, PathBuf::from(rotated));
    }
}

/// A running engine's log past the cap is copied to `<log>.1` and emptied in place (the engine appends).
fn cap_log(log: &Path) {
    if !fs::metadata(log).map(|m| m.len() > LOG_CAP_BYTES).unwrap_or(false) {
        return;
    }
    let mut rotated = log.as_os_str().to_owned();
    rotated.push(".1");
    if fs::copy(log, PathBuf::from(rotated)).is_ok() {
        if let Ok(file) = fs::OpenOptions::new().write(true).open(log) {
            let _ = file.set_len(0);
        }
    }
}

/// One round of the model instances of a node: every stop is done before any start, so two models never hold the same
/// memory at once because one round both releases one and activates another.
pub(crate) async fn stops_then_starts<T, F, Fut>(items: Vec<T>, stops: impl Fn(&T) -> bool, run: F)
where
    F: Fn(T) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    use futures::stream::{self, StreamExt};
    let (stopping, starting): (Vec<T>, Vec<T>) = items.into_iter().partition(|item| stops(item));
    stream::iter(stopping).for_each_concurrent(4, &run).await;
    stream::iter(starting).for_each_concurrent(4, &run).await;
}
