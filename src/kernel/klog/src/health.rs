use crate::auth::{KLogAccess, KLogAuth, KLogReplayStats, send_request};
use crate::{KLogId, KNodeId, KRaftRef};
use openraft::ServerState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const HEALTH_PATH: &str = "/klog/admin/health";
pub const READY_PATH: &str = "/klog/admin/ready";
const PROBE_TIMEOUT: Duration = Duration::from_millis(800);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KLogHealthReport {
    pub disk: crate::capacity::KLogDiskReport,
    pub maintenance: crate::capacity::KLogMaintenanceReport,
    pub write_ready: bool,
    pub node_id: KNodeId,
    pub live: bool,
    pub draining: bool,
    pub local_ready: bool,
    pub ready: Option<bool>,
    pub reason: Option<String>,
    pub raft_error: Option<String>,
    pub server_state: String,
    pub current_term: u64,
    pub current_leader: Option<KNodeId>,
    pub last_log_index: Option<u64>,
    pub last_applied: Option<KLogId>,
    pub snapshot: Option<KLogId>,
    pub purged: Option<KLogId>,
    pub membership_log_id: Option<KLogId>,
    pub members: BTreeSet<KNodeId>,
    pub replication: Option<BTreeMap<KNodeId, Option<u64>>>,
    pub millis_since_quorum_ack: Option<u64>,
    pub auth_cache: BTreeMap<KLogAccess, KLogReplayStats>,
}

pub struct KLogHealth {
    maintenance: Arc<crate::capacity::KLogMaintenanceMonitor>,
    disk: Arc<crate::capacity::KLogDiskGuard>,
    raft: KRaftRef,
    auth: Arc<KLogAuth>,
    client: reqwest::Client,
    draining: AtomicBool,
}

impl KLogHealth {
    pub fn new(raft: KRaftRef, auth: Arc<KLogAuth>) -> Arc<Self> {
        Self::new_with_disk(raft, auth, crate::capacity::KLogDiskGuard::disabled())
    }

    pub fn maintenance(&self) -> Arc<crate::capacity::KLogMaintenanceMonitor> {
        self.maintenance.clone()
    }

    pub fn disk(&self) -> Arc<crate::capacity::KLogDiskGuard> {
        self.disk.clone()
    }

    pub fn new_with_disk(
        raft: KRaftRef,
        auth: Arc<KLogAuth>,
        disk: Arc<crate::capacity::KLogDiskGuard>,
    ) -> Arc<Self> {
        Arc::new(Self {
            maintenance: Arc::new(Default::default()),
            disk,
            raft,
            auth,
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(PROBE_TIMEOUT)
                .build()
                .expect("build klog health client"),
            draining: AtomicBool::new(false),
        })
    }

    pub fn start_draining(&self) {
        self.draining.store(true, Ordering::Release);
    }

    pub fn local_unavailable(&self) -> Option<String> {
        let metrics = self.raft.metrics().borrow().clone();
        Self::unavailable(&metrics, self.draining.load(Ordering::Acquire))
    }

    fn unavailable(
        metrics: &openraft::RaftMetrics<KNodeId, crate::KNode>,
        draining: bool,
    ) -> Option<String> {
        if draining {
            return Some("draining".into());
        }
        if let Err(error) = &metrics.running_state {
            return Some(format!("raft_fatal: {error}"));
        }
        if metrics.state == ServerState::Shutdown {
            return Some("raft_stopped".into());
        }
        let membership = &metrics.membership_config;
        if membership.log_id().is_none() || membership.membership().get_node(&metrics.id).is_none()
        {
            return Some("not_joined".into());
        }
        if metrics.last_applied < *membership.log_id() {
            return Some("membership_not_applied".into());
        }
        None
    }

    pub fn report(&self) -> KLogHealthReport {
        let metrics = self.raft.metrics().borrow().clone();
        let cache = self.auth.replay_stats();
        let draining = self.draining.load(Ordering::Acquire);
        let reason =
            Self::unavailable(&metrics, draining).or_else(|| cache.as_ref().err().cloned());
        let disk = self.disk.report();
        KLogHealthReport {
            maintenance: self.maintenance.report(),
            write_ready: reason.is_none() && !disk.blocked,
            disk,
            node_id: metrics.id,
            live: metrics.running_state.is_ok() && metrics.state != ServerState::Shutdown,
            draining,
            local_ready: reason.is_none(),
            ready: None,
            reason,
            raft_error: metrics
                .running_state
                .as_ref()
                .err()
                .map(ToString::to_string),
            server_state: format!("{:?}", metrics.state),
            current_term: metrics.current_term,
            current_leader: metrics.current_leader,
            last_log_index: metrics.last_log_index,
            last_applied: metrics.last_applied,
            snapshot: metrics.snapshot,
            purged: metrics.purged,
            membership_log_id: *metrics.membership_config.log_id(),
            members: metrics
                .membership_config
                .nodes()
                .map(|(id, _)| *id)
                .collect(),
            replication: metrics.replication.map(|items| {
                items
                    .into_iter()
                    .map(|(id, log)| (id, log.map(|log| log.index)))
                    .collect()
            }),
            millis_since_quorum_ack: metrics.millis_since_quorum_ack,
            auth_cache: cache.unwrap_or_default(),
        }
    }

    pub async fn readiness(&self, leader_only: bool) -> KLogHealthReport {
        let before = self.report();
        let result = if before.local_ready {
            tokio::time::timeout(PROBE_TIMEOUT, self.confirm_quorum(&before, leader_only))
                .await
                .unwrap_or_else(|_| Err("quorum_probe_timeout".into()))
        } else {
            Err(before
                .reason
                .clone()
                .unwrap_or_else(|| "local_unavailable".into()))
        };
        let mut after = self.report();
        after.ready = Some(false);
        if !after.local_ready {
            return after;
        }
        if after.current_term != before.current_term
            || after.current_leader != before.current_leader
            || after.membership_log_id != before.membership_log_id
        {
            after.reason = Some("cluster_changed_during_probe".into());
        } else if let Err(reason) = result {
            after.reason = Some(reason);
        } else if !after.write_ready {
            after.reason = after.disk.reason.clone();
        } else {
            after.ready = Some(true);
        }
        after
    }

    async fn confirm_quorum(
        &self,
        before: &KLogHealthReport,
        leader_only: bool,
    ) -> Result<(), String> {
        if before.current_leader == Some(before.node_id) && before.server_state == "Leader" {
            self.raft
                .ensure_linearizable()
                .await
                .map_err(|error| format!("quorum_unavailable: {error}"))?;
            return Ok(());
        }
        if leader_only {
            return Err("not_leader".into());
        }
        let leader_id = before.current_leader.ok_or("leader_unknown")?;
        let leader = self
            .raft
            .metrics()
            .borrow()
            .membership_config
            .membership()
            .get_node(&leader_id)
            .cloned()
            .ok_or("leader_address_unknown")?;
        let response = send_request(
            self.client.get(format!(
                "http://{}:{}{}?leader_only=true",
                leader.addr, leader.admin_port, READY_PATH
            )),
            Some(&self.auth.signer()),
            Some(leader_id),
        )
        .await
        .map_err(|error| format!("leader_probe_failed: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("leader_not_ready: {}", response.status()));
        }
        let report: KLogHealthReport = response
            .json()
            .await
            .map_err(|error| format!("invalid_leader_health: {error}"))?;
        if report.node_id != leader_id
            || report.current_leader != Some(leader_id)
            || report.server_state != "Leader"
            || report.ready != Some(true)
            || report.current_term != before.current_term
            || report.membership_log_id != before.membership_log_id
            || !report.members.contains(&before.node_id)
        {
            return Err("leader_or_membership_changed".into());
        }
        Ok(())
    }
}
