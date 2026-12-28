//! The llama.cpp launcher: `llama-server` of an ext-model-loader build (`<tools>/online/<item>/bin/`).

use super::engine::*;
use std::path::{Path, PathBuf};

pub(crate) struct LlamaCpp;

fn server_name() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

/// Every library dir in front, and CUDA numbering its devices the way nvidia-smi does (by PCI bus), so `gpuN` and
/// `CUDAN` name the same card.
fn engine_env(lib_dirs: &[PathBuf]) -> Vec<(String, String)> {
    let mut env = vec![("CUDA_DEVICE_ORDER".to_string(), "PCI_BUS_ID".to_string())];
    env.extend(library_path_env(lib_dirs));
    env
}

#[async_trait::async_trait]
impl EngineLauncher for LlamaCpp {
    fn binary(&self, item_dir: &Path) -> PathBuf {
        item_dir.join("bin").join(server_name())
    }

    fn list_devices(&self, binary: &Path, lib_dirs: &[PathBuf]) -> EngineCommand {
        EngineCommand { program: binary.to_path_buf(), args: vec!["--list-devices".to_string()], env: engine_env(lib_dirs) }
    }

    fn parse_devices(&self, output: &str) -> Vec<EngineDevice> {
        parse_llama_devices(output)
    }

    fn command(&self, spec: &LaunchSpec<'_>) -> EngineCommand {
        EngineCommand { program: spec.binary.to_path_buf(), args: llama_server_args(spec), env: engine_env(spec.lib_dirs) }
    }
}
