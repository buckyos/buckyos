//! What happens to an installed App after its install task: whether the nodes deployed and run it (I6), the version an
//! upgrade replaced (I9, I11), what uninstall removes on each node (M4), the state of its DID document (M5), and the
//! packages an administrator put on the Zone's shelf (L2). See design/pikg/types.md and the App Service PRD §9–§10.

use crate::{
    AppDataDisposition, AppId, AppInstanceId, AppScheduledInstanceStatus, AppType, DeploymentError,
    DeploymentHealth, DeploymentIdentity, DocumentStatus, InstallRecord, ServiceInstanceReportInfo,
    ServiceInstanceState, StaticWebDeploymentEvidence,
};
use name_lib::DID;
use ndn_lib::ObjId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// I6: configuration published / deployed / healthy, per DeploymentIdentity
// ---------------------------------------------------------------------------

/// One user-facing state of a deployment (App Service PRD §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppDeploymentState {
    /// The desired state is committed; no node has reported this deployment yet.
    ConfigPublished,
    /// A node reported this deployment; it is not running healthy yet.
    Deployed,
    /// Fresh healthy evidence of this deployment.
    Running,
    /// Deployed and not supposed to run (auto start off, or stopped).
    Stopped,
    /// The node could not prepare this version (image, package).
    DeployFailed,
    /// Deployed, but the instance did not start or exited.
    StartFailed,
    /// No fresh report: the node is offline, timed out, or its report expired.
    Unknown,
}

/// What a node's last report says about the desired deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppNodeReportState {
    None,
    Stale,
    OtherDeployment,
    Current,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppDeploymentNodeStatus {
    pub node_id: String,
    /// The node's NodeConfig carries this App instance.
    pub scheduled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_state: Option<ServiceInstanceState>,
    /// The NodeConfig entry carries the desired deployment (not an older one).
    pub config_current: bool,
    pub report: AppNodeReportState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_state: Option<ServiceInstanceState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<DeploymentHealth>,
    pub deployed: bool,
    pub healthy: bool,
    pub state: AppDeploymentState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<DeploymentError>,
}

/// `apps.status` → `deployment`: the three facts the install task cannot tell (it completes once the scheduler has
/// published the NodeConfig), aggregated over the node reports that match the desired deployment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppDeploymentStatus {
    pub identity: DeploymentIdentity,
    pub state: AppDeploymentState,
    /// Every node the App is placed on carries this deployment in its NodeConfig (static web: the spec is committed).
    pub config_published: bool,
    /// Every placed node reported this deployment prepared.
    pub deployed: bool,
    /// Enough fresh healthy evidence of this deployment.
    pub healthy: bool,
    /// The App is supposed to run (enabled, not stopped).
    pub should_run: bool,
    pub expected_instance_count: u32,
    pub ready_instance_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<AppDeploymentNodeStatus>,
}

/// The facts [`aggregate_deployment`] reads.
pub struct AppDeploymentInputs<'a> {
    pub desired: &'a DeploymentIdentity,
    pub app_type: AppType,
    pub should_run: bool,
    pub expected_instance_count: u32,
    pub scheduled: &'a [AppScheduledInstanceStatus],
    pub reports: &'a [ServiceInstanceReportInfo],
    pub static_evidence: &'a [StaticWebDeploymentEvidence],
    pub now: u64,
}

fn fresh(observed_at: u64, expires_at: u64, now: u64) -> bool {
    observed_at <= now && expires_at > now
}

fn runtime_node(
    node_id: &str,
    scheduled: Option<&AppScheduledInstanceStatus>,
    report: Option<&ServiceInstanceReportInfo>,
    inputs: &AppDeploymentInputs<'_>,
) -> AppDeploymentNodeStatus {
    let config_current = scheduled.is_some_and(|entry| entry.deployment == *inputs.desired);
    let report_state = match report {
        None => AppNodeReportState::None,
        Some(report) if !fresh(report.observed_at, report.expires_at, inputs.now) => {
            AppNodeReportState::Stale
        }
        Some(report) if report.deployment.as_ref() != Some(inputs.desired) => {
            AppNodeReportState::OtherDeployment
        }
        Some(_) => AppNodeReportState::Current,
    };
    let should_run = inputs.should_run
        && scheduled.is_none_or(|entry| entry.target_state == ServiceInstanceState::Started);
    let current = report.filter(|_| report_state == AppNodeReportState::Current);
    let deploy_failed = current
        .and_then(|report| report.deployment_error.as_ref())
        .is_some_and(|error| error.code == "deploy_failed" || error.code == "not_supported");
    let deployed = current.is_some_and(|report| {
        !deploy_failed
            && !matches!(
                report.state,
                ServiceInstanceState::NotExist | ServiceInstanceState::Deploying
            )
    });
    let healthy = current.is_some_and(|report| {
        report.state == ServiceInstanceState::Started && report.health == DeploymentHealth::Healthy
    });
    let state = match (report_state, current) {
        (AppNodeReportState::Stale, _) => AppDeploymentState::Unknown,
        (AppNodeReportState::None | AppNodeReportState::OtherDeployment, _) => {
            if should_run || !config_current {
                AppDeploymentState::ConfigPublished
            } else {
                AppDeploymentState::Stopped
            }
        }
        (AppNodeReportState::Current, Some(report)) => {
            if deploy_failed {
                AppDeploymentState::DeployFailed
            } else if healthy {
                AppDeploymentState::Running
            } else {
                match report.state {
                    ServiceInstanceState::Started => AppDeploymentState::Deployed,
                    ServiceInstanceState::Deploying => AppDeploymentState::ConfigPublished,
                    ServiceInstanceState::NotExist if should_run => {
                        AppDeploymentState::ConfigPublished
                    }
                    ServiceInstanceState::Exited
                        if should_run
                            && (report.deployment_error.is_some()
                                || report.health == DeploymentHealth::Unhealthy) =>
                    {
                        AppDeploymentState::StartFailed
                    }
                    _ if should_run => AppDeploymentState::Deployed,
                    _ => AppDeploymentState::Stopped,
                }
            }
        }
        (AppNodeReportState::Current, None) => AppDeploymentState::Unknown,
    };
    AppDeploymentNodeStatus {
        node_id: node_id.to_string(),
        scheduled: scheduled.is_some(),
        target_state: scheduled.map(|entry| entry.target_state.clone()),
        config_current,
        report: report_state,
        instance_state: report.map(|report| report.state.clone()),
        health: report.map(|report| report.health.clone()),
        deployed,
        healthy,
        state,
        observed_at: report.map(|report| report.observed_at),
        expires_at: report.map(|report| report.expires_at),
        error: report.and_then(|report| report.deployment_error.clone()),
    }
}

fn static_web_node(
    evidence: &StaticWebDeploymentEvidence,
    inputs: &AppDeploymentInputs<'_>,
) -> AppDeploymentNodeStatus {
    let report = if !fresh(evidence.observed_at, evidence.expires_at, inputs.now) {
        AppNodeReportState::Stale
    } else if evidence.deployment != *inputs.desired {
        AppNodeReportState::OtherDeployment
    } else {
        AppNodeReportState::Current
    };
    let current = report == AppNodeReportState::Current;
    let deployed = current && evidence.deployment_error.is_none() && evidence.materialized_at > 0;
    let healthy = deployed
        && !evidence.gateway_config_generation.is_empty()
        && evidence.gateway_ready_at >= evidence.materialized_at;
    let state = match report {
        AppNodeReportState::Stale | AppNodeReportState::None => AppDeploymentState::Unknown,
        AppNodeReportState::OtherDeployment => AppDeploymentState::ConfigPublished,
        AppNodeReportState::Current if evidence.deployment_error.is_some() => {
            AppDeploymentState::DeployFailed
        }
        AppNodeReportState::Current if !inputs.should_run => AppDeploymentState::Stopped,
        AppNodeReportState::Current if healthy => AppDeploymentState::Running,
        AppNodeReportState::Current if deployed => AppDeploymentState::Deployed,
        AppNodeReportState::Current => AppDeploymentState::ConfigPublished,
    };
    AppDeploymentNodeStatus {
        node_id: evidence.node_id.clone(),
        scheduled: false,
        target_state: None,
        config_current: true,
        report,
        instance_state: None,
        health: None,
        deployed,
        healthy,
        state,
        observed_at: Some(evidence.observed_at),
        expires_at: Some(evidence.expires_at),
        error: evidence.deployment_error.clone(),
    }
}

/// The deployment's state from what the nodes reported. Evidence of an older deployment never counts for the new one.
pub fn aggregate_deployment(inputs: &AppDeploymentInputs<'_>) -> AppDeploymentStatus {
    let static_web = inputs.app_type == AppType::Web;
    let nodes: Vec<AppDeploymentNodeStatus> = if static_web {
        let mut nodes: Vec<_> = inputs
            .static_evidence
            .iter()
            .map(|evidence| static_web_node(evidence, inputs))
            .collect();
        // Evidence is never removed: a node that no longer reports only counts when none does.
        if nodes.iter().any(|node| node.report != AppNodeReportState::Stale) {
            nodes.retain(|node| node.report != AppNodeReportState::Stale);
        }
        nodes
    } else {
        let mut node_ids: BTreeMap<&str, ()> = BTreeMap::new();
        for entry in inputs.scheduled {
            node_ids.insert(entry.node_id.as_str(), ());
        }
        for report in inputs.reports {
            node_ids.insert(report.node_id.as_str(), ());
        }
        node_ids
            .keys()
            .map(|node_id| {
                runtime_node(
                    node_id,
                    inputs.scheduled.iter().find(|entry| entry.node_id == *node_id),
                    inputs.reports.iter().find(|report| report.node_id == *node_id),
                    inputs,
                )
            })
            .filter(|node| node.scheduled || node.report == AppNodeReportState::Current)
            .collect()
    };
    let ready_instance_count = nodes.iter().filter(|node| node.healthy).count() as u32;
    let placed: Vec<&AppDeploymentNodeStatus> = if static_web {
        nodes.iter().collect()
    } else {
        nodes.iter().filter(|node| node.scheduled).collect()
    };
    let config_published = if static_web {
        true
    } else {
        (!placed.is_empty() || !inputs.should_run) && placed.iter().all(|node| node.config_current)
    };
    let deployed = !placed.is_empty() && placed.iter().all(|node| node.deployed);
    let healthy = inputs.should_run && ready_instance_count >= inputs.expected_instance_count.max(1);
    let any = |state: AppDeploymentState| placed.iter().any(|node| node.state == state);
    let state = if healthy {
        AppDeploymentState::Running
    } else if !inputs.should_run
        && placed.iter().all(|node| {
            matches!(
                node.state,
                AppDeploymentState::Stopped | AppDeploymentState::ConfigPublished
            )
        })
    {
        AppDeploymentState::Stopped
    } else if any(AppDeploymentState::DeployFailed) {
        AppDeploymentState::DeployFailed
    } else if any(AppDeploymentState::StartFailed) {
        AppDeploymentState::StartFailed
    } else if any(AppDeploymentState::Unknown) {
        AppDeploymentState::Unknown
    } else if deployed {
        AppDeploymentState::Deployed
    } else {
        AppDeploymentState::ConfigPublished
    };
    AppDeploymentStatus {
        identity: inputs.desired.clone(),
        state,
        config_published,
        deployed,
        healthy,
        should_run: inputs.should_run,
        expected_instance_count: inputs.expected_instance_count,
        ready_instance_count,
        nodes,
    }
}

// ---------------------------------------------------------------------------
// I9 / I11: the version an upgrade replaced, and what an upgrade interrupts
// ---------------------------------------------------------------------------

/// `apps.status` → `previous_version`: what “back to the previous version” (`apps.rollback`) would install.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppPreviousVersion {
    pub version: String,
    pub app_doc_object_id: ObjId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pikg_digest: Option<String>,
    /// The PIKG of that version is still kept, so it can be installed again.
    pub rollback_available: bool,
}

impl AppPreviousVersion {
    pub fn of(record: &InstallRecord) -> Option<Self> {
        record.previous.as_ref().map(|previous| Self {
            version: previous.app.version.clone(),
            app_doc_object_id: previous.app.object_id.clone(),
            pikg_digest: previous.pikg_digest.clone(),
            rollback_available: previous.pikg_obj_id.is_some(),
        })
    }
}

/// An upgrade of a running app service or Agent runtime stops the old instance before the new one starts (the node
/// prepares the new image or package first, then replaces the container). A static web App switches its directory.
pub fn upgrade_interrupts_service(app_type: AppType, running: bool) -> bool {
    running && matches!(app_type, AppType::AppService | AppType::Agent | AppType::Model)
}

// ---------------------------------------------------------------------------
// M4: uninstall on the nodes that ran the App
// ---------------------------------------------------------------------------

/// What an uninstall asks every node that ran the App to remove. Written by the uninstall task at
/// [`app_removal_request_key`]; the scheduler copies it into the instance's NodeConfig entry when it removes the
/// instance, and node_daemon carries it out once per `task_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppRemovalRequest {
    pub task_id: String,
    pub data_disposition: AppDataDisposition,
    pub requested_at: u64,
}

pub fn app_removal_request_key(owner_user_id: &str, app_id: &AppId) -> String {
    format!("users/{owner_user_id}/apps/{app_id}/removal")
}

/// One node's answer to an [`AppRemovalRequest`]. Paths are relative to that node's `BUCKYOS_ROOT` unless absolute
/// (the per-user temporary directory).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppNodeRemovalReport {
    pub app_instance_id: AppInstanceId,
    pub node_id: String,
    pub task_id: String,
    pub data_disposition: AppDataDisposition,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_paths: Vec<String>,
    /// Kept on purpose: data under `retain`, and mounts the administrator chose at install time (user files).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_volumes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_packages: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_images: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    pub completed_at: u64,
}

pub fn app_removal_report_key(app_instance_id: &AppInstanceId, node_id: &str) -> String {
    format!("services/{app_instance_id}/removal/{node_id}")
}

/// Where an App keeps its own data on a node, relative to `BUCKYOS_ROOT`: what `data_disposition: delete` removes.
pub fn app_owned_data_paths(owner_user_id: &str, app_id: &str, app_type: AppType) -> Vec<String> {
    let data = if app_type == AppType::Agent {
        format!("data/home/{owner_user_id}/agents/{app_id}")
    } else {
        format!("data/home/{owner_user_id}/.local/share/{app_id}")
    };
    let mut paths = vec![data, format!("data/cache/{owner_user_id}/{app_id}")];
    for part in [crate::RdbPartition::UserData, crate::RdbPartition::Cache] {
        paths.extend(crate::app_rdb_directory(owner_user_id, app_id, part));
    }
    paths
}

/// The per-instance Docker volume (`/opt/buckyos/instance` in a worker container).
pub fn app_instance_volume_name(app_instance_id: &AppInstanceId) -> String {
    format!("buckyos-instance-{}", app_instance_id.runtime_key())
}

// ---------------------------------------------------------------------------
// M5: the installed App's DID document, re-checked periodically
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppDocState {
    Active,
    Revoked,
    #[default]
    Unknown,
}

impl AppDocState {
    /// Revoked and tombstoned documents are `revoked`; a document never published (local developer installs),
    /// expired, migrated or unreachable is `unknown`.
    pub fn of(status: DocumentStatus) -> Self {
        match status {
            DocumentStatus::Active => AppDocState::Active,
            DocumentStatus::Revoked | DocumentStatus::Tombstoned => AppDocState::Revoked,
            _ => AppDocState::Unknown,
        }
    }
}

/// Stored at [`app_doc_state_key`] by control-panel's periodic check. Nothing stops an App because of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppDocStateRecord {
    pub state: AppDocState,
    pub document_status: DocumentStatus,
    pub app_doc_object_id: ObjId,
    pub checked_at: u64,
    /// When the state last changed.
    pub since: u64,
}

pub fn app_doc_state_key(owner_user_id: &str, app_id: &AppId) -> String {
    format!("users/{owner_user_id}/apps/{app_id}/doc_state")
}

/// The record's state for the installed document; a record about another document (the App was upgraded since) or
/// no record is `unknown`.
pub fn app_doc_state_for(record: Option<&AppDocStateRecord>, installed: &ObjId) -> AppDocState {
    record
        .filter(|record| record.app_doc_object_id == *installed)
        .map(|record| record.state)
        .unwrap_or(AppDocState::Unknown)
}

// ---------------------------------------------------------------------------
// L2: the administrator's own shelf
// ---------------------------------------------------------------------------

/// Keys a shelf entry keeps on the Repo record's meta (besides `name`, `version`, `app_type`, `app_doc_id`).
pub const SHELF_META_APP_ID: &str = "app_id";
pub const SHELF_META_SHOW_NAME: &str = "show_name";
pub const SHELF_META_PIKG_DIGEST: &str = "pikg_digest";
pub const SHELF_META_SIGNER: &str = "signer_did";
/// The risk level assessed when it was published: what an Agent taking it off the shelf is measured by (rule A).
pub const SHELF_META_RISK_LEVEL: &str = "risk_level";
pub const SHELF_SHARE_DURATIONS: [i64; 3] = [86_400, 604_800, 2_592_000];

/// One package on the shelf (`apps.shelf.list`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppShelfEntry {
    pub app_id: String,
    pub name: String,
    pub version: String,
    pub app_type: String,
    pub size: u64,
    pub published_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_by: Option<String>,
    pub app_doc_object_id: String,
    pub content_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pikg_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_did: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<crate::pikg_trust::PikgRiskLevel>,
    /// The App DID published by this Zone names this entry's AppDoc: the version other Zones see.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub did_current: bool,
}

/// Why `apps.shelf.publish` put a package on the shelf without publishing its App DID.
pub mod app_did_not_published {
    /// The App DID is not a direct child name of this Zone's DID: this Zone has no say over it.
    pub const NOT_IN_ZONE: &str = "not_in_zone";
    /// The AppDoc's `owner` is not the App DID's parent (this Zone's DID); other Zones would refuse it.
    pub const OWNER_MISMATCH: &str = "owner_mismatch";
    /// The App DID names a newer version (its document version is later); the DID keeps it.
    pub const OLDER_THAN_PUBLISHED: &str = "older_than_published";
    /// The App DID names another AppDoc with the same document version; the DID keeps it.
    pub const CONFLICTS_WITH_PUBLISHED: &str = "conflicts_with_published";
    /// The version derived from `exp` lies more than a year before `last_update_time`: the package was not built by
    /// `buckyos pikg build`, and its version cannot be ordered. Rebuild it with `pikg build`.
    pub const EXP_NOT_STANDARD: &str = "exp_not_standard";
    /// This Control Panel has no OOD device key to sign the document with.
    pub const SIGNER_UNAVAILABLE: &str = "signer_unavailable";
    /// Reading or writing the Zone's resolver registration failed (`detail` says how); publishing again retries.
    pub const WRITE_FAILED: &str = "write_failed";
}

/// The App DID part of `apps.shelf.publish`: whether other Zones can now resolve the App DID to this AppDoc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppDidPublication {
    pub app_did: DID,
    pub published: bool,
    /// One of [`app_did_not_published`] when `published` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The document version of this AppDoc (`exp` minus the five-year document lifetime).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_version: Option<u64>,
    /// The document version the App DID names now, when it names another AppDoc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_version: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TaskId;

    fn identity(generation: u64) -> DeploymentIdentity {
        DeploymentIdentity {
            app_instance_id: AppInstanceId::new(AppId::parse("demo.buckyos.bns.did").unwrap(), "alice")
                .unwrap(),
            task_id: TaskId::from(format!("task-{generation}")),
            app_doc_object_id: ObjId::new_by_raw("appdoc".to_string(), vec![generation as u8; 32]),
            spec_generation: generation,
            pikg_digest: None,
        }
    }

    fn scheduled(node: &str, deployment: DeploymentIdentity) -> AppScheduledInstanceStatus {
        AppScheduledInstanceStatus {
            node_id: node.to_string(),
            target_state: ServiceInstanceState::Started,
            deployment,
        }
    }

    fn report(
        node: &str,
        deployment: DeploymentIdentity,
        state: ServiceInstanceState,
        health: DeploymentHealth,
        error: Option<&str>,
        now: u64,
    ) -> ServiceInstanceReportInfo {
        ServiceInstanceReportInfo {
            node_id: node.to_string(),
            node_did: name_lib::DID::from_str("did:web:ood1.alice.example").unwrap(),
            state,
            service_ports: Default::default(),
            last_update_time: now,
            start_time: 0,
            pid: 0,
            deployment: Some(deployment),
            instance_epoch: "e".to_string(),
            node_session_id: "s".to_string(),
            observed_at: now - 5,
            expires_at: now + 85,
            health,
            deployment_error: error.map(|code| DeploymentError {
                code: code.to_string(),
                message: code.to_string(),
                detail: None,
            }),
        }
    }

    fn aggregate(
        should_run: bool,
        scheduled: &[AppScheduledInstanceStatus],
        reports: &[ServiceInstanceReportInfo],
        now: u64,
    ) -> AppDeploymentStatus {
        aggregate_deployment(&AppDeploymentInputs {
            desired: &identity(2),
            app_type: AppType::AppService,
            should_run,
            expected_instance_count: 1,
            scheduled,
            reports,
            static_evidence: &[],
            now,
        })
    }

    #[test]
    fn evidence_of_the_old_deployment_never_counts_for_the_new_one() {
        let now = 1_000;
        let old = report(
            "ood1",
            identity(1),
            ServiceInstanceState::Started,
            DeploymentHealth::Healthy,
            None,
            now,
        );
        let status = aggregate(true, &[scheduled("ood1", identity(2))], &[old], now);
        assert_eq!(status.state, AppDeploymentState::ConfigPublished);
        assert!(status.config_published && !status.deployed && !status.healthy);
        assert_eq!(status.nodes[0].report, AppNodeReportState::OtherDeployment);

        let status = aggregate(true, &[scheduled("ood1", identity(1))], &[], now);
        assert!(!status.config_published, "the node config still carries the old deployment");
    }

    #[test]
    fn running_deployed_and_failed_states_follow_the_matching_report() {
        let now = 1_000;
        let placed = [scheduled("ood1", identity(2))];
        let healthy = report(
            "ood1",
            identity(2),
            ServiceInstanceState::Started,
            DeploymentHealth::Healthy,
            None,
            now,
        );
        let status = aggregate(true, &placed, &[healthy.clone()], now);
        assert_eq!(status.state, AppDeploymentState::Running);
        assert!(status.config_published && status.deployed && status.healthy);
        assert_eq!(status.ready_instance_count, 1);

        let starting = report(
            "ood1",
            identity(2),
            ServiceInstanceState::Started,
            DeploymentHealth::Unknown,
            None,
            now,
        );
        assert_eq!(aggregate(true, &placed, &[starting], now).state, AppDeploymentState::Deployed);

        let start_failed = report(
            "ood1",
            identity(2),
            ServiceInstanceState::Exited,
            DeploymentHealth::Unhealthy,
            Some("start_failed"),
            now,
        );
        let status = aggregate(true, &placed, &[start_failed], now);
        assert_eq!(status.state, AppDeploymentState::StartFailed);
        assert!(status.deployed && !status.healthy);

        let deploy_failed = report(
            "ood1",
            identity(2),
            ServiceInstanceState::Exited,
            DeploymentHealth::Unhealthy,
            Some("deploy_failed"),
            now,
        );
        let status = aggregate(true, &placed, &[deploy_failed], now);
        assert_eq!(status.state, AppDeploymentState::DeployFailed);
        assert!(!status.deployed);

        let mut expired = healthy;
        expired.expires_at = now;
        assert_eq!(aggregate(true, &placed, &[expired], now).state, AppDeploymentState::Unknown);
    }

    #[test]
    fn a_stopped_app_is_stopped_not_unhealthy() {
        let now = 1_000;
        let mut placed = scheduled("ood1", identity(2));
        placed.target_state = ServiceInstanceState::Stopped;
        let stopped = report(
            "ood1",
            identity(2),
            ServiceInstanceState::Stopped,
            DeploymentHealth::Unknown,
            None,
            now,
        );
        let status = aggregate(false, &[placed.clone()], &[stopped], now);
        assert_eq!(status.state, AppDeploymentState::Stopped);
        assert!(status.deployed && !status.healthy);
        assert_eq!(aggregate(false, &[placed], &[], now).state, AppDeploymentState::Stopped);
    }

    #[test]
    fn static_web_needs_gateway_ready_evidence_of_this_deployment() {
        let now = 1_000;
        let evidence = |deployment: DeploymentIdentity, gateway_ready_at: u64| StaticWebDeploymentEvidence {
            deployment,
            node_id: "ood1".to_string(),
            content_id: "chunk".to_string(),
            gateway_config_generation: "g1".to_string(),
            materialized_at: 900,
            gateway_ready_at,
            observed_at: now - 1,
            expires_at: now + 60,
            deployment_error: None,
        };
        let inputs = |items: &[StaticWebDeploymentEvidence]| {
            aggregate_deployment(&AppDeploymentInputs {
                desired: &identity(2),
                app_type: AppType::Web,
                should_run: true,
                expected_instance_count: 1,
                scheduled: &[],
                reports: &[],
                static_evidence: items,
                now,
            })
        };
        assert_eq!(inputs(&[]).state, AppDeploymentState::ConfigPublished);
        assert_eq!(inputs(&[evidence(identity(1), 950)]).state, AppDeploymentState::ConfigPublished);
        assert_eq!(inputs(&[evidence(identity(2), 0)]).state, AppDeploymentState::Deployed);
        let running = inputs(&[evidence(identity(2), 950)]);
        assert_eq!(running.state, AppDeploymentState::Running);
        assert!(running.config_published && running.deployed && running.healthy);

        let mut gone = evidence(identity(1), 950);
        gone.node_id = "node".to_string();
        gone.expires_at = now;
        assert_eq!(inputs(&[gone.clone()]).state, AppDeploymentState::Unknown);
        let running = inputs(&[gone, evidence(identity(2), 950)]);
        assert!(running.deployed && running.nodes.len() == 1);
    }

    #[test]
    fn doc_state_is_about_the_installed_document() {
        assert_eq!(AppDocState::of(DocumentStatus::Tombstoned), AppDocState::Revoked);
        assert_eq!(AppDocState::of(DocumentStatus::Missing), AppDocState::Unknown);
        let installed = identity(2).app_doc_object_id;
        let record = AppDocStateRecord {
            state: AppDocState::Revoked,
            document_status: DocumentStatus::Revoked,
            app_doc_object_id: identity(1).app_doc_object_id,
            checked_at: 1,
            since: 1,
        };
        assert_eq!(app_doc_state_for(Some(&record), &installed), AppDocState::Unknown);
        let record = AppDocStateRecord {
            app_doc_object_id: installed.clone(),
            ..record
        };
        assert_eq!(app_doc_state_for(Some(&record), &installed), AppDocState::Revoked);
        assert_eq!(app_doc_state_for(None, &installed), AppDocState::Unknown);
    }

    #[test]
    fn owned_paths_follow_the_loaders_layout() {
        assert_eq!(
            app_owned_data_paths("alice", "notes.alice.bns.did", AppType::AppService),
            vec![
                "data/home/alice/.local/share/notes.alice.bns.did".to_string(),
                "data/cache/alice/notes.alice.bns.did".to_string(),
                "data/alice/notes.alice.bns.did".to_string(),
                "data/cache/@rdb/alice/notes.alice.bns.did".to_string(),
            ]
        );
        assert_eq!(
            app_owned_data_paths("alice", "jarvis", AppType::Agent)[0],
            "data/home/alice/agents/jarvis"
        );
    }
}
