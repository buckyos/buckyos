//! What every engine launcher does (notepads/local-model-runtime-todo.md §4.5): list its devices, build its command
//! line and environment, tell loading from ready, and how long it gets to stop.

use buckyos_api::ModelMode;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Which device the engine runs the model on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EngineDeviceArg {
    /// An engine device name (`CUDA0`, `Vulkan0`).
    Named(String),
    /// Nothing offloaded: system memory only.
    None,
    /// The engine's own choice (a unified-memory GPU).
    EngineDefault,
}

pub(crate) struct LaunchSpec<'a> {
    pub binary: &'a Path,
    pub lib_dirs: &'a [PathBuf],
    /// The model file, or for a directory format (`mlx`) the weights directory.
    pub model: &'a Path,
    pub mmproj: Option<&'a Path>,
    pub port: u16,
    /// The key in a file only the node's user reads (`--api-key-file`).
    pub api_key_file: &'a Path,
    /// The same key, for an engine that only takes it from its environment.
    pub api_key: &'a str,
    /// An empty directory of this instance for an engine that writes under `$HOME`.
    pub home: &'a Path,
    pub alias: &'a str,
    pub ctx_size: u32,
    pub parallel: u32,
    pub device: EngineDeviceArg,
    pub mode: ModelMode,
    /// `$BUCKYOS_ROOT` of the node.
    pub root: &'a Path,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EngineCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// A device the engine lists (`--list-devices`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EngineDevice {
    pub name: String,
    pub desc: String,
    pub total_mb: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Readiness {
    Ready,
    /// Listening, the model still loading.
    Loading,
    NotListening,
}

#[async_trait::async_trait]
pub(crate) trait EngineLauncher: Send + Sync {
    /// The engine binary in the build's first online item (`<tools>/online/<item>`).
    fn binary(&self, item_dir: &Path) -> PathBuf;
    /// The level-2 probe: the engine lists its devices (`--list-devices`); an engine without such a listing shows it
    /// runs here instead (`--version`).
    fn list_devices(&self, binary: &Path, lib_dirs: &[PathBuf]) -> EngineCommand;
    /// The devices in the probe's output; none means a GPU build does not work here.
    fn parse_devices(&self, output: &str) -> Vec<EngineDevice>;
    fn command(&self, spec: &LaunchSpec<'_>) -> EngineCommand;
    async fn readiness(&self, port: u16) -> Readiness {
        health_readiness(port).await
    }
    fn stop_grace(&self) -> Duration {
        crate::native_app::STOP_GRACE
    }
}

/// `GET /health`: 200 ready, 503 loading (llama-server's own semantics; the port answering is not enough).
pub(crate) async fn health_readiness(port: u16) -> Readiness {
    let client = match reqwest::Client::builder().timeout(Duration::from_secs(2)).no_proxy().build() {
        Ok(client) => client,
        Err(_) => return Readiness::NotListening,
    };
    match client.get(format!("http://127.0.0.1:{port}/health")).send().await {
        Ok(response) if response.status().is_success() => Readiness::Ready,
        Ok(_) => Readiness::Loading,
        Err(error) if error.is_timeout() => Readiness::Loading,
        Err(_) => Readiness::NotListening,
    }
}

/// The variable a dynamic loader searches, with `dirs` in front of what is there.
pub(crate) fn library_path_env(dirs: &[PathBuf]) -> Option<(String, String)> {
    if dirs.is_empty() {
        return None;
    }
    let var = if cfg!(windows) {
        "PATH"
    } else if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let mut paths: Vec<PathBuf> = dirs.to_vec();
    if let Some(existing) = std::env::var_os(var) {
        paths.extend(std::env::split_paths(&existing));
    }
    let joined = std::env::join_paths(paths).ok()?;
    Some((var.to_string(), joined.to_string_lossy().to_string()))
}

/// llama-server's command line; the test engine takes the same one.
pub(crate) fn llama_server_args(spec: &LaunchSpec<'_>) -> Vec<String> {
    let mut args = vec!["--model".to_string(), spec.model.to_string_lossy().to_string()];
    if let Some(mmproj) = spec.mmproj {
        args.extend(["--mmproj".to_string(), mmproj.to_string_lossy().to_string()]);
    }
    args.extend([
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        spec.port.to_string(),
        "--api-key-file".to_string(),
        spec.api_key_file.to_string_lossy().to_string(),
        "--alias".to_string(),
        spec.alias.to_string(),
        "--ctx-size".to_string(),
        spec.ctx_size.to_string(),
        "--parallel".to_string(),
        spec.parallel.max(1).to_string(),
    ]);
    match &spec.device {
        EngineDeviceArg::Named(device) => args.extend(["--device".to_string(), device.clone()]),
        EngineDeviceArg::None => args.extend(["--device".to_string(), "none".to_string()]),
        EngineDeviceArg::EngineDefault => {}
    }
    // DirectIO instead of the default mmap: with mmap the resident memory also counts the weight file's pages, which
    // the CPU build has already copied out (repacked), and the GPU builds into VRAM; the measured memory (`measured_mb`)
    // came out half as much again as the model needs (27B Q4_K_M: 27.6 GiB measured, 18.3 GiB used). DirectIO reads
    // the weights into the process once, leaves no page cache behind, and loads about as fast as mmap.
    args.extend(["--offline".to_string(), "--no-ui".to_string(), "--load-mode".to_string(), "dio".to_string()]);
    match spec.mode {
        ModelMode::Chat => {}
        ModelMode::Embedding => args.push("--embeddings".to_string()),
        ModelMode::Rerank => args.push("--rerank".to_string()),
        // Qwen3-TTS takes the chat model's command line (W0-1): the talker as `--model`, the speech tokenizer as
        // `--mmproj`; the voice and language come with each request.
        ModelMode::Tts => {}
    }
    args
}

/// `--list-devices` as llama.cpp prints it: `Available devices:` then one `  NAME: desc (total MiB, free MiB free)` per
/// device, or `  (none)`. Software Vulkan devices are not devices to run a model on.
pub(crate) fn parse_llama_devices(output: &str) -> Vec<EngineDevice> {
    let mut devices = Vec::new();
    let mut listing = false;
    for line in output.lines() {
        let line = line.trim();
        if line.starts_with("Available devices") {
            listing = true;
            continue;
        }
        if !listing || line.is_empty() || line == "(none)" {
            continue;
        }
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if name.contains(' ') {
            continue;
        }
        let rest = rest.trim();
        let (desc, total_mb) = match rest.rfind('(') {
            Some(open) => {
                let numbers = &rest[open + 1..];
                let total = numbers.split_whitespace().next().and_then(|n| n.parse::<u64>().ok());
                (rest[..open].trim().to_string(), total)
            }
            None => (rest.to_string(), None),
        };
        let lower = desc.to_lowercase();
        if ["llvmpipe", "lavapipe", "swiftshader"].iter().any(|soft| lower.contains(soft)) {
            continue;
        }
        devices.push(EngineDevice { name: name.to_string(), desc, total_mb });
    }
    devices
}
