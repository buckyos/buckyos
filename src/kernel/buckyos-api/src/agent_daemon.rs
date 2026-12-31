use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    AppInstanceId, ExecutorConfig, ExecutorLimits, ExecutorOp, ExecutorPrincipalBinding,
    ExecutorProfile, ExecutorRunAs, RuntimeBaseline, TokenPrincipalKind, TokenUse,
};

pub const AGENT_DAEMON_PROTOCOL_VERSION: u32 = 1;
pub const AGENT_DAEMON_MANAGE_PATH: &str = "/kapi/control-panel/executor/manage";
pub const AGENT_DAEMON_DATA_PATH: &str = "/kapi/control-panel/executor/data";
pub const AGENT_DAEMON_ROUTE_PATH: &str = "/kapi/control-panel/executor/route";
pub const AGENT_DAEMON_HEARTBEAT_MS: u64 = 5_000;
pub const AGENT_DAEMON_LEASE_MS: u64 = 15_000;
pub const AGENT_DAEMON_STREAM_TTL_MS: u64 = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentDaemonDevice {
    pub executor_id: String,
    pub name: String,
    pub owner_user_id: String,
    pub enabled: bool,
    pub expires_at_ms: Option<u64>,
    pub generation: u64,
    pub profiles: BTreeMap<String, ExecutorProfile>,
    pub limits: ExecutorLimits,
    pub created_at_ms: u64,
}

/// The kRPC error code of `executor.stream.open` for a device that was revoked, has expired or was
/// deleted, or that this App may no longer use: asking again changes nothing.
pub const AGENT_EXECUTOR_REVOKED: &str = "executor_revoked";

/// `services/control_panel/agent_executors/<executor_id>`: the Agent Daemon devices control-panel issued.
pub const AGENT_EXECUTOR_RECORDS_KEY: &str = "services/control_panel/agent_executors";

/// The value of `<AGENT_EXECUTOR_RECORDS_KEY>/<executor_id>`: the device and the digest of its credential.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentExecutorRecord {
    pub device: AgentDaemonDevice,
    pub credential_sha256: String,
}

impl AgentExecutorRecord {
    /// Not revoked, not expired.
    pub fn active(&self, now_ms: u64) -> bool {
        self.device.enabled
            && !self.credential_sha256.is_empty()
            && self.device.expires_at_ms.is_none_or(|expiry| now_ms < expiry)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentDaemonSession {
    pub subject: String,
    pub principal_kind: TokenPrincipalKind,
    pub token_use: TokenUse,
    pub app_instance_id: Option<AppInstanceId>,
    pub authorization_key: String,
    pub expires_at_ms: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentDaemonClientMessage {
    Hello {
        protocol_version: u32,
        executor_id: String,
        instance_id: String,
        resume_token: Option<String>,
    },
    Ready {
        generation: u64,
        store_id: String,
        capabilities: Value,
    },
    Heartbeat {
        generation: u64,
    },
    Goodbye {
        generation: u64,
    },
}

#[derive(Deserialize)]
#[serde(remote = "ExecutorConfig", deny_unknown_fields)]
struct ManagementConfig {
    enabled: bool,
    revision: String,
    generation: u64,
    auth_valid_until_ms: u64,
    #[serde(default)]
    allowed_devices: Vec<String>,
    #[serde(default)]
    principal_bindings: BTreeMap<String, ExecutorPrincipalBinding>,
    #[serde(default, deserialize_with = "management_profiles")]
    profiles: BTreeMap<String, ExecutorProfile>,
    #[serde(default)]
    limits: ExecutorLimits,
}

fn management_profiles<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, ExecutorProfile>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ManagementProfile {
        run_as: Option<ExecutorRunAs>,
        workdir_roots: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        principals: Vec<String>,
        #[serde(deserialize_with = "crate::read_executor_ops")]
        ops: Vec<ExecutorOp>,
        #[serde(rename = "baseline")]
        _baseline: Option<RuntimeBaseline>,
    }

    let profiles = BTreeMap::<String, ManagementProfile>::deserialize(deserializer)?;
    Ok(profiles
        .into_iter()
        .map(|(id, profile)| {
            let current = ExecutorProfile {
                run_as: profile.run_as,
                workdir_roots: profile.workdir_roots,
                env: profile.env,
                principals: profile.principals,
                ops: profile.ops,
            };
            (id, current)
        })
        .collect())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentDaemonServerMessage {
    Welcome {
        protocol_version: u32,
        executor_id: String,
        generation: u64,
        resume_token: String,
        server_time_ms: u64,
        expires_at_ms: Option<u64>,
        heartbeat_interval_ms: u64,
        lease_timeout_ms: u64,
        #[serde(deserialize_with = "ManagementConfig::deserialize")]
        config: ExecutorConfig,
    },
    Snapshot {
        generation: u64,
        server_time_ms: u64,
        expires_at_ms: Option<u64>,
        #[serde(deserialize_with = "ManagementConfig::deserialize")]
        config: ExecutorConfig,
    },
    OpenStream {
        generation: u64,
        stream_id: String,
        ticket: String,
        expires_at_ms: u64,
        profile_id: String,
        session: AgentDaemonSession,
        session_token_sha256: String,
    },
    Closing {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentDaemonOnlineTarget {
    pub executor_id: String,
    pub name: String,
    pub generation: u64,
    pub store_id: String,
    pub profiles: Vec<String>,
    pub capabilities: Value,
    pub expires_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentDaemonStreamRoute {
    pub executor_id: String,
    pub generation: u64,
    pub profile_id: String,
    pub stream_id: String,
    pub ws_url: String,
    pub ticket: String,
    pub expires_at_ms: u64,
}

impl std::fmt::Debug for AgentDaemonClientMessage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Hello { .. } => "Hello { credentials: [redacted] }",
            Self::Ready { .. } => "Ready",
            Self::Heartbeat { .. } => "Heartbeat",
            Self::Goodbye { .. } => "Goodbye",
        })
    }
}

impl std::fmt::Debug for AgentDaemonServerMessage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Welcome { .. } => "Welcome { credentials: [redacted] }",
            Self::Snapshot { .. } => "Snapshot",
            Self::OpenStream { .. } => "OpenStream { credentials: [redacted] }",
            Self::Closing { .. } => "Closing",
        })
    }
}
