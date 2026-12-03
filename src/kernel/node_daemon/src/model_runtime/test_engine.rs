//! The test engine (`src/test/model_engine_stub`): offered only where `BUCKYOS_MODEL_TEST_ENGINE` names its program.
//! It takes llama-server's command line and reads its knobs under the `BUCKYOS_ROOT` it is given.

use super::engine::*;
use std::path::{Path, PathBuf};

pub(crate) struct TestEngine {
    pub program: PathBuf,
}

#[async_trait::async_trait]
impl EngineLauncher for TestEngine {
    fn binary(&self, _item_dir: &Path) -> PathBuf {
        self.program.clone()
    }

    fn list_devices(&self, binary: &Path, _lib_dirs: &[PathBuf]) -> EngineCommand {
        EngineCommand { program: binary.to_path_buf(), args: vec!["--list-devices".to_string()], env: Vec::new() }
    }

    fn parse_devices(&self, output: &str) -> Vec<EngineDevice> {
        parse_llama_devices(output)
    }

    fn command(&self, spec: &LaunchSpec<'_>) -> EngineCommand {
        EngineCommand {
            program: spec.binary.to_path_buf(),
            args: llama_server_args(spec),
            env: vec![("BUCKYOS_ROOT".to_string(), spec.root.to_string_lossy().to_string())],
        }
    }
}
