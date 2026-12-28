use crate::app_install_driver::ProductionInstallDriver;
use crate::app_install_engine::InstallTaskView;
use buckyos_api::{
    app_removal_report_key, app_removal_request_key, AppDataDisposition, AppDeletionManifest,
    AppInstanceId, AppNodeRemovalReport, AppRemovalRequest, AppServiceSpec, SystemConfigClient,
};
use kRPC::RPCErrors;
use buckyos_api::{
    get_buckyos_api_runtime, install_record_key, AppDoc, AppInstallTaskData, AppType, InstallError,
    InstallErrorCode, InstallParams, InstallPlan, InstallPlanExecutionKey,
    InstallPlanExecutionRecord, InstallPlanExecutionState, InstallRecord, InstallSourceIdentity,
    InstallStage, InstallTaskResult, MountPointConfig, PreparedDeployment, SchedulerClient,
    ServiceEndpointConfig, ServiceExposeConfig, ServiceExposeRouteTips, ServiceSpecConfig,
};
use buckyos_kit::{buckyos_get_unix_timestamp, get_buckyos_root_dir};
use std::collections::HashMap;
use tokio::time::{sleep, Duration, Instant};

const SCHEDULER_WAIT_TIMEOUT_SECS: u64 = 180;

fn stage_error(
    stage: InstallStage,
    code: InstallErrorCode,
    retryable: bool,
    message: impl Into<String>,
) -> InstallError {
    InstallError::new(stage, code, retryable, message)
}

fn install_plan(data: &AppInstallTaskData) -> Result<&InstallPlan, InstallError> {
    data.state.plan.as_ref().ok_or_else(|| {
        stage_error(
            InstallStage::Prepare,
            InstallErrorCode::Internal,
            false,
            "install plan is missing",
        )
    })
}

async fn inspect_rdb_upgrade(
    plan: &InstallPlan,
) -> Result<Option<buckyos_api::AppUpgradePlan>, String> {
    if plan.app_doc.pkg_list.script.is_none()
        && plan.app_doc.service_config_tips.rdb_upgrade.is_none()
    {
        return plan.inspect_rdb_upgrade(&get_buckyos_root_dir(), None);
    }
    let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
    let client = runtime
        .get_system_config_client()
        .await
        .map_err(|e| e.to_string())?;
    let key = buckyos_api::user_app_spec_key(&plan.owner_user_id, plan.app_instance_id.app_id());
    let installed = match client.get(&key).await {
        Ok(raw) => {
            Some(serde_json::from_str::<AppServiceSpec>(&raw.value).map_err(|e| e.to_string())?)
        }
        Err(buckyos_api::SystemConfigError::KeyNotFound(_)) => None,
        Err(error) => return Err(error.to_string()),
    };
    let upgrade = plan.inspect_rdb_upgrade(&get_buckyos_root_dir(), installed.as_ref())?;
    if upgrade.is_some() {
        let local = runtime
            .device_config
            .as_ref()
            .ok_or("missing local device identity")?;
        let nodes = client.list("nodes").await.map_err(|e| e.to_string())?;
        if nodes.len() != 1
            || nodes[0] != local.name
            || plan.target.node_id.as_ref() != Some(&local.name)
        {
            return Err(
                "RDB migration requires a single node holding this application's data".into(),
            );
        }
    }
    Ok(upgrade)
}

pub(crate) async fn complete_rdb_inspection(inspection: &mut buckyos_api::InstallInspection) {
    let plan = &mut inspection.plan;
    let status = &mut inspection.status;
    match inspect_rdb_upgrade(plan).await {
        Ok(Some(upgrade)) => {
            plan.service_spec_config.rdb_upgrade = Some(upgrade);
            plan.plan_fingerprint = plan.expected_fingerprint();
            status.plan_fingerprint.clone_from(&plan.plan_fingerprint);
        }
        Ok(None) => {}
        Err(error) => {
            status.config_issues.push(error);
            status.readiness.config = buckyos_api::ReadinessState::NotReady;
            if matches!(
                status.readiness.install,
                buckyos_api::InstallReadiness::OfflineReady
                    | buckyos_api::InstallReadiness::ContentDownloadRequired
            ) {
                status.readiness.install = buckyos_api::InstallReadiness::ConfigBlocked;
            }
        }
    }
}

pub(crate) async fn recheck_rdb_upgrade(
    plan: &InstallPlan,
    stage: InstallStage,
) -> Result<(), InstallError> {
    inspect_rdb_upgrade(plan)
        .await
        .and_then(|current| plan.verify_rdb_upgrade(current.as_ref()))
        .map_err(|message| stage_error(stage, InstallErrorCode::PlanStale, false, message))
}

async fn scheduler_client(stage: InstallStage) -> Result<SchedulerClient, InstallError> {
    get_buckyos_api_runtime()
        .map_err(|error| stage_error(stage, InstallErrorCode::Internal, true, error.to_string()))?
        .get_scheduler_client()
        .await
        .map_err(|error| {
            stage_error(
                stage,
                InstallErrorCode::DeployFailed,
                true,
                error.to_string(),
            )
        })
}

async fn reconcile_execution(
    scheduler: &SchedulerClient,
    plan: &InstallPlan,
    stage: InstallStage,
    submit: bool,
) -> Result<InstallPlanExecutionRecord, InstallError> {
    let key = InstallPlanExecutionKey::from_plan(plan);
    let result = if submit {
        match scheduler.submit_install_plan(plan.clone()).await {
            Ok(record) => Ok(record),
            Err(_) => scheduler.get_install_plan_status(key.clone()).await,
        }
    } else {
        scheduler.get_install_plan_status(key.clone()).await
    };
    let rpc_error = |error: kRPC::RPCErrors| {
        stage_error(
            stage,
            InstallErrorCode::DeployFailed,
            true,
            format!("waiting to reconcile scheduler execution: {error}"),
        )
    };
    let mut record = result.map_err(rpc_error)?;
    for attempt in 0..2 {
        if record.key != key || !record.plan.same_execution(plan) {
            return Err(stage_error(
                stage,
                InstallErrorCode::Conflict,
                false,
                "scheduler execution does not match the approved plan",
            ));
        }
        match record.state {
            InstallPlanExecutionState::Completed => return Ok(record),
            InstallPlanExecutionState::Scheduled
                if record.commit_point == buckyos_api::InstallPlanCommitPoint::NodeConfigPublished
                    && plan.service_spec_config.rdb_upgrade.is_some() => return Ok(record),
            InstallPlanExecutionState::Canceled => {
                return Err(stage_error(
                    stage,
                    InstallErrorCode::Canceled,
                    false,
                    "scheduler execution was canceled",
                ));
            }
            InstallPlanExecutionState::Failed
                if attempt == 1 || record.error.as_ref().is_some_and(|error| !error.retryable) =>
            {
                let mut error = record.error.unwrap_or_else(|| {
                    stage_error(
                        stage,
                        InstallErrorCode::DeployFailed,
                        true,
                        "scheduler execution failed without a structured error",
                    )
                });
                error.stage = stage;
                return Err(error);
            }
            _ if attempt == 0 => {
                record = scheduler
                    .retry_install_plan(key.clone())
                    .await
                    .map_err(rpc_error)?;
            }
            _ => break,
        }
    }
    if !record.commit_point.is_committed() {
        return Err(stage_error(
            stage,
            InstallErrorCode::DeployFailed,
            true,
            "waiting for scheduler desired-state commit",
        ));
    }
    Ok(record)
}

async fn load_install_record(plan: &InstallPlan) -> Option<InstallRecord> {
    let client = get_buckyos_api_runtime()
        .ok()?
        .get_system_config_client()
        .await
        .ok()?;
    let value = client
        .get(&install_record_key(
            &plan.owner_user_id,
            plan.app_instance_id.app_id(),
        ))
        .await
        .ok()?;
    serde_json::from_str(&value.value).ok()
}

/// I9: what an activated installation keeps bound in the `packages` buckets — the installed
/// version and the version the last upgrade replaced (`InstallRecord.previous`), with the PIKGs
/// they were installed from. Everything older is released. Nothing is released when the record
/// already belongs to another installation (a later upgrade, an uninstall).
#[derive(Debug, PartialEq)]
pub(crate) struct RetainedVersions {
    versions: Vec<String>,
    digests: Vec<String>,
}

impl RetainedVersions {
    pub(crate) fn of(plan: &InstallPlan, installed: Option<&InstallRecord>) -> Option<Self> {
        let record = installed.filter(|record| {
            record.app.object_id == plan.app.object_id && record.task_id == plan.task_id
        })?;
        let mut versions = vec![plan.app_doc.version.clone()];
        let mut digests: Vec<String> = record.pikg_digest.iter().cloned().collect();
        if let InstallSourceIdentity::Pikg { pikg_digest, .. } = &plan.source_identity {
            digests.push(pikg_digest.clone());
        }
        // a model App keeps no previous version: its weights may take tens of GB (§4.6, no rollback)
        if let Some(previous) = record.previous.as_ref().filter(|_| plan.app_doc.get_app_type() != AppType::Model) {
            versions.push(previous.app.version.clone());
            digests.extend(previous.pikg_digest.clone());
        }
        versions.dedup();
        digests.sort();
        digests.dedup();
        Some(Self { versions, digests })
    }

    fn versions(&self) -> Vec<&str> {
        self.versions.iter().map(String::as_str).collect()
    }

    fn digests(&self) -> Vec<&str> {
        self.digests.iter().map(String::as_str).collect()
    }
}

impl ProductionInstallDriver {
    pub(crate) async fn prepare_impl(
        &self,
        _view: &InstallTaskView,
        data: &AppInstallTaskData,
    ) -> Result<PreparedDeployment, InstallError> {
        let plan = install_plan(data)?;
        let scheduler = scheduler_client(InstallStage::Prepare).await?;
        let exists = scheduler
            .get_install_plan_status(InstallPlanExecutionKey::from_plan(plan))
            .await
            .is_ok();
        if !exists {
            self.materialize_candidate_pikg(data).await?;
        }
        reconcile_execution(&scheduler, plan, InstallStage::Prepare, !exists).await?;
        Ok(PreparedDeployment {
            app_instance_id: plan.app_instance_id.clone(),
            task_id: plan.task_id.clone(),
            plan_fingerprint: plan.plan_fingerprint.clone(),
            submitted_at: buckyos_get_unix_timestamp(),
        })
    }

    pub(crate) async fn deploy_impl(
        &self,
        _view: &InstallTaskView,
        data: &AppInstallTaskData,
    ) -> Result<(), InstallError> {
        let scheduler = scheduler_client(InstallStage::Deploy).await?;
        reconcile_execution(&scheduler, install_plan(data)?, InstallStage::Deploy, false).await?;
        Ok(())
    }

    pub(crate) async fn activate_impl(
        &self,
        _view: &InstallTaskView,
        data: &AppInstallTaskData,
    ) -> Result<InstallTaskResult, InstallError> {
        let plan = install_plan(data)?;
        let scheduler = scheduler_client(InstallStage::Activate).await?;
        let deadline = Instant::now() + Duration::from_secs(SCHEDULER_WAIT_TIMEOUT_SECS);
        loop {
            let record =
                reconcile_execution(&scheduler, plan, InstallStage::Activate, false).await?;
            if record.state == InstallPlanExecutionState::Completed {
                let installed = load_install_record(plan).await;
                let replaced_weights = match RetainedVersions::of(plan, installed.as_ref()) {
                    Some(_) => crate::model_apps::replaced_weights(plan, installed.as_ref()).await,
                    None => None,
                };
                if let Some(retained) = RetainedVersions::of(plan, installed.as_ref()) {
                    if let Err(error) = crate::buckets::PackageBuckets::zone()
                        .release_except(
                            &plan.owner_user_id,
                            plan.app_instance_id.app_id().as_str(),
                            &retained.versions(),
                            Some(&retained.digests()),
                        )
                        .await
                    {
                        log::warn!(
                            "release package versions of {} older than the previous one failed: {error}",
                            plan.app_instance_id
                        );
                    }
                }
                if let Some(content) = replaced_weights {
                    crate::model_apps::release_weights_unless_used(&content).await;
                }
                return Ok(InstallTaskResult {
                    install_record_key: Some(install_record_key(
                        &plan.owner_user_id,
                        plan.app_instance_id.app_id(),
                    )),
                    proof_id: None,
                    instance_node_id: None,
                    completed_at: Some(buckyos_get_unix_timestamp()),
                    config_published: true,
                    deployment: installed.and_then(|record| record.target_deployment),
                });
            }
            if Instant::now() >= deadline {
                return Err(stage_error(
                    InstallStage::Activate,
                    InstallErrorCode::DeployFailed,
                    true,
                    if record.state == InstallPlanExecutionState::Scheduled {
                        "waiting for the application to verify its data and report ready"
                    } else {
                        "waiting for scheduler execution to complete"
                    },
                ));
            }
            sleep(Duration::from_secs(2)).await;
        }
    }

    pub(crate) async fn rollback_impl(
        &self,
        _view: &InstallTaskView,
        data: &AppInstallTaskData,
    ) -> Result<(), InstallError> {
        let scheduler = scheduler_client(InstallStage::Prepare).await?;
        let plan = install_plan(data)?;
        let record = scheduler
            .cancel_install_plan(plan.clone())
            .await
            .map_err(|error| {
                stage_error(
                    InstallStage::Prepare,
                    InstallErrorCode::Conflict,
                    !error
                        .to_string()
                        .contains("cannot be canceled after desired-state commit"),
                    error.to_string(),
                )
            })?;
        if record.key != InstallPlanExecutionKey::from_plan(plan)
            || !record.plan.same_execution(plan)
            || record.state != InstallPlanExecutionState::Canceled
            || (record.commit_point.is_committed() && plan.service_spec_config.rdb_upgrade.is_none())
        {
            return Err(stage_error(
                InstallStage::Prepare,
                InstallErrorCode::Conflict,
                false,
                "scheduler did not confirm cancellation before desired-state commit",
            ));
        }
        Ok(())
    }
}

/// How long an uninstall waits for the nodes that ran the App to report its removal (M4).
const NODE_REMOVAL_WAIT_SECS: u64 = 90;

/// M4: what `data_disposition: delete` removes, shown before the uninstall runs: the App's own
/// data and cache directories relative to the node's `BUCKYOS_ROOT` (the node also removes its
/// logs and, for container runtimes, the instance volume). Mounts chosen at install time are kept.
pub(crate) fn app_deletion_manifest(spec: &AppServiceSpec) -> AppDeletionManifest {
    let (data_paths, cache_paths) = buckyos_api::app_owned_data_paths(
        &spec.owner_user_id,
        spec.app_id().as_str(),
        spec.app_doc.get_app_type(),
    )
    .into_iter()
    .partition(|path| !path.starts_with("data/cache/"));
    AppDeletionManifest { data_paths, cache_paths }
}

/// M4: the uninstall's removal request, written before the spec is marked deleted so the
/// scheduler hands it to every node that ran the App.
pub(crate) async fn request_node_removal(
    client: &SystemConfigClient,
    spec: &AppServiceSpec,
    task_id: &str,
    data_disposition: AppDataDisposition,
) -> Result<(), RPCErrors> {
    let request = AppRemovalRequest {
        task_id: task_id.to_string(),
        data_disposition,
        requested_at: buckyos_get_unix_timestamp(),
    };
    let raw = serde_json::to_string(&request).map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
    client
        .set(
            &app_removal_request_key(&spec.owner_user_id, spec.app_id()),
            &raw,
        )
        .await
        .map_err(|error| RPCErrors::ReasonError(error.to_string()))?;
    Ok(())
}

/// The nodes whose NodeConfig carries the App instance.
async fn nodes_running(
    client: &SystemConfigClient,
    app_instance_id: &AppInstanceId,
) -> Result<Vec<String>, RPCErrors> {
    let mut nodes = Vec::new();
    for (node_id, config) in crate::app_servcie_mgr::load_node_configs(client).await? {
        if config.apps.contains_key(app_instance_id) {
            nodes.push(node_id);
        }
    }
    Ok(nodes)
}

/// M4: waits until every node that ran the App reported the removal of `task_id`, up to
/// [`NODE_REMOVAL_WAIT_SECS`]. Returns what they deleted (`<node>:<path>` when several nodes
/// ran it) and the nodes that had not reported; those carry the removal out when they next
/// converge, so the uninstall does not wait for an offline node.
pub(crate) async fn await_node_removal(
    client: &SystemConfigClient,
    spec: &AppServiceSpec,
    task_id: &str,
) -> Result<(Vec<String>, Vec<String>), RPCErrors> {
    let deadline = Instant::now() + Duration::from_secs(NODE_REMOVAL_WAIT_SECS);
    let nodes = nodes_running(client, &spec.app_instance_id).await?;
    let mut reports: HashMap<String, AppNodeRemovalReport> = HashMap::new();
    loop {
        for node_id in &nodes {
            if reports.contains_key(node_id) {
                continue;
            }
            let key = app_removal_report_key(&spec.app_instance_id, node_id);
            if let Ok(value) = client.get(&key).await {
                if let Ok(report) = serde_json::from_str::<AppNodeRemovalReport>(&value.value) {
                    if report.task_id == task_id {
                        reports.insert(node_id.clone(), report);
                    }
                }
            }
        }
        if reports.len() == nodes.len() || Instant::now() >= deadline {
            break;
        }
        sleep(Duration::from_secs(2)).await;
    }
    Ok(removal_outcome(&nodes, &reports))
}

pub(crate) fn removal_outcome(
    nodes: &[String],
    reports: &HashMap<String, AppNodeRemovalReport>,
) -> (Vec<String>, Vec<String>) {
    let mut deleted = Vec::new();
    let mut pending = Vec::new();
    for node_id in nodes {
        match reports.get(node_id) {
            Some(report) => {
                for path in &report.deleted_paths {
                    deleted.push(if nodes.len() > 1 {
                        format!("{node_id}:{path}")
                    } else {
                        path.clone()
                    });
                }
                for error in &report.errors {
                    log::warn!(
                        "removing {} from node {node_id}: {error}",
                        report.app_instance_id
                    );
                }
            }
            None => pending.push(node_id.clone()),
        }
    }
    (deleted, pending)
}

pub(crate) fn build_install_config(
    app_doc: &AppDoc,
    owner_user_id: &str,
    install_params: &InstallParams,
) -> (ServiceSpecConfig, Vec<String>) {
    let tips = &app_doc.service_config_tips;
    let mut issues = Vec::new();
    let mut config = ServiceSpecConfig {
        local_cache_mount_point: tips
            .local_cache_mount_points
            .iter()
            .map(|(path, info)| {
                (
                    path.clone(),
                    MountPointConfig {
                        target_path: String::new(),
                        access: info
                            .as_ref()
                            .map(|info| info.access.as_str())
                            .filter(|access| !access.is_empty())
                            .unwrap_or("read_write")
                            .to_string(),
                    },
                )
            })
            .collect(),
        rdb_instances: tips
            .rdb_instances
            .iter()
            .map(|(id, decl)| (id.clone(), decl.to_config()))
            .collect(),
        buckets: tips.buckets.clone(),
        storage_quota_mib: tips.storage_quota_mib,
        instance_volume: tips.instance_volume.clone(),
        runtime_caps: tips.runtime_caps.clone(),
        container_param: tips.container_param.clone(),
        start_param: tips.start_param.clone(),
        ..Default::default()
    };
    let appid = buckyos_api::AppId::from_app_did(app_doc.app_did())
        .map(|value| value.to_string())
        .unwrap_or_else(|_| app_doc.app_did().to_string());
    if app_doc.pkg_list.script.is_some() {
        if let Some(options) = &config.container_param {
            if let Err(error) = buckyos_api::script_worker_options(options) {
                issues.push(error);
            }
        }
    }
    if let Err(error) = buckyos_api::app_rdb_paths(
        &buckyos_kit::get_buckyos_root_dir(),
        &appid,
        owner_user_id,
        &config.rdb_instances,
    ) {
        issues.push(error.to_string());
    }
    issues.extend(buckyos_api::validate_app_buckets(&config.buckets, config.storage_quota_mib));
    for (name, endpoint) in &tips.service_endpoints {
        let setting = install_params.service_settings.services.get(name);
        if matches!(setting, Some(setting) if !setting.enabled) {
            if endpoint.required {
                issues.push(format!("required service endpoint `{name}` is disabled"));
            }
            continue;
        }
        config.service_config.insert(
            name.clone(),
            ServiceEndpointConfig {
                protocol: endpoint.protocol,
                inner_port: endpoint.inner_port,
            },
        );
        if let Some(expose) = setting.and_then(|setting| setting.expose.as_ref()) {
            let mut route = expose.route.clone();
            if let buckyos_api::ServiceExposeRouteConfig::Web { sub_hostname, .. } = &mut route {
                sub_hostname.clear();
            }
            config.expose_config.insert(
                name.clone(),
                ServiceExposeConfig {
                    route,
                    scope: expose.scope.clone(),
                    allow_guest: expose.allow_guest,
                    bind_address: None,
                },
            );
        } else if setting.is_none() {
            if let Some(expose) = &endpoint.expose {
                let expose = match &expose.route {
                    ServiceExposeRouteTips::Web => Some(ServiceExposeConfig::web(
                        Vec::new(),
                        expose.scope.clone(),
                        expose.allow_guest,
                    )),
                    ServiceExposeRouteTips::Port {
                        preferred_port: Some(port),
                    } => Some(ServiceExposeConfig::port(
                        *port,
                        expose.scope.clone(),
                        expose.allow_guest,
                    )),
                    ServiceExposeRouteTips::Port {
                        preferred_port: None,
                    } => None,
                };
                if let Some(expose) = expose {
                    config.expose_config.insert(name.clone(), expose);
                }
            }
        }
    }
    // a model's engine listens on loopback only; requests reach it through the local-models entry
    if app_doc.get_app_type() == AppType::Model {
        config.expose_config.clear();
    }
    if app_doc.get_app_type() == AppType::Web && !config.expose_config.contains_key("www") {
        config.expose_config.insert(
            "www".to_string(),
            ServiceExposeConfig::web(Vec::new(), String::new(), true),
        );
    }
    apply_selected_mounts(
        &tips.data_mount_points,
        &install_params.data_mount_points,
        &mut config.data_mount_point,
        &mut issues,
    );
    apply_selected_mounts(
        &tips.local_cache_mount_points,
        &install_params.local_cache_mount_points,
        &mut config.local_cache_mount_point,
        &mut issues,
    );
    apply_selected_mounts(
        &tips.external_mount_points,
        &install_params.external_mount_points,
        &mut config.external_mount_point,
        &mut issues,
    );
    issues.extend(
        config
            .mount_checks()
            .into_iter()
            .filter_map(|check| check.result.err()),
    );
    config.bash_envs = install_params.bash_envs.clone();
    if let Some(res_pool_id) = &install_params.res_pool_id {
        config.res_pool_id = res_pool_id.clone();
    }
    (config, issues)
}

fn apply_selected_mounts(
    declared: &HashMap<String, Option<buckyos_api::MountPointInfo>>,
    selected: &HashMap<String, MountPointConfig>,
    output: &mut HashMap<String, MountPointConfig>,
    issues: &mut Vec<String>,
) {
    for (path, selected) in selected {
        if declared.contains_key(path) {
            output.insert(path.clone(), selected.clone());
        } else {
            issues.push(format!("unknown mount point `{path}`"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::{RdbBackend, RdbInstanceConfig, RdbInstanceDecl, RdbPartition};

    #[test]
    fn mounts_take_a_linux_path_inside_and_a_zone_folder_outside() {
        let mut plan = plan_fixture::plan();
        let tips = &mut plan.app_doc.service_config_tips;
        tips.external_mount_points.insert("/photos".into(), None);
        tips.local_cache_mount_points.insert("/var/cache/notes".into(), None);
        let select = |target_path: &str| {
            let mut params = InstallParams::default();
            params.external_mount_points.insert(
                "/photos".into(),
                MountPointConfig {
                    target_path: target_path.into(),
                    access: "read_only".into(),
                },
            );
            build_install_config(&plan.app_doc, "alice", &params)
        };

        let (config, issues) = select("cyfs:///home/alice/photos");
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(
            config.external_mount_point["/photos"].target_path,
            "cyfs:///home/alice/photos"
        );
        assert_eq!(config.local_cache_mount_point["/var/cache/notes"].target_path, "");
        assert_eq!(config.local_cache_mount_point["/var/cache/notes"].access, "read_write");

        for target_path in ["local/photos", "data/home/alice/photos", "C:\\photos"] {
            let (_, issues) = select(target_path);
            assert_eq!(issues.len(), 1, "{issues:?}");
            assert!(issues[0].contains(target_path) && issues[0].contains("cyfs:///"), "{issues:?}");
        }
    }

    #[test]
    fn app_rdb_config_rejects_host_partitions() {
        let mut plan = plan_fixture::plan();
        let mut instance = RdbInstanceDecl {
            backend: RdbBackend::Sqlite,
            version: None,
            schema: None,
            connection: None,
            partitions: None,
        };
        plan.app_doc.service_config_tips.rdb_instances.insert("main".into(), instance.clone());
        let (config, issues) = build_install_config(&plan.app_doc, "alice", &InstallParams::default());
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(
            config.rdb_instances["main"],
            RdbInstanceConfig {
                backend: RdbBackend::Sqlite,
                version: 1,
                schema: HashMap::new(),
                connection: String::new(),
                partitions: vec![RdbPartition::UserData],
            }
        );
        for (partitions, code) in [
            (vec![RdbPartition::UserData], None),
            (vec![RdbPartition::Cache], None),
            (vec![RdbPartition::Local], Some("partition_not_allowed_for_app")),
            (vec![RdbPartition::Storage], Some("partition_not_allowed_for_app")),
            (vec![], Some("invalid_partitions")),
            (vec![RdbPartition::Cache; 2], Some("invalid_partitions")),
        ] {
            instance.partitions = Some(partitions);
            plan.app_doc.service_config_tips.rdb_instances.insert("main".into(), instance.clone());
            let (config, issues) = build_install_config(&plan.app_doc, "alice", &InstallParams::default());
            if let Some(code) = code {
                assert_eq!(issues.len(), 1);
                assert!(issues[0].contains(code));
                assert!(issues[0].contains("appid="));
                assert!(issues[0].contains("instance_id=main"));
            } else {
                assert!(issues.is_empty(), "{issues:?}");
                assert_eq!(config.rdb_instances["main"], instance.to_config());
            }
        }
        instance.partitions = Some(vec![RdbPartition::UserData]);
        instance.backend = RdbBackend::Postgres;
        instance.connection = Some("postgres://private".into());
        plan.app_doc.service_config_tips.rdb_instances.insert("main".into(), instance);
        let (_, issues) = build_install_config(&plan.app_doc, "alice", &InstallParams::default());
        assert!(issues[0].contains("unsupported_backend"));
        assert!(!issues[0].contains("private"));
    }

    #[test]
    fn activation_keeps_the_installed_and_the_previous_version() {
        let mut plan = plan_fixture::plan();
        plan.source_identity = InstallSourceIdentity::Pikg {
            app_doc_object_id: plan.app.object_id.clone(),
            pikg_digest: "sha256:new".to_string(),
        };
        let (_, mut record) = plan_fixture::installation(&plan, 2);
        record.pikg_digest = Some("sha256:new".to_string());
        assert_eq!(
            RetainedVersions::of(&plan, Some(&record)),
            Some(RetainedVersions {
                versions: vec!["0.1.2".to_string()],
                digests: vec!["sha256:new".to_string()],
            })
        );
        let mut previous_app = plan.app.clone();
        previous_app.version = "0.1.1".to_string();
        record.previous = Some(buckyos_api::InstallRecordPrevious {
            app: previous_app,
            pikg_obj_id: None,
            pikg_digest: Some("sha256:old".to_string()),
            package_meta_ids: Vec::new(),
            install_params: InstallParams::default(),
            deployment: None,
        });
        assert_eq!(
            RetainedVersions::of(&plan, Some(&record)),
            Some(RetainedVersions {
                versions: vec!["0.1.2".to_string(), "0.1.1".to_string()],
                digests: vec!["sha256:new".to_string(), "sha256:old".to_string()],
            })
        );
        record.task_id = "install-2".to_string();
        assert_eq!(
            RetainedVersions::of(&plan, Some(&record)),
            None,
            "a later installation owns the record: release nothing"
        );
        assert_eq!(RetainedVersions::of(&plan, None), None);
    }

    #[test]
    fn uninstall_waits_for_every_node_and_names_the_missing_ones() {
        let (spec, _) = plan_fixture::installation(&plan_fixture::plan(), 1);
        let report = |node: &str, paths: &[&str]| AppNodeRemovalReport {
            app_instance_id: spec.app_instance_id.clone(),
            node_id: node.to_string(),
            task_id: "uninstall-1".to_string(),
            data_disposition: AppDataDisposition::Delete,
            deleted_paths: paths.iter().map(|path| path.to_string()).collect(),
            kept_paths: Vec::new(),
            removed_volumes: Vec::new(),
            removed_packages: Vec::new(),
            removed_images: Vec::new(),
            errors: Vec::new(),
            completed_at: 1,
        };
        let one = vec!["ood1".to_string()];
        let reports = HashMap::from([("ood1".to_string(), report("ood1", &["data/home/alice/.local/share/notes"]))]);
        assert_eq!(
            removal_outcome(&one, &reports),
            (vec!["data/home/alice/.local/share/notes".to_string()], Vec::new())
        );
        let two = vec!["ood1".to_string(), "node2".to_string()];
        assert_eq!(
            removal_outcome(&two, &reports),
            (
                vec!["ood1:data/home/alice/.local/share/notes".to_string()],
                vec!["node2".to_string()]
            )
        );
        let manifest = app_deletion_manifest(&spec);
        assert_eq!(
            manifest.data_paths,
            vec![
                format!("data/home/alice/.local/share/{}", spec.app_id()),
                format!("data/alice/{}", spec.app_id()),
            ]
        );
        assert_eq!(
            manifest.cache_paths,
            vec![
                format!("data/cache/alice/{}", spec.app_id()),
                format!("data/cache/@rdb/alice/{}", spec.app_id()),
            ]
        );
    }
}

#[cfg(test)]
#[path = "../../../test/install_plan_fixture.rs"]
mod plan_fixture;

#[cfg(test)]
#[path = "app_install_recovery_tests.rs"]
mod recovery_tests;
