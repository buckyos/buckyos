//! libOpenDAN — advance a Session as an Agent, outside the OpenDAN process.
//!
//! See `design/opendan/Agent Session SDK 实现计划.md`. The **protocol** is the
//! session directory layout, the commit order, the lock semantics, the input
//! message format and xllm's run directory; everything else here (Agent State
//! client, runtime, runner) is the Rust reference implementation.
//!
//! - [`session`]: the self-contained, location independent session directory
//!   (`.opendan_agent_session/`), created with [`api::create_session`].
//! - [`lock`]: long-held exclusive file locks (`lease.json`, run `.lock`).
//! - [`state`]: Agent State through [`state::AgentStateClient`] (registry,
//!   active session view, perception, cognition facade, artifact list).
//! - [`channel`]: kmsg inputs + kevent wake-ups.
//! - [`bridge`]: msg-center / task state → Session Input Bus records.
//! - [`runtime`]: execution environments for `exec` (native, Node Executor).
//! - [`runner`]: drives a session to its end condition.
//! - [`goal`]: Goals and their Goal Sessions (derivation, run
//!   opportunities, budgets); the Goal object is in [`state::GoalStore`].
//! - [`xagent_cli`]: the `xagent` command line.

pub mod agent_root;
mod agent_tools;
pub mod api;
pub mod baseline;
pub mod bridge;
pub mod channel;
pub mod deliveries;
pub mod error;
pub mod fault;
pub mod fsutil;
pub mod goal;
pub mod goal_check;
pub mod goal_jobs;
pub mod goal_stats;
pub mod group_trigger;
pub mod goal_time;
pub mod host;
pub mod ids;
pub mod lock;
pub mod macros;
pub mod memory;
pub mod msg_parser;
pub mod notify;
pub mod protocol;
pub mod runner;
pub mod runtime;
pub mod session;
pub mod session_context;
pub mod share;
pub mod skills;
pub mod sync;
pub mod state;
pub mod template;
pub mod todos;
pub mod transfer;
pub mod work_card;
pub mod xagent_cli;

pub use api::{
    create_session, post_input, read_session, InputChannel,
    SessionSpec, SessionView,
};
pub use error::{OpenDanError, RecoveryBlocked, Result};
pub use session::{Session, SessionDir};
pub use state::{AgentStateClient, FsAgentStateClient};
pub use template::SessionTemplate;

/// `fs::canonicalize`, with a Windows drive path in its plain form (`C:\a`,
/// not `\\?\C:\a`): a session opened by its registered location then has the
/// path it has when opened by its directory.
pub fn canonical_path(path: impl AsRef<std::path::Path>) -> std::io::Result<std::path::PathBuf> {
    let path = std::fs::canonicalize(path)?;
    #[cfg(windows)]
    if let Some(plain) = path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).filter(|p| p.as_bytes().get(1) == Some(&b':')) {
        return Ok(std::path::PathBuf::from(plain));
    }
    Ok(path)
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
