//! Hardware detection and engine builds (§4.5), only on a node whose `model_runtime/settings` exists.
//!
//! Level 1 needs no engine: OS, arch and memory; on Linux the GPUs of `/sys/class/drm` and `nvidia-smi`; Apple Silicon
//! has a unified GPU; on Windows `nvidia-smi` and the display adapters of the registry (an Intel GPU there counts as
//! unified, and nothing of it is tested on real hardware yet). It gives the pools and the auto order of backends.
//!
//! Level 2 runs the engine's `--list-devices` once a build is on the node: when a model is first deployed with it, or
//! when the administrator bumps `detect_seq` (which may download the selected build of the engine `detect_engine`
//! names; the other engines are checked only with the builds already here). With `auto` a build that cannot be used
//! here (driver, OS, an ext-model-loader too old or without its items) or that the engine finds does not work gives way
//! to the next, down to `cpu`, and each step's reason goes into the status; a backend the administrator picked does not
//! give way. A download that fails is no such reason: the deploy fails, and is tried again after its backoff, or at once
//! when the administrator asks to detect again. Online items are asked for through
//! `nodes/<node>/ext_tools_online/<item>`, only those ext-model-loader declares, and only ever downloaded by the
//! ext-tools reconciler.

use super::engine::{EngineDevice, EngineLauncher};
use super::{now_ms, Deployed, ModelEnv};
use buckyos_api::ext_tools_install::{ExtToolsOnlineEntry, ToolsRoot};
use buckyos_api::*;
use futures::future::BoxFuture;
use log::{info, warn};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const LIST_DEVICES_TIMEOUT: Duration = Duration::from_secs(60);
const ITEM_POLL: Duration = Duration::from_secs(2);
/// A request nothing picks up (the reconciler is not running) fails after this long.
const ITEM_UNANSWERED: Duration = Duration::from_secs(300);
/// A failed download is asked for again at most this often, unless the administrator asks to detect again.
const ITEM_RETRY_MS: u64 = 10 * 60 * 1000;
/// A deploy's download progress goes into its report at most this often.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(5);
const NVIDIA_SMI_QUERY: &[&str] = &["--query-gpu=index,name,memory.total,driver_version,pci.bus_id", "--format=csv,noheader,nounits"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Hardware {
    pub platform: String,
    /// The OS version, where a build needs a minimum one (macOS: `sw_vers -productVersion`).
    pub os_version: Option<String>,
    pub mem_mb: u64,
    pub devices: Vec<ModelDevice>,
}

impl Hardware {
    pub(crate) fn has_unified_gpu(&self) -> bool {
        self.devices.iter().any(|d| d.unified)
    }
    fn nvidia_driver(&self) -> Option<&str> {
        self.devices.iter().filter(|d| d.vendor == GpuVendor::Nvidia).find_map(|d| d.driver_version.as_deref())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NvidiaGpu {
    pub index: u32,
    pub name: String,
    pub vram_mb: u64,
    pub driver: String,
    pub bus: String,
}

pub(crate) fn parse_nvidia_smi(output: &str) -> Vec<NvidiaGpu> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(',').map(str::trim).collect();
            if fields.len() < 5 {
                return None;
            }
            Some(NvidiaGpu {
                index: fields[0].parse().ok()?,
                name: fields[1].to_string(),
                vram_mb: fields[2].parse().ok()?,
                driver: fields[3].to_string(),
                bus: fields[4].to_string(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DrmCard {
    pub vendor: GpuVendor,
    pub device_id: String,
    pub vram_mb: Option<u64>,
    pub bus: Option<String>,
}

fn vendor_of_pci(id: &str) -> GpuVendor {
    match id.trim().trim_start_matches("0x").to_ascii_lowercase().as_str() {
        "10de" => GpuVendor::Nvidia,
        "1002" => GpuVendor::Amd,
        "8086" => GpuVendor::Intel,
        "106b" => GpuVendor::Apple,
        _ => GpuVendor::Other,
    }
}

/// The GPUs of `<sys>/class/drm/card<N>/device` (connectors like `card0-DP-1` skipped).
pub(crate) fn read_drm(sys: &Path) -> Vec<DrmCard> {
    let Ok(entries) = std::fs::read_dir(sys.join("class/drm")) else {
        return Vec::new();
    };
    let mut cards: Vec<(u32, DrmCard)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(index) = name.strip_prefix("card").and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let device = entry.path().join("device");
        let read = |file: &str| std::fs::read_to_string(device.join(file)).ok().map(|s| s.trim().to_string());
        let Some(vendor) = read("vendor") else {
            continue;
        };
        let vram_mb = read("mem_info_vram_total").and_then(|v| v.parse::<u64>().ok()).filter(|b| *b > 0).map(|b| b >> 20);
        let bus = std::fs::canonicalize(&device).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()));
        cards.push((index, DrmCard { vendor: vendor_of_pci(&vendor), device_id: read("device").unwrap_or_default(), vram_mb, bus }));
    }
    cards.sort_by_key(|(index, _)| *index);
    cards.into_iter().map(|(_, card)| card).collect()
}

/// `MatchingDeviceId|DriverDesc|HardwareInformation.qwMemorySize` lines of the display adapter class in the registry.
pub(crate) fn parse_windows_adapters(output: &str) -> Vec<(GpuVendor, String, Option<u64>)> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.trim().splitn(3, '|');
            let id = fields.next()?.to_ascii_lowercase();
            let name = fields.next()?.trim().to_string();
            let vendor = id.split("ven_").nth(1).map(|v| vendor_of_pci(&v[..v.len().min(4)]))?;
            let vram = fields.next().and_then(|v| v.trim().parse::<u64>().ok()).filter(|b| *b > 0).map(|b| b >> 20);
            Some((vendor, name, vram))
        })
        .collect()
}

fn same_bus(a: &str, b: &str) -> bool {
    let tail = |s: &str| {
        let s = s.trim().to_ascii_lowercase();
        s[s.len().saturating_sub(7)..].to_string()
    };
    tail(a) == tail(b)
}

/// One list of GPUs (`gpu0`, `gpu1`, … NVIDIA first, in nvidia-smi's order), out of what each source saw.
pub(crate) fn merge_devices(platform: &str, nvidia: &[NvidiaGpu], drm: &[DrmCard], windows: &[(GpuVendor, String, Option<u64>)]) -> Vec<ModelDevice> {
    let mut devices = Vec::new();
    let mut push = |vendor, name: String, vram_mb: Option<u64>, unified: bool, driver: Option<String>| {
        let id = format!("gpu{}", devices.len());
        devices.push(ModelDevice { id, vendor, name, vram_mb: if unified { None } else { vram_mb }, unified, driver_version: driver });
    };
    for gpu in nvidia {
        push(GpuVendor::Nvidia, gpu.name.clone(), Some(gpu.vram_mb), false, Some(gpu.driver.clone()));
    }
    if platform == "darwin-arm64" {
        push(GpuVendor::Apple, "Apple Silicon GPU".to_string(), None, true, None);
    }
    for card in drm {
        if card.vendor == GpuVendor::Nvidia && (card.bus.as_deref().is_some_and(|b| nvidia.iter().any(|g| same_bus(&g.bus, b))) || !nvidia.is_empty()) {
            continue;
        }
        let label = match card.vendor {
            GpuVendor::Nvidia => "NVIDIA GPU",
            GpuVendor::Amd => "AMD GPU",
            GpuVendor::Intel => "Intel GPU",
            GpuVendor::Apple => "Apple GPU",
            GpuVendor::Other => "GPU",
        };
        let name = if card.device_id.is_empty() { label.to_string() } else { format!("{label} ({})", card.device_id) };
        // An Intel GPU without memory of its own, or any GPU whose memory the driver does not tell, shares system memory.
        let unified = card.vram_mb.is_none() && card.vendor != GpuVendor::Nvidia;
        push(card.vendor, name, card.vram_mb, unified, None);
    }
    for (vendor, name, vram) in windows {
        if *vendor == GpuVendor::Nvidia && !nvidia.is_empty() || *vendor == GpuVendor::Other {
            continue;
        }
        let unified = *vendor == GpuVendor::Intel || vram.is_none();
        push(*vendor, name.clone(), *vram, unified, None);
    }
    devices
}

pub(crate) fn pools_for(mem_mb: u64, devices: &[ModelDevice], limits: &BTreeMap<String, u64>) -> Vec<ModelPool> {
    let mut pools = vec![make_pool(POOL_MEM, PoolKind::Mem, mem_mb, limits.get(POOL_MEM).copied(), None)];
    for device in devices.iter().filter(|d| !d.unified) {
        if let Some(vram) = device.vram_mb {
            pools.push(make_pool(&device.id, PoolKind::Gpu, vram, limits.get(&device.id).copied(), Some(device.id.clone())));
        }
    }
    pools
}

async fn run_text(program: &str, args: &[&str]) -> Option<String> {
    let command = super::engine::EngineCommand {
        program: PathBuf::from(program),
        args: args.iter().map(|a| a.to_string()).collect(),
        env: Vec::new(),
    };
    super::process::run_to_end(&command, Duration::from_secs(20)).await.ok()
}

pub(crate) async fn detect_hardware() -> Hardware {
    let platform = current_platform();
    let mem_mb = {
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        system.total_memory() >> 20
    };
    let nvidia = run_text("nvidia-smi", NVIDIA_SMI_QUERY).await.map(|out| parse_nvidia_smi(&out)).unwrap_or_default();
    let drm = if cfg!(target_os = "linux") { read_drm(Path::new("/sys")) } else { Vec::new() };
    let windows = if cfg!(windows) {
        let script = r"Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' -ErrorAction SilentlyContinue | ForEach-Object { '{0}|{1}|{2}' -f $_.MatchingDeviceId, $_.DriverDesc, $_.'HardwareInformation.qwMemorySize' }";
        run_text("powershell", &["-NoProfile", "-NonInteractive", "-Command", script]).await.map(|out| parse_windows_adapters(&out)).unwrap_or_default()
    } else {
        Vec::new()
    };
    let os_version = if cfg!(target_os = "macos") {
        run_text("sw_vers", &["-productVersion"]).await.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    } else {
        sysinfo::System::os_version()
    };
    Hardware { devices: merge_devices(&platform, &nvidia, &drm, &windows), platform, os_version, mem_mb }
}

/// One reading of an engine process (MiB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Measured {
    /// All the memory it takes, what it holds on its GPU included.
    pub mb: u64,
    /// The part of `mb` on a GPU card; None for a CPU build and on unified memory (macOS).
    pub gpu_mb: Option<u64>,
}

/// Memory an engine process takes. On macOS its physical footprint: the resident memory there leaves out what Metal
/// holds (mlx-serve with a 4B model: 1.2 GB resident, 2.7 GB footprint); the GPU shares that memory, so no GPU part.
#[cfg(target_os = "macos")]
pub(crate) async fn measure_process_mb(pid: i32, _backend: &str) -> Option<Measured> {
    Some(Measured { mb: phys_footprint(pid)? >> 20, gpu_mb: None })
}

/// Memory an engine process takes: its resident memory, and for a GPU build what nvidia-smi says the process holds on
/// the cards (the GPU part). nvidia-smi lists Vulkan processes as well as CUDA ones (a
/// Vulkan llama-server with the 4B on an RTX 3060: 794 MiB resident, 3305 MiB on the card). A GPU run it does not
/// list (ROCm, Vulkan on another maker's card, no nvidia-smi) holds memory nothing here reads: no reading, so the run
/// does not lower what the model reserves.
#[cfg(not(target_os = "macos"))]
pub(crate) async fn measure_process_mb(pid: i32, backend: &str) -> Option<Measured> {
    let mut system = sysinfo::System::new();
    let sys_pid = sysinfo::Pid::from_u32(pid as u32);
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[sys_pid]));
    let rss = system.process(sys_pid)?.memory() >> 20;
    if backend == BACKEND_CPU {
        return Some(Measured { mb: rss, gpu_mb: None });
    }
    let out = run_text("nvidia-smi", &["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]).await?;
    gpu_reading(rss, &out, pid)
}

/// A GPU build's reading: its resident memory plus what `nvidia-smi --query-compute-apps` says it holds on the cards;
/// None when it is not listed.
pub(crate) fn gpu_reading(rss_mb: u64, compute_apps: &str, pid: i32) -> Option<Measured> {
    let gpu_mb = parse_compute_apps(compute_apps, pid)?;
    Some(Measured { mb: rss_mb + gpu_mb, gpu_mb: Some(gpu_mb) })
}

/// `ri_phys_footprint` of `proc_pid_rusage(RUSAGE_INFO_V2)`, what Activity Monitor shows as Memory (bytes).
#[cfg(target_os = "macos")]
pub(crate) fn phys_footprint(pid: i32) -> Option<u64> {
    extern "C" {
        fn proc_pid_rusage(pid: libc::c_int, flavor: libc::c_int, buffer: *mut libc::c_void) -> libc::c_int;
    }
    const RUSAGE_INFO_V2: libc::c_int = 2;
    // rusage_info_v2: a 16-byte uuid, then 64-bit fields: user time, system time, package idle wakeups, interrupt
    // wakeups, pageins, wired size, resident size, physical footprint, … (18 in all). A larger buffer does no harm.
    let mut info = [0u64; 32];
    let rc = unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V2, info.as_mut_ptr().cast()) };
    (rc == 0).then_some(info[9])
}

/// What one process holds on the GPUs, from `nvidia-smi --query-compute-apps`; None when it is not listed.
pub(crate) fn parse_compute_apps(output: &str, pid: i32) -> Option<u64> {
    output
        .lines()
        .filter_map(|line| {
            let (p, mb) = line.split_once(',')?;
            (p.trim().parse::<i32>().ok()? == pid).then(|| mb.trim().parse::<u64>().ok()).flatten()
        })
        .reduce(|a, b| a + b)
}

// ---------------------------------------------------------------------------
// builds
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub build: &'static EngineBuild,
    /// Why it cannot be used here without trying (driver too old, no driver).
    pub skip: Option<String>,
}

fn version_pair(v: &str) -> Option<(u32, u32)> {
    let mut parts = v.trim().split('.');
    Some((parts.next()?.parse().ok()?, parts.next().unwrap_or("0").parse().ok()?))
}

fn driver_skip(build: &EngineBuild, hardware: &Hardware) -> Option<String> {
    if let Some(min) = build.min_os {
        match hardware.os_version.as_deref() {
            Some(have) if os_version_at_least(have, min) => {}
            Some(have) => return Some(format!("{}: the OS is {have}, it needs {min} or later", build.id)),
            None => return Some(format!("{}: needs OS {min} or later, and the OS version is unknown", build.id)),
        }
    }
    let min = build.min_driver?;
    match hardware.nvidia_driver() {
        None => Some(format!("{}: no NVIDIA driver (nvidia-smi) on this node", build.id)),
        Some(have) if version_pair(have) < version_pair(min) => Some(format!("{}: NVIDIA driver {have} is older than the {min} it needs", build.id)),
        Some(_) => None,
    }
}

/// The builds a deploy tries, in order: the auto chain, or only the requested backend's.
pub(crate) fn candidate_builds(engine: &'static EngineDesc, hardware: &Hardware, requested: &str) -> Result<Vec<Candidate>, String> {
    let platform = hardware.platform.as_str();
    let backends: Vec<&str> = if requested == DEVICE_AUTO { auto_backend_order(platform, &hardware.devices) } else { vec![requested] };
    let mut out = Vec::new();
    for backend in backends {
        for build in engine.builds.iter().filter(|b| (b.platform == platform || b.platform == "*") && b.backend == backend) {
            out.push(Candidate { build, skip: driver_skip(build, hardware) });
        }
    }
    if out.is_empty() {
        return Err(format!("{} has no {requested} build for {platform}", engine.id));
    }
    Ok(out)
}

/// Engine devices for the pools: `gpu0` → `CUDA0`. By name or vendor, then in order.
pub(crate) fn map_devices(devices: &[ModelDevice], engine: &[EngineDevice]) -> BTreeMap<String, String> {
    let mut free: Vec<&EngineDevice> = engine.iter().collect();
    let mut map = BTreeMap::new();
    for device in devices.iter().filter(|d| !d.unified && d.vram_mb.is_some()) {
        let keyword = match device.vendor {
            GpuVendor::Nvidia => "nvidia",
            GpuVendor::Amd => "amd",
            GpuVendor::Intel => "intel",
            GpuVendor::Apple => "apple",
            GpuVendor::Other => "",
        };
        let name = device.name.to_lowercase();
        let pick = free
            .iter()
            .position(|e| e.desc.to_lowercase().contains(&name))
            .or_else(|| free.iter().position(|e| !keyword.is_empty() && e.desc.to_lowercase().contains(keyword)))
            .or(if free.is_empty() { None } else { Some(0) });
        if let Some(index) = pick {
            map.insert(device.id.clone(), free.remove(index).name.clone());
        }
    }
    map
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Probe {
    pub usable: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub engine_devices: Vec<String>,
    #[serde(default)]
    pub devices: BTreeMap<String, String>,
    pub detect_seq: u64,
    /// What it holds for besides the detection: [`build_versions`].
    #[serde(default)]
    pub versions: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Probes {
    /// By [`probe_key`].
    #[serde(default)]
    pub builds: BTreeMap<String, Probe>,
    /// The `detect_seq` the last detection run answered.
    #[serde(default)]
    pub answered_seq: u64,
}

/// What a probe is kept under: two engines have builds of the same id (`darwin-arm64-metal`).
pub(crate) fn probe_key(engine: &str, build: &str) -> String {
    format!("{engine}/{build}")
}

impl ModelEnv {
    fn probes_path(&self) -> PathBuf {
        self.state_dir().join("probes.json")
    }
    pub(crate) fn probes(&self) -> Probes {
        std::fs::read_to_string(self.probes_path()).ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
    }
    fn update_probes(&self, change: impl FnOnce(&mut Probes)) {
        let _guard = self.file_lock.lock().unwrap();
        let mut probes = self.probes();
        change(&mut probes);
        if let Err(error) = super::write_json(&self.probes_path(), &probes) {
            warn!("model runtime: {error}");
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedBuild {
    pub build: String,
    pub backend: String,
    pub binary: PathBuf,
    pub lib_dirs: Vec<PathBuf>,
    pub devices: BTreeMap<String, String>,
    pub requested: String,
    pub detect_seq: u64,
    /// [`build_versions`] of the build.
    pub versions: Vec<String>,
}

/// Hears how far the download of a deploy's engine build got.
pub(crate) type OnProgress<'a> = Option<&'a (dyn Fn(ModelDeployProgress) -> BoxFuture<'static, ()> + Send + Sync)>;

/// Why the node's ext-model-loader cannot serve a build, whatever the hardware.
pub(crate) struct PackageProblem {
    pub unavailable: LmUnavailable,
    /// With `EngineOutdated`: the version the build needs.
    pub requires: Option<String>,
    pub reason: String,
}

/// An item counts only as ext-model-loader declares it: an item of another package would be its archive the engine
/// runs, as root.
fn loader_item<'a>(entries: &'a BTreeMap<String, ExtToolsOnlineEntry>, item: &str) -> Option<&'a ExtToolsOnlineEntry> {
    entries.get(item).filter(|entry| entry.package == EXT_MODEL_LOADER_PACKAGE_ID)
}

/// ext-model-loader not here, older than the build's `min_package`, or without one of its items (O1). None for a build
/// without items (the test engine), which needs no package.
pub(crate) fn package_problem(build: &EngineBuild, entries: &BTreeMap<String, ExtToolsOnlineEntry>, package_version: Option<&str>) -> Option<PackageProblem> {
    if build.online_items.is_empty() {
        return None;
    }
    let not_in = |reason: String| Some(PackageProblem { unavailable: LmUnavailable::NotInPackage, requires: None, reason });
    let Some(version) = package_version else {
        return not_in(format!("{}: {EXT_MODEL_LOADER_PACKAGE_ID} is not installed on this node", build.id));
    };
    if !os_version_at_least(version, build.min_package) {
        return Some(PackageProblem {
            unavailable: LmUnavailable::EngineOutdated,
            requires: Some(build.min_package.to_string()),
            reason: format!("{}: needs {EXT_MODEL_LOADER_PACKAGE_ID} {} or later, this node has {version}", build.id, build.min_package),
        });
    }
    for item in build.online_items {
        match entries.get(*item) {
            None => return not_in(format!("{}: {EXT_MODEL_LOADER_PACKAGE_ID} {version} does not carry {item}", build.id)),
            Some(entry) if loader_item(entries, item).is_none() => {
                return not_in(format!("{}: {item} is declared by {}, not {EXT_MODEL_LOADER_PACKAGE_ID}", build.id, entry.package))
            }
            Some(_) => {}
        }
    }
    None
}

/// What the online items of a build look like here.
fn items_state(entries: &BTreeMap<String, ExtToolsOnlineEntry>, items: &[&str]) -> BuildState {
    let states: Vec<Option<ExtToolsOnlineState>> = items.iter().map(|i| entries.get(*i).map(|e| e.status.state)).collect();
    if states.iter().all(|s| *s == Some(ExtToolsOnlineState::Ready)) {
        BuildState::Ready
    } else if states.contains(&Some(ExtToolsOnlineState::Downloading)) {
        BuildState::Downloading
    } else if states.contains(&Some(ExtToolsOnlineState::Failed)) {
        BuildState::Failed
    } else {
        BuildState::NotDownloaded
    }
}

/// What a probe of a build holds for, besides one detection: the versions of its online items and of ext-model-loader, whose
/// `lib/` a Linux build loads too ([`build_lib_dirs`]). An upgrade of either probes the build again, so a build that
/// failed for want of a library works once a package that carries it is in place.
pub(crate) fn build_versions(items: &[&str], item_version: impl Fn(&str) -> Option<String>, package_version: Option<&str>) -> Vec<String> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut versions: Vec<String> = items.iter().filter_map(|item| item_version(item).map(|v| format!("{item}@{v}"))).collect();
    if let Some(version) = package_version {
        versions.push(format!("{EXT_MODEL_LOADER_PACKAGE_ID}@{version}"));
    }
    versions
}

/// The libraries a build loads besides its own, in front of the system's: the `bin/` of its other online items (a CUDA
/// runtime) and, for a Linux build, the `lib/` ext-model-loader carries: `libgomp.so.1`, GCC's OpenMP runtime, which every Linux
/// build of llama.cpp loads and a minimal system (a cloud image, a container) lacks.
pub(crate) fn build_lib_dirs(tools_root: &Path, platform: &str, item_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = item_dirs.iter().skip(1).map(|d| d.join("bin")).collect();
    if !item_dirs.is_empty() && platform.starts_with("linux-") {
        dirs.push(tools_root.join("store").join(EXT_MODEL_LOADER_PACKAGE_ID).join("lib"));
    }
    dirs
}

/// The online items of a build in place: their directories, first the one with the engine. Asks the reconciler for
/// the missing ones (a failed one again once `ITEM_RETRY_MS` passed or `detect_seq` went past its request) and waits
/// for them, telling `progress` how far the ones it waits for got.
async fn ensure_items(env: &ModelEnv, node_id: &str, build: &EngineBuild, detect_seq: u64, progress: OnProgress<'_>) -> Result<Vec<PathBuf>, String> {
    let tools = ToolsRoot::new(env.tools_root());
    let mut asked_at: BTreeMap<String, std::time::Instant> = BTreeMap::new();
    let mut fetching: Option<Vec<&str>> = None;
    let mut told: Option<(std::time::Instant, u64)> = None;
    loop {
        let entries = tools.online();
        let mut waiting = false;
        for item in build.online_items {
            let entry = loader_item(&entries, item)
                .ok_or_else(|| format!("{EXT_MODEL_LOADER_PACKAGE_ID} declares no engine build item `{item}` here: is it installed and enabled on this node?"))?;
            match entry.status.state {
                ExtToolsOnlineState::Ready => {}
                ExtToolsOnlineState::Downloading => waiting = true,
                state => {
                    waiting = true;
                    let last = env.item_requests.lock().unwrap().get(*item).copied();
                    let pending = last.is_some_and(|(ms, _)| entry.request_ms < ms);
                    if pending {
                        if last.is_some_and(|(ms, _)| now_ms() > ms + ITEM_UNANSWERED.as_millis() as u64) {
                            return Err(format!("nothing answered the download request of {item} in {}s", ITEM_UNANSWERED.as_secs()));
                        }
                        continue;
                    }
                    if let Some(at) = asked_at.get(*item) {
                        if state == ExtToolsOnlineState::Missing {
                            if at.elapsed() > ITEM_UNANSWERED {
                                return Err(format!("{item} is still missing after its download request was answered"));
                            }
                            continue;
                        }
                    }
                    let again = last.is_none_or(|(ms, seq)| now_ms() >= ms + ITEM_RETRY_MS || detect_seq > seq);
                    if state == ExtToolsOnlineState::Failed && !again {
                        let error = entry.status.error.clone().unwrap_or_else(|| "the download failed".to_string());
                        return Err(format!("downloading {item} failed: {error}"));
                    }
                    request_item(env, node_id, item, &entry.package, detect_seq).await?;
                    asked_at.insert(item.to_string(), std::time::Instant::now());
                }
            }
        }
        if !waiting {
            return Ok(build.online_items.iter().map(|item| env.tools_root().join("online").join(item)).collect());
        }
        if let Some(progress) = progress {
            let fetching = fetching.get_or_insert_with(|| {
                build.online_items.iter().copied().filter(|i| entries.get(*i).is_none_or(|e| e.status.state != ExtToolsOnlineState::Ready)).collect()
            });
            let (size_bytes, downloaded_bytes) = fetching.iter().filter_map(|i| entries.get(*i)).fold((0, 0), |(size, done), e| {
                let got = if e.status.state == ExtToolsOnlineState::Ready { e.status.size_bytes } else { e.status.downloaded_bytes.min(e.status.size_bytes) };
                (size + e.status.size_bytes, done + got)
            });
            if told.is_none_or(|(at, done)| done != downloaded_bytes && at.elapsed() >= PROGRESS_INTERVAL) {
                progress(ModelDeployProgress { build: build.id.to_string(), size_bytes, downloaded_bytes }).await;
                told = Some((std::time::Instant::now(), downloaded_bytes));
            }
        }
        tokio::time::sleep(ITEM_POLL).await;
    }
}

async fn request_item(env: &ModelEnv, node_id: &str, item: &str, package: &str, detect_seq: u64) -> Result<(), String> {
    let request_ms = now_ms();
    let request = ExtToolsOnlineRequest { package: package.to_string(), request_ms, by: "node-daemon:model-runtime".to_string() };
    let body = serde_json::to_string(&request).map_err(|e| e.to_string())?;
    env.zone.set(&ext_tools_online_request_key(node_id, item), &body).await.map_err(|e| format!("ask for {item}: {e}"))?;
    env.item_requests.lock().unwrap().insert(item.to_string(), (request_ms, detect_seq));
    info!("model runtime: asked for the engine build item {item} of {package}");
    Ok(())
}

/// Level 2 for one build: the engine lists its devices. A GPU backend that sees none does not count.
async fn probe_build(launcher: &dyn EngineLauncher, build: &EngineBuild, binary: &Path, lib_dirs: &[PathBuf], hardware: &Hardware) -> Result<(Vec<EngineDevice>, BTreeMap<String, String>), String> {
    if !binary.is_file() {
        return Err(format!("{}: no engine at {}", build.id, binary.display()));
    }
    let output = super::process::run_to_end(&launcher.list_devices(binary, lib_dirs), LIST_DEVICES_TIMEOUT)
        .await
        .map_err(|e| format!("{}: {e}", build.id))?;
    let devices = launcher.parse_devices(&output);
    if build.backend != BACKEND_CPU && devices.is_empty() {
        return Err(format!("{}: the engine sees no {} device", build.id, build.backend));
    }
    let map = map_devices(&hardware.devices, &devices);
    Ok((devices, map))
}

/// What one build of the chain comes to.
enum Step {
    Use { binary: PathBuf, lib_dirs: Vec<PathBuf>, devices: BTreeMap<String, String>, versions: Vec<String> },
    /// It cannot be used here: with `auto` the next build is tried.
    Next(String),
    /// Its download did not work: no lesser build instead.
    Fail(String),
}

/// The build a model of `engine` runs with on this node, in place and checked with the engine. `download`: the online
/// items a build lacks are downloaded (a deploy, or the administrator's check of this engine); without it only the
/// builds already here are checked.
pub(crate) async fn ensure_engine_build(env: &Arc<ModelEnv>, node_id: &str, engine_id: &str, download: bool, progress: OnProgress<'_>) -> Result<ResolvedBuild, String> {
    let engine = engine_desc(engine_id).ok_or_else(|| format!("unknown engine `{engine_id}`"))?;
    let launcher = env.launcher(engine_id).ok_or_else(|| format!("the engine `{engine_id}` is not offered on this node"))?;
    let lock = env.engine_lock(engine_id);
    let _guard = lock.lock().await;
    let settings = env.settings(node_id).await;
    let hardware = env.hardware(settings.detect_seq).await;
    let requested = settings.backend_for(engine_id).to_string();
    let explicit = requested != DEVICE_AUTO;
    let chain = candidate_builds(engine, &hardware, &requested)?;
    let mut reasons = Vec::new();
    for candidate in chain {
        let build = candidate.build;
        let step = async {
            if let Some(skip) = &candidate.skip {
                return Step::Next(skip.clone());
            }
            let tools = ToolsRoot::new(env.tools_root());
            let package_version = tools.install_record(EXT_MODEL_LOADER_PACKAGE_ID).map(|r| r.version);
            let entries = tools.online();
            if let Some(problem) = package_problem(build, &entries, package_version.as_deref()) {
                return Step::Next(problem.reason);
            }
            let versions = build_versions(build.online_items, |i| entries.get(i).map(|e| e.version.clone()), package_version.as_deref());
            let key = probe_key(engine_id, build.id);
            let known = env.probes().builds.get(&key).cloned().filter(|p| p.detect_seq == settings.detect_seq && p.versions == versions);
            if let Some(probe) = known.as_ref().filter(|p| !p.usable) {
                return Step::Next(probe.reason.clone().unwrap_or_else(|| format!("{} did not work here", build.id)));
            }
            if !download && build.online_items.iter().any(|i| entries.get(*i).is_none_or(|e| e.status.state != ExtToolsOnlineState::Ready)) {
                return Step::Next(format!("{}: not on this node, and this check downloads nothing for {engine_id}", build.id));
            }
            let dirs = if build.online_items.is_empty() {
                Vec::new()
            } else {
                match ensure_items(env, node_id, build, settings.detect_seq, progress).await {
                    Ok(dirs) => dirs,
                    Err(reason) => return Step::Fail(format!("{}: {reason}", build.id)),
                }
            };
            let item_dir = dirs.first().cloned().unwrap_or_default();
            let binary = launcher.binary(&item_dir);
            let lib_dirs = build_lib_dirs(&env.tools_root(), build.platform, &dirs);
            if let Some(probe) = known {
                return Step::Use { binary, lib_dirs, devices: probe.devices, versions };
            }
            match probe_build(launcher.as_ref(), build, &binary, &lib_dirs, &hardware).await {
                Ok((devices, map)) => {
                    let probe = Probe {
                        usable: true,
                        reason: None,
                        engine_devices: devices.iter().map(|d| d.name.clone()).collect(),
                        devices: map.clone(),
                        detect_seq: settings.detect_seq,
                        versions: versions.clone(),
                    };
                    env.update_probes(|p| {
                        p.builds.insert(key, probe);
                    });
                    Step::Use { binary, lib_dirs, devices: map, versions }
                }
                Err(reason) => {
                    let probe = Probe { usable: false, reason: Some(reason.clone()), detect_seq: settings.detect_seq, versions, ..Probe::default() };
                    env.update_probes(|p| {
                        p.builds.insert(key, probe);
                    });
                    Step::Next(reason)
                }
            }
        }
        .await;
        match step {
            Step::Use { binary, lib_dirs, devices, versions } => {
                if !reasons.is_empty() {
                    info!("model runtime: {engine_id} runs with {} here; {}", build.id, reasons.join("; "));
                }
                return Ok(ResolvedBuild {
                    build: build.id.to_string(),
                    backend: build.backend.to_string(),
                    binary,
                    lib_dirs,
                    devices,
                    requested,
                    detect_seq: settings.detect_seq,
                    versions,
                });
            }
            Step::Fail(reason) => return Err(reason),
            Step::Next(reason) if explicit => return Err(format!("{engine_id} with the {requested} backend the administrator chose: {reason}")),
            Step::Next(reason) => {
                warn!("model runtime: {engine_id}: {reason}; trying the next backend");
                reasons.push(reason);
            }
        }
    }
    Err(format!("no build of {engine_id} works on this node: {}", reasons.join("; ")))
}

/// Whether a deployed build is still the one to run with: its online items and ext-model-loader are the versions it was
/// deployed with, and with `auto` no build ahead of it in the chain has since been found to work here (another deploy
/// probed it).
pub(crate) async fn deployed_build_holds(env: &ModelEnv, engine_id: &str, deployed: &Deployed, settings: &ModelRuntimeSettings) -> bool {
    let Some(engine) = engine_desc(engine_id) else {
        return false;
    };
    let Some(build) = engine.builds.iter().find(|b| b.id == deployed.build) else {
        return false;
    };
    let tools = ToolsRoot::new(env.tools_root());
    let entries = tools.online();
    let package_version = tools.install_record(EXT_MODEL_LOADER_PACKAGE_ID).map(|r| r.version);
    let versions = |build: &EngineBuild| build_versions(build.online_items, |i| entries.get(i).map(|e| e.version.clone()), package_version.as_deref());
    if versions(build) != deployed.build_versions {
        return false;
    }
    if deployed.requested != DEVICE_AUTO {
        return true;
    }
    let hardware = env.hardware(settings.detect_seq).await;
    let Ok(chain) = candidate_builds(engine, &hardware, DEVICE_AUTO) else {
        return true;
    };
    let probes = env.probes();
    !chain.iter().take_while(|c| c.build.id != build.id).any(|c| {
        c.skip.is_none()
            && package_problem(c.build, &entries, package_version.as_deref()).is_none()
            && probes
                .builds
                .get(&probe_key(engine_id, c.build.id))
                .is_some_and(|p| p.usable && p.detect_seq == settings.detect_seq && p.versions == versions(c.build))
    })
}

/// The node's `model_runtime/status` as of now.
pub(crate) fn build_status(env: &ModelEnv, hardware: &Hardware, settings: &ModelRuntimeSettings, answered_seq: u64) -> ModelRuntimeStatus {
    let probes = env.probes();
    let tools = ToolsRoot::new(env.tools_root());
    let entries = tools.online();
    let package_version = tools.install_record(EXT_MODEL_LOADER_PACKAGE_ID).map(|r| r.version);
    let mut engines = BTreeMap::new();
    for engine in ENGINES.iter().filter(|e| env.launcher(e.id).is_some()) {
        let requested = settings.backend_for(engine.id).to_string();
        let mut status = EngineNodeStatus { requested: requested.clone(), ..EngineNodeStatus::default() };
        let chain = match candidate_builds(engine, hardware, &requested) {
            Ok(chain) => chain,
            Err(reason) => {
                status.reason = Some(reason);
                engines.insert(engine.id.to_string(), status);
                continue;
            }
        };
        let mut reasons = Vec::new();
        for candidate in chain {
            let build = candidate.build;
            let versions = build_versions(build.online_items, |i| entries.get(i).map(|e| e.version.clone()), package_version.as_deref());
            let probe = probes.builds.get(&probe_key(engine.id, build.id)).filter(|p| p.detect_seq == settings.detect_seq && p.versions == versions);
            let build_state = items_state(&entries, build.online_items);
            let item_error = build.online_items.iter().find_map(|i| entries.get(*i).and_then(|e| e.status.error.clone()));
            let problem = if candidate.skip.is_none() { package_problem(build, &entries, package_version.as_deref()) } else { None };
            let (probe_state, reason) = match (&candidate.skip, &problem, probe) {
                (Some(skip), _, _) => (ProbeState::Unusable, Some(skip.clone())),
                (None, Some(problem), _) => (ProbeState::Unusable, Some(problem.reason.clone())),
                (None, None, Some(p)) if !p.usable => (ProbeState::Unusable, p.reason.clone()),
                (None, None, Some(_)) => (ProbeState::Usable, None),
                (None, None, None) => (ProbeState::Candidate, if build_state == BuildState::Failed { item_error } else { None }),
            };
            if let Some(reason) = &reason {
                reasons.push(reason.clone());
            }
            if status.selected.is_none() && probe_state != ProbeState::Unusable {
                status.selected = Some(build.backend.to_string());
            }
            let download_bytes = if problem.is_some() {
                0
            } else {
                build
                    .online_items
                    .iter()
                    .filter_map(|i| entries.get(*i))
                    .filter(|e| e.status.state != ExtToolsOnlineState::Ready)
                    .map(|e| e.source.size_bytes)
                    .sum()
            };
            status.backends.push(BackendStatus {
                backend: build.backend.to_string(),
                build: build.id.to_string(),
                build_state,
                download_bytes,
                probe: probe_state,
                reason,
                engine_devices: probe.map(|p| p.engine_devices.clone()).unwrap_or_default(),
                unavailable: problem.as_ref().map(|p| p.unavailable),
                requires: problem.and_then(|p| p.requires),
            });
        }
        // What a model here really runs with, when one is deployed: the one furthest down the chain.
        let deployed = super::deployed_backends(env, engine.id, &requested, settings.detect_seq);
        if let Some(backend) = status.backends.iter().rev().find(|b| deployed.contains(&b.backend)) {
            status.selected = Some(backend.backend.clone());
        }
        if !reasons.is_empty() {
            status.reason = Some(reasons.join("; "));
        }
        engines.insert(engine.id.to_string(), status);
    }
    ModelRuntimeStatus {
        schema: MODEL_RUNTIME_STATUS_SCHEMA.to_string(),
        platform: hardware.platform.clone(),
        os_version: hardware.os_version.clone(),
        devices: hardware.devices.clone(),
        pools: pools_for(hardware.mem_mb, &hardware.devices, &settings.pool_limits_mb),
        engines,
        detect_seq: answered_seq,
        enabled: settings.enabled,
    }
}

const DETECT_TICK: Duration = Duration::from_secs(15);

/// One round: settings → hardware → status, written only when it changed; a new `detect_seq` starts level 2.
pub(crate) async fn detect_round(env: &Arc<ModelEnv>, node_id: &str) {
    let Some(raw) = env.zone.get(&model_runtime_settings_key(node_id)).await else {
        return;
    };
    let settings: ModelRuntimeSettings = match serde_json::from_str(&raw) {
        Ok(settings) => settings,
        Err(error) => {
            warn!("model runtime: {}: {error}", model_runtime_settings_key(node_id));
            return;
        }
    };
    *env.settings.lock().unwrap() = Some(settings.clone());
    let hardware = env.hardware(settings.detect_seq).await;
    let answered = env.probes().answered_seq;
    if settings.enabled && settings.detect_seq > answered && !env.detecting.swap(true, std::sync::atomic::Ordering::SeqCst) {
        let (env2, node, seq, named) = (env.clone(), node_id.to_string(), settings.detect_seq, settings.detect_engine.clone());
        tokio::spawn(async move {
            for engine in ENGINES.iter().filter(|e| env2.launcher(e.id).is_some()) {
                let download = named.as_deref().is_none_or(|named| named == engine.id);
                match ensure_engine_build(&env2, &node, engine.id, download, None).await {
                    Ok(build) => info!("model runtime: {} checked: {} works here", engine.id, build.build),
                    Err(error) => warn!("model runtime: {} checked: {error}", engine.id),
                }
            }
            env2.update_probes(|p| p.answered_seq = p.answered_seq.max(seq));
            env2.detecting.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }
    let answered = if settings.enabled { settings.detect_seq.min(env.probes().answered_seq) } else { settings.detect_seq };
    let status = build_status(env, &hardware, &settings, answered);
    if env.last_status.lock().unwrap().as_ref() == Some(&status) {
        return;
    }
    match serde_json::to_string(&status) {
        Ok(body) => match env.zone.set(&model_runtime_status_key(node_id), &body).await {
            Ok(()) => *env.last_status.lock().unwrap() = Some(status),
            Err(error) => warn!("model runtime: write the status: {error}"),
        },
        Err(error) => warn!("model runtime: {error}"),
    }
}

/// Runs for the life of the node.
pub(crate) fn spawn_detector(env: Arc<ModelEnv>, node_id: String) {
    tokio::spawn(async move {
        loop {
            detect_round(&env, &node_id).await;
            tokio::time::sleep(DETECT_TICK).await;
        }
    });
}
