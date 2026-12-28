//! The MLX launcher: `mlx-serve` of the ext-model-loader item `mlx-serve` (`<tools>/online/mlx-serve/bin/`), Apple Silicon
//! only. Its own defaults are not ours (local-model-phase2-todo §3.6): it listens on every address, writes its log and
//! state under `$HOME`, logs user messages at `info`, stops generating after 100 tokens, and asks only remote callers
//! for the key. The command line closes each of them.

use super::engine::*;
use std::path::{Path, PathBuf};

pub(crate) struct MlxServe;

/// Where mlx-serve reads the key: the environment, not the command line (it has no key file).
pub(crate) const MLX_KEY_ENV: &str = "BUCKYOS_ENGINE_KEY";

/// The first line of `--version`: `mlx-serve 26.11.4 (fast)`.
pub(crate) fn parse_version(output: &str) -> Option<String> {
    output.lines().map(str::trim).find(|l| l.starts_with("mlx-serve ")).map(str::to_string)
}

#[async_trait::async_trait]
impl EngineLauncher for MlxServe {
    fn binary(&self, item_dir: &Path) -> PathBuf {
        item_dir.join("bin").join("mlx-serve")
    }

    fn list_devices(&self, binary: &Path, lib_dirs: &[PathBuf]) -> EngineCommand {
        EngineCommand { program: binary.to_path_buf(), args: vec!["--version".to_string()], env: library_path_env(lib_dirs).into_iter().collect() }
    }

    /// No device listing: an Apple Silicon GPU it runs on, named after the version it prints.
    fn parse_devices(&self, output: &str) -> Vec<EngineDevice> {
        parse_version(output).map(|desc| EngineDevice { name: "Metal".to_string(), desc, total_mb: None }).into_iter().collect()
    }

    fn command(&self, spec: &LaunchSpec<'_>) -> EngineCommand {
        let ctx = spec.ctx_size.to_string();
        let args = [
            "--model",
            &spec.model.to_string_lossy(),
            "--host",
            "127.0.0.1",
            "--port",
            &spec.port.to_string(),
            "--api-key-env",
            MLX_KEY_ENV,
            "--api-key-strict",
            "--ctx-size",
            &ctx,
            "--max-tokens",
            &ctx,
            "--max-concurrent",
            &spec.parallel.max(1).to_string(),
            "--log-file",
            "off",
            "--log-level",
            "warn",
            "--no-plugins",
            "--shutdown-persist-secs",
            "0",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        let mut env = vec![
            (MLX_KEY_ENV.to_string(), spec.api_key.to_string()),
            ("HOME".to_string(), spec.home.to_string_lossy().to_string()),
            // Nothing is fetched from Hugging Face: the weights are the deployed directory.
            ("HF_ENDPOINT".to_string(), "http://127.0.0.1:9".to_string()),
            ("HF_HUB_OFFLINE".to_string(), "1".to_string()),
        ];
        env.extend(library_path_env(spec.lib_dirs));
        EngineCommand { program: spec.binary.to_path_buf(), args, env }
    }
}
