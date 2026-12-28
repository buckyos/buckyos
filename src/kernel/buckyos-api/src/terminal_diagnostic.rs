use serde::{Deserialize, Serialize};

use crate::ExecutorErrorCode;

pub const DISPATCH: &str = "terminal.diagnostic";
pub const CLAIM: &str = "executor.diagnostic.claim";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticTask {
    pub executor_id: String,
    pub generation: u64,
    pub store_id: String,
    pub profile_id: String,
    pub revision: String,
    pub action: DiagnosticAction,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DiagnosticAction {
    Exec {
        id: String,
        command: String,
        cwd: String,
    },
    Query {
        ids: Vec<String>,
    },
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticState {
    Running,
    Completed,
    Failed,
    Unknown,
    Expired,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticResult {
    pub id: String,
    pub state: DiagnosticState,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub truncated: bool,
}

pub type DiagnosticReply = Result<Vec<DiagnosticResult>, ExecutorErrorCode>;
