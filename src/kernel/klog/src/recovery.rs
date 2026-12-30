use crate::health::KLogHealthReport;
use crate::{KNode, KNodeId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const RECOVERY_PATH: &str = "/klog/admin/recovery";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KLogRecoveryReport {
    pub cluster_id: String,
    pub bootstrap_node_id: KNodeId,
    pub health: KLogHealthReport,
    pub membership_version: Option<u64>,
    pub voter_groups: Vec<BTreeSet<KNodeId>>,
    pub required_quorums: Vec<usize>,
    pub learners: BTreeSet<KNodeId>,
    pub nodes: BTreeMap<KNodeId, KNode>,
    pub membership_stable: bool,
    pub leader_quorum_confirmed: bool,
    pub quorum_error: Option<String>,
    pub actions: Vec<KLogRecoveryAction>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryExecutor {
    Automatic,
    Supervisor,
    Administrator,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KLogRecoveryAction {
    pub code: String,
    pub executor: RecoveryExecutor,
    pub detail: String,
}

impl KLogRecoveryReport {
    pub(crate) fn diagnose(&mut self) {
        let mut add = |code: &str, executor, detail: &str| {
            self.actions.push(KLogRecoveryAction {
                code: code.into(),
                executor,
                detail: detail.into(),
            });
        };
        if !self.health.live {
            add(
                "inspect_fatal",
                RecoveryExecutor::Administrator,
                "Preserve identity and both stores; inspect storage and credentials before restart. Never clear or bootstrap the directory.",
            );
        } else if self.health.draining {
            add(
                "await_shutdown",
                RecoveryExecutor::Supervisor,
                "Wait for shutdown and restart with the same intact directory under the supervisor restart policy.",
            );
        } else if !self.nodes.contains_key(&self.health.node_id) {
            add(
                "review_membership",
                RecoveryExecutor::Administrator,
                "Local state cannot distinguish an unjoined node from a removed node. Inspect the current leader and authorized join intent before adding it.",
            );
        } else if !self.membership_stable {
            let applied = self
                .health
                .last_applied
                .map(|id| id.index)
                .zip(self.membership_version)
                .is_some_and(|(applied, member)| applied >= member);
            if self.voter_groups.len() == 2 && applied {
                add(
                    "review_joint_membership",
                    RecoveryExecutor::Administrator,
                    "An interrupted caller can leave a committed joint configuration. Inspect the current leader and review resume-membership with its current version; keep the recorded target. The original retain policy is not persisted, so CLI resume retains former voters as learners for separate cleanup.",
                );
            } else {
                add(
                    "await_membership",
                    RecoveryExecutor::Automatic,
                    "Wait for the pending membership entry to commit with all required quorums. If the caller was interrupted, a committed joint configuration requires explicit review before completion.",
                );
            }
        }
        if self.health.disk.blocked {
            add(
                "restore_disk_capacity",
                RecoveryExecutor::Administrator,
                "Restore storage availability or advance only an authorized consumer retention watermark. Disk polling automatically reopens writes after recovery.",
            );
        }
        if self.health.live && !self.health.draining && self.health.local_ready {
            if self.health.current_leader != Some(self.health.node_id) {
                add(
                    "observe_leader",
                    RecoveryExecutor::Automatic,
                    "Election and log or snapshot catch-up are automatic. Query the leader recovery endpoint for quorum and replication evidence; this local view may be stale.",
                );
            } else if !self.leader_quorum_confirmed {
                add(
                    "await_quorum",
                    RecoveryExecutor::Automatic,
                    "Retry while restoring connectivity or original members. A failed probe cannot prove permanent quorum loss; persistent failure requires administrator diagnosis, never forced bootstrap.",
                );
            } else {
                add(
                    "replicate",
                    RecoveryExecutor::Automatic,
                    "The leader confirmed quorum at this observation. Raft retries replication and snapshot transfer without membership rewrites.",
                );
            }
        }
        if self.learners.contains(&self.health.node_id) {
            add(
                "review_learner_role",
                RecoveryExecutor::Administrator,
                "Learner may be intentional or an interrupted join. Promotion requires explicit authorization and current membership version; restart does not promote it.",
            );
        }
    }
}
