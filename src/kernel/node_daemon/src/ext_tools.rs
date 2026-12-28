//! The extension package reconciler (ExtTools TODO §3.3, X3): this node's `NodeConfig.ext_tools` against what is installed.
//! `native` is `$BUCKYOS_ROOT/tools`, for whatever runs on the machine itself: host runtimes, the workflow service's media
//! functions. On Linux the workers mount that same directory. Where Docker runs in a VM they cannot run its files, so there
//! is a second root, `container`: a real volume filled with the Linux payload, through the worker image's copy of the one
//! engine in `buckyos_api::ext_tools_install`. Agents and their services never install anything: they read `tools/installs/`.
//!
//! A package's online items (`tools/online/<item>/`) are downloaded here from their upstream, beside the reconciler and
//! never in its way: once by itself when the package is there and the item never was, and after that only when the
//! administrator asks (`nodes/<node>/ext_tools_online/<item>`). A download that fails stays failed.

use crate::app_loader::{CommandOutput, PlatformTarget};
use crate::paios_images::{self, PaiosDocker, PaiosImageKind, EXTTOOL_MOUNT_ROOT};
use buckyos_api::ext_tools_install::*;
use buckyos_api::pikg::PikgReader;
use buckyos_api::{
    ext_tools_container_platform, ext_tools_current_platform, ext_tools_install_order, ext_tools_node_status_key, ext_tools_online_request_key,
    ext_tools_online_request_prefix, ext_tools_platform, get_buckyos_api_runtime, ExtToolsNodeStatus, ExtToolsOnlineRequest,
    ExtToolsOnlineState, ExtToolsOnlineStatus, ExtToolsPlatform, ExtToolsStage, ExtToolsTargetStatus, NodeExtTools, RepoServeRequestContext,
    RuntimeNamedStore, REPO_SERVE_STATUS_OK,
};
use buckyos_kit::get_buckyos_root_dir;
use log::{info, warn};
use named_store::{NamedDataMgr, PinScope};
use ndn_lib::{load_named_obj_and_verify, ChunkId, ChunkList, ChunkReader, FileObject, NdnResult, ObjId};
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(15);
/// How often a download's progress is looked at between rounds.
const PROGRESS_TICK: Duration = Duration::from_secs(2);
const RETRY_MIN: Duration = Duration::from_secs(30);
const RETRY_MAX: Duration = Duration::from_secs(30 * 60);
const VOLUME_STATE_TTL: Duration = Duration::from_secs(300);
const DOWNLOAD_DIR: &str = "local/node_daemon/ext_tools";
/// Archives of online items on their way to the tools volume. Not under `DOWNLOAD_DIR`, which every round clears.
const ONLINE_DOWNLOAD_DIR: &str = "local/node_daemon/ext_tools_online";
const INTERRUPTED: &str = "the node stopped during the download";
const NATIVE: &str = "native";
const CONTAINER: &str = "container";

/// What an online item needs next on one tools root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OnlineStep {
    Keep,
    /// Download it, answering the request made at `request_ms`; 0: nobody asked, its package was just installed.
    Download { request_ms: u64 },
    /// The record says a download is under way and none is: the node stopped in the middle of it.
    Interrupted,
}

/// For an item with no download under way. By itself only when it is `auto` and was never tried: a failure is not
/// retried, after a restart either. A request newer than the one the record answered always downloads again.
pub(crate) fn plan_online(entry: &ExtToolsOnlineEntry, request: Option<&ExtToolsOnlineRequest>) -> OnlineStep {
    let asked = request.map(|r| r.request_ms).unwrap_or(0);
    if asked > entry.request_ms {
        return OnlineStep::Download { request_ms: asked };
    }
    match entry.status.state {
        ExtToolsOnlineState::Downloading => OnlineStep::Interrupted,
        ExtToolsOnlineState::Missing if entry.auto => OnlineStep::Download { request_ms: asked },
        _ => OnlineStep::Keep,
    }
}

/// Downloads of one online item on one root that failed in a row: how many, when the last one ended and why. Only in
/// memory: a restart of the node forgets them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OnlineFailures {
    pub count: u32,
    pub at_ms: u64,
    pub error: String,
}

impl OnlineFailures {
    /// After the first failure the next request downloads at once; after `n` in a row, not before 2^(n-2) minutes
    /// went by since the last one, half an hour at most.
    pub(crate) fn retry_at_ms(&self) -> u64 {
        if self.count < 2 {
            return 0;
        }
        self.at_ms + (60_000u64 << (self.count - 2).min(5)).min(30 * 60_000)
    }

    /// The answer to a request that comes too early: the last failure, how often it failed and when it tries again.
    pub(crate) fn early_answer(&self) -> String {
        let at = chrono::DateTime::from_timestamp_millis(self.retry_at_ms() as i64).map(|t| t.format("%H:%M UTC").to_string()).unwrap_or_default();
        format!("{} (failed {} times in a row; the node tries again after {at})", self.error.trim_end_matches('.'), self.count)
    }
}

/// Whether a request (`request_ms` > 0; the automatic download is not one) comes before the failures in a row allow
/// another download: it is answered with the last failure instead.
pub(crate) fn asked_too_soon(failures: Option<&OnlineFailures>, request_ms: u64, now_ms: u64) -> bool {
    request_ms > 0 && failures.is_some_and(|f| now_ms < f.retry_at_ms())
}

/// Count how a download ended: one more failure in a row, or none once it is ready.
pub(crate) fn count_online_outcome(failures: &mut HashMap<(String, String), OnlineFailures>, key: (String, String), status: &ExtToolsOnlineStatus, now_ms: u64) {
    match status.state {
        ExtToolsOnlineState::Ready => {
            failures.remove(&key);
        }
        ExtToolsOnlineState::Failed => {
            let failed = failures.entry(key).or_default();
            failed.count += 1;
            failed.at_ms = now_ms;
            failed.error = status.error.clone().unwrap_or_else(|| "the download failed".to_string());
        }
        ExtToolsOnlineState::Missing | ExtToolsOnlineState::Downloading => {}
    }
}

/// A download under way, as the reconciler follows it.
struct OnlineDownload {
    package: String,
    job: Arc<ExtToolsOnlineJob>,
    task: tokio::task::JoinHandle<()>,
    status: ExtToolsOnlineStatus,
}

impl OnlineDownload {
    /// Progress in steps of one percent: that is how often it is worth telling the Zone.
    fn status(&mut self) -> ExtToolsOnlineStatus {
        let step = (self.status.size_bytes / 100).max(1);
        let downloaded = self.job.downloaded_bytes.load(Ordering::Relaxed) / step * step;
        if downloaded != self.status.downloaded_bytes {
            self.status.downloaded_bytes = downloaded;
            self.status.updated_at_ms = now_ms();
        }
        self.status.clone()
    }
}

/// What a tools root needs next for one package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// Installed and what is asked for.
    Keep,
    /// The right bytes, unpacked from the release: the desired state owns it from now on.
    Adopt,
    /// Not there, or another version.
    Install { platform: String },
    /// Installed, and asked to go.
    Remove,
    /// Not there, and asked not to be.
    Absent,
    /// This root's platform has no payload.
    Unsupported,
    /// The Zone's entry for it does not read: whatever is there stays, and the reason is reported.
    Hold { error: String },
}

/// `wanted`: this node's target state; `unreadable`: its entries that do not read, by id. Whatever is enabled and has a
/// payload gets installed; what was installed for the desired state leaves with it; what a release seeded stays until the
/// desired state says otherwise. The same AppDoc in another `.pikg` is the package already there: only its record learns
/// the new file. In the order the steps are taken: removals with what depends on a package before it, then the rest with
/// what a package requires before it.
pub(crate) fn plan_root(
    wanted: &BTreeMap<String, NodeExtTools>,
    unreadable: &BTreeMap<String, String>,
    installed: &BTreeMap<String, ExtToolsInstall>,
    payload_of: impl Fn(&NodeExtTools) -> Option<&String>,
) -> Vec<(String, Step)> {
    let mut steps = BTreeMap::new();
    for (id, entry) in wanted {
        let current = installed.get(id);
        let step = if !entry.enabled {
            if current.is_some() { Step::Remove } else { Step::Absent }
        } else {
            match payload_of(entry) {
                None => Step::Unsupported,
                Some(platform) => match current {
                    Some(install) if entry.is_same_package(install.pikg_digest.as_deref(), install.app_doc_object_id.as_deref()) => {
                        if install.origin == ExtToolsOrigin::Seed || install.pikg_digest.as_deref() != Some(entry.pikg_digest.as_str()) {
                            Step::Adopt
                        } else {
                            Step::Keep
                        }
                    }
                    _ => Step::Install { platform: platform.clone() },
                },
            }
        };
        steps.insert(id.clone(), step);
    }
    for (id, error) in unreadable {
        steps.insert(id.clone(), Step::Hold { error: error.clone() });
    }
    for (id, install) in installed {
        if !steps.contains_key(id) {
            steps.insert(id.clone(), if install.origin == ExtToolsOrigin::Desired { Step::Remove } else { Step::Keep });
        }
    }
    let requires: BTreeMap<String, Vec<String>> = steps.keys().map(|id| (id.clone(), wanted.get(id).map(|w| w.requires.clone()).unwrap_or_default())).collect();
    let order = ext_tools_install_order(&requires);
    let mut ordered: Vec<(String, Step)> = order.iter().rev().filter_map(|id| matches!(steps.get(id), Some(Step::Remove)).then(|| (id.clone(), Step::Remove))).collect();
    for id in &order {
        if let Some(step) = steps.remove(id).filter(|step| *step != Step::Remove) {
            ordered.push((id.clone(), step));
        }
    }
    ordered
}

/// This node's target state as the scheduler wrote it, entry by entry: one entry that does not read is held, not dropped.
pub(crate) fn wanted_of(config: &serde_json::Value) -> (BTreeMap<String, NodeExtTools>, BTreeMap<String, String>) {
    let mut wanted = BTreeMap::new();
    let mut unreadable = BTreeMap::new();
    for (id, raw) in config.get("ext_tools").and_then(serde_json::Value::as_object).into_iter().flatten() {
        match serde_json::from_value::<NodeExtTools>(raw.clone()) {
            Ok(entry) => {
                wanted.insert(id.clone(), entry);
            }
            Err(error) => {
                unreadable.insert(id.clone(), format!("the Zone's entry for {id} does not read: {error}"));
            }
        }
    }
    (wanted, unreadable)
}

/// The packages the desired state has an opinion on, an entry that does not read included: the seed leaves them alone.
pub(crate) fn named_of(wanted: &BTreeMap<String, NodeExtTools>, unreadable: &BTreeMap<String, String>) -> BTreeSet<String> {
    wanted.keys().chain(unreadable.keys()).cloned().collect()
}

/// Failed installs wait, longer each time; a change of what is asked for starts over.
#[derive(Default)]
struct RetryClock {
    failures: HashMap<(String, String, String), (u32, Instant)>,
}

impl RetryClock {
    fn waiting(&self, key: &(String, String, String)) -> bool {
        self.failures.get(key).is_some_and(|(count, at)| at.elapsed() < (RETRY_MIN * 2u32.saturating_pow(*count - 1)).min(RETRY_MAX))
    }

    fn failed(&mut self, key: (String, String, String)) {
        let entry = self.failures.entry(key).or_insert((0, Instant::now()));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = Instant::now();
    }

    fn succeeded(&mut self, key: &(String, String, String)) {
        self.failures.remove(key);
    }
}

fn engine_result<T: DeserializeOwned>(output: &CommandOutput) -> Result<T, String> {
    let line = output.stdout.lines().rev().find(|line| line.trim_start().starts_with('{'));
    let Some(line) = line else {
        return Err(format!("the worker image's engine printed no result: {} {}", output.stdout.trim(), output.stderr.trim()));
    };
    let value: serde_json::Value = serde_json::from_str(line).map_err(|e| format!("engine result: {e}"))?;
    if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        return Err(value.get("error").and_then(serde_json::Value::as_str).unwrap_or("the engine failed").to_string());
    }
    serde_json::from_value(value.get("result").cloned().unwrap_or_default()).map_err(|e| format!("engine result: {e}"))
}

/// The tools volume, reached through the worker image.
struct VolumeRoot {
    state: Option<(Instant, BTreeMap<String, ExtToolsInstall>)>,
    online: Option<(Instant, BTreeMap<String, ExtToolsOnlineEntry>)>,
    /// The seed image's payload, for a machine whose release carries no Linux tar, was looked at.
    own_seed_tried: bool,
}

/// Run the worker image's engine against the tools volume. It has no network there.
async fn volume_engine<T: DeserializeOwned>(mount: Option<(&str, &str)>, args: Vec<String>) -> Result<T, String> {
    let worker = VolumeRoot::prepare().await?;
    let mut command = args;
    command.extend(["--root".to_string(), EXTTOOL_MOUNT_ROOT.to_string()]);
    let output = PaiosDocker::new(None).run_tools_engine(worker.as_str(), mount, &command).await.map_err(|e| e.to_string())?;
    engine_result(&output)
}

/// An online item of the tools volume: the archive is downloaded here, where the network is, and the engine in the
/// worker image checks and unpacks it.
async fn volume_online(item: &str, job: &ExtToolsOnlineJob) -> Result<ExtToolsOnlineRecord, String> {
    let step = |command: &str| vec![command.to_string(), "--item".to_string(), item.to_string(), "--request-ms".to_string(), job.request_ms.load(Ordering::Relaxed).to_string()];
    let entry: ExtToolsOnlineEntry = volume_engine(None, step("online-begin")).await?;
    let archive = get_buckyos_root_dir().join(ONLINE_DOWNLOAD_DIR).join(format!("{item}-{}", entry.source.sha256));
    let fetched = ext_tools_online_fetch(&entry.source, &archive, &ExtToolsOnlineLimits::default(), &mut |received| job.downloaded_bytes.store(received, Ordering::Relaxed)).await;
    let placed = match fetched {
        Ok(()) => {
            let mut args = step("online-apply");
            args.extend(["--archive".to_string(), "/in/archive".to_string()]);
            volume_engine(Some((archive.to_string_lossy().as_ref(), "/in/archive")), args).await
        }
        Err(error) => Err(error),
    };
    let _ = std::fs::remove_file(&archive);
    if let Err(error) = &placed {
        let mut args = step("online-fail");
        args.extend(["--error".to_string(), error.clone()]);
        let _ = volume_engine::<ExtToolsOnlineRecord>(None, args).await;
    }
    placed
}

/// Inside the volume: what the seed image copied there.
const VOLUME_SEED_DIR: &str = "/opt/buckyos/tools/seed";

impl VolumeRoot {
    async fn prepare() -> Result<String, String> {
        let root = get_buckyos_root_dir();
        let arch = PlatformTarget::current().arch;
        let worker = paios_images::resolve(PaiosImageKind::Aios, arch, root.as_path())?
            .ok_or_else(|| "this node has no worker image".to_string())?;
        let exttool = paios_images::resolve(PaiosImageKind::Exttool, arch, root.as_path())?;
        let docker = PaiosDocker::new(None);
        docker.ensure_image(&worker).await.map_err(|e| e.to_string())?;
        docker.prepare_exttool(exttool.as_ref(), worker.reference.as_str()).await.map_err(|e| e.to_string())?;
        Ok(worker.reference)
    }

    async fn engine<T: DeserializeOwned>(&mut self, mount: Option<(&str, &str)>, args: Vec<String>) -> Result<T, String> {
        let result = volume_engine(mount, args).await;
        self.forget();
        result
    }

    /// What was read from the volume no longer holds.
    fn forget(&mut self) {
        self.state = None;
        self.online = None;
    }

    /// A worker image from before online items has no answer: the volume has none until the image is replaced.
    async fn online(&mut self) -> BTreeMap<String, ExtToolsOnlineEntry> {
        if let Some((at, online)) = &self.online {
            if at.elapsed() < VOLUME_STATE_TTL {
                return online.clone();
            }
        }
        let online: BTreeMap<String, ExtToolsOnlineEntry> = volume_engine(None, vec!["online".to_string()]).await.unwrap_or_else(|error| {
            warn!("ext_tools {CONTAINER}: online items: {error}");
            BTreeMap::new()
        });
        self.online = Some((Instant::now(), online.clone()));
        online
    }

    async fn installed(&mut self) -> Result<BTreeMap<String, ExtToolsInstall>, String> {
        if let Some((at, state)) = &self.state {
            if at.elapsed() < VOLUME_STATE_TTL {
                return Ok(state.clone());
            }
        }
        let state: BTreeMap<String, ExtToolsInstall> = self.engine(None, vec!["status".to_string()]).await?;
        self.state = Some((Instant::now(), state.clone()));
        Ok(state)
    }
}

enum ToolsTarget {
    Native(ToolsRoot),
    Volume(VolumeRoot),
}

fn skip_smoke() -> bool {
    std::env::var(EXT_TOOLS_SKIP_SMOKE_ENV).is_ok_and(|value| !value.is_empty() && value != "0")
}

fn seed_dir() -> PathBuf {
    get_buckyos_root_dir().join(EXT_TOOLS_PIN_DIR)
}

/// The engine's `seed` of the pin in `dir`, as a worker container sees it, leaving alone what the desired state names.
fn seed_args(dir: &str, named: &BTreeSet<String>) -> Vec<String> {
    let mut args = vec!["seed".to_string(), "--dir".to_string(), dir.to_string()];
    if !named.is_empty() {
        args.extend(["--named".to_string(), named.iter().cloned().collect::<Vec<_>>().join(",")]);
    }
    if skip_smoke() {
        args.push("--skip-smoke".to_string());
    }
    args
}

impl ToolsTarget {
    fn name(&self) -> &'static str {
        match self {
            Self::Native(_) => NATIVE,
            Self::Volume(_) => CONTAINER,
        }
    }

    fn payload_of<'a>(&self, entry: &'a NodeExtTools) -> Option<&'a String> {
        match self {
            Self::Native(_) => entry.payload.as_ref(),
            Self::Volume(_) => entry.container_payload.as_ref(),
        }
    }

    fn platform(&self) -> Option<&'static ExtToolsPlatform> {
        match self {
            Self::Native(_) => ext_tools_current_platform(),
            Self::Volume(_) => ext_tools_container_platform(std::env::consts::ARCH),
        }
    }

    async fn installed(&mut self) -> Result<BTreeMap<String, ExtToolsInstall>, String> {
        match self {
            Self::Native(root) => {
                let root = ToolsRoot::new(root.path());
                tokio::task::spawn_blocking(move || {
                    root.prepare()?;
                    Ok(root.installed())
                })
                .await
                .map_err(|e| e.to_string())?
            }
            Self::Volume(volume) => volume.installed().await,
        }
    }

    /// What `installed` says is really in place, or put back from the version directory it came from. A worker's volume
    /// can only be looked at through a container, and nothing else writes it.
    async fn repair(&self, id: &str, install: Option<&ExtToolsInstall>) -> Result<(), String> {
        let (Self::Native(root), Some(install)) = (self, install) else {
            return Ok(());
        };
        if root.health(id).is_ok() {
            return Ok(());
        }
        warn!("ext_tools native: {id} is damaged; restoring it from {}", install.dir);
        let (root, id, dir, origin) = (ToolsRoot::new(root.path()), id.to_string(), install.dir.clone(), install.origin);
        tokio::task::spawn_blocking(move || root.activate_existing(&id, &dir, origin).map(|_| ())).await.map_err(|e| e.to_string())?
    }

    /// Unpack what the release shipped for packages this root never had. A package the desired state already names is
    /// not seeded: it comes from there, or has been asked to stay away.
    async fn seed(&mut self, named: &BTreeSet<String>) -> Result<Vec<ExtToolsInstall>, String> {
        let dir = seed_dir();
        let installed = self.installed().await?;
        if let Self::Native(root) = self {
            let inside = root.path().join("seed");
            if inside.is_dir() {
                let (root, platform, skip, named) = (ToolsRoot::new(root.path()), self.platform(), skip_smoke(), named.clone());
                if let Some(platform) = platform {
                    return tokio::task::spawn_blocking(move || root.seed(&inside, platform, skip, &named)).await.map_err(|e| e.to_string())?;
                }
            }
        }
        if let Self::Volume(volume) = self {
            if !volume.own_seed_tried && installed.is_empty() && named.is_empty() {
                volume.own_seed_tried = true;
                let seeded: Vec<ExtToolsInstall> = volume.engine(None, seed_args(VOLUME_SEED_DIR, named)).await?;
                if !seeded.is_empty() {
                    return Ok(seeded);
                }
            }
        }
        let Some(pin) = ExtToolsPinFile::load(&dir)? else {
            return Ok(Vec::new());
        };
        let Some(platform) = self.platform() else {
            return Ok(Vec::new());
        };
        let needed = pin.packages.iter().any(|(id, package)| !installed.contains_key(id) && !named.contains(id) && package.platforms.get(platform.name).is_some_and(|p| dir.join(&p.file).is_file()));
        if !needed {
            return Ok(Vec::new());
        }
        self.seed_from(dir, named).await
    }

    async fn seed_from(&mut self, dir: PathBuf, named: &BTreeSet<String>) -> Result<Vec<ExtToolsInstall>, String> {
        let Some(platform) = self.platform() else {
            return Ok(Vec::new());
        };
        match self {
            Self::Native(root) => {
                let (root, skip, named) = (ToolsRoot::new(root.path()), skip_smoke(), named.clone());
                tokio::task::spawn_blocking(move || root.seed(&dir, platform, skip, &named)).await.map_err(|e| e.to_string())?
            }
            Self::Volume(volume) => {
                let host = dir.to_string_lossy().to_string();
                volume.engine(Some((host.as_str(), "/in")), seed_args("/in", named)).await
            }
        }
    }

    async fn activate_kept(&mut self, id: &str, entry: &NodeExtTools) -> Result<Option<ExtToolsInstall>, String> {
        match self {
            Self::Native(root) => {
                let root = ToolsRoot::new(root.path());
                let (id, digest, app_doc) = (id.to_string(), entry.pikg_digest.clone(), entry.app_doc_object_id.clone());
                tokio::task::spawn_blocking(move || match root.find_version(&id, &digest, Some(app_doc.as_str())) {
                    Some(dir) => {
                        root.activate_existing(&id, &dir, ExtToolsOrigin::Desired)?;
                        root.adopt(&id, Some(&digest), Some(&app_doc))?;
                        Ok(root.install_record(&id))
                    }
                    None => Ok(None),
                })
                .await
                .map_err(|e| e.to_string())?
            }
            Self::Volume(volume) => {
                let mut args = vec!["activate".to_string(), "--id".to_string(), id.to_string(), "--pikg-digest".to_string(), entry.pikg_digest.clone()];
                if !entry.app_doc_object_id.is_empty() {
                    args.extend(["--app-doc-object-id".to_string(), entry.app_doc_object_id.clone()]);
                }
                let result: Result<ExtToolsInstall, String> = volume.engine(None, args).await;
                match result {
                    Ok(install) => Ok(Some(install)),
                    Err(error) if error.contains("not here") => Ok(None),
                    Err(error) => Err(error),
                }
            }
        }
    }

    /// `expected`: the digest the tar must have, when it comes from the seed (the Repo's is checked against its object id).
    async fn install(&mut self, tar: &Path, expected: Option<&str>, id: &str, entry: &NodeExtTools, platform: &'static ExtToolsPlatform) -> Result<ExtToolsInstall, String> {
        let app_doc = Some(entry.app_doc_object_id.clone()).filter(|a| !a.is_empty());
        match self {
            Self::Native(root) => {
                let root = ToolsRoot::new(root.path());
                let (tar, id, digest, expected) = (tar.to_path_buf(), id.to_string(), entry.pikg_digest.clone(), expected.map(str::to_string));
                tokio::task::spawn_blocking(move || {
                    root.install(
                        &ExtToolsApply {
                            tar: &tar,
                            id: &id,
                            expected_digest: expected.as_deref(),
                            pikg_digest: Some(&digest),
                            app_doc_object_id: app_doc.as_deref(),
                            platform,
                            origin: ExtToolsOrigin::Desired,
                            skip_smoke: false,
                        },
                        &mut |_| {},
                    )
                })
                .await
                .map_err(|e| e.to_string())?
            }
            Self::Volume(volume) => {
                let host = tar.to_string_lossy().to_string();
                let mut args = vec![
                    "apply".to_string(),
                    "--tar".to_string(),
                    "/in/payload.tar.gz".to_string(),
                    "--id".to_string(),
                    id.to_string(),
                    "--pikg-digest".to_string(),
                    entry.pikg_digest.clone(),
                ];
                if let Some(app_doc) = app_doc {
                    args.extend(["--app-doc-object-id".to_string(), app_doc]);
                }
                if let Some(expected) = expected {
                    args.extend(["--digest".to_string(), expected.to_string()]);
                }
                volume.engine(Some((host.as_str(), "/in/payload.tar.gz")), args).await
            }
        }
    }

    async fn adopt(&mut self, id: &str, entry: &NodeExtTools) -> Result<(), String> {
        let app_doc = Some(entry.app_doc_object_id.as_str()).filter(|a| !a.is_empty());
        match self {
            Self::Native(root) => root.adopt(id, Some(&entry.pikg_digest), app_doc),
            Self::Volume(volume) => {
                let mut args = vec!["adopt".to_string(), "--id".to_string(), id.to_string(), "--pikg-digest".to_string(), entry.pikg_digest.clone()];
                if let Some(app_doc) = app_doc {
                    args.extend(["--app-doc-object-id".to_string(), app_doc.to_string()]);
                }
                volume.engine::<serde_json::Value>(None, args).await.map(|_| ())
            }
        }
    }

    async fn remove(&mut self, id: &str) -> Result<(), String> {
        match self {
            Self::Native(root) => {
                let root = ToolsRoot::new(root.path());
                let id = id.to_string();
                tokio::task::spawn_blocking(move || root.remove(&id)).await.map_err(|e| e.to_string())?
            }
            Self::Volume(volume) => volume.engine::<serde_json::Value>(None, vec!["remove".to_string(), "--id".to_string(), id.to_string()]).await.map(|_| ()),
        }
    }

    /// The online items of the packages active on this root.
    async fn online(&mut self) -> Result<BTreeMap<String, ExtToolsOnlineEntry>, String> {
        match self {
            Self::Native(root) => {
                let root = ToolsRoot::new(root.path());
                tokio::task::spawn_blocking(move || root.online()).await.map_err(|e| e.to_string())
            }
            Self::Volume(volume) => Ok(volume.online().await),
        }
    }

    async fn online_fail(&mut self, item: &str, error: &str, request_ms: u64) -> Result<ExtToolsOnlineRecord, String> {
        match self {
            Self::Native(root) => {
                let (root, item, error) = (ToolsRoot::new(root.path()), item.to_string(), error.to_string());
                tokio::task::spawn_blocking(move || root.online_fail(&item, &error, request_ms)).await.map_err(|e| e.to_string())?
            }
            Self::Volume(volume) => {
                let args = ["online-fail", "--item", item, "--error", error, "--request-ms", &request_ms.to_string()].map(str::to_string).to_vec();
                let record = volume.engine(None, args).await;
                volume.forget();
                record
            }
        }
    }

    /// Start a download and come back at once: it runs beside the reconciler, which only looks at how far it is.
    fn start_online(&self, item: &str, job: Arc<ExtToolsOnlineJob>) -> tokio::task::JoinHandle<()> {
        let (name, item) = (self.name(), item.to_string());
        let root = match self {
            Self::Native(root) => Some(root.path().to_path_buf()),
            Self::Volume(_) => None,
        };
        tokio::spawn(async move {
            let done = match root {
                Some(root) => ext_tools_online_install(&root, &item, &ExtToolsOnlineLimits::default(), &job).await,
                None => volume_online(&item, &job).await,
            };
            match done {
                Ok(record) => info!("ext_tools {name}: online item {item} {} is ready", record.version),
                Err(error) => warn!("ext_tools {name}: online item {item}: {error}"),
            }
        })
    }

    /// A download ended: what the volume said before no longer holds.
    fn online_ended(&mut self) {
        if let Self::Volume(volume) = self {
            volume.forget();
        }
    }
}

/// The payload of `platform` out of the `.pikg` the Repo keeps, to a file. A node whose named store lacks the package (any
/// node but the Repo's) copies it in first.
async fn fetch_payload(node_id: &str, entry: &NodeExtTools, platform: &ExtToolsPlatform, dest: &Path) -> Result<(), String> {
    let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
    let store = runtime.get_local_named_store().await.map_err(|e| format!("named store: {e}"))?;
    let file_id = ObjId::new(&entry.content_id).map_err(|e| format!("{}: {e}", entry.content_id))?;
    if !store.is_object_stored(&file_id, None).await.unwrap_or(false) {
        fetch_package(node_id, &entry.content_id, &store, &file_id).await?;
    }
    extract_payload(store, &file_id, entry, platform, dest).await
}

/// Copies of Repo packages in this node's named store are pinned by this owner while a desired entry names them.
const COPY_PIN_OWNER: &str = "node-daemon/ext_tools";

/// Asks the Repo to serve the package to this node, which grants the node exactly its objects in the Zone's NDM (RBAC
/// `obj://bucket/zone/repo-service/_/packages/*` for the `node` group), then copies them from nfs-server, which keeps what
/// the Repo publishes.
async fn fetch_package(node_id: &str, content_id: &str, store: &NamedDataMgr, file_id: &ObjId) -> Result<(), String> {
    let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
    let repo = runtime.get_repo_client().await.map_err(|e| format!("repo: {e}"))?;
    let served = repo
        .serve(content_id, RepoServeRequestContext::new(None, Some(node_id.to_string()), None, serde_json::Value::Null))
        .await
        .map_err(|e| format!("the Repo does not serve {content_id} to this node: {e}"))?;
    if served.status != REPO_SERVE_STATUS_OK {
        let why = served.reject_reason.or(served.reject_code).unwrap_or_default();
        return Err(format!("the Repo does not serve {content_id}: {why}"));
    }
    copy_package(&runtime.get_remote_named_store(), store, file_id).await?;
    if let Err(error) = store.pin(file_id, COPY_PIN_OWNER, PinScope::Recursive, None).await {
        warn!("ext_tools: pin the copy of {content_id}: {error}");
    }
    Ok(())
}

/// The objects of a package where another store keeps them.
#[async_trait::async_trait]
trait PackageSource: Sync {
    async fn object(&self, id: &ObjId) -> NdnResult<String>;
    async fn chunk(&self, id: &ChunkId) -> NdnResult<(ChunkReader, u64)>;
}

#[async_trait::async_trait]
impl PackageSource for RuntimeNamedStore<'_> {
    async fn object(&self, id: &ObjId) -> NdnResult<String> {
        self.get_object(id).await
    }

    async fn chunk(&self, id: &ChunkId) -> NdnResult<(ChunkReader, u64)> {
        self.open_chunk_reader(id, 0).await
    }
}

/// The pikg FileObject `file_id`, its chunk list and its chunks from `source` into `local`, one chunk per request and only
/// the chunks `local` lacks, so an interrupted copy goes on where it stopped. The FileObject and the chunk list are checked
/// against their ids and every chunk by the store that takes it: `local` gets exactly `file_id` or nothing it can use.
async fn copy_package(source: &dyn PackageSource, local: &NamedDataMgr, file_id: &ObjId) -> Result<(), String> {
    let file_body = source.object(file_id).await.map_err(|e| format!("{file_id}: {e}"))?;
    let file: FileObject = load_named_obj_and_verify(file_id, &file_body).map_err(|e| format!("{file_id}: {e}"))?;
    let content = ObjId::new(&file.content).map_err(|e| format!("{file_id}: content {e}"))?;
    let (chunks, list) = if content.is_chunk() {
        (vec![ChunkId::from_obj_id(&content)], None)
    } else if content.is_chunk_list() {
        let body = source.object(&content).await.map_err(|e| format!("{content}: {e}"))?;
        let ids: Vec<ChunkId> = serde_json::from_str(&body).map_err(|e| format!("{content}: {e}"))?;
        let (actual, canonical) = ChunkList::from_chunk_list(ids.clone()).map_err(|e| format!("{content}: {e}"))?.gen_obj_id();
        if actual != content {
            return Err(format!("the chunk list of {file_id} hashes to {actual}, not {content}"));
        }
        (ids, Some(canonical))
    } else {
        return Err(format!("{file_id}: content {content} is neither a chunk nor a chunk list"));
    };
    for chunk in &chunks {
        if local.have_chunk(chunk).await {
            continue;
        }
        let name = chunk.to_string();
        let expected = chunk.get_length().ok_or_else(|| format!("chunk {name} has no length"))?;
        let (reader, size) = source.chunk(chunk).await.map_err(|e| format!("chunk {name}: {e}"))?;
        if size != expected {
            return Err(format!("chunk {name} is {size} bytes, its id says {expected}"));
        }
        local.put_chunk_by_reader(chunk, size, reader).await.map_err(|e| format!("chunk {name}: {e}"))?;
    }
    if let Some(body) = list {
        local.put_object(&content, &body).await.map_err(|e| format!("{content}: {e}"))?;
    }
    local.put_object(file_id, &file_body).await.map_err(|e| format!("{file_id}: {e}"))
}

/// Unpins the copies no enabled entry names any more. What the Repo keeps on its own node is never pinned by this owner.
async fn release_copies(store: &NamedDataMgr, wanted: &BTreeMap<String, NodeExtTools>) {
    let keep: Vec<&str> = wanted.values().filter(|e| e.enabled && !e.seed).map(|e| e.content_id.as_str()).collect();
    let pins = match store.list_pins_by_owner(COPY_PIN_OWNER, None, 1000).await {
        Ok(pins) => pins,
        Err(error) => {
            warn!("ext_tools: list the package copies: {error}");
            return;
        }
    };
    for pin in pins.into_iter().filter(|p| p.owner == COPY_PIN_OWNER) {
        let id = pin.obj_id.to_string();
        if keep.contains(&id.as_str()) {
            continue;
        }
        match store.unpin(&pin.obj_id, COPY_PIN_OWNER).await {
            Ok(()) => info!("ext_tools: released the copy of {id}"),
            Err(error) => warn!("ext_tools: release the copy of {id}: {error}"),
        }
    }
}

/// The payload of `platform` out of the `.pikg` in `store`, to a file. The named store checks the bytes against the object
/// id and the reader against `pikg_digest`, so this is the same package the administrator chose, wherever it came from.
async fn extract_payload(store: NamedDataMgr, file_id: &ObjId, entry: &NodeExtTools, platform: &ExtToolsPlatform, dest: &Path) -> Result<(), String> {
    let reader = PikgReader::open_named(store, file_id, Some(&entry.pikg_digest)).await.map_err(|e| format!("open {}: {e}", entry.content_id))?;
    let inspection = reader.inspection();
    let desc = inspection.app_doc.pkg_list.get(platform.key).ok_or_else(|| format!("the package has no payload for {}", platform.name))?;
    let meta_id = desc.pkg_objid.as_ref().ok_or_else(|| format!("{}: no package meta", platform.key))?.to_string();
    let content = inspection
        .package_meta
        .package_objects
        .get(&meta_id)
        .and_then(|meta| meta.get("content"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("{}: no content", platform.key))?
        .to_string();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    reader.copy_content_to_file(&content, dest).await.map_err(|e| format!("read {}: {e}", platform.key))
}

/// The payload of `platform` from the seed this node's release ships: the tar and the digest it must have. A desired
/// package marked `seed` is installed from here, never from the Repo.
fn seed_payload(id: &str, entry: &NodeExtTools, platform: &ExtToolsPlatform) -> Result<(PathBuf, String), String> {
    let dir = seed_dir();
    let pin = ExtToolsPinFile::load(&dir)?.ok_or_else(|| format!("this node's release carries no seed ({} is missing)", dir.join(EXT_TOOLS_PIN_FILE).display()))?;
    pin.payload(&dir, id, &entry.version, &entry.pikg_digest, platform.name)
        .ok_or_else(|| format!("this node's release does not carry {id} {} for {}", entry.version, platform.name))
}

/// A bare Linux host has no container program and only ever the native root.
fn container_program_present() -> bool {
    if matches!(crate::wslc::program(), Ok(Some(_))) {
        return true;
    }
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(if cfg!(windows) { "docker.exe" } else { "docker" }).is_file()))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// One package across a node's roots. An upgrade in progress beats a root that is done; a failure beats everything.
fn summarize(version: String, targets: BTreeMap<String, ExtToolsTargetStatus>) -> ExtToolsNodeStatus {
    let rank = |stage: ExtToolsStage| match stage {
        ExtToolsStage::Failed => 0,
        ExtToolsStage::Queued | ExtToolsStage::Downloading | ExtToolsStage::Verifying | ExtToolsStage::Staging | ExtToolsStage::Checking | ExtToolsStage::Removing => 1,
        ExtToolsStage::Active => 2,
        ExtToolsStage::Removed => 3,
        ExtToolsStage::Unsupported => 4,
    };
    let stage = targets.values().map(|t| t.stage).min_by_key(|s| rank(*s)).unwrap_or(ExtToolsStage::Removed);
    let error = targets.iter().find_map(|(name, t)| t.error.as_ref().map(|error| format!("{name}: {error}")));
    // An online item across the roots: the one furthest from ready, a failure before everything.
    let online_rank = |state: ExtToolsOnlineState| match state {
        ExtToolsOnlineState::Failed => 0,
        ExtToolsOnlineState::Downloading => 1,
        ExtToolsOnlineState::Missing => 2,
        ExtToolsOnlineState::Ready => 3,
    };
    let mut online: BTreeMap<String, ExtToolsOnlineStatus> = BTreeMap::new();
    for (item, status) in targets.values().flat_map(|t| t.online.iter()) {
        if online.get(item).is_none_or(|known| online_rank(status.state) < online_rank(known.state)) {
            online.insert(item.clone(), status.clone());
        }
    }
    ExtToolsNodeStatus { version, stage, targets, error, online, at_ms: now_ms() }
}

fn target_status(stage: ExtToolsStage, version: Option<String>, digest: Option<String>, error: Option<String>) -> ExtToolsTargetStatus {
    ExtToolsTargetStatus { stage, version, digest, error, online: BTreeMap::new(), waiting: BTreeMap::new() }
}

struct Reconciler {
    node_id: String,
    targets: Vec<ToolsTarget>,
    retry: RetryClock,
    reported: HashMap<String, ExtToolsNodeStatus>,
    /// By root and online item.
    downloads: HashMap<(String, String), OnlineDownload>,
    /// By root and online item.
    failures: HashMap<(String, String), OnlineFailures>,
}

impl Reconciler {
    fn new(node_id: String) -> Self {
        Self { node_id, targets: Vec::new(), retry: RetryClock::default(), reported: HashMap::new(), downloads: HashMap::new(), failures: HashMap::new() }
    }

    /// The machine always has its root. The containers need one of their own only when their volume is not that directory.
    fn ensure_targets(&mut self) {
        if self.targets.is_empty() {
            self.targets.push(ToolsTarget::Native(ToolsRoot::new(get_buckyos_root_dir().join("tools"))));
        }
        let device_runs_containers = get_buckyos_api_runtime().ok().and_then(|r| r.device_config.as_ref().map(|d| d.support_container)).unwrap_or(true);
        let separate = crate::product::containers_enabled() && device_runs_containers && paios_images::tools_volume_device().is_none() && container_program_present();
        if separate && !self.targets.iter().any(|t| matches!(t, ToolsTarget::Volume(_))) {
            self.targets.push(ToolsTarget::Volume(VolumeRoot { state: None, online: None, own_seed_tried: false }));
        }
    }

    /// What the administrator asked this node to download again, by online item.
    async fn load_requests(&self) -> BTreeMap<String, ExtToolsOnlineRequest> {
        let mut requests = BTreeMap::new();
        let Ok(runtime) = get_buckyos_api_runtime() else { return requests };
        let Ok(client) = runtime.get_system_config_client().await else { return requests };
        for item in client.list(ext_tools_online_request_prefix(&self.node_id).as_str()).await.unwrap_or_default() {
            if let Ok(value) = client.get(ext_tools_online_request_key(&self.node_id, &item).as_str()).await {
                if let Ok(request) = serde_json::from_str(&value.value) {
                    requests.insert(item, request);
                }
            }
        }
        requests
    }

    async fn load_config(&self) -> Option<serde_json::Value> {
        let runtime = get_buckyos_api_runtime().ok()?;
        let client = runtime.get_system_config_client().await.ok()?;
        let value = client.get(buckyos_api::node_config_key(&self.node_id).as_str()).await.ok()?.value;
        serde_json::from_str(&value).ok()
    }

    async fn report(&mut self, id: &str, status: Option<ExtToolsNodeStatus>) {
        let same = match (&status, self.reported.get(id)) {
            (Some(new), Some(old)) => new.version == old.version && new.stage == old.stage && new.targets == old.targets,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let Ok(runtime) = get_buckyos_api_runtime() else { return };
        let Ok(client) = runtime.get_system_config_client().await else { return };
        let key = ext_tools_node_status_key(&self.node_id, id);
        let written = match &status {
            Some(status) => client.set(key.as_str(), serde_json::to_string(status).unwrap_or_default().as_str()).await.map(|_| ()),
            None => client.delete(key.as_str()).await.map(|_| ()),
        };
        if let Err(error) = written {
            warn!("report {key}: {error}");
            return;
        }
        match status {
            Some(status) => {
                self.reported.insert(id.to_string(), status);
            }
            None => {
                self.reported.remove(id);
            }
        }
    }

    async fn tick(&mut self) {
        // No config is not an empty config: the Zone may just be unreachable, and only the seed goes ahead without it.
        let config = self.load_config().await;
        self.ensure_targets();
        let mut targets = std::mem::take(&mut self.targets);
        let Some((wanted, unreadable)) = config.as_ref().map(wanted_of) else {
            for target in targets.iter_mut() {
                self.seed_target(target, &BTreeSet::new()).await;
                self.reconcile_online(target, &BTreeMap::new(), &mut BTreeMap::new()).await;
            }
            self.targets = targets;
            first_seed_done();
            return;
        };
        let requests = self.load_requests().await;
        let mut per_package: BTreeMap<String, BTreeMap<String, ExtToolsTargetStatus>> = BTreeMap::new();
        for target in targets.iter_mut() {
            self.reconcile_target(target, &wanted, &unreadable, &mut per_package).await;
            self.reconcile_online(target, &requests, &mut per_package).await;
        }
        self.targets = targets;
        first_seed_done();
        if unreadable.is_empty() {
            if let Ok(runtime) = get_buckyos_api_runtime() {
                if let Ok(store) = runtime.get_local_named_store().await {
                    release_copies(&store, &wanted).await;
                }
            }
        }
        let mut seen: Vec<String> = Vec::new();
        for (id, states) in per_package {
            let version = wanted
                .get(&id)
                .map(|e| e.version.clone())
                .or_else(|| states.values().find_map(|s| s.version.clone()))
                .unwrap_or_default();
            let status = summarize(version, states);
            seen.push(id.clone());
            if status.stage == ExtToolsStage::Removed {
                self.report(&id, None).await;
            } else {
                self.report(&id, Some(status)).await;
            }
        }
        let gone: Vec<String> = self.reported.keys().filter(|id| !seen.contains(id)).cloned().collect();
        for id in gone {
            self.report(&id, None).await;
        }
        let download_dir = get_buckyos_root_dir().join(DOWNLOAD_DIR);
        let _ = std::fs::remove_dir_all(download_dir);
    }

    async fn seed_target(&mut self, target: &mut ToolsTarget, named: &BTreeSet<String>) {
        let key = (target.name().to_string(), "seed".to_string(), String::new());
        if self.retry.waiting(&key) {
            return;
        }
        match target.seed(named).await {
            Ok(seeded) => {
                for install in seeded {
                    info!("ext_tools {}: seeded {} {}", target.name(), install.id, install.version);
                }
                self.retry.succeeded(&key);
            }
            Err(error) => {
                warn!("ext_tools {}: seed failed: {error}", target.name());
                self.retry.failed(key);
            }
        }
    }

    async fn reconcile_target(
        &mut self,
        target: &mut ToolsTarget,
        wanted: &BTreeMap<String, NodeExtTools>,
        unreadable: &BTreeMap<String, String>,
        per_package: &mut BTreeMap<String, BTreeMap<String, ExtToolsTargetStatus>>,
    ) {
        let name = target.name();
        let failed_root = |error: String, per_package: &mut BTreeMap<String, BTreeMap<String, ExtToolsTargetStatus>>| {
            warn!("ext_tools {name}: {error}");
            for id in wanted.keys() {
                per_package.entry(id.clone()).or_default().insert(name.to_string(), target_status(ExtToolsStage::Failed, None, None, Some(error.clone())));
            }
        };
        self.seed_target(target, &named_of(wanted, unreadable)).await;
        let root_key = (name.to_string(), "root".to_string(), String::new());
        if self.retry.waiting(&root_key) {
            failed_root("the tools root was unavailable; retrying later".to_string(), per_package);
            return;
        }
        let mut installed = match target.installed().await {
            Ok(installed) => {
                self.retry.succeeded(&root_key);
                installed
            }
            Err(error) => {
                self.retry.failed(root_key);
                failed_root(error, per_package);
                return;
            }
        };
        let steps = plan_root(wanted, unreadable, &installed, |entry| target.payload_of(entry));
        for (id, step) in steps {
            let entry = wanted.get(&id);
            let current = installed.get(&id);
            let mut state = target_status(
                ExtToolsStage::Active,
                current.map(|i| i.version.clone()),
                current.and_then(|i| i.pikg_digest.clone().or_else(|| Some(i.payload_digest.clone()))),
                None,
            );
            state.waiting = current.map(|i| i.waiting.clone()).unwrap_or_default();
            match step {
                Step::Keep => {
                    if let Err(problem) = target.repair(&id, current).await {
                        warn!("ext_tools {name}: {id} is broken and could not be repaired: {problem}");
                        state.stage = ExtToolsStage::Failed;
                        state.error = Some(problem);
                    }
                }
                Step::Adopt => {
                    if let Some(entry) = entry {
                        match target.adopt(&id, entry).await {
                            Ok(()) => state.digest = Some(entry.pikg_digest.clone()),
                            Err(error) => warn!("ext_tools {name}: adopt {id}: {error}"),
                        }
                    }
                }
                Step::Install { platform } => {
                    if let Some(entry) = entry {
                        self.install_one(target, &id, entry, &platform, &mut state, &mut installed).await;
                    }
                }
                Step::Remove => {
                    let key = (name.to_string(), id.clone(), "remove".to_string());
                    if self.retry.waiting(&key) {
                        state.stage = ExtToolsStage::Failed;
                        state.error = Some("removal failed; retrying later".to_string());
                    } else {
                        match target.remove(&id).await {
                            Ok(()) => {
                                info!("ext_tools {name}: removed {id}");
                                self.retry.succeeded(&key);
                                installed.remove(&id);
                                state = target_status(ExtToolsStage::Removed, None, None, None);
                            }
                            Err(error) => {
                                warn!("ext_tools {name}: remove {id}: {error}");
                                self.retry.failed(key);
                                state.stage = ExtToolsStage::Failed;
                                state.error = Some(error);
                            }
                        }
                    }
                }
                Step::Absent => {
                    state = target_status(ExtToolsStage::Removed, None, None, None);
                }
                Step::Unsupported => {
                    state.stage = ExtToolsStage::Unsupported;
                }
                Step::Hold { error } => {
                    state.stage = ExtToolsStage::Failed;
                    state.error = Some(error);
                }
            }
            per_package.entry(id).or_default().insert(name.to_string(), state);
        }
    }

    /// The online items of one root: start what is due, and say where each one is. Nothing here waits for a download.
    async fn reconcile_online(
        &mut self,
        target: &mut ToolsTarget,
        requests: &BTreeMap<String, ExtToolsOnlineRequest>,
        per_package: &mut BTreeMap<String, BTreeMap<String, ExtToolsTargetStatus>>,
    ) {
        let name = target.name();
        let ended: Vec<(String, String)> = self.downloads.iter().filter(|((root, _), download)| root == name && download.task.is_finished()).map(|(key, _)| key.clone()).collect();
        for key in &ended {
            self.downloads.remove(key);
            target.online_ended();
        }
        let entries = match target.online().await {
            Ok(entries) => entries,
            Err(error) => {
                warn!("ext_tools {name}: online items: {error}");
                return;
            }
        };
        for key in ended {
            if let Some(entry) = entries.get(&key.1) {
                count_online_outcome(&mut self.failures, key, &entry.status, now_ms());
            }
        }
        for (item, entry) in entries {
            let key = (name.to_string(), item.clone());
            let request = requests.get(&item);
            let mut status = entry.status.clone();
            if let Some(download) = self.downloads.get_mut(&key) {
                // Asked again while it is on its way: this download is the answer.
                download.job.request_ms.fetch_max(request.map(|r| r.request_ms).unwrap_or(0), Ordering::Relaxed);
                status = download.status();
            } else {
                match plan_online(&entry, request) {
                    OnlineStep::Keep => {}
                    OnlineStep::Interrupted => match target.online_fail(&item, INTERRUPTED, 0).await {
                        Ok(record) => status = record.status(),
                        Err(error) => warn!("ext_tools {name}: online item {item}: {error}"),
                    },
                    OnlineStep::Download { request_ms } if asked_too_soon(self.failures.get(&key), request_ms, now_ms()) => {
                        let answer = self.failures[&key].early_answer();
                        info!("ext_tools {name}: online item {item} asked for too soon after its failures: {answer}");
                        match target.online_fail(&item, &answer, request_ms).await {
                            Ok(record) => status = record.status(),
                            Err(error) => warn!("ext_tools {name}: online item {item}: {error}"),
                        }
                    }
                    OnlineStep::Download { request_ms } => {
                        info!("ext_tools {name}: downloading online item {item} {} of {} from {}", entry.version, entry.package, entry.source.url);
                        status = ExtToolsOnlineStatus { state: ExtToolsOnlineState::Downloading, downloaded_bytes: 0, error: None, updated_at_ms: now_ms(), ..status };
                        let job = Arc::new(ExtToolsOnlineJob::new(request_ms));
                        let task = target.start_online(&item, job.clone());
                        self.downloads.insert(key, OnlineDownload { package: entry.package.clone(), job, task, status: status.clone() });
                    }
                }
            }
            if let Some(state) = per_package.get_mut(&entry.package).and_then(|targets| targets.get_mut(name)) {
                state.online.insert(item, status);
            }
        }
    }

    /// Between rounds: how far the downloads are, for the Zone to show. `true`: one ended, and the next round is due.
    async fn report_downloads(&mut self) -> bool {
        let ended = self.downloads.values().any(|download| download.task.is_finished());
        let running: Vec<(String, String, String, ExtToolsOnlineStatus)> = self
            .downloads
            .iter_mut()
            .filter(|(_, download)| !download.task.is_finished())
            .map(|((root, item), download)| (download.package.clone(), root.clone(), item.clone(), download.status()))
            .collect();
        for (package, root, item, status) in running {
            let Some(mut reported) = self.reported.get(&package).cloned() else { continue };
            let Some(state) = reported.targets.get_mut(&root) else { continue };
            if state.online.get(&item) != Some(&status) {
                state.online.insert(item, status);
                self.report(&package, Some(summarize(reported.version, reported.targets))).await;
            }
        }
        ended
    }

    async fn install_one(
        &mut self,
        target: &mut ToolsTarget,
        id: &str,
        entry: &NodeExtTools,
        platform_name: &str,
        state: &mut ExtToolsTargetStatus,
        installed: &mut BTreeMap<String, ExtToolsInstall>,
    ) {
        let name = target.name();
        let key = (name.to_string(), id.to_string(), entry.pikg_digest.clone());
        if self.retry.waiting(&key) {
            state.stage = ExtToolsStage::Failed;
            state.error = Some(format!("{} failed; retrying later", entry.version));
            return;
        }
        let Some(platform) = ext_tools_platform(platform_name) else {
            state.stage = ExtToolsStage::Unsupported;
            return;
        };
        let attempt = async {
            if let Some(install) = target.activate_kept(id, entry).await? {
                return Ok::<ExtToolsInstall, String>(install);
            }
            if entry.seed {
                let (tar, digest) = seed_payload(id, entry, platform)?;
                self.report_progress(id, &entry.version, name, ExtToolsStage::Staging, state).await;
                return target.install(&tar, Some(&digest), id, entry, platform).await;
            }
            self.report_progress(id, &entry.version, name, ExtToolsStage::Downloading, state).await;
            let dest = get_buckyos_root_dir().join(DOWNLOAD_DIR).join(format!("{id}-{platform_name}-{}.tar.gz", entry.pikg_digest.trim_start_matches("sha256:")));
            if !dest.is_file() {
                fetch_payload(&self.node_id, entry, platform, &dest).await?;
            }
            self.report_progress(id, &entry.version, name, ExtToolsStage::Staging, state).await;
            target.install(&dest, None, id, entry, platform).await
        };
        match attempt.await {
            Ok(install) => {
                info!("ext_tools {name}: {id} {} active", install.version);
                self.retry.succeeded(&key);
                state.stage = ExtToolsStage::Active;
                state.version = Some(install.version.clone());
                state.digest = Some(entry.pikg_digest.clone());
                state.error = None;
                state.waiting = install.waiting.clone();
                installed.insert(id.to_string(), install);
            }
            Err(error) => {
                warn!("ext_tools {name}: {id} {}: {error}", entry.version);
                self.retry.failed(key);
                state.stage = ExtToolsStage::Failed;
                state.error = Some(error);
            }
        }
    }

    async fn report_progress(&mut self, id: &str, version: &str, target: &str, stage: ExtToolsStage, state: &ExtToolsTargetStatus) {
        let mut targets = self.reported.get(id).map(|s| s.targets.clone()).unwrap_or_default();
        targets.insert(target.to_string(), ExtToolsTargetStatus { stage, ..state.clone() });
        self.report(id, Some(summarize(version.to_string(), targets))).await;
    }
}

static FIRST_SEED: OnceLock<tokio::sync::watch::Sender<bool>> = OnceLock::new();

fn first_seed_done() {
    if let Some(sender) = FIRST_SEED.get() {
        sender.send_replace(true);
    }
}

/// Until the reconciler has been through its first round, or `limit`. No reconciler (a test, a machine in the middle of
/// activation) means there is nothing to wait for.
pub(crate) async fn wait_first_seed(limit: Duration) {
    let Some(sender) = FIRST_SEED.get() else { return };
    let mut receiver = sender.subscribe();
    if tokio::time::timeout(limit, receiver.wait_for(|done| *done)).await.is_err() {
        warn!("ext_tools: the seed is taking longer than {}s; starting without it", limit.as_secs());
    }
}

/// Runs for the life of the node. Starts with the seed, which needs nothing from the Zone.
pub(crate) fn spawn_reconciler(node_id: String) {
    if FIRST_SEED.set(tokio::sync::watch::channel(false).0).is_err() {
        return;
    }
    tokio::spawn(async move {
        let root = ToolsRoot::new(get_buckyos_root_dir().join("tools"));
        match tokio::task::spawn_blocking(move || root.rewrite_current()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => warn!("ext_tools native: current.json: {error}"),
            Err(error) => warn!("ext_tools native: current.json: {error}"),
        }
        let mut reconciler = Reconciler::new(node_id);
        loop {
            reconciler.tick().await;
            let round = Instant::now();
            while round.elapsed() < TICK {
                if reconciler.downloads.is_empty() {
                    tokio::time::sleep(TICK.saturating_sub(round.elapsed())).await;
                } else {
                    tokio::time::sleep(PROGRESS_TICK).await;
                    if reconciler.report_downloads().await {
                        break;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(enabled: bool, payload: Option<&str>) -> NodeExtTools {
        NodeExtTools {
            version: "1.1.0".to_string(),
            pikg_digest: "sha256:new".to_string(),
            content_id: "file:new".to_string(),
            app_doc_object_id: "appdoc:new".to_string(),
            seed: false,
            enabled,
            payload: payload.map(str::to_string),
            container_payload: None,
            requires: vec![],
        }
    }

    fn install(digest: Option<&str>, origin: ExtToolsOrigin) -> ExtToolsInstall {
        ExtToolsInstall {
            schema: EXT_TOOLS_INSTALL_SCHEMA.to_string(),
            id: "ext-core".to_string(),
            version: "1.0.0".to_string(),
            payload_digest: "sha256:payload".to_string(),
            pikg_digest: digest.map(str::to_string),
            app_doc_object_id: None,
            platform: "linux-x86_64".to_string(),
            origin,
            dir: "1.0.0-abc".to_string(),
            commands: BTreeMap::new(),
            waiting: BTreeMap::new(),
            launchers: vec![],
            smoke: ExtToolsSmokeResult::Passed,
            activated_at_ms: 1,
            previous: None,
        }
    }

    fn plan(wanted: Option<NodeExtTools>, installed: Option<ExtToolsInstall>) -> Step {
        let wanted: BTreeMap<_, _> = wanted.map(|w| ("ext-core".to_string(), w)).into_iter().collect();
        let installed: BTreeMap<_, _> = installed.map(|i| ("ext-core".to_string(), i)).into_iter().collect();
        plan_root(&wanted, &BTreeMap::new(), &installed, |e| e.payload.as_ref()).into_iter().find(|(id, _)| id == "ext-core").map(|(_, step)| step).unwrap_or(Step::Absent)
    }

    #[test]
    fn a_root_converges_on_what_is_asked_and_seeds_stay_until_told_otherwise() {
        let platform = || Step::Install { platform: "linux-x86_64".to_string() };
        assert_eq!(plan(Some(wanted(true, Some("linux-x86_64"))), None), platform());
        assert_eq!(plan(Some(wanted(true, Some("linux-x86_64"))), Some(install(Some("sha256:old"), ExtToolsOrigin::Desired))), platform(), "an upgrade");
        assert_eq!(plan(Some(wanted(true, Some("linux-x86_64"))), Some(install(Some("sha256:new"), ExtToolsOrigin::Desired))), Step::Keep);
        assert_eq!(plan(Some(wanted(true, Some("linux-x86_64"))), Some(install(Some("sha256:new"), ExtToolsOrigin::Seed))), Step::Adopt, "the same package from the release");
        assert_eq!(plan(Some(wanted(true, Some("linux-x86_64"))), Some(install(Some("sha256:old"), ExtToolsOrigin::Seed))), platform(), "another version than the release's");
        assert_eq!(plan(Some(wanted(false, Some("linux-x86_64"))), Some(install(Some("sha256:new"), ExtToolsOrigin::Seed))), Step::Remove, "disabled means gone, seeded or not");
        assert_eq!(plan(Some(wanted(false, Some("linux-x86_64"))), None), Step::Absent);
        assert_eq!(plan(Some(wanted(true, None)), None), Step::Unsupported);
        assert_eq!(plan(None, Some(install(None, ExtToolsOrigin::Seed))), Step::Keep, "no opinion in the Zone: the seed stays");
        assert_eq!(plan(None, Some(install(None, ExtToolsOrigin::Desired))), Step::Remove, "dropped from the Zone");
    }

    #[test]
    fn the_seed_leaves_alone_every_package_the_zone_names() {
        let (wanted, unreadable) = wanted_of(&serde_json::json!({"ext_tools": {
            "ext-fonts": {"version": "1.0.0", "pikg_digest": "sha256:a", "enabled": false},
            "ext-odd": {"version": 1},
        }}));
        let named = named_of(&wanted, &unreadable);
        assert_eq!(named, BTreeSet::from(["ext-fonts".to_string(), "ext-odd".to_string()]), "disabled, or not readable");
        assert_eq!(seed_args("/in", &named)[..5], ["seed", "--dir", "/in", "--named", "ext-fonts,ext-odd"], "a worker's volume hears it too");
        assert!(!seed_args("/in", &BTreeSet::new()).contains(&"--named".to_string()));
    }

    #[tokio::test]
    async fn a_native_root_is_seeded_without_what_the_zone_names() {
        let Some(platform) = ext_tools_current_platform() else { return };
        let scratch = tempfile::tempdir().unwrap();
        let pin_dir = scratch.path().join("pin");
        std::fs::create_dir_all(&pin_dir).unwrap();
        std::fs::write(pin_dir.join("ext-fonts.tar.gz"), "not a tar").unwrap();
        let pin = serde_json::json!({"schema": EXT_TOOLS_PIN_SCHEMA, "packages": {"ext-fonts": {"version": "1.0.0", "platforms": {
            (platform.name): {"file": "ext-fonts.tar.gz", "sha256": ext_tools_sha256_file(&pin_dir.join("ext-fonts.tar.gz")).unwrap(), "size": 9}}}}});
        std::fs::write(pin_dir.join(EXT_TOOLS_PIN_FILE), pin.to_string()).unwrap();
        let mut target = ToolsTarget::Native(ToolsRoot::new(scratch.path().join("tools")));
        assert!(target.seed_from(pin_dir.clone(), &BTreeSet::from(["ext-fonts".to_string()])).await.unwrap().is_empty(), "disabled in the Zone: not unpacked again");
        assert!(target.installed().await.unwrap().is_empty());
        assert!(target.seed_from(pin_dir, &BTreeSet::new()).await.is_err(), "not named: unpacked, and this tar is broken");
    }

    #[test]
    fn the_same_appdoc_in_another_pikg_is_relabelled_not_installed() {
        let mut same = install(Some("sha256:unsigned"), ExtToolsOrigin::Desired);
        same.app_doc_object_id = Some("appdoc:new".to_string());
        assert_eq!(plan(Some(wanted(true, Some("linux-x86_64"))), Some(same.clone())), Step::Adopt, "the record learns the new file, nothing is fetched");
        same.app_doc_object_id = Some("appdoc:old".to_string());
        assert_eq!(plan(Some(wanted(true, Some("linux-x86_64"))), Some(same)), Step::Install { platform: "linux-x86_64".to_string() });
    }

    #[test]
    fn an_entry_that_does_not_read_holds_what_is_there() {
        let installed = BTreeMap::from([("ext-core".to_string(), install(Some("sha256:old"), ExtToolsOrigin::Desired))]);
        let unreadable = BTreeMap::from([("ext-core".to_string(), "bad".to_string())]);
        let steps = plan_root(&BTreeMap::new(), &unreadable, &installed, |e| e.payload.as_ref());
        assert_eq!(steps, vec![("ext-core".to_string(), Step::Hold { error: "bad".to_string() })], "not removed");
        let config = serde_json::json!({"ext_tools": {"ext-core": {"version": 1}, "ext-fonts": serde_json::to_value(wanted(true, None)).unwrap()}});
        let (read, held) = wanted_of(&config);
        assert!(read.contains_key("ext-fonts"));
        assert!(held["ext-core"].starts_with("the Zone's entry for ext-core does not read"));
        assert!(wanted_of(&serde_json::json!({"node_id": "n"})).0.is_empty(), "nothing asked for");
    }

    #[test]
    fn packages_are_installed_after_what_they_require_and_removed_before_it() {
        let mut core = wanted(true, Some("linux-x86_64"));
        core.version = "1.0.0".to_string();
        let mut media = wanted(true, Some("linux-x86_64"));
        media.requires = vec!["z-core".to_string()];
        let wanted = BTreeMap::from([("a-media".to_string(), media), ("z-core".to_string(), core)]);
        let order: Vec<String> = plan_root(&wanted, &BTreeMap::new(), &BTreeMap::new(), |e| e.payload.as_ref()).into_iter().map(|(id, _)| id).collect();
        assert_eq!(order, vec!["z-core", "a-media"]);

        let mut leaving = wanted.clone();
        leaving.values_mut().for_each(|w| w.enabled = false);
        let installed = BTreeMap::from([
            ("a-media".to_string(), install(Some("sha256:new"), ExtToolsOrigin::Desired)),
            ("z-core".to_string(), install(Some("sha256:new"), ExtToolsOrigin::Desired)),
        ]);
        let order: Vec<(String, Step)> = plan_root(&leaving, &BTreeMap::new(), &installed, |e| e.payload.as_ref());
        assert_eq!(order, vec![("a-media".to_string(), Step::Remove), ("z-core".to_string(), Step::Remove)]);
    }

    #[test]
    fn a_failure_waits_longer_each_time_and_success_forgets_it() {
        let mut clock = RetryClock::default();
        let key = ("native".to_string(), "ext-core".to_string(), "sha256:new".to_string());
        assert!(!clock.waiting(&key));
        clock.failed(key.clone());
        assert!(clock.waiting(&key));
        clock.succeeded(&key);
        assert!(!clock.waiting(&key));
    }

    #[test]
    fn the_status_of_a_package_is_its_worst_root() {
        let state = |stage| target_status(stage, Some("1.0.0".to_string()), None, None);
        let status = |stages: &[(&str, ExtToolsStage)]| summarize("1.0.0".to_string(), stages.iter().map(|(n, s)| (n.to_string(), state(*s))).collect());
        assert_eq!(status(&[(NATIVE, ExtToolsStage::Active), (CONTAINER, ExtToolsStage::Active)]).stage, ExtToolsStage::Active);
        assert_eq!(status(&[(NATIVE, ExtToolsStage::Active), (CONTAINER, ExtToolsStage::Downloading)]).stage, ExtToolsStage::Downloading);
        assert_eq!(status(&[(NATIVE, ExtToolsStage::Failed), (CONTAINER, ExtToolsStage::Downloading)]).stage, ExtToolsStage::Failed);
        assert_eq!(status(&[(NATIVE, ExtToolsStage::Unsupported), (CONTAINER, ExtToolsStage::Active)]).stage, ExtToolsStage::Active, "a Mac with Docker");
        assert_eq!(status(&[(NATIVE, ExtToolsStage::Unsupported)]).stage, ExtToolsStage::Unsupported);
    }

    fn online_status(state: ExtToolsOnlineState) -> ExtToolsOnlineStatus {
        ExtToolsOnlineStatus { state, version: "159.0".to_string(), size_bytes: 1000, downloaded_bytes: 0, error: None, updated_at_ms: 1 }
    }

    fn online_entry(state: ExtToolsOnlineState, auto: bool, answered: u64) -> ExtToolsOnlineEntry {
        ExtToolsOnlineEntry {
            id: "chromium".to_string(),
            package: "ext-core".to_string(),
            version: "159.0".to_string(),
            auto,
            platform: "linux-x86_64".to_string(),
            source: buckyos_api::ExtToolsOnlineSource {
                url: "https://storage.googleapis.com/chrome.zip".to_string(),
                sha256: "ab".repeat(32),
                size_bytes: 1000,
                format: "zip".to_string(),
                into: None,
                rename: vec![],
                overlay: None,
            },
            status: online_status(state),
            request_ms: answered,
        }
    }

    #[test]
    fn an_online_item_downloads_once_by_itself_and_again_only_when_asked() {
        use ExtToolsOnlineState::*;
        let asked = |at| ExtToolsOnlineRequest { package: "ext-core".to_string(), request_ms: at, by: "root".to_string() };
        let download = |request_ms| OnlineStep::Download { request_ms };
        assert_eq!(plan_online(&online_entry(Missing, true, 0), None), download(0), "its package is there and it never was");
        assert_eq!(plan_online(&online_entry(Missing, false, 0), None), OnlineStep::Keep, "not automatic: it waits to be asked for");
        assert_eq!(plan_online(&online_entry(Missing, false, 0), Some(&asked(5))), download(5));
        assert_eq!(plan_online(&online_entry(Failed, true, 0), None), OnlineStep::Keep, "a failure is not retried, after a restart either");
        assert_eq!(plan_online(&online_entry(Failed, true, 0), Some(&asked(5))), download(5), "asked again");
        assert_eq!(plan_online(&online_entry(Failed, true, 5), Some(&asked(5))), OnlineStep::Keep, "that request is the one that failed");
        assert_eq!(plan_online(&online_entry(Ready, true, 5), Some(&asked(5))), OnlineStep::Keep);
        assert_eq!(plan_online(&online_entry(Ready, true, 5), Some(&asked(9))), download(9), "asked for again, though it is there");
        assert_eq!(plan_online(&online_entry(Downloading, true, 0), None), OnlineStep::Interrupted, "nothing of this process downloads it: the node stopped in the middle");
        assert_eq!(plan_online(&online_entry(Downloading, true, 0), Some(&asked(5))), download(5));
        assert_eq!(plan_online(&online_entry(Missing, true, 9), Some(&asked(5))), download(5), "another version of an item whose request was answered");
    }

    #[test]
    fn failures_in_a_row_space_the_downloads_out() {
        use ExtToolsOnlineState::*;
        let key = || (NATIVE.to_string(), "chromium".to_string());
        let ended = |state, error: Option<&str>| ExtToolsOnlineStatus { error: error.map(str::to_string), ..online_status(state) };
        let mut failures = HashMap::new();
        const MIN: u64 = 60_000;
        count_online_outcome(&mut failures, key(), &ended(Failed, Some("connection refused")), 1_000);
        assert!(!asked_too_soon(failures.get(&key()), 1_001, 1_001), "after the first failure the next request downloads at once");
        count_online_outcome(&mut failures, key(), &ended(Failed, Some("connection refused")), 2_000);
        let twice = &failures[&key()];
        assert_eq!((twice.count, twice.retry_at_ms()), (2, 2_000 + MIN));
        assert!(asked_too_soon(Some(twice), 2_500, 2_500), "within the minute: answered, not downloaded");
        assert!(!asked_too_soon(Some(twice), 0, 2_500), "the automatic download is not a request");
        assert!(twice.early_answer().starts_with("connection refused (failed 2 times in a row; the node tries again after "), "{}", twice.early_answer());
        assert!(!asked_too_soon(Some(twice), 2_000 + MIN, 2_000 + MIN), "the interval went by: it downloads again");
        for (n, at) in (3..=8).zip(3_000..) {
            count_online_outcome(&mut failures, key(), &ended(Failed, None), at);
            let wait = failures[&key()].retry_at_ms() - at;
            assert_eq!((failures[&key()].count, wait), (n, ((1u64 << (n - 2)) * MIN).min(30 * MIN)));
        }
        assert_eq!(failures[&key()].error, "the download failed");
        count_online_outcome(&mut failures, key(), &ended(Downloading, None), 9_000);
        assert_eq!(failures[&key()].count, 8, "only an ending counts");
        count_online_outcome(&mut failures, key(), &ended(Ready, None), 10_000);
        assert!(failures.is_empty(), "a download that works starts the count again");
        assert!(!asked_too_soon(failures.get(&key()), 10_001, 10_001));
    }

    #[test]
    fn an_online_item_of_a_node_is_the_one_furthest_from_ready() {
        use ExtToolsOnlineState::*;
        let node = |states: &[(&str, ExtToolsOnlineState)]| {
            let targets = states
                .iter()
                .map(|(name, state)| {
                    let mut target = target_status(ExtToolsStage::Active, Some("1.0.0".to_string()), None, None);
                    target.online.insert("chromium".to_string(), online_status(*state));
                    (name.to_string(), target)
                })
                .collect();
            let status = summarize("1.0.0".to_string(), targets);
            assert_eq!(status.stage, ExtToolsStage::Active, "an online item that is not there does not break its package");
            status.online["chromium"].state
        };
        assert_eq!(node(&[(NATIVE, Ready), (CONTAINER, Ready)]), Ready);
        assert_eq!(node(&[(NATIVE, Ready), (CONTAINER, Missing)]), Missing);
        assert_eq!(node(&[(NATIVE, Missing), (CONTAINER, Downloading)]), Downloading);
        assert_eq!(node(&[(NATIVE, Downloading), (CONTAINER, Failed)]), Failed);
        let plain = summarize("1.0.0".to_string(), BTreeMap::from([(NATIVE.to_string(), target_status(ExtToolsStage::Active, None, None, None))]));
        assert!(serde_json::to_value(&plain).unwrap().get("online").is_none(), "a package without online items reports as before");
    }

    #[tokio::test]
    async fn a_download_tells_its_progress_in_steps_of_one_percent() {
        let job = Arc::new(ExtToolsOnlineJob::new(0));
        let mut download = OnlineDownload { package: "ext-core".to_string(), job: job.clone(), task: tokio::spawn(async {}), status: online_status(ExtToolsOnlineState::Downloading) };
        job.downloaded_bytes.store(9, Ordering::Relaxed);
        assert_eq!(download.status(), online_status(ExtToolsOnlineState::Downloading), "less than a percent: nothing new to tell");
        job.downloaded_bytes.store(25, Ordering::Relaxed);
        let status = download.status();
        assert_eq!(status.downloaded_bytes, 20);
        assert!(status.updated_at_ms > 1);
    }

    #[test]
    fn a_failed_engine_run_says_why() {
        let output = |stdout: &str| CommandOutput { command_line: String::new(), status: std::process::ExitStatus::default(), stdout: stdout.to_string(), stderr: "stderr".to_string() };
        let failed = engine_result::<serde_json::Value>(&output("noise\n{\"ok\":false,\"error\":\"smoke failed\"}\n")).unwrap_err();
        assert_eq!(failed, "smoke failed");
        assert!(engine_result::<serde_json::Value>(&output("not json at all")).unwrap_err().contains("not json at all"));
        let state: BTreeMap<String, ExtToolsInstall> = engine_result(&output("{\"ok\":true,\"result\":{}}")).unwrap();
        assert!(state.is_empty());
    }

    async fn store_at(path: &Path) -> NamedDataMgr {
        use named_store::{NamedLocalStore, StoreLayout, StoreTarget};
        let local = NamedLocalStore::get_named_store_by_path(path.to_path_buf()).await.unwrap();
        let store_id = local.store_id().to_string();
        let store = NamedDataMgr::new();
        store.register_store(Arc::new(tokio::sync::Mutex::new(local))).await;
        let target = StoreTarget { store_id, device_did: String::new(), capacity: None, used: None, readonly: false, enabled: true, weight: 1 };
        store.add_layout(StoreLayout::new(1, vec![target], 0, 0)).await;
        store
    }

    fn chunk_of(bytes: &[u8]) -> ChunkId {
        use sha2::{Digest, Sha256};
        ChunkId::from_mix_hash_result(bytes.len() as u64, &Sha256::digest(bytes), ndn_lib::ChunkType::Mix256)
    }

    /// `bytes` as a FileObject over a chunk list of `size`-byte chunks.
    async fn put_split(store: &NamedDataMgr, bytes: &[u8], size: usize) -> (ObjId, Vec<ChunkId>) {
        let mut chunks = Vec::new();
        for part in bytes.chunks(size) {
            let chunk = chunk_of(part);
            store.put_chunk(&chunk, part).await.unwrap();
            chunks.push(chunk);
        }
        let (list_id, list_body) = ChunkList::from_chunk_list(chunks.clone()).unwrap().gen_obj_id();
        store.put_object(&list_id, &list_body).await.unwrap();
        let (file_id, file_body) = ndn_lib::NamedObject::gen_obj_id(&FileObject::new("vtools.pikg".to_string(), bytes.len() as u64, list_id.to_string()));
        store.put_object(&file_id, &file_body).await.unwrap();
        (file_id, chunks)
    }

    /// Another node's store as nfs-server serves it: counts the chunks it hands out, and can lie.
    struct Remote {
        store: NamedDataMgr,
        fetched: std::sync::atomic::AtomicUsize,
        bad_chunk: Option<ChunkId>,
        bad_object: Option<ObjId>,
    }

    impl Remote {
        fn new(store: NamedDataMgr) -> Self {
            Self { store, fetched: Default::default(), bad_chunk: None, bad_object: None }
        }
    }

    #[async_trait::async_trait]
    impl PackageSource for Remote {
        async fn object(&self, id: &ObjId) -> NdnResult<String> {
            let body = self.store.get_object(id).await?;
            Ok(if self.bad_object.as_ref() == Some(id) { body.replace("vtools.pikg", "other.pikg") } else { body })
        }

        async fn chunk(&self, id: &ChunkId) -> NdnResult<(ChunkReader, u64)> {
            self.fetched.fetch_add(1, Ordering::Relaxed);
            if self.bad_chunk.as_ref() == Some(id) {
                let size = id.get_length().unwrap();
                let bytes = vec![b'x'; size as usize];
                return Ok((Box::pin(std::io::Cursor::new(bytes)) as ChunkReader, size));
            }
            self.store.open_chunk_reader(id, 0).await
        }
    }

    fn vector() -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/app_installer_test/pikg_samples/vectors/ext-tools.pikg")).unwrap()
    }

    #[tokio::test]
    async fn a_package_another_node_keeps_is_copied_here_then_installed() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = vector();
        let remote = Remote::new(store_at(&dir.path().join("remote")).await);
        let (file_id, chunks) = put_split(&remote.store, &bytes, 512).await;
        assert!(chunks.len() > 2);
        let local = store_at(&dir.path().join("local")).await;
        assert!(!local.is_object_stored(&file_id, None).await.unwrap_or(false));

        copy_package(&remote, &local, &file_id).await.unwrap();
        assert!(local.is_object_stored(&file_id, None).await.unwrap());
        assert_eq!(remote.fetched.load(Ordering::Relaxed), chunks.len());
        copy_package(&remote, &local, &file_id).await.unwrap();
        assert_eq!(remote.fetched.load(Ordering::Relaxed), chunks.len(), "what is here is not fetched again");

        use sha2::{Digest, Sha256};
        let entry = NodeExtTools {
            version: "0.1.0".to_string(),
            pikg_digest: format!("sha256:{}", hex::encode(Sha256::digest(&bytes))),
            content_id: file_id.to_string(),
            app_doc_object_id: String::new(),
            seed: false,
            enabled: true,
            payload: Some("linux-x86_64".to_string()),
            container_payload: None,
            requires: vec![],
        };
        let platform = ext_tools_platform("linux-x86_64").unwrap();
        let tar = dir.path().join("download/vtools.tar.gz");
        extract_payload(local.clone(), &file_id, &entry, platform, &tar).await.unwrap();
        let wrong = NodeExtTools { pikg_digest: format!("sha256:{}", "0".repeat(64)), ..entry.clone() };
        assert!(extract_payload(local.clone(), &file_id, &wrong, platform, &dir.path().join("x.tar.gz")).await.is_err());

        #[cfg(unix)]
        {
            let root = ToolsRoot::new(dir.path().join("tools"));
            let apply = ExtToolsApply {
                tar: &tar,
                id: "vtools",
                expected_digest: None,
                pikg_digest: Some(&entry.pikg_digest),
                app_doc_object_id: None,
                platform,
                origin: ExtToolsOrigin::Desired,
                skip_smoke: true,
            };
            let installed = root.install(&apply, &mut |_| {}).unwrap();
            assert_eq!((installed.id.as_str(), installed.version.as_str()), ("vtools", "0.1.0"));
        }
    }

    #[tokio::test]
    async fn a_copy_resumes_and_takes_nothing_that_does_not_match_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = vector();
        let mut remote = Remote::new(store_at(&dir.path().join("remote")).await);
        let (file_id, chunks) = put_split(&remote.store, &bytes, 512).await;
        let local = store_at(&dir.path().join("local")).await;

        remote.bad_chunk = Some(chunks[1].clone());
        assert!(copy_package(&remote, &local, &file_id).await.is_err());
        assert!(local.have_chunk(&chunks[0]).await);
        assert!(!local.have_chunk(&chunks[1]).await, "a chunk with other bytes is refused");
        assert!(!local.is_object_stored(&file_id, None).await.unwrap_or(false));

        remote.bad_chunk = None;
        remote.bad_object = Some(file_id.clone());
        let error = copy_package(&remote, &local, &file_id).await.unwrap_err();
        assert!(!local.is_object_stored(&file_id, None).await.unwrap_or(false), "{error}");

        remote.bad_object = None;
        remote.fetched.store(0, Ordering::Relaxed);
        copy_package(&remote, &local, &file_id).await.unwrap();
        assert_eq!(remote.fetched.load(Ordering::Relaxed), chunks.len() - 1, "the chunk copied before is not fetched again");
        assert!(local.is_object_stored(&file_id, None).await.unwrap());
    }

    #[tokio::test]
    async fn copies_stay_pinned_while_an_enabled_entry_names_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_at(&dir.path().join("local")).await;
        let (old, _) = put_split(&store, b"old package bytes", 8).await;
        let (new, _) = put_split(&store, b"new package bytes", 8).await;
        for id in [&old, &new] {
            store.pin(id, COPY_PIN_OWNER, PinScope::Recursive, None).await.unwrap();
        }
        store.pin(&old, "repo-service", PinScope::Recursive, None).await.unwrap();
        let entry = |content: &ObjId, enabled: bool| NodeExtTools { content_id: content.to_string(), enabled, ..wanted(enabled, Some("linux-x86_64")) };
        let pinned = |store: NamedDataMgr| async move {
            store.list_pins_by_owner("", None, 100).await.unwrap().into_iter().map(|p| (p.owner, p.obj_id.to_string())).collect::<Vec<_>>()
        };

        release_copies(&store, &BTreeMap::from([("vtools".to_string(), entry(&new, true))])).await;
        let pins = pinned(store.clone()).await;
        assert!(pins.contains(&(COPY_PIN_OWNER.to_string(), new.to_string())));
        assert!(!pins.contains(&(COPY_PIN_OWNER.to_string(), old.to_string())));
        assert!(pins.contains(&("repo-service".to_string(), old.to_string())), "other owners' pins are not touched");

        release_copies(&store, &BTreeMap::from([("vtools".to_string(), entry(&new, false))])).await;
        assert!(!pinned(store.clone()).await.contains(&(COPY_PIN_OWNER.to_string(), new.to_string())));
    }
}
