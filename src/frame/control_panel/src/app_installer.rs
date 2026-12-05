use crate::app_mutation::{self, AppMutationLease};
use buckyos_api::{
    app_availability_audit_key, app_availability_policy_key, get_buckyos_api_runtime, AgentSpec,
    AppAvailabilityPolicy, AppDataDisposition, AppDeletionManifest, AppDoc, AppInstanceId,
    AppLifecycleAction, AppLifecycleTaskResult, AppServiceSpec, AppStartTaskData,
    AppStartTaskRequest, AppType, AppUninstallTaskData, AppUninstallTaskRequest,
    AppUninstallTaskResult, AppUpdateAvailability, AppUpdateBatchItemOutcome,
    AppUpdateBatchItemResult, AppUpdateBatchProgress, AppUpdateBatchRequestItem,
    AppUpdateBatchTaskData, AppUpdateBatchTaskRequest, AppUpdateBatchTaskResult, AppUpdateState,
    AvailabilityEffect, InstallPolicy, RepoClient, RestartStrategy, ServiceInstanceReportInfo,
    ServiceInstanceState, ServiceState, SubPkgDesc, SystemConfigClient, SystemConfigError,
    TaskManagerClient, TaskOutcome, TaskPhase, APP_AVAILABILITY_SCHEMA_VERSION,
    APP_INSTALL_SCHEMA_VERSION, APP_INSTALL_TASK_SCHEMA_ID, APP_START_TASK_SCHEMA_ID,
    APP_UNINSTALL_TASK_SCHEMA_ID, APP_UPDATE_BATCH_TASK_SCHEMA_ID, APP_UPDATE_TASK_SCHEMA_ID,
};
use buckyos_kit::{buckyos_get_unix_timestamp, KVAction};
use kRPC::RPCErrors;
use log::{info, warn};
use ndn_lib::{build_named_object_by_json, FileObject, ObjId};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;

// 主要流程（AppInstaller 视角）：
// - install_app: 写 users/{uid}/apps|agents/{app}/spec (state=New) -> 等待 scheduler 调度
// - uninstall_app: spec -> Deleted -> stop_app -> 等待 scheduler RemoveInstance
// - start_app / stop_app: 改 spec.state -> 触发 scheduler 调度
// - upgrade_app: stop 后覆盖 spec -> 触发 scheduler 重新分配 instance
//
// 调度器视角核心流程（design/arch/scheduler.md, system_config_agent.rs）：
// 1. schedule_loop 每 5s: dump_configs_for_scheduler -> create_scheduler_by_system_config -> schedule(last_snapshot) -> exec_tx -> 写 system/scheduler/snapshot
// 2. 输入: devices/*/info(节点), users/*/apps|agents/*/spec(非 Static app), nodes/*/config(已有实例), services/*/instances/*(实例上报)
// 3. schedule() 四阶段: Step1 resort_nodes -> Step2 schedule_spec_change(New->选点+InstanceReplica, Deleted->RemoveInstance) -> Step4 calc_service_infos
// 4. 输出: InstanceReplica -> nodes/{node}/config.apps, RemoveInstance -> 删 node config, UpdateServiceInfo -> services/{spec}/info
// 5. node-daemon 读 nodes/{node}/config 收敛实例; 实例上报 services/{spec}/instances/{node}; gateway 读 service_info 做路由
const UNINSTALL_TASK_TYPE: &str = "app.uninstall";
const START_TASK_TYPE: &str = "app.start";
const WAIT_INTERVAL_MS: u64 = 1_000;
const WAIT_TIMEOUT_SECS: u64 = 45;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppSubmitAction {
    FreshInstall,
    Upgrade,
    Satisfied,
}

fn parse_installed_spec(
    key: &str,
    raw: &str,
    app_instance_id: &AppInstanceId,
    app_did: &name_lib::DID,
    owner_user_id: &str,
) -> Result<Option<AppServiceSpec>, RPCErrors> {
    let spec: AppServiceSpec = serde_json::from_str(raw).map_err(|error| {
        RPCErrors::ReasonError(format!("invalid installed spec `{key}`: {error}"))
    })?;
    if spec.app_instance_id != *app_instance_id
        || spec.app_did != *app_did
        || spec.owner_user_id != owner_user_id
    {
        return Err(RPCErrors::ReasonError(format!(
            "installed spec `{key}` does not match installation identity"
        )));
    }
    Ok(Some(spec).filter(AppServiceSpec::is_installed))
}

fn decide_app_submit_action(
    submitted_plan_use: Option<buckyos_api::InstallPlanUse>,
    installed_object_id: Option<&ObjId>,
    target_object_id: &ObjId,
    installed_document_version: Option<u64>,
    target_document_version: Option<u64>,
) -> Result<AppSubmitAction, buckyos_api::InstallError> {
    match submitted_plan_use {
        Some(buckyos_api::InstallPlanUse::FreshInstall) => {
            return if installed_object_id.is_some() {
                Err(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::PlanNotApplicable,
                    false,
                    "FreshInstall plan cannot be consumed by an installed target",
                ))
            } else {
                Ok(AppSubmitAction::FreshInstall)
            };
        }
        Some(buckyos_api::InstallPlanUse::Upgrade) if installed_object_id.is_none() => {
            return Err(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Inspect,
                buckyos_api::InstallErrorCode::PlanNotApplicable,
                false,
                "Upgrade plan requires an installed target",
            ));
        }
        Some(buckyos_api::InstallPlanUse::Satisfied) => {
            return Err(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Inspect,
                buckyos_api::InstallErrorCode::PlanNotApplicable,
                false,
                "Satisfied inspection result cannot be submitted as a mutation plan",
            ));
        }
        _ => {}
    }
    let Some(installed_object_id) = installed_object_id else {
        return Err(buckyos_api::InstallError::new(
            buckyos_api::InstallStage::Inspect,
            buckyos_api::InstallErrorCode::PlanRequired,
            false,
            "first installation requires an approved FreshInstall plan",
        ));
    };
    if installed_object_id == target_object_id {
        return Ok(AppSubmitAction::Satisfied);
    }
    if matches!(
        (installed_document_version, target_document_version),
        (Some(installed), Some(target)) if target < installed
    ) {
        return Err(buckyos_api::InstallError::new(
            buckyos_api::InstallStage::Inspect,
            buckyos_api::InstallErrorCode::DowngradeNotAllowed,
            false,
            "resolved App Document is older than the installed authority version",
        ));
    }
    Ok(AppSubmitAction::Upgrade)
}

pub(crate) fn register_app_doc_authority(
    app_did: &name_lib::DID,
    app_doc_value: Value,
    scope: &str,
) -> Result<(), RPCErrors> {
    let name_client = name_client::get_name_client().ok_or_else(|| {
        RPCErrors::ReasonError("name client unavailable for local App authority".to_string())
    })?;
    lock_app_doc(name_client, app_did, app_doc_value, scope);
    Ok(())
}

/// 本机 locker(hosts 语义):本 Zone 的 App Document 在本进程内闭环解析。
pub(crate) fn lock_app_doc(
    name_client: &name_client::NameClient,
    app_did: &name_lib::DID,
    app_doc_value: Value,
    scope: &str,
) {
    name_client.lock_document(
        app_did.clone(),
        name_client::DidDocType::Custom(crate::app_install_resolver::APP_DID_DOC_TYPE.to_string()),
        name_lib::EncodedDocument::JsonLd(app_doc_value),
        name_client::LockOptions {
            scope: scope.to_string(),
            ..Default::default()
        },
    );
}

pub(crate) fn unlock_app_doc(name_client: &name_client::NameClient, app_did: &name_lib::DID) {
    name_client.unlock_document(
        app_did,
        name_client::DidDocType::Custom(crate::app_install_resolver::APP_DID_DOC_TYPE.to_string()),
    );
}

fn task_data_value<T: Serialize>(data: T) -> Result<Value, RPCErrors> {
    serde_json::to_value(data)
        .map_err(|error| RPCErrors::ReasonError(format!("Serialize task data failed: {error}")))
}

#[derive(Clone)]
pub struct AppInstaller {
    wait_interval: Duration,
    wait_timeout: Duration,
    running_lifecycle_tasks: Arc<tokio::sync::Mutex<HashSet<String>>>,
}

impl AppInstaller {
    pub fn new() -> Self {
        Self {
            wait_interval: Duration::from_millis(WAIT_INTERVAL_MS),
            wait_timeout: Duration::from_secs(WAIT_TIMEOUT_SECS),
            running_lifecycle_tasks: Arc::new(tokio::sync::Mutex::new(HashSet::new())),
        }
    }

    async fn system_config_client(&self) -> Result<Arc<SystemConfigClient>, RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        runtime.get_system_config_client().await
    }

    async fn task_mgr_client(&self) -> Result<TaskManagerClient, RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        runtime.get_task_mgr_client().await
    }

    async fn ensure_runtime_has_no_agent_bindings(
        &self,
        target: &AppInstanceId,
    ) -> Result<(), RPCErrors> {
        let client = self.system_config_client().await?;
        let users = match client.list("users").await {
            Ok(users) => users,
            Err(SystemConfigError::KeyNotFound(_)) => Vec::new(),
            Err(error) => return Err(RPCErrors::ReasonError(error.to_string())),
        };
        for owner in users {
            let root = format!("users/{owner}/agents");
            let agent_ids = match client.list(&root).await {
                Ok(agent_ids) => agent_ids,
                Err(SystemConfigError::KeyNotFound(_)) => continue,
                Err(error) => return Err(RPCErrors::ReasonError(error.to_string())),
            };
            for agent_id in agent_ids {
                let path = format!("{root}/{agent_id}/spec");
                let Ok(value) = client.get(&path).await else {
                    continue;
                };
                let spec: AgentSpec = serde_json::from_str(&value.value).map_err(|error| {
                    RPCErrors::ReasonError(format!("invalid AgentSpec at {path}: {error}"))
                })?;
                spec.validate().map_err(RPCErrors::ReasonError)?;
                if spec.binding.references_runtime(target) {
                    return Err(RPCErrors::ReasonError(format!(
                        "cannot uninstall runtime {target}: Agent {} still references it",
                        spec.agent_id
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) async fn repo_client(&self) -> Result<RepoClient, RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        runtime.get_repo_client().await.map_err(|error| {
            warn!("init repo client failed: {}", error);
            RPCErrors::ReasonError(format!("Init repo client failed: {}", error))
        })
    }

    fn should_wait_for_instance(spec: &AppServiceSpec) -> bool {
        !matches!(spec.app_doc.get_app_type(), AppType::Web | AppType::Model)
            && spec.enable
            && spec.expected_instance_count > 0
            && spec.state != ServiceState::Stopped
            && spec.state != ServiceState::Deleted
    }

    fn service_spec_id(spec: &AppServiceSpec) -> String {
        spec.app_instance_id().to_string()
    }

    fn service_state_label(state: &ServiceState) -> &'static str {
        match state {
            ServiceState::New => "new",
            ServiceState::Running => "running",
            ServiceState::Stopped => "stopped",
            ServiceState::Stopping => "stopping",
            ServiceState::Restarting => "restarting",
            ServiceState::Updating => "updating",
            ServiceState::Deleted => "deleted",
        }
    }

    fn log_spec_state_change(spec: &AppServiceSpec, state: ServiceState, detail: &str) {
        info!(
            "app `{}` for user `{}` state -> {}: {}",
            spec.app_id(),
            spec.owner_user_id,
            Self::service_state_label(&state),
            detail
        );
    }

    fn to_rpc_error(error: SystemConfigError) -> RPCErrors {
        RPCErrors::ReasonError(error.to_string())
    }

    async fn list_children(
        client: &SystemConfigClient,
        key: &str,
    ) -> Result<Vec<String>, RPCErrors> {
        match client.list(key).await {
            Ok(items) => Ok(items),
            Err(SystemConfigError::KeyNotFound(_)) => Ok(Vec::new()),
            Err(error) => Err(Self::to_rpc_error(error)),
        }
    }

    async fn get_optional_json<T: DeserializeOwned>(
        client: &SystemConfigClient,
        key: &str,
    ) -> Result<Option<T>, RPCErrors> {
        match client.get(key).await {
            Ok(value) => serde_json::from_str::<T>(&value.value)
                .map(Some)
                .map_err(|error| {
                    RPCErrors::ReasonError(format!("Failed to parse `{key}` as JSON: {error}"))
                }),
            Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
            Err(error) => Err(Self::to_rpc_error(error)),
        }
    }

    async fn set_spec_at(
        client: &SystemConfigClient,
        key: &str,
        spec: &AppServiceSpec,
    ) -> Result<(), RPCErrors> {
        let raw = serde_json::to_string(spec).map_err(|error| {
            RPCErrors::ReasonError(format!("Failed to serialize app spec `{key}`: {error}"))
        })?;
        client.set(key, &raw).await.map_err(Self::to_rpc_error)?;
        Ok(())
    }

    async fn mark_spec_deleted(
        client: &SystemConfigClient,
        spec_key: &str,
        spec: &mut AppServiceSpec,
        updated_by: &str,
    ) -> Result<(), RPCErrors> {
        spec.state = ServiceState::Deleted;
        for expose in spec.spec_config.expose_config.values_mut() {
            expose.allow_guest = false;
        }
        spec.spec_config.buckets.clear();

        let app_instance_id = spec.app_instance_id();
        let policy_key = app_availability_policy_key(app_instance_id);
        let stored_policy = match client.get(&policy_key).await {
            Ok(value) => value,
            Err(SystemConfigError::KeyNotFound(_)) => {
                return Self::set_spec_at(client, spec_key, spec).await;
            }
            Err(error) => return Err(Self::to_rpc_error(error)),
        };
        let mut policy: AppAvailabilityPolicy = serde_json::from_str(&stored_policy.value)
            .map_err(|error| {
                RPCErrors::ReasonError(format!(
                    "Failed to parse availability policy `{policy_key}`: {error}"
                ))
            })?;
        if policy.schema_version != APP_AVAILABILITY_SCHEMA_VERSION
            || policy.app_instance_id != *app_instance_id
        {
            return Err(RPCErrors::ReasonError(format!(
                "Availability policy `{policy_key}` does not match the app instance"
            )));
        }

        let old_revision = policy.revision;
        policy.revision += 1;
        policy.default_effect = AvailabilityEffect::Deny;
        policy.group_rules.clear();
        policy.user_rules.clear();
        policy.updated_by = updated_by.to_string();
        policy.updated_at = buckyos_get_unix_timestamp();

        let spec_raw = serde_json::to_string(spec).map_err(|error| {
            RPCErrors::ReasonError(format!(
                "Failed to serialize app spec `{spec_key}`: {error}"
            ))
        })?;
        let policy_raw = serde_json::to_string(&policy).map_err(|error| {
            RPCErrors::ReasonError(format!(
                "Failed to serialize availability policy `{policy_key}`: {error}"
            ))
        })?;
        let audit_key = app_availability_audit_key(&app_instance_id, policy.revision);
        let audit_raw = json!({
            "schema_version": APP_AVAILABILITY_SCHEMA_VERSION,
            "app_instance_id": app_instance_id,
            "updated_by": updated_by,
            "updated_at": policy.updated_at,
            "old_revision": old_revision,
            "new_revision": policy.revision,
            "change": "uninstall_reset",
            "group_rule_count": 0,
            "user_rule_count": 0,
            "guest_allowed": false,
        })
        .to_string();
        let mut actions = HashMap::new();
        actions.insert(spec_key.to_string(), KVAction::Update(spec_raw));
        actions.insert(policy_key.clone(), KVAction::Update(policy_raw));
        actions.insert(audit_key, KVAction::Create(audit_raw));
        client
            .exec_tx(actions, Some((policy_key, stored_policy.version)))
            .await
            .map_err(Self::to_rpc_error)?;
        Ok(())
    }

    async fn find_matching_specs(
        &self,
        app_id: &str,
        user_id: Option<&str>,
    ) -> Result<Vec<(String, AppServiceSpec)>, RPCErrors> {
        let client = self.system_config_client().await?;
        let mut matches = Vec::new();

        let users = Self::list_children(&client, "users").await?;

        for current_user in users {
            if let Some(expected_user) = user_id {
                if current_user != expected_user {
                    continue;
                }
            }

            let key = format!("users/{}/apps/{}/spec", current_user, app_id);
            if let Some(spec) = Self::get_optional_json::<AppServiceSpec>(&client, &key).await? {
                matches.push((key, spec));
            }
        }

        Ok(matches)
    }

    async fn get_single_matching_spec(
        &self,
        app_id: &str,
        user_id: Option<&str>,
    ) -> Result<(String, AppServiceSpec), RPCErrors> {
        let matches = self.find_matching_specs(app_id, user_id).await?;
        if matches.is_empty() {
            return Err(RPCErrors::ReasonError(format!(
                "App `{app_id}` is not installed"
            )));
        }
        if matches.len() > 1 {
            return Err(RPCErrors::ReasonError(format!(
                "App `{app_id}` is installed for multiple users; specify user_id explicitly"
            )));
        }
        Ok(matches.into_iter().next().unwrap())
    }

    async fn wait_for_instance_ready(&self, spec: &AppServiceSpec) -> Result<u32, RPCErrors> {
        let client = self.system_config_client().await?;
        let instances_key = format!("services/{}/instances", Self::service_spec_id(spec));
        let mut waited = Duration::ZERO;
        while waited <= self.wait_timeout {
            let now = buckyos_get_unix_timestamp();
            let mut ready_nodes = HashSet::new();
            for node_id in Self::list_children(&client, &instances_key).await? {
                let key = format!("{instances_key}/{node_id}");
                if let Some(instance) =
                    Self::get_optional_json::<ServiceInstanceReportInfo>(&client, &key).await?
                {
                    if instance.deployment.as_ref() == Some(&spec.deployment)
                        && instance.state == ServiceInstanceState::Started
                        && instance.health == buckyos_api::DeploymentHealth::Healthy
                        && instance.observed_at <= now
                        && instance.expires_at > now
                        && !instance.instance_epoch.is_empty()
                        && !instance.node_session_id.is_empty()
                    {
                        ready_nodes.insert(node_id);
                    }
                }
            }
            if ready_nodes.len() >= spec.expected_instance_count.max(1) as usize {
                return Ok(ready_nodes.len() as u32);
            }
            sleep(self.wait_interval).await;
            waited += self.wait_interval;
        }

        let error = RPCErrors::ReasonError(format!(
            "Timed out waiting for app `{}` instance to become ready",
            spec.app_id()
        ));
        warn!(
            "wait for app `{}` user `{}` instance ready failed: {}",
            spec.app_id(),
            spec.owner_user_id,
            error
        );
        Err(error)
    }

    async fn wait_for_instances_removed(&self, spec: &AppServiceSpec) -> Result<(), RPCErrors> {
        let client = self.system_config_client().await?;
        Self::wait_for_instances_removed_in(&client, spec, self.wait_interval, self.wait_timeout).await
    }

    /// An instance report a stop waits for: this deployment, fresh, and running or about to run. A model App's
    /// instance runs nothing until its engine starts: its background deploy (engine download) is not waited for, a
    /// removal cancels it.
    fn instance_keeps_running(spec: &AppServiceSpec, instance: &ServiceInstanceReportInfo, now: u64) -> bool {
        let running = match instance.state {
            ServiceInstanceState::Started => true,
            ServiceInstanceState::Deploying => spec.app_doc.get_app_type() != AppType::Model,
            _ => false,
        };
        running
            && instance.deployment.as_ref() == Some(&spec.deployment)
            && instance.observed_at <= now
            && instance.expires_at > now
    }

    async fn wait_for_instances_removed_in(
        client: &SystemConfigClient,
        spec: &AppServiceSpec,
        interval: Duration,
        timeout: Duration,
    ) -> Result<(), RPCErrors> {
        let service_spec_id = Self::service_spec_id(spec);
        let instances_key = format!("services/{service_spec_id}/instances");
        let mut waited = Duration::ZERO;

        while waited <= timeout {
            let now = buckyos_get_unix_timestamp();
            let node_ids = Self::list_children(client, &instances_key).await?;
            if node_ids.is_empty() {
                info!(
                    "all instances removed for app `{}` user `{}`",
                    spec.app_id(),
                    spec.owner_user_id
                );
                return Ok(());
            }

            let mut has_active = false;
            for node_id in node_ids {
                let key = format!("{instances_key}/{node_id}");
                if let Some(instance) =
                    Self::get_optional_json::<ServiceInstanceReportInfo>(client, &key).await?
                {
                    if Self::instance_keeps_running(spec, &instance, now) {
                        has_active = true;
                        break;
                    }
                }
            }

            if !has_active {
                info!(
                    "all active instances stopped for app `{}` user `{}`",
                    spec.app_id(),
                    spec.owner_user_id
                );
                return Ok(());
            }

            sleep(interval).await;
            waited += interval;
        }

        let error = RPCErrors::ReasonError(format!(
            "Timed out waiting for app `{}` instances to stop",
            spec.app_id()
        ));
        warn!(
            "wait for app `{}` user `{}` instances removed failed: {}",
            spec.app_id(),
            spec.owner_user_id,
            error
        );
        Err(error)
    }

    async fn create_task(
        &self,
        name: String,
        task_type: &str,
        data: Value,
        creator_user_id: &str,
        creator_app_id: &str,
        idempotency_key: &str,
    ) -> Result<(String, String), RPCErrors> {
        let task_mgr = self.task_mgr_client().await?;
        let task = task_mgr
            .create_delegated_task(buckyos_api::CreateDelegatedTaskReq {
                task_id: None,
                name,
                schema_id: format!("{}/v1", task_type.replace('/', ".")),
                schema_version: None,
                input: data,
                creator: buckyos_api::ActorRef::new(creator_user_id, creator_app_id),
                runner_app_instance_id: None,
                parent_id: None,
                child_control_policy: None,
                policy_preset: None,
                permission_boundary: false,
                storage_domain: Some(buckyos_api::StorageDomain::System),
                idempotency_key: idempotency_key.to_string(),
                retry_of: None,
                supersedes: None,
                message: None,
            })
            .await?;
        Ok((task.task_id, task.root_id))
    }

    fn task_envelope(task: &buckyos_api::Task) -> buckyos_api::RunnerWriteEnvelope {
        let app_instance_id = match &task.executor {
            buckyos_api::TaskExecutor::App {
                app_instance_id, ..
            } => app_instance_id.clone(),
            _ => None,
        };
        buckyos_api::RunnerWriteEnvelope {
            task_id: task.task_id.clone(),
            app_instance_id,
            runner_epoch: task.runner_epoch,
            expected_revision: task.revision,
        }
    }

    async fn enable_safe_cancel(&self, task_id: &str) -> Result<(), RPCErrors> {
        let client = self.task_mgr_client().await?;
        let task = client.get_task(task_id).await?;
        client
            .update_control_profile(buckyos_api::UpdateControlProfileReq {
                envelope: Self::task_envelope(&task),
                profile: buckyos_api::TaskControlProfile {
                    pause: buckyos_api::ControlAvailability::Unavailable { reason: None },
                    resume: buckyos_api::ControlAvailability::Unavailable { reason: None },
                    cancel: buckyos_api::CancelCapability::Safe,
                    updated_at: buckyos_get_unix_timestamp() * 1000,
                },
            })
            .await?;
        Ok(())
    }

    async fn acknowledge_pending_cancel(&self, task_id: &str) -> Result<bool, RPCErrors> {
        let client = self.task_mgr_client().await?;
        let task = client.get_task(task_id).await?;
        let Some(pending) = task.pending_control.as_ref() else {
            return Ok(false);
        };
        if pending.action != buckyos_api::TaskControlAction::Cancel {
            return Ok(false);
        }
        client
            .ack_control(buckyos_api::AckControlReq {
                envelope: Self::task_envelope(&task),
                request_id: pending.request_id.clone(),
                applied: true,
                reject_reason: None,
            })
            .await?;
        Ok(true)
    }

    async fn disable_cancel(&self, task_id: &str, reason: &str) -> Result<(), RPCErrors> {
        let client = self.task_mgr_client().await?;
        let task = client.get_task(task_id).await?;
        client
            .update_control_profile(buckyos_api::UpdateControlProfileReq {
                envelope: Self::task_envelope(&task),
                profile: buckyos_api::TaskControlProfile {
                    pause: buckyos_api::ControlAvailability::Unavailable { reason: None },
                    resume: buckyos_api::ControlAvailability::Unavailable { reason: None },
                    cancel: buckyos_api::CancelCapability::Unavailable {
                        reason: Some(reason.to_string()),
                    },
                    updated_at: buckyos_get_unix_timestamp() * 1000,
                },
            })
            .await?;
        Ok(())
    }

    async fn run_start_task(
        &self,
        data: AppStartTaskData,
        task_id: String,
    ) -> Result<(), RPCErrors> {
        let client = self.system_config_client().await?;
        let request = data.request;
        let (spec_key, mut spec) = self
            .get_single_matching_spec(
                request.app_instance_id.app_id().as_str(),
                Some(request.app_instance_id.owner_user_id()),
            )
            .await?;

        if spec.state == ServiceState::Deleted {
            let error = RPCErrors::ReasonError(format!(
                "App `{}` has been deleted and can not be managed",
                request.app_instance_id
            ));
            return Err(error);
        }
        if spec.app_instance_id != request.app_instance_id {
            return Err(RPCErrors::ReasonError(
                "lifecycle task installation identity changed".to_string(),
            ));
        }
        let task_mgr = self.task_mgr_client().await?;
        task_mgr.runner_start(&task_id).await?;
        self.enable_safe_cancel(&task_id).await?;
        if self.acknowledge_pending_cancel(&task_id).await? {
            return Ok(());
        }

        let ready_instance_count = match request.action {
            AppLifecycleAction::Start => {
                task_mgr
                    .runner_progress(
                        &task_id,
                        Some(json!({"percent": 20.0, "action": "start"})),
                        Some("Setting desired state to running".to_string()),
                    )
                    .await?;
                spec.state = ServiceState::Running;
                Self::set_spec_at(&client, &spec_key, &spec).await?;
                let ready = if Self::should_wait_for_instance(&spec) {
                    self.wait_for_instance_ready(&spec).await?
                } else {
                    0
                };
                if self.acknowledge_pending_cancel(&task_id).await? {
                    return Ok(());
                }
                ready
            }
            AppLifecycleAction::Stop => {
                task_mgr
                    .runner_progress(
                        &task_id,
                        Some(json!({"percent": 20.0, "action": "stop"})),
                        Some("Setting desired state to stopped".to_string()),
                    )
                    .await?;
                spec.state = ServiceState::Stopped;
                Self::set_spec_at(&client, &spec_key, &spec).await?;
                self.wait_for_instances_removed(&spec).await?;
                if self.acknowledge_pending_cancel(&task_id).await? {
                    return Ok(());
                }
                0
            }
            AppLifecycleAction::Restart => {
                if request.restart_strategy == RestartStrategy::Rolling {
                    return Err(RPCErrors::ReasonError(
                        "rolling restart is not supported by the current deployment strategy"
                            .to_string(),
                    ));
                }
                task_mgr
                    .runner_progress(
                        &task_id,
                        Some(json!({"percent": 15.0, "action": "restart"})),
                        Some("Stopping current instances".to_string()),
                    )
                    .await?;
                spec.state = ServiceState::Stopped;
                Self::set_spec_at(&client, &spec_key, &spec).await?;
                self.wait_for_instances_removed(&spec).await?;
                if self.acknowledge_pending_cancel(&task_id).await? {
                    return Ok(());
                }
                task_mgr
                    .runner_progress(
                        &task_id,
                        Some(json!({"percent": 60.0, "action": "restart"})),
                        Some("Starting replacement instances".to_string()),
                    )
                    .await?;
                spec.state = ServiceState::Running;
                Self::set_spec_at(&client, &spec_key, &spec).await?;
                let ready = if Self::should_wait_for_instance(&spec) {
                    self.wait_for_instance_ready(&spec).await?
                } else {
                    0
                };
                if self.acknowledge_pending_cancel(&task_id).await? {
                    return Ok(());
                }
                ready
            }
        };

        task_mgr
            .runner_complete(
                &task_id,
                serde_json::to_value(AppLifecycleTaskResult {
                    app_instance_id: spec.app_instance_id.clone(),
                    action: request.action,
                    desired_state: spec.state.clone(),
                    ready_instance_count,
                    completed_at: buckyos_get_unix_timestamp(),
                })
                .map_err(|error| RPCErrors::ReasonError(error.to_string()))?,
            )
            .await?;
        info!(
            "start task {} completed for app `{}` user `{}`",
            task_id,
            spec.app_id(),
            spec.owner_user_id
        );
        Ok(())
    }

    async fn run_uninstall_task(
        &self,
        data: AppUninstallTaskData,
        task_id: String,
    ) -> Result<(), RPCErrors> {
        let client = self.system_config_client().await?;
        let request = data.request;
        let (spec_key, mut spec) = self
            .get_single_matching_spec(
                request.app_instance_id.app_id().as_str(),
                Some(request.app_instance_id.owner_user_id()),
            )
            .await?;
        if spec.app_instance_id != request.app_instance_id {
            return Err(RPCErrors::ReasonError(
                "uninstall task installation identity changed".to_string(),
            ));
        }

        let task_mgr = self.task_mgr_client().await?;
        task_mgr.runner_start(&task_id).await?;
        self.enable_safe_cancel(&task_id).await?;
        if self.acknowledge_pending_cancel(&task_id).await? {
            return Ok(());
        }
        task_mgr
            .runner_progress(
                &task_id,
                Some(json!({"percent": 15.0})),
                Some("Stopping app".to_string()),
            )
            .await?;

        spec.state = ServiceState::Stopped;
        Self::set_spec_at(&client, &spec_key, &spec).await?;
        self.wait_for_instances_removed(&spec).await?;
        if self.acknowledge_pending_cancel(&task_id).await? {
            return Ok(());
        }
        self.disable_cancel(
            &task_id,
            "uninstall has crossed the metadata deletion boundary",
        )
        .await?;

        task_mgr
            .runner_progress(
                &task_id,
                Some(json!({"percent": 55.0})),
                Some("Marking app as deleted".to_string()),
            )
            .await?;

        crate::app_install_deployer::request_node_removal(
            &client,
            &spec,
            &task_id,
            request.data_disposition,
        )
        .await?;
        Self::mark_spec_deleted(
            &client,
            &spec_key,
            &mut spec,
            request.creator_user_id.as_str(),
        )
        .await?;
        Self::log_spec_state_change(
            &spec,
            ServiceState::Deleted,
            format!("uninstall task {} wrote spec `{}`", task_id, spec_key).as_str(),
        );

        self.wait_for_instances_removed(&spec).await?;

        task_mgr
            .runner_progress(
                &task_id,
                Some(json!({"percent": 70.0})),
                Some("Releasing app storage".to_string()),
            )
            .await?;
        let owner = request.app_instance_id.owner_user_id();
        let app_id = request.app_instance_id.app_id().as_str();
        let weights = crate::model_apps::weights_of_spec(&spec).await;
        crate::buckets::PackageBuckets::zone()
            .release(owner, app_id, None)
            .await?;
        if let Some(content) = weights {
            crate::model_apps::release_weights_unless_used(&content).await;
        }
        crate::buckets::release_app_buckets(
            owner,
            app_id,
            request.data_disposition == AppDataDisposition::Retain,
        )
        .await?;

        task_mgr
            .runner_progress(
                &task_id,
                Some(json!({"percent": 80.0})),
                Some("Removing the app from its nodes".to_string()),
            )
            .await?;
        let (deleted_paths, removal_pending_nodes) =
            crate::app_install_deployer::await_node_removal(&client, &spec, &task_id).await?;

        task_mgr
            .runner_complete(
                &task_id,
                serde_json::to_value(AppUninstallTaskResult {
                    app_instance_id: spec.app_instance_id.clone(),
                    data_disposition: request.data_disposition,
                    deleted_paths,
                    completed_at: buckyos_get_unix_timestamp(),
                    removal_pending_nodes,
                })
                .map_err(|error| RPCErrors::ReasonError(error.to_string()))?,
            )
            .await?;
        info!(
            "uninstall task {} completed for app `{}` user `{}`",
            task_id,
            spec.app_id(),
            spec.owner_user_id
        );
        Ok(())
    }

    fn build_deletion_manifest(spec: &AppServiceSpec) -> AppDeletionManifest {
        crate::app_install_deployer::app_deletion_manifest(spec)
    }

    pub async fn uninstall_app(
        &self,
        spec: &AppServiceSpec,
        selector: &str,
        data_disposition: AppDataDisposition,
        creator_user_id: &str,
        creator_app_id: &str,
        idempotency_key: &str,
    ) -> Result<String, RPCErrors> {
        self.ensure_runtime_has_no_agent_bindings(&spec.app_instance_id)
            .await?;
        let data = AppUninstallTaskData {
            schema_version: APP_INSTALL_SCHEMA_VERSION,
            request: AppUninstallTaskRequest {
                selector: selector.to_string(),
                app_instance_id: spec.app_instance_id.clone(),
                creator_user_id: creator_user_id.to_string(),
                creator_app_id: creator_app_id.to_string(),
                idempotency_key: idempotency_key.to_string(),
                data_disposition,
                deletion_manifest: Self::build_deletion_manifest(spec),
            },
            progress: None,
            result: None,
            error: None,
        };
        let (task_id, _root_id) = self
            .create_task(
                format!("Uninstall app {}", spec.app_doc.show_name),
                UNINSTALL_TASK_TYPE,
                task_data_value(data)?,
                creator_user_id,
                creator_app_id,
                idempotency_key,
            )
            .await?;
        Ok(task_id)
    }

    pub async fn lifecycle_app(
        &self,
        spec: &AppServiceSpec,
        selector: &str,
        action: AppLifecycleAction,
        restart_strategy: RestartStrategy,
        creator_user_id: &str,
        creator_app_id: &str,
        idempotency_key: &str,
    ) -> Result<String, RPCErrors> {
        let data = AppStartTaskData {
            schema_version: APP_INSTALL_SCHEMA_VERSION,
            request: AppStartTaskRequest {
                selector: selector.to_string(),
                app_instance_id: spec.app_instance_id.clone(),
                creator_user_id: creator_user_id.to_string(),
                creator_app_id: creator_app_id.to_string(),
                idempotency_key: idempotency_key.to_string(),
                action,
                restart_strategy,
            },
            progress: None,
            result: None,
            error: None,
        };
        let (task_id, _root_id) = self
            .create_task(
                format!("{:?} app {}", action, spec.app_doc.show_name),
                START_TASK_TYPE,
                task_data_value(data)?,
                creator_user_id,
                creator_app_id,
                idempotency_key,
            )
            .await?;
        Ok(task_id)
    }

    async fn release_mutation(&self, app_instance_id: &buckyos_api::AppInstanceId, task_id: &str) {
        let Ok(client) = self.system_config_client().await else {
            return;
        };
        let key = format!("services/control_panel/app_mutations/{app_instance_id}");
        let Ok(current) = client.get(&key).await else {
            return;
        };
        let owned = serde_json::from_str::<Value>(&current.value)
            .ok()
            .and_then(|value| {
                value
                    .get("task_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .as_deref()
            == Some(task_id);
        if owned {
            let mut actions = HashMap::new();
            actions.insert(key.clone(), KVAction::Remove);
            let _ = client.exec_tx(actions, Some((key, current.version))).await;
        }
    }

    pub fn spawn_lifecycle_task(&self, task_id: String) {
        let installer = self.clone();
        tokio::spawn(async move {
            {
                let mut running = installer.running_lifecycle_tasks.lock().await;
                if !running.insert(task_id.clone()) {
                    return;
                }
            }
            let result = installer.run_persisted_lifecycle_task(&task_id).await;
            if let Err(error) = result {
                warn!("lifecycle task {} failed: {}", task_id, error);
                if let Ok(task_mgr) = installer.task_mgr_client().await {
                    let _ = task_mgr
                        .runner_fail(&task_id, "app_lifecycle_failed", error.to_string(), None)
                        .await;
                }
            }
            if let Ok(task_mgr) = installer.task_mgr_client().await {
                if let Ok(task) = task_mgr.get_task(&task_id).await {
                    let app_instance_id = if task.schema_id == APP_START_TASK_SCHEMA_ID {
                        serde_json::from_value::<AppStartTaskData>(task.input)
                            .ok()
                            .map(|data| data.request.app_instance_id)
                    } else {
                        serde_json::from_value::<AppUninstallTaskData>(task.input)
                            .ok()
                            .map(|data| data.request.app_instance_id)
                    };
                    if let Some(app_instance_id) = app_instance_id {
                        installer.release_mutation(&app_instance_id, &task_id).await;
                    }
                }
            }
            installer
                .running_lifecycle_tasks
                .lock()
                .await
                .remove(&task_id);
        });
    }

    async fn run_persisted_lifecycle_task(&self, task_id: &str) -> Result<(), RPCErrors> {
        let task = self.task_mgr_client().await?.get_task(task_id).await?;
        if task.phase.is_terminal() {
            return Ok(());
        }
        match task.schema_id.as_str() {
            APP_START_TASK_SCHEMA_ID => {
                let data: AppStartTaskData =
                    serde_json::from_value(task.input).map_err(|error| {
                        RPCErrors::ReasonError(format!("invalid lifecycle task input: {error}"))
                    })?;
                self.run_start_task(data, task_id.to_string()).await
            }
            APP_UNINSTALL_TASK_SCHEMA_ID => {
                let data: AppUninstallTaskData =
                    serde_json::from_value(task.input).map_err(|error| {
                        RPCErrors::ReasonError(format!("invalid uninstall task input: {error}"))
                    })?;
                self.run_uninstall_task(data, task_id.to_string()).await
            }
            other => Err(RPCErrors::ReasonError(format!(
                "unsupported lifecycle schema `{other}`"
            ))),
        }
    }

    pub fn start_lifecycle_runner(&self) {
        let installer = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                let Ok(client) = installer.task_mgr_client().await else {
                    continue;
                };
                for schema_id in [APP_START_TASK_SCHEMA_ID, APP_UNINSTALL_TASK_SCHEMA_ID] {
                    let mut cursor = None;
                    loop {
                        let Ok(page) = client
                            .list_tasks(buckyos_api::ListTasksReq {
                                schema_id: Some(schema_id.to_string()),
                                runner_app_id: Some(
                                    buckyos_api::CONTROL_PANEL_SERVICE_NAME.to_string(),
                                ),
                                cursor: cursor.clone(),
                                limit: Some(100),
                                ..Default::default()
                            })
                            .await
                        else {
                            break;
                        };
                        for task in page.tasks {
                            if !task.phase.is_terminal()
                                && matches!(task.phase, TaskPhase::Accepted | TaskPhase::Running)
                            {
                                installer.spawn_lifecycle_task(task.task_id);
                            }
                        }
                        cursor = page.next_cursor;
                        if cursor.is_none() {
                            break;
                        }
                    }
                }
            }
        });
    }

    pub(crate) fn published_pikg_meta(file: &mut FileObject, final_doc: &AppDoc, app_doc_object_id: &ObjId) {
        file.content_obj.author = final_doc.author.to_string();
        file.content_obj.owner = final_doc.owner.clone();
        file.meta.insert("version".to_string(), json!(final_doc.version));
        file.meta.insert("app_type".to_string(), json!(final_doc.get_app_type().to_string()));
        file.meta.insert("app_doc_id".to_string(), json!(app_doc_object_id.to_string()));
    }

    pub(crate) fn set_sub_pkg_desc(
        app_doc: &mut AppDoc,
        key: &str,
        desc: SubPkgDesc,
    ) -> Result<(), RPCErrors> {
        match key {
            "amd64_docker_image" => app_doc.pkg_list.amd64_docker_image = Some(desc),
            "aarch64_docker_image" => app_doc.pkg_list.aarch64_docker_image = Some(desc),
            "amd64_win_app" => app_doc.pkg_list.amd64_win_app = Some(desc),
            "aarch64_win_app" => app_doc.pkg_list.aarch64_win_app = Some(desc),
            "aarch64_apple_app" => app_doc.pkg_list.aarch64_apple_app = Some(desc),
            "amd64_apple_app" => app_doc.pkg_list.amd64_apple_app = Some(desc),
            "script" => app_doc.pkg_list.script = Some(desc),
            "web" => app_doc.pkg_list.web = Some(desc),
            "agent" => app_doc.pkg_list.agent = Some(desc),
            "agent_skills" => app_doc.pkg_list.agent_skills = Some(desc),
            other => {
                app_doc.pkg_list.others.insert(other.to_string(), desc);
            }
        }
        Ok(())
    }
}

use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCRequest, RPCResponse, RPCResult};

#[derive(Debug, Clone)]
pub(crate) struct InternalInstallOutcome {
    pub action: String,
    pub task_id: Option<String>,
    pub app_instance_id: buckyos_api::AppInstanceId,
    pub plan_fingerprint: String,
}

/// Why control_panel installs a PIKG on its own behalf. The intent is part of
/// the immutable task identity, so a rebuilt Agent runtime never replays the
/// task of an earlier Agent that used the same name.
#[derive(Debug, Clone, Copy)]
pub(crate) enum InternalInstall<'a> {
    Preinstall,
    /// `supersedes`: the failed runtime install this attempt replaces, so a
    /// retry gets its own task instead of colliding with the failed one.
    AgentRuntime {
        agent_doc_object_id: &'a ObjId,
        supersedes: Option<&'a str>,
    },
}

impl InternalInstall<'_> {
    fn material(&self) -> Value {
        match self {
            Self::Preinstall => json!({ "kind": "preinstall" }),
            Self::AgentRuntime {
                agent_doc_object_id,
                supersedes,
            } => json!({
                "kind": "agent_runtime",
                "agent_doc_object_id": agent_doc_object_id,
                "supersedes": supersedes,
            }),
        }
    }

    fn origin(&self) -> AppSubmitOrigin {
        match self {
            Self::Preinstall => AppSubmitOrigin::Preinstall,
            Self::AgentRuntime { .. } => AppSubmitOrigin::AgentRuntime,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppSubmitOrigin {
    Rpc,
    Preinstall,
    AgentRuntime,
    /// `apps.rollback`: the kept previous version, the only allowed downgrade (I9).
    Rollback,
    /// `apps.reconfigure`: the installed AppDoc with new parameters (M3).
    Reconfigure,
}

impl AppSubmitOrigin {
    fn admission(self) -> buckyos_api::AdmissionOrigin {
        match self {
            Self::Rpc | Self::Rollback | Self::Reconfigure => buckyos_api::AdmissionOrigin::User,
            Self::Preinstall => buckyos_api::AdmissionOrigin::Preinstall,
            Self::AgentRuntime => buckyos_api::AdmissionOrigin::AgentRuntime,
        }
    }

    fn is_internal(self) -> bool {
        matches!(self, Self::Preinstall | Self::AgentRuntime)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppSubmitRoute {
    Install,
    RegisterAgentTemplate,
    /// An `aiws` package goes into the submitter's AI Workspace control library (`aiws_pkg.rs`).
    RegisterAiwsPackage,
    Reject,
    /// An `ext_tools` package is no App in any case: it reaches the Repo through `ext_tools.import`.
    RejectExtTools,
    /// A skill package lands on one Agent through that Agent's `skills.install_plan` / `skills.install`.
    RejectAgentSkills,
}

/// Agent PIKGs submitted by users register templates; only the internally
/// constructed Agent runtime App is deployed as an Agent App.
pub(crate) fn app_submit_route(app_type: AppType, origin: AppSubmitOrigin) -> AppSubmitRoute {
    match (app_type, origin) {
        (AppType::Agent, AppSubmitOrigin::Rpc) => AppSubmitRoute::RegisterAgentTemplate,
        (AppType::Agent, AppSubmitOrigin::AgentRuntime) => AppSubmitRoute::Install,
        (AppType::Agent, _) => AppSubmitRoute::Reject,
        (AppType::Aiws, AppSubmitOrigin::Rpc) => AppSubmitRoute::RegisterAiwsPackage,
        (AppType::Aiws, _) => AppSubmitRoute::Reject,
        (AppType::ExtTools, _) => AppSubmitRoute::RejectExtTools,
        (AppType::AgentSkills, _) => AppSubmitRoute::RejectAgentSkills,
        (_, AppSubmitOrigin::AgentRuntime) => AppSubmitRoute::Reject,
        _ => AppSubmitRoute::Install,
    }
}

impl ControlPanelServer {
    pub(crate) fn resolve_target_user_id(req: &RPCRequest, principal: &RpcAuthPrincipal) -> String {
        Self::param_str(req, "owner_user_id").unwrap_or_else(|| principal.owner_user_id.clone())
    }

    fn requested_app_owner(
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
        selector: &str,
    ) -> String {
        Self::param_str(req, "owner_user_id")
            .or_else(|| {
                selector
                    .parse::<AppInstanceId>()
                    .ok()
                    .map(|value| value.owner_user_id().to_string())
            })
            .unwrap_or_else(|| principal.owner_user_id.clone())
    }

    /// `app.publish { staging_handle }` (S1): the same as `apps.shelf.publish` — an administrator puts a staged
    /// package of any type into this Zone's Repo as their own (`local`) content. There is no server-directory input.
    pub(crate) async fn handle_app_publish(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        self.handle_apps_shelf_publish(req, principal).await
    }

    fn principal_is_admin(principal: &RpcAuthPrincipal) -> bool {
        principal.user_type.is_privileged()
    }

    fn require_install_scope(
        principal: &RpcAuthPrincipal,
        target_user: &str,
    ) -> Result<(), RPCErrors> {
        if principal.username == target_user || Self::principal_is_admin(principal) {
            Ok(())
        } else {
            Err(RPCErrors::ReasonError(
                "only admin can install for another user".to_string(),
            ))
        }
    }

    fn require_app_lifecycle_scope(
        principal: &RpcAuthPrincipal,
        spec: &AppServiceSpec,
    ) -> Result<(), RPCErrors> {
        if spec.owner_user_id == principal.username || Self::principal_is_admin(principal) {
            Ok(())
        } else {
            Err(RPCErrors::NoPermission(
                "only the app owner or an admin can manage this app".to_string(),
            ))
        }
    }

    pub(crate) fn install_error_to_rpc(error: buckyos_api::InstallError) -> RPCErrors {
        RPCErrors::ReasonError(serde_json::to_string(&error).unwrap_or_else(|_| error.to_string()))
    }

    pub(crate) fn parse_install_source(
        req: &RPCRequest,
    ) -> Result<buckyos_api::InstallSource, RPCErrors> {
        if let Some(value) = req.params.get("source") {
            return serde_json::from_value(value.clone())
                .map_err(|error| RPCErrors::ParseRequestError(format!("invalid source: {error}")));
        }
        if let Some(staging_handle) = Self::param_str(req, "staging_handle") {
            return Ok(buckyos_api::InstallSource::local_pikg(staging_handle));
        }
        let identifier = Self::require_param_str(req, "identifier")?;
        Ok(buckyos_api::InstallSource::identifier(
            identifier,
            Self::param_str(req, "referrer"),
        ))
    }

    fn merged_install_options(req: &RPCRequest) -> Result<Value, RPCErrors> {
        let mut options = req
            .params
            .get("options")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let options_map = options
            .as_object_mut()
            .ok_or_else(|| RPCErrors::ParseRequestError("options must be an object".to_string()))?;
        for key in buckyos_api::INSTALL_SERVER_OPTIONS {
            options_map.remove(key);
        }
        if let Some(target) = req.params.get("target") {
            options_map.insert("target".to_string(), target.clone());
        }
        if let Some(install_params) = req.params.get("install_params") {
            options_map.insert("install_params".to_string(), install_params.clone());
        }
        Ok(options)
    }

    async fn authorize_staging_source(
        token: Option<&str>,
        source: &ObjId,
    ) -> Result<(), RPCErrors> {
        let token = token
            .filter(|token| !token.trim().is_empty())
            .ok_or_else(|| {
                RPCErrors::ReasonError("PIKG input requires the original caller token".into())
            })?;
        let runtime = get_buckyos_api_runtime()?;
        let endpoint = runtime
            .get_zone_service_url(buckyos_api::NFS_SERVER_SERVICE_NAME, false)
            .await?;
        let mut url = reqwest::Url::parse(&endpoint)
            .map_err(|_| RPCErrors::ReasonError("invalid NDM authorization endpoint".into()))?;
        url.set_path("/ndm/v1/store/get_object");
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| RPCErrors::ReasonError("NDM authorization unavailable".into()))?;
        let response = client
            .post(url)
            .bearer_auth(token)
            .json(&serde_json::json!({ "obj_id": source.to_string() }))
            .send()
            .await
            .map_err(|_| RPCErrors::ReasonError("NDM authorization unavailable".into()))?;
        if !response.status().is_success() {
            return Err(RPCErrors::ReasonError(
                "PIKG source is not readable by the authenticated caller".into(),
            ));
        }
        Ok(())
    }

    /// `apps.staging.finalize`: exactly one of `source_obj_id` (a FileObject the caller may read), `local_file_id`
    /// (a file dropped in `incoming/`) or `zone_path` (a file of the Zone, read with the caller's token: I7);
    /// `source: { kind, referrer?, curator?, note? }` says where the package came from (I12).
    pub(crate) async fn handle_apps_staging_finalize(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let source_raw = Self::param_str(&req, "source_obj_id");
        let local_file_id = Self::param_str(&req, "local_file_id");
        let zone_path = Self::param_str(&req, "zone_path");
        if [source_raw.is_some(), local_file_id.is_some(), zone_path.is_some()]
            .iter()
            .filter(|given| **given)
            .count()
            != 1
        {
            return Err(RPCErrors::ParseRequestError(
                "provide exactly one of source_obj_id (FileObject), local_file_id or zone_path".to_string(),
            ));
        }
        let digest = Self::param_str(&req, "pikg_digest");
        let size = req.params.get("size").and_then(Value::as_u64);
        let purpose = match Self::param_str(&req, "purpose").as_deref() {
            None | Some("inspect") => buckyos_api::PikgStagingPurpose::Inspect,
            Some("install") => buckyos_api::PikgStagingPurpose::Install,
            Some(other) => {
                return Err(RPCErrors::ParseRequestError(format!(
                    "invalid staging purpose `{other}`"
                )))
            }
        };
        let default_kind = if zone_path.is_some() {
            buckyos_api::pikg_trust::PikgSourceKind::ZoneFile
        } else {
            buckyos_api::pikg_trust::PikgSourceKind::Upload
        };
        let origin = match req.params.get("source").filter(|value| !value.is_null()) {
            Some(value) => serde_json::from_value::<buckyos_api::pikg_trust::PikgSourceRecord>(value.clone())
                .map_err(|error| {
                    RPCErrors::ParseRequestError(format!(
                        "source must be {{ kind, referrer?, curator?, note? }}: {error}"
                    ))
                })?,
            None => buckyos_api::pikg_trust::PikgSourceRecord {
                kind: default_kind,
                ..Default::default()
            },
        };
        if matches!(
            origin.kind,
            buckyos_api::pikg_trust::PikgSourceKind::System
        ) {
            return Err(RPCErrors::ParseRequestError(
                "source kind `system` is the system's own".to_string(),
            ));
        }
        let require_size = || {
            size.ok_or_else(|| {
                RPCErrors::ParseRequestError("size must be an unsigned integer".to_string())
            })
        };
        let runtime = get_buckyos_api_runtime()?;
        let metadata = if let Some(file_id) = local_file_id {
            self.staging_store
                .finalize_local_file(
                    &file_id,
                    digest.as_deref().ok_or_else(|| {
                        RPCErrors::ParseRequestError("local_file_id requires pikg_digest".into())
                    })?,
                    require_size()?,
                    principal.username.as_str(),
                    principal.authenticated_app_id.as_str(),
                    &runtime.zone_id,
                    purpose,
                    origin,
                )
                .await?
        } else if let Some(zone_path) = zone_path {
            let token = req
                .token
                .as_deref()
                .filter(|token| !token.trim().is_empty())
                .ok_or_else(|| {
                    RPCErrors::ReasonError("zone_path requires the original caller token".into())
                })?;
            self.staging_store
                .finalize_zone_path(
                    &zone_path,
                    token,
                    digest.as_deref(),
                    principal.username.as_str(),
                    principal.authenticated_app_id.as_str(),
                    &runtime.zone_id,
                    purpose,
                    origin,
                )
                .await?
        } else {
            let source = ObjId::new(source_raw.as_deref().unwrap()).map_err(|error| {
                RPCErrors::ParseRequestError(format!("invalid source_obj_id: {error}"))
            })?;
            Self::authorize_staging_source(req.token.as_deref(), &source).await?;
            self.staging_store
                .finalize_named_object(
                    &source,
                    digest.as_deref(),
                    require_size()?,
                    principal.username.as_str(),
                    principal.authenticated_app_id.as_str(),
                    &runtime.zone_id,
                    purpose,
                    origin,
                )
                .await?
        };
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::to_value(metadata).map_err(|error| {
                RPCErrors::ReasonError(format!("serialize staging metadata failed: {error}"))
            })?),
            req.seq,
        ))
    }

    pub(crate) async fn handle_apps_staging_status(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let handle = Self::require_param_str(&req, "staging_handle")?;
        let runtime = get_buckyos_api_runtime()?;
        let metadata = self
            .staging_store
            .status(
                handle.as_str(),
                principal.username.as_str(),
                principal.authenticated_app_id.as_str(),
                &runtime.zone_id,
            )
            .await?;
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::to_value(metadata).map_err(|error| {
                RPCErrors::ReasonError(format!("serialize staging metadata failed: {error}"))
            })?),
            req.seq,
        ))
    }

    pub(crate) async fn handle_apps_staging_release(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let handle = Self::require_param_str(&req, "staging_handle")?;
        let runtime = get_buckyos_api_runtime()?;
        let metadata = self
            .staging_store
            .release(
                handle.as_str(),
                principal.username.as_str(),
                principal.authenticated_app_id.as_str(),
                &runtime.zone_id,
                None,
            )
            .await?;
        self.staging_store.gc().await?;
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::to_value(metadata).map_err(|error| {
                RPCErrors::ReasonError(format!("serialize staging metadata failed: {error}"))
            })?),
            req.seq,
        ))
    }

    async fn inspect_from_rpc(
        &self,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
        task_type: &str,
        planning_task_id: Option<String>,
        policy: InstallPolicy,
    ) -> Result<buckyos_api::InstallInspection, RPCErrors> {
        let source = Self::parse_install_source(req)?;
        let owner_user_id = Self::resolve_target_user_id(req, principal);
        Self::require_install_scope(principal, owner_user_id.as_str())?;
        let options = Self::merged_install_options(req)?;
        self.install_engine
            .inspect_request(
                buckyos_api::AppInstallTaskRequest {
                    source,
                    creator_user_id: principal.username.clone(),
                    creator_app_id: principal.authenticated_app_id.clone(),
                    owner_user_id,
                    idempotency_key: "inspect-only".to_string(),
                    submitted_plan: None,
                    approved_plan_fingerprint: None,
                    policy,
                    options: Some(options),
                },
                task_type,
                planning_task_id,
            )
            .await
            .map_err(Self::install_error_to_rpc)
    }

    /// The product decides what may be added, by who asks (App kinds only: the other types are no App).
    async fn apply_user_admission(
        inspection: &mut buckyos_api::InstallInspection,
    ) -> Result<(), RPCErrors> {
        if !matches!(
            inspection.plan.app_doc.get_app_type(),
            AppType::Web | AppType::AppService | AppType::Model
        ) {
            return Ok(());
        }
        let app_doc = inspection.plan.app_doc.clone();
        let product = crate::product::current_product().await?;
        let own_script = crate::product::own_script_facts(
            &product,
            &app_doc,
            &inspection.plan.owner_user_id,
            None,
        )
        .await?;
        crate::product::apply_admission(
            &product,
            &app_doc,
            buckyos_api::AdmissionOrigin::User,
            own_script.facts(),
            inspection,
        );
        Ok(())
    }

    /// The inspection with what the front door adds (G4): levels, landing, high-risk parameters, standards,
    /// whether the caller may install it and its size against the limit of its type.
    pub(crate) async fn inspect_response(
        &self,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
        task_type: &str,
        planning_task_id: Option<String>,
        origin: AppSubmitOrigin,
    ) -> Result<Value, RPCErrors> {
        let mut facts = self.package_facts(req, principal, origin).await?;
        let mut inspection = self
            .inspect_from_rpc(req, principal, task_type, planning_task_id, facts.policy)
            .await?;
        facts.settle_identifier_trust(&inspection);
        Self::apply_user_admission(&mut inspection).await?;
        let summary = self
            .inspect_summary(&facts, &inspection, principal, origin)
            .await?;
        let mut value = serde_json::to_value(&inspection).map_err(|error| {
            RPCErrors::ReasonError(format!("serialize inspection failed: {error}"))
        })?;
        let extra = serde_json::to_value(summary).map_err(|error| {
            RPCErrors::ReasonError(format!("serialize inspection summary failed: {error}"))
        })?;
        if let (Some(target), Value::Object(extra)) = (value.as_object_mut(), extra) {
            target.extend(extra);
        }
        Ok(value)
    }

    fn inspected_installed_app(value: &Value) -> bool {
        let landing = &value["landing"];
        landing["kind"].as_str() == Some("app")
            && landing["installed"].is_object()
            && value["plan"]["plan_use"].as_str() == Some("FRESH_INSTALL")
    }

    /// apps.inspect: side-effect-free default plan + dynamic inspection, for every package type.
    pub(crate) async fn handle_apps_inspect(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let action = Self::param_str(&req, "action");
        let task_type = if action.as_deref() == Some("upgrade") {
            buckyos_api::TASK_DATA_TYPE_APP_UPDATE
        } else {
            buckyos_api::TASK_DATA_TYPE_APP_INSTALL
        };
        let mut value = self
            .inspect_response(&req, principal, task_type, None, AppSubmitOrigin::Rpc)
            .await?;
        // A package of an App that is already installed is its upgrade (rule 4): plan it as one unless the caller
        // said which it wants.
        if action.is_none() && Self::inspected_installed_app(&value) {
            value = self
                .inspect_response(
                    &req,
                    principal,
                    buckyos_api::TASK_DATA_TYPE_APP_UPDATE,
                    None,
                    AppSubmitOrigin::Rpc,
                )
                .await?;
        }
        Ok(RPCResponse::new(RPCResult::Success(value), req.seq))
    }

    /// apps.plan.recompute: recompute target/params on the authoritative source.
    pub(crate) async fn handle_apps_plan_recompute(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let previous: buckyos_api::InstallPlan = serde_json::from_value(
            req.params
                .get("plan")
                .cloned()
                .ok_or_else(|| RPCErrors::ParseRequestError("plan is required".to_string()))?,
        )
        .map_err(|error| RPCErrors::ParseRequestError(format!("invalid plan: {error}")))?;
        if previous.schema_version != buckyos_api::APP_INSTALL_SCHEMA_VERSION
            || !previous.fingerprint_is_valid()
        {
            return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Inspect,
                buckyos_api::InstallErrorCode::PlanStale,
                false,
                "plan schema or fingerprint is invalid",
            )));
        }
        let task_type = if previous.plan_use == buckyos_api::InstallPlanUse::Upgrade {
            buckyos_api::TASK_DATA_TYPE_APP_UPDATE
        } else {
            buckyos_api::TASK_DATA_TYPE_APP_INSTALL
        };
        let value = self
            .inspect_response(
                &req,
                principal,
                task_type,
                Some(previous.task_id.clone()),
                AppSubmitOrigin::Rpc,
            )
            .await?;
        let inspection: buckyos_api::InstallInspection = serde_json::from_value(json!({
            "schema_version": value["schema_version"],
            "plan": value["plan"],
            "resolution_status": value["resolution_status"],
            "status": value["status"],
        }))
        .map_err(|error| RPCErrors::ReasonError(format!("reread inspection failed: {error}")))?;
        if inspection.plan.app.did != previous.app.did
            || inspection.plan.app_instance_id != previous.app_instance_id
            || inspection.plan.source_identity != previous.source_identity
        {
            return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Inspect,
                buckyos_api::InstallErrorCode::PlanStale,
                false,
                "source identity or installation scope changed while recomputing plan",
            )));
        }
        Ok(RPCResponse::new(RPCResult::Success(value), req.seq))
    }

    pub(crate) async fn handle_apps_install_status(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let task_id = Self::parse_task_id(&req)?;
        let status = self
            .install_engine
            .status(
                task_id.as_str(),
                principal.username.as_str(),
                Self::principal_is_admin(principal),
            )
            .await
            .map_err(Self::install_error_to_rpc)?;
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::to_value(status).map_err(|error| {
                RPCErrors::ReasonError(format!("serialize install status failed: {error}"))
            })?),
            req.seq,
        ))
    }

    async fn update_availability_and_inspection_for_spec(
        &self,
        spec: &AppServiceSpec,
        principal: &RpcAuthPrincipal,
    ) -> Result<(AppUpdateAvailability, buckyos_api::InstallInspection), RPCErrors> {
        Self::require_app_lifecycle_scope(principal, spec)?;
        let inspection = self
            .install_engine
            .inspect_request(
                buckyos_api::AppInstallTaskRequest {
                    source: buckyos_api::InstallSource::identifier(spec.app_did.to_string(), None),
                    creator_user_id: principal.username.clone(),
                    creator_app_id: principal.authenticated_app_id.clone(),
                    owner_user_id: spec.owner_user_id.clone(),
                    idempotency_key: format!("availability:{}", spec.app_instance_id),
                    submitted_plan: None,
                    approved_plan_fingerprint: None,
                    policy: InstallPolicy::Normal,
                    options: None,
                },
                buckyos_api::TASK_DATA_TYPE_APP_UPDATE,
                None,
            )
            .await
            .map_err(Self::install_error_to_rpc)?;
        let plan = &inspection.plan;
        let permissions_added = plan
            .install_params
            .permissions
            .iter()
            .filter(|permission| {
                // 通知默认开、随时可关，不要求重新确认。
                permission.scope_path != buckyos_api::APP_PERMISSION_NOTIFY
                    && !spec.permission.iter().any(|installed| {
                        installed.scope_path == permission.scope_path
                            && installed.actions == permission.actions
                    })
            })
            .cloned()
            .collect::<Vec<_>>();
        let target_compatible =
            inspection.status.readiness.target == buckyos_api::ReadinessState::Ready;
        let state = if inspection.resolution_status.document_status.is_terminal() {
            AppUpdateState::IdentityRevoked
        } else if !inspection
            .resolution_status
            .is_trust_ready(InstallPolicy::Normal)
        {
            AppUpdateState::TrustResolutionRequired
        } else if !target_compatible {
            AppUpdateState::IncompatibleTarget
        } else if !permissions_added.is_empty() {
            AppUpdateState::PermissionReconfirmRequired
        } else if spec.deployment.app_doc_object_id == plan.app.object_id {
            AppUpdateState::UpToDate
        } else {
            AppUpdateState::UpdateAvailable
        };
        let record_key =
            buckyos_api::install_record_key(spec.owner_user_id.as_str(), spec.app_id());
        let installed_document_version = match self
            .app_installer
            .system_config_client()
            .await?
            .get(&record_key)
            .await
        {
            Ok(value) => serde_json::from_str::<buckyos_api::InstallRecord>(&value.value)
                .ok()
                .and_then(|record| record.resolution.document_version),
            Err(_) => None,
        };
        let availability = AppUpdateAvailability {
            app_did: spec.app_did.clone(),
            app_instance_id: spec.app_instance_id.clone(),
            state,
            installed_app_doc_id: Some(spec.deployment.app_doc_object_id.clone()),
            resolved_app_doc_id: Some(plan.app.object_id.clone()),
            installed_document_version,
            resolved_document_version: plan.resolution.document_version,
            installed_version: Some(spec.app_doc.version.clone()),
            resolved_version: Some(plan.app.version.clone()),
            did_resolution: Some(inspection.resolution_status.clone()),
            permissions_added,
            target_compatible: Some(target_compatible),
            checked_at: buckyos_get_unix_timestamp(),
            doc_state: buckyos_api::AppDocState::of(
                inspection.resolution_status.document_status,
            ),
        };
        Ok((availability, inspection))
    }

    async fn update_availability_for_spec(
        &self,
        spec: &AppServiceSpec,
        principal: &RpcAuthPrincipal,
    ) -> Result<AppUpdateAvailability, RPCErrors> {
        self.update_availability_and_inspection_for_spec(spec, principal)
            .await
            .map(|(availability, _)| availability)
    }

    pub(crate) async fn handle_apps_update_availability(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let is_batch = req.params.get("selector").is_none()
            && req.params.get("app_instance_id").is_none()
            && req.params.get("app_did").is_none()
            && req.params.get("identifier").is_none();
        let mut results = Vec::new();
        if is_batch {
            let user_id = Self::param_str(&req, "owner_user_id")
                .unwrap_or_else(|| principal.owner_user_id.clone());
            Self::require_install_scope(principal, user_id.as_str())?;
            for (installation, _) in Self::app_availability_resolver()
                .await?
                .list_user_installations(user_id.as_str())
                .await?
            {
                if Self::require_app_lifecycle_scope(principal, &installation.spec).is_ok() {
                    match self
                        .update_availability_for_spec(&installation.spec, principal)
                        .await
                    {
                        Ok(result) => {
                            results.push(serde_json::to_value(result).unwrap_or(Value::Null))
                        }
                        Err(error) => results.push(json!({
                            "app_instance_id": installation.spec.app_instance_id,
                            "state": "UNKNOWN",
                            "error": error.to_string(),
                        })),
                    }
                }
            }
        } else {
            let installation = self.resolve_app_selector(&req, principal).await?;
            results.push(
                serde_json::to_value(
                    self.update_availability_for_spec(&installation.spec, principal)
                        .await?,
                )
                .map_err(|error| RPCErrors::ReasonError(error.to_string()))?,
            );
        }
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "batch": is_batch,
                "total": results.len(),
                "items": results,
            })),
            req.seq,
        ))
    }

    async fn find_update_batch_replay(
        &self,
        principal: &RpcAuthPrincipal,
        idempotency_key: &str,
    ) -> Result<Option<buckyos_api::Task>, RPCErrors> {
        let client = self.app_installer.task_mgr_client().await?;
        let page = client
            .list_tasks(buckyos_api::ListTasksReq {
                creator_user_id: Some(principal.username.clone()),
                creator_app_id: Some(principal.authenticated_app_id.clone()),
                idempotency_key: Some(idempotency_key.to_string()),
                schema_id: Some(APP_UPDATE_BATCH_TASK_SCHEMA_ID.to_string()),
                include_archived: true,
                limit: Some(1),
                ..Default::default()
            })
            .await?;
        match page.tasks.first() {
            Some(summary) => Ok(Some(client.get_task(&summary.task_id).await?)),
            None => Ok(None),
        }
    }

    /// `apps.upgrade { selector: "<app>" | { app_instance_id } | { app_id }, owner_user_id?, idempotency_key? }`:
    /// one `app.update` task from the App's catalog DID. It resolves and plans the new version, then waits for the
    /// administrator's approval (`apps.install.confirm`, which needs sudo); nothing is committed before that, so
    /// creating it needs an administrator but no sudo. Answers `{ action: "upgrade", task_id, app_instance_id,
    /// app_did, waiting_for: "approval" }`, `{ action: "replay", task_id, … }`, or `{ action: "<state>", task_id:
    /// null, availability }` when there is nothing to upgrade to.
    async fn upgrade_one(
        &self,
        req: RPCRequest,
        principal: &RpcAuthPrincipal,
    ) -> Result<RPCResponse, RPCErrors> {
        crate::app_install_frontdoor::require_package_actor(
            principal,
            crate::app_install_frontdoor::PackageChange::PLAN,
        )?;
        let selector = match req.params.get("selector") {
            Some(Value::String(selector)) => selector.clone(),
            Some(Value::Object(map)) => map
                .get("app_instance_id")
                .or_else(|| map.get("app_id"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| {
                    RPCErrors::ParseRequestError(
                        "selector must be { app_instance_id } or { app_id }".to_string(),
                    )
                })?,
            _ => {
                return Err(RPCErrors::ParseRequestError(
                    "selector must be a string or { app_instance_id } | { app_id }".to_string(),
                ))
            }
        };
        let idempotency_key = Self::param_str(&req, "idempotency_key")
            .unwrap_or_else(|| format!("upgrade-{}", uuid::Uuid::new_v4().simple()));
        if let Some(task) = self
            .find_app_submit_replay(principal, idempotency_key.as_str())
            .await?
        {
            if task.schema_id != APP_UPDATE_TASK_SCHEMA_ID {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::IdempotencyConflict,
                    false,
                    "idempotency key was already used for another request",
                )));
            }
            self.install_runner.spawn_run(task.task_id.clone());
            return Ok(RPCResponse::new(
                RPCResult::Success(json!({
                    "action": "replay",
                    "task_id": task.task_id,
                    "phase": task.phase,
                    "outcome": task.outcome,
                })),
                req.seq,
            ));
        }
        let mut lookup = json!({ "selector": selector });
        if let Some(owner) = Self::param_str(&req, "owner_user_id") {
            lookup["owner_user_id"] = json!(owner);
        }
        let lookup = RPCRequest {
            method: req.method.clone(),
            params: lookup,
            seq: req.seq,
            token: req.token.clone(),
            trace_id: req.trace_id.clone(),
        };
        let spec = self.resolve_app_selector(&lookup, principal).await?.spec;
        Self::require_app_lifecycle_scope(principal, &spec)?;
        let (availability, _) = self
            .update_availability_and_inspection_for_spec(&spec, principal)
            .await?;
        if !matches!(
            availability.state,
            AppUpdateState::UpdateAvailable | AppUpdateState::PermissionReconfirmRequired
        ) {
            return Ok(RPCResponse::new(
                RPCResult::Success(json!({
                    "action": serde_json::to_value(&availability.state).unwrap_or(Value::Null),
                    "task_id": null,
                    "app_instance_id": spec.app_instance_id,
                    "availability": availability,
                })),
                req.seq,
            ));
        }
        let source = buckyos_api::InstallSource::identifier(spec.app_did.to_string(), None);
        let mutation_key = Self::acquire_app_mutation(
            &spec.app_instance_id,
            principal.username.as_str(),
            principal.authenticated_app_id.as_str(),
            idempotency_key.as_str(),
        )
        .await?;
        let options = json!({
            buckyos_api::INSTALL_OPTION_SOURCE: buckyos_api::pikg_trust::PikgSourceRecord {
                kind: buckyos_api::pikg_trust::PikgSourceKind::Link,
                ..Default::default()
            },
        });
        let created = self
            .install_engine
            .create_update_task(
                buckyos_api::AppUpdateTaskRequest {
                    source,
                    creator_user_id: principal.username.clone(),
                    creator_app_id: principal.authenticated_app_id.clone(),
                    owner_user_id: spec.owner_user_id.clone(),
                    idempotency_key: idempotency_key.clone(),
                    submitted_plan: None,
                    approved_plan_fingerprint: None,
                    policy: InstallPolicy::Normal,
                    options: Some(options),
                },
                spec.app_doc.show_name.as_str(),
            )
            .await;
        let task_id = match created {
            Ok(task_id) => task_id,
            Err(error) => {
                Self::release_app_mutation_key(&mutation_key).await;
                return Err(Self::install_error_to_rpc(error));
            }
        };
        Self::bind_app_mutation_task(&mutation_key, task_id.as_str()).await?;
        self.install_runner.spawn_run(task_id.clone());
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "action": "upgrade",
                "task_id": task_id,
                "app_instance_id": spec.app_instance_id,
                "app_did": spec.app_did,
                "from_version": spec.app_doc.version,
                "to_version": availability.resolved_version,
                "waiting_for": "approval",
            })),
            req.seq,
        ))
    }

    /// apps.upgrade with no selector creates a recoverable Catalog batch root.
    pub(crate) async fn handle_apps_upgrade_batch(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        if req.params.get("selector").is_some_and(|value| !value.is_null()) {
            return self.upgrade_one(req, principal).await;
        }
        let actor = crate::app_install_frontdoor::require_package_actor(
            principal,
            crate::app_install_frontdoor::PackageChange::COMMIT,
        )?;
        let idempotency_key = Self::require_param_str(&req, "idempotency_key")?;
        let owner_user_id = Self::param_str(&req, "owner_user_id")
            .unwrap_or_else(|| principal.owner_user_id.clone());
        Self::require_install_scope(principal, owner_user_id.as_str())?;

        if let Some(task) = self
            .find_update_batch_replay(principal, idempotency_key.as_str())
            .await?
        {
            let previous: AppUpdateBatchTaskData = serde_json::from_value(task.input.clone())
                .map_err(|error| {
                    RPCErrors::ReasonError(format!("invalid update batch task input: {error}"))
                })?;
            if previous.request.owner_user_id != owner_user_id {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::IdempotencyConflict,
                    false,
                    "idempotency key was already used for another batch scope",
                )));
            }
            self.spawn_update_batch_task(task.task_id.clone());
            return Ok(RPCResponse::new(
                RPCResult::Success(json!({
                    "action": "replay",
                    "task_id": task.task_id,
                    "root_id": task.root_id,
                    "total": previous.request.items.len(),
                })),
                req.seq,
            ));
        }

        let mut items = Vec::new();
        for (installation, _) in Self::app_availability_resolver()
            .await?
            .list_user_installations(owner_user_id.as_str())
            .await?
        {
            let spec = installation.spec;
            if Self::require_app_lifecycle_scope(principal, &spec).is_err() {
                continue;
            }
            let source = buckyos_api::InstallSource::identifier(spec.app_did.to_string(), None);
            let (availability, submitted_plan, approved_plan_fingerprint) = match self
                .update_availability_and_inspection_for_spec(&spec, principal)
                .await
            {
                Ok((availability, inspection)) => {
                    let submitted_plan = (availability.state == AppUpdateState::UpdateAvailable)
                        .then_some(inspection.plan);
                    let fingerprint = submitted_plan
                        .as_ref()
                        .map(|plan| plan.plan_fingerprint.clone());
                    (availability, submitted_plan, fingerprint)
                }
                Err(_error) => (
                    AppUpdateAvailability {
                        app_did: spec.app_did.clone(),
                        app_instance_id: spec.app_instance_id.clone(),
                        state: AppUpdateState::Unknown,
                        installed_app_doc_id: Some(spec.deployment.app_doc_object_id.clone()),
                        resolved_app_doc_id: None,
                        installed_document_version: None,
                        resolved_document_version: None,
                        installed_version: Some(spec.app_doc.version.clone()),
                        resolved_version: None,
                        did_resolution: None,
                        permissions_added: Vec::new(),
                        target_compatible: None,
                        checked_at: buckyos_get_unix_timestamp(),
                        doc_state: buckyos_api::AppDocState::Unknown,
                    },
                    None,
                    None,
                ),
            };
            items.push(AppUpdateBatchRequestItem {
                app_id: spec.app_id().clone(),
                app_instance_id: spec.app_instance_id,
                source,
                availability,
                submitted_plan,
                approved_plan_fingerprint,
            });
        }
        items.sort_by(|left, right| left.app_instance_id.cmp(&right.app_instance_id));
        // Rule A: an Agent approves the batch when none of the upgrades it plans is high risk.
        let risk = items
            .iter()
            .filter_map(|item| item.submitted_plan.as_ref())
            .map(|plan| {
                crate::app_install_frontdoor::identifier_trust(
                    plan,
                    buckyos_api::pikg_trust::PikgSourceKind::Link,
                )
                .risk_level
            })
            .fold(
                buckyos_api::pikg_trust::PikgRiskLevel::Low,
                crate::app_install_frontdoor::higher_risk,
            );
        crate::app_install_frontdoor::require_package_actor(
            principal,
            crate::app_install_frontdoor::PackageChange::commit(risk),
        )?;

        let data = AppUpdateBatchTaskData {
            schema_version: APP_INSTALL_SCHEMA_VERSION,
            request: AppUpdateBatchTaskRequest {
                creator_user_id: principal.username.clone(),
                creator_app_id: principal.authenticated_app_id.clone(),
                owner_user_id,
                idempotency_key: idempotency_key.clone(),
                items,
                approver: Some(actor.approver()),
            },
            progress: None,
            result: None,
            error: None,
        };
        let total = data.request.items.len();
        let update_count = data
            .request
            .items
            .iter()
            .filter(|item| item.availability.state == AppUpdateState::UpdateAvailable)
            .count();
        let task = self
            .app_installer
            .task_mgr_client()
            .await?
            .create_delegated_task(buckyos_api::CreateDelegatedTaskReq {
                task_id: None,
                name: format!("Upgrade {} Catalog apps", update_count),
                schema_id: APP_UPDATE_BATCH_TASK_SCHEMA_ID.to_string(),
                schema_version: None,
                input: task_data_value(data)?,
                creator: buckyos_api::ActorRef::new(
                    principal.username.clone(),
                    principal.authenticated_app_id.clone(),
                ),
                runner_app_instance_id: None,
                parent_id: None,
                child_control_policy: None,
                policy_preset: None,
                permission_boundary: false,
                storage_domain: Some(buckyos_api::StorageDomain::System),
                idempotency_key,
                retry_of: None,
                supersedes: None,
                message: None,
            })
            .await?;
        self.spawn_update_batch_task(task.task_id.clone());
        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "action": "batch_upgrade",
                "task_id": task.task_id,
                "root_id": task.root_id,
                "total": total,
                "update_count": update_count,
            })),
            req.seq,
        ))
    }

    fn batch_item_result(
        item: &AppUpdateBatchRequestItem,
        outcome: AppUpdateBatchItemOutcome,
        child_task_id: Option<String>,
        error: Option<String>,
    ) -> AppUpdateBatchItemResult {
        AppUpdateBatchItemResult {
            app_instance_id: item.app_instance_id.clone(),
            outcome,
            child_task_id,
            error,
        }
    }

    async fn report_update_batch_progress(
        &self,
        task_id: &str,
        results: &[AppUpdateBatchItemResult],
    ) -> Result<(), RPCErrors> {
        let completed_items = results
            .iter()
            .filter(|item| item.outcome != AppUpdateBatchItemOutcome::Pending)
            .count() as u32;
        self.app_installer
            .task_mgr_client()
            .await?
            .runner_progress(
                task_id,
                Some(
                    serde_json::to_value(AppUpdateBatchProgress {
                        completed_items,
                        total_items: results.len() as u32,
                        items: results.to_vec(),
                        updated_at: buckyos_get_unix_timestamp(),
                    })
                    .map_err(|error| RPCErrors::ReasonError(error.to_string()))?,
                ),
                Some(format!(
                    "Catalog batch: {completed_items}/{} items complete",
                    results.len()
                )),
            )
            .await?;
        Ok(())
    }

    async fn run_update_batch_task(&self, task_id: &str) -> Result<(), RPCErrors> {
        let task_mgr = self.app_installer.task_mgr_client().await?;
        let task = task_mgr.get_task(task_id).await?;
        if task.phase.is_terminal() {
            return Ok(());
        }
        let data: AppUpdateBatchTaskData = serde_json::from_value(task.input).map_err(|error| {
            RPCErrors::ReasonError(format!("invalid update batch task input: {error}"))
        })?;
        if data.schema_version != APP_INSTALL_SCHEMA_VERSION {
            return Err(RPCErrors::ReasonError(
                "unsupported update batch schema version".to_string(),
            ));
        }
        task_mgr.runner_start(task_id).await?;

        let mut results = Vec::with_capacity(data.request.items.len());
        for item in &data.request.items {
            match item.availability.state {
                AppUpdateState::UpToDate => results.push(Self::batch_item_result(
                    item,
                    AppUpdateBatchItemOutcome::Satisfied,
                    None,
                    None,
                )),
                AppUpdateState::UpdateAvailable => {
                    let Some(fingerprint) = item.approved_plan_fingerprint.clone() else {
                        results.push(Self::batch_item_result(
                            item,
                            AppUpdateBatchItemOutcome::Failed,
                            None,
                            Some("update item has no frozen plan fingerprint".to_string()),
                        ));
                        continue;
                    };
                    let Some(submitted_plan) = item.submitted_plan.clone() else {
                        results.push(Self::batch_item_result(
                            item,
                            AppUpdateBatchItemOutcome::Failed,
                            None,
                            Some("update item has no frozen Upgrade plan".to_string()),
                        ));
                        continue;
                    };
                    let child_idempotency_key =
                        format!("{}:{}", data.request.idempotency_key, item.app_instance_id);
                    let mutation_key = match Self::acquire_app_mutation(
                        &item.app_instance_id,
                        data.request.creator_user_id.as_str(),
                        data.request.creator_app_id.as_str(),
                        child_idempotency_key.as_str(),
                    )
                    .await
                    {
                        Ok(key) => key,
                        Err(error) => {
                            results.push(Self::batch_item_result(
                                item,
                                AppUpdateBatchItemOutcome::Failed,
                                None,
                                Some(error.to_string()),
                            ));
                            continue;
                        }
                    };
                    let child = self
                        .install_engine
                        .create_update_task_with_parent(
                            buckyos_api::AppUpdateTaskRequest {
                                source: item.source.clone(),
                                creator_user_id: data.request.creator_user_id.clone(),
                                creator_app_id: data.request.creator_app_id.clone(),
                                owner_user_id: item.app_instance_id.owner_user_id().to_string(),
                                idempotency_key: child_idempotency_key,
                                submitted_plan: Some(submitted_plan),
                                approved_plan_fingerprint: Some(fingerprint),
                                policy: InstallPolicy::Normal,
                                options: data.request.approver.as_ref().map(|approver| {
                                    json!({ buckyos_api::INSTALL_OPTION_APPROVER: approver })
                                }),
                            },
                            item.app_id.as_str(),
                            Some(task_id),
                        )
                        .await;
                    let child_task_id = match child {
                        Ok(child_task_id) => child_task_id,
                        Err(error) => {
                            Self::release_app_mutation_key(&mutation_key).await;
                            results.push(Self::batch_item_result(
                                item,
                                AppUpdateBatchItemOutcome::Failed,
                                None,
                                Some(error.to_string()),
                            ));
                            continue;
                        }
                    };
                    Self::bind_app_mutation_task(&mutation_key, child_task_id.as_str()).await?;
                    self.install_runner.spawn_run(child_task_id.clone());
                    results.push(Self::batch_item_result(
                        item,
                        AppUpdateBatchItemOutcome::Pending,
                        Some(child_task_id),
                        None,
                    ));
                }
                state => results.push(Self::batch_item_result(
                    item,
                    AppUpdateBatchItemOutcome::Blocked,
                    None,
                    Some(format!("Catalog update is blocked by {state:?}")),
                )),
            }
        }
        self.report_update_batch_progress(task_id, &results).await?;

        loop {
            let root = task_mgr.get_task(task_id).await?;
            if root.phase.is_terminal() {
                return Ok(());
            }
            let mut pending = false;
            let mut changed = false;
            for result in &mut results {
                if result.outcome != AppUpdateBatchItemOutcome::Pending {
                    continue;
                }
                let Some(child_task_id) = result.child_task_id.as_deref() else {
                    result.outcome = AppUpdateBatchItemOutcome::Failed;
                    result.error = Some("batch child id was not persisted".to_string());
                    changed = true;
                    continue;
                };
                let child = task_mgr.get_task(child_task_id).await?;
                if !child.phase.is_terminal() {
                    pending = true;
                    continue;
                }
                result.outcome = match child.outcome {
                    Some(buckyos_api::TaskOutcome::Succeeded) => {
                        AppUpdateBatchItemOutcome::Succeeded
                    }
                    Some(buckyos_api::TaskOutcome::Canceled) => AppUpdateBatchItemOutcome::Canceled,
                    _ => AppUpdateBatchItemOutcome::Failed,
                };
                result.error = child.error.map(|error| error.message);
                changed = true;
            }
            if changed {
                self.report_update_batch_progress(task_id, &results).await?;
            }
            if !pending
                && results
                    .iter()
                    .all(|item| item.outcome != AppUpdateBatchItemOutcome::Pending)
            {
                break;
            }
            sleep(Duration::from_secs(1)).await;
        }

        let count = |outcome| {
            results
                .iter()
                .filter(|item| item.outcome == outcome)
                .count() as u32
        };
        task_mgr
            .runner_complete(
                task_id,
                serde_json::to_value(AppUpdateBatchTaskResult {
                    succeeded: count(AppUpdateBatchItemOutcome::Succeeded),
                    failed: count(AppUpdateBatchItemOutcome::Failed)
                        + count(AppUpdateBatchItemOutcome::Canceled),
                    satisfied: count(AppUpdateBatchItemOutcome::Satisfied),
                    blocked: count(AppUpdateBatchItemOutcome::Blocked),
                    items: results,
                    completed_at: buckyos_get_unix_timestamp(),
                })
                .map_err(|error| RPCErrors::ReasonError(error.to_string()))?,
            )
            .await?;
        Ok(())
    }

    fn spawn_update_batch_task(&self, task_id: String) {
        let server = self.clone();
        tokio::spawn(async move {
            {
                let mut running = server.running_update_batch_tasks.lock().await;
                if !running.insert(task_id.clone()) {
                    return;
                }
            }
            if let Err(error) = server.run_update_batch_task(&task_id).await {
                warn!(
                    "update batch task {} paused for recovery after error: {}",
                    task_id, error
                );
            }
            server
                .running_update_batch_tasks
                .lock()
                .await
                .remove(&task_id);
        });
    }

    pub(crate) fn start_update_batch_runner(&self) {
        let server = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                let Ok(client) = server.app_installer.task_mgr_client().await else {
                    continue;
                };
                let mut cursor = None;
                loop {
                    let Ok(page) = client
                        .list_tasks(buckyos_api::ListTasksReq {
                            schema_id: Some(APP_UPDATE_BATCH_TASK_SCHEMA_ID.to_string()),
                            runner_app_id: Some(
                                buckyos_api::CONTROL_PANEL_SERVICE_NAME.to_string(),
                            ),
                            cursor: cursor.clone(),
                            limit: Some(100),
                            ..Default::default()
                        })
                        .await
                    else {
                        break;
                    };
                    for task in page.tasks {
                        if matches!(task.phase, TaskPhase::Accepted | TaskPhase::Running) {
                            server.spawn_update_batch_task(task.task_id);
                        }
                    }
                    cursor = page.next_cursor;
                    if cursor.is_none() {
                        break;
                    }
                }
            }
        });
    }

    pub(crate) async fn find_spec_for_inspection(
        inspection: &buckyos_api::InstallInspection,
    ) -> Result<Option<AppServiceSpec>, RPCErrors> {
        let runtime = get_buckyos_api_runtime()?;
        let client = runtime.get_system_config_client().await?;
        let plan = &inspection.plan;
        let key = buckyos_api::user_app_spec_key(
            plan.app_instance_id.owner_user_id(),
            plan.app_instance_id.app_id(),
        );
        match client.get(&key).await {
            Ok(value) => parse_installed_spec(
                &key,
                &value.value,
                &plan.app_instance_id,
                &plan.app.did,
                &plan.owner_user_id,
            ),
            Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
            Err(error) => Err(RPCErrors::ReasonError(error.to_string())),
        }
    }

    pub(crate) async fn acquire_app_mutation(
        app_instance_id: &buckyos_api::AppInstanceId,
        creator_user_id: &str,
        creator_app_id: &str,
        idempotency_key: &str,
    ) -> Result<AppMutationLease, RPCErrors> {
        let key = format!("services/control_panel/app_mutations/{app_instance_id}");
        let runtime = get_buckyos_api_runtime()?;
        let client = runtime.get_system_config_client().await?;
        let now = buckyos_get_unix_timestamp();
        let value = serde_json::json!({
            "schema_version": buckyos_api::APP_INSTALL_SCHEMA_VERSION,
            "app_instance_id": app_instance_id,
            "creator_user_id": creator_user_id,
            "creator_app_id": creator_app_id,
            "idempotency_key": idempotency_key,
            "task_id": null,
            "created_at": now,
            "expires_at": now + 24 * 60 * 60,
        });
        let mut actions = HashMap::new();
        actions.insert(key.clone(), KVAction::Create(value.to_string()));
        if client.exec_tx(actions, None).await.is_ok() {
            return Ok(AppMutationLease { key, owner: value });
        }
        client.invalidate_cache(&key).await;
        let current = client.get(&key).await.map_err(|error| {
            RPCErrors::ReasonError(format!("read app mutation owner failed: {error}"))
        })?;
        let current_value: Value = serde_json::from_str(&current.value).map_err(|error| {
            RPCErrors::ReasonError(format!("invalid app mutation owner: {error}"))
        })?;
        let same_request = current_value.get("creator_user_id").and_then(Value::as_str)
            == Some(creator_user_id)
            && current_value.get("creator_app_id").and_then(Value::as_str) == Some(creator_app_id)
            && current_value.get("idempotency_key").and_then(Value::as_str)
                == Some(idempotency_key);
        if same_request {
            return Ok(AppMutationLease {
                key,
                owner: current_value,
            });
        }
        let tasks = runtime.get_task_mgr_client().await?;
        if app_mutation::reclaimable(&current_value, &tasks).await? {
            let mut actions = HashMap::new();
            actions.insert(key.clone(), KVAction::Update(value.to_string()));
            if client
                .exec_tx(actions, Some((key.clone(), current.version)))
                .await
                .is_ok()
            {
                return Ok(AppMutationLease { key, owner: value });
            }
        }
        Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
            buckyos_api::InstallStage::Inspect,
            buckyos_api::InstallErrorCode::AppMutationInProgress,
            true,
            "another mutation owns this App installation",
        )))
    }

    pub(crate) async fn bind_app_mutation_task(
        lease: &AppMutationLease,
        task_id: &str,
    ) -> Result<(), RPCErrors> {
        let mutation_key = lease.key.as_str();
        let runtime = get_buckyos_api_runtime()?;
        let client = runtime.get_system_config_client().await?;
        client.invalidate_cache(mutation_key).await;
        let current = client.get(mutation_key).await.map_err(|error| {
            RPCErrors::ReasonError(format!("read app mutation owner failed: {error}"))
        })?;
        let mut value: Value = serde_json::from_str(&current.value).map_err(|error| {
            RPCErrors::ReasonError(format!("invalid app mutation owner: {error}"))
        })?;
        if !app_mutation::same_owner(&value, &lease.owner)
            || value
                .get("task_id")
                .and_then(Value::as_str)
                .is_some_and(|existing| existing != task_id)
        {
            return Err(RPCErrors::ReasonError(
                "app mutation reservation was replaced".to_string(),
            ));
        }
        if value.get("task_id").and_then(Value::as_str) == Some(task_id) {
            return Ok(());
        }
        value["task_id"] = Value::String(task_id.to_string());
        let mut actions = HashMap::new();
        actions.insert(
            mutation_key.to_string(),
            KVAction::Update(value.to_string()),
        );
        client
            .exec_tx(actions, Some((mutation_key.to_string(), current.version)))
            .await
            .map_err(|error| {
                RPCErrors::ReasonError(format!("bind app mutation task failed: {error}"))
            })?;
        Ok(())
    }

    pub(crate) async fn release_app_mutation_key(lease: &AppMutationLease) {
        let mutation_key = lease.key.as_str();
        let Ok(runtime) = get_buckyos_api_runtime() else {
            return;
        };
        let Ok(client) = runtime.get_system_config_client().await else {
            return;
        };
        client.invalidate_cache(mutation_key).await;
        let Ok(current) = client.get(mutation_key).await else {
            return;
        };
        let Ok(value) = serde_json::from_str::<Value>(&current.value) else {
            return;
        };
        if !app_mutation::same_owner(&value, &lease.owner)
            || value.get("task_id").and_then(Value::as_str).is_some()
        {
            return;
        }
        let mut actions = HashMap::new();
        actions.insert(mutation_key.to_string(), KVAction::Remove);
        let _ = client
            .exec_tx(actions, Some((mutation_key.to_string(), current.version)))
            .await;
    }

    pub(crate) async fn find_app_submit_replay(
        &self,
        principal: &RpcAuthPrincipal,
        idempotency_key: &str,
    ) -> Result<Option<buckyos_api::Task>, RPCErrors> {
        let client = self.app_installer.task_mgr_client().await?;
        let page = client
            .list_tasks(buckyos_api::ListTasksReq {
                creator_user_id: Some(principal.username.clone()),
                creator_app_id: Some(principal.authenticated_app_id.clone()),
                idempotency_key: Some(idempotency_key.to_string()),
                include_archived: true,
                limit: Some(1),
                ..Default::default()
            })
            .await?;
        match page.tasks.first() {
            Some(summary) => Ok(Some(client.get_task(&summary.task_id).await?)),
            None => Ok(None),
        }
    }

    fn submitted_plan_replay_matches(
        persisted: Option<&buckyos_api::InstallPlan>,
        submitted: Option<&buckyos_api::InstallPlan>,
    ) -> bool {
        match (persisted, submitted) {
            (None, None) => true,
            (Some(persisted), Some(submitted)) => {
                persisted.schema_version == APP_INSTALL_SCHEMA_VERSION
                    && submitted.schema_version == APP_INSTALL_SCHEMA_VERSION
                    && persisted.fingerprint_is_valid()
                    && submitted.fingerprint_is_valid()
                    && persisted.plan_fingerprint == submitted.plan_fingerprint
            }
            _ => false,
        }
    }

    fn app_submit_replay_matches(
        task: &buckyos_api::Task,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
        idempotency_key: &str,
        submitted_plan: &Option<buckyos_api::InstallPlan>,
    ) -> Result<bool, RPCErrors> {
        let source = Self::parse_install_source(req)?;
        let owner_user_id = Self::resolve_target_user_id(req, principal);
        Self::require_install_scope(principal, owner_user_id.as_str())?;
        let options = Some(Self::merged_install_options(req)?);
        let client_options = |stored: &Option<Value>| {
            stored.clone().map(|mut value| {
                if let Some(map) = value.as_object_mut() {
                    for key in buckyos_api::INSTALL_SERVER_OPTIONS {
                        map.remove(key);
                    }
                }
                value
            })
        };
        let approved_plan_fingerprint = Self::param_str(req, "approved_plan_fingerprint");

        match task.schema_id.as_str() {
            APP_INSTALL_TASK_SCHEMA_ID => {
                let data: buckyos_api::AppInstallTaskData =
                    serde_json::from_value(task.input.clone()).map_err(|error| {
                        RPCErrors::ReasonError(format!("invalid install task input: {error}"))
                    })?;
                Ok(data.request.source == source
                    && data.request.creator_user_id == principal.username
                    && data.request.creator_app_id == principal.authenticated_app_id
                    && data.request.owner_user_id == owner_user_id
                    && data.request.idempotency_key == idempotency_key
                    && Self::submitted_plan_replay_matches(
                        data.request.submitted_plan.as_ref(),
                        submitted_plan.as_ref(),
                    )
                    && data.request.approved_plan_fingerprint == approved_plan_fingerprint
                    && client_options(&data.request.options) == options)
            }
            APP_UPDATE_TASK_SCHEMA_ID => {
                let data: buckyos_api::AppUpdateTaskData =
                    serde_json::from_value(task.input.clone()).map_err(|error| {
                        RPCErrors::ReasonError(format!("invalid update task input: {error}"))
                    })?;
                Ok(data.request.source == source
                    && data.request.creator_user_id == principal.username
                    && data.request.creator_app_id == principal.authenticated_app_id
                    && data.request.owner_user_id == owner_user_id
                    && data.request.idempotency_key == idempotency_key
                    && Self::submitted_plan_replay_matches(
                        data.request.submitted_plan.as_ref(),
                        submitted_plan.as_ref(),
                    )
                    && data.request.approved_plan_fingerprint == approved_plan_fingerprint
                    && client_options(&data.request.options) == options)
            }
            _ => Ok(false),
        }
    }

    fn internal_intent_id(
        intent: InternalInstall<'_>,
        owner_user_id: &str,
        app_id: &buckyos_api::AppId,
        pikg_digest: &str,
        seed: &buckyos_api::PreInstallPlanSeed,
    ) -> Result<String, RPCErrors> {
        let material = serde_json::json!({
            "intent": intent.material(),
            "owner_user_id": owner_user_id,
            "app_id": app_id,
            "pikg_digest": pikg_digest,
            "install_plan": seed,
        });
        let (object_id, _) = build_named_object_by_json("preseed", &material);
        let object_id = object_id.to_string();
        let digest = object_id
            .split_once(':')
            .map(|(_, digest)| digest)
            .ok_or_else(|| {
                RPCErrors::ReasonError("internal install intent ObjectId is malformed".to_string())
            })?;
        Ok(format!("t-{}", &digest[..32]))
    }

    fn internal_idempotency_key(
        intent: InternalInstall<'_>,
        owner_user_id: &str,
        app_id: &buckyos_api::AppId,
        pikg_digest: &str,
        plan_fingerprint: &str,
    ) -> String {
        let material = serde_json::json!({
            "intent": intent.material(),
            "owner_user_id": owner_user_id,
            "app_id": app_id,
            "pikg_digest": pikg_digest,
            "plan_fingerprint": plan_fingerprint,
        });
        let (object_id, _) = build_named_object_by_json("preidem", &material);
        format!(
            "internal-install:{}",
            object_id.to_string().replace(':', "-")
        )
    }

    fn internal_retry_idempotency_key(retry_of_task_id: &str, plan_fingerprint: &str) -> String {
        let material = serde_json::json!({
            "kind": "internal_install_retry",
            "retry_of_task_id": retry_of_task_id,
            "plan_fingerprint": plan_fingerprint,
        });
        let (object_id, _) = build_named_object_by_json("preretry", &material);
        format!(
            "internal-install-retry:{}",
            object_id.to_string().replace(':', "-")
        )
    }

    fn internal_replay_matches(
        task: &buckyos_api::Task,
        owner_user_id: &str,
        plan_fingerprint: &str,
        idempotency_key: &str,
    ) -> Result<bool, RPCErrors> {
        let request = match task.schema_id.as_str() {
            APP_INSTALL_TASK_SCHEMA_ID => {
                serde_json::from_value::<buckyos_api::AppInstallTaskData>(task.input.clone())
                    .map_err(|error| {
                        RPCErrors::ReasonError(format!("invalid install task input: {error}"))
                    })?
                    .request
            }
            APP_UPDATE_TASK_SCHEMA_ID => {
                let data =
                    serde_json::from_value::<buckyos_api::AppUpdateTaskData>(task.input.clone())
                        .map_err(|error| {
                            RPCErrors::ReasonError(format!("invalid update task input: {error}"))
                        })?;
                buckyos_api::AppInstallTaskRequest {
                    source: data.request.source,
                    creator_user_id: data.request.creator_user_id,
                    creator_app_id: data.request.creator_app_id,
                    owner_user_id: data.request.owner_user_id,
                    idempotency_key: data.request.idempotency_key,
                    submitted_plan: data.request.submitted_plan,
                    approved_plan_fingerprint: data.request.approved_plan_fingerprint,
                    policy: data.request.policy,
                    options: data.request.options,
                }
            }
            _ => return Ok(false),
        };
        Ok(request.creator_user_id == owner_user_id
            && request.creator_app_id == "system:control-panel"
            && request.owner_user_id == owner_user_id
            && request.idempotency_key == idempotency_key
            && request.policy == InstallPolicy::SystemInternal
            && request.approved_plan_fingerprint.as_deref() == Some(plan_fingerprint)
            && request.submitted_plan.as_ref().is_some_and(|plan| {
                plan.fingerprint_is_valid() && plan.plan_fingerprint == plan_fingerprint
            }))
    }

    async fn resume_internal_replay(
        &self,
        principal: &RpcAuthPrincipal,
        owner_user_id: &str,
        app_instance_id: &buckyos_api::AppInstanceId,
        plan_fingerprint: &str,
        mut task: buckyos_api::Task,
        mut idempotency_key: String,
    ) -> Result<InternalInstallOutcome, RPCErrors> {
        const MAX_RETRY_CHAIN_DEPTH: usize = 32;

        for _ in 0..MAX_RETRY_CHAIN_DEPTH {
            if !Self::internal_replay_matches(
                &task,
                owner_user_id,
                plan_fingerprint,
                idempotency_key.as_str(),
            )? {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::IdempotencyConflict,
                    false,
                    "internal install idempotency key belongs to different immutable input",
                )));
            }

            let should_retry = task.phase == TaskPhase::Paused
                || (task.phase == TaskPhase::Terminal && task.outcome == Some(TaskOutcome::Failed));
            if should_retry {
                let retry_key =
                    Self::internal_retry_idempotency_key(&task.task_id, plan_fingerprint);
                if let Some(retry_task) = self
                    .find_app_submit_replay(principal, retry_key.as_str())
                    .await?
                {
                    if retry_task.retry_of.as_deref() != Some(task.task_id.as_str()) {
                        return Err(Self::install_error_to_rpc(
                            buckyos_api::InstallError::new(
                                buckyos_api::InstallStage::Inspect,
                                buckyos_api::InstallErrorCode::IdempotencyConflict,
                                false,
                                "internal install retry idempotency key belongs to a different predecessor task",
                            ),
                        ));
                    }
                    task = retry_task;
                    idempotency_key = retry_key;
                    continue;
                }

                let retry_task_id = self
                    .install_engine
                    .retry(
                        task.task_id.as_str(),
                        owner_user_id,
                        true,
                        buckyos_api::CONTROL_PANEL_SERVICE_NAME,
                        retry_key.as_str(),
                    )
                    .await
                    .map_err(Self::install_error_to_rpc)?;
                self.install_runner.spawn_run(retry_task_id.clone());
                return Ok(InternalInstallOutcome {
                    action: "retry".to_string(),
                    task_id: Some(retry_task_id),
                    app_instance_id: app_instance_id.clone(),
                    plan_fingerprint: plan_fingerprint.to_string(),
                });
            }

            if task.phase == TaskPhase::Terminal {
                let message = match task.outcome {
                    Some(TaskOutcome::Succeeded) => format!(
                        "internal install task {} succeeded but the AppSpec is missing",
                        task.task_id
                    ),
                    Some(TaskOutcome::Canceled) => {
                        format!("internal install task {} was canceled", task.task_id)
                    }
                    Some(TaskOutcome::Failed) => unreachable!("failed task handled above"),
                    None => format!(
                        "internal install task {} is terminal without an outcome",
                        task.task_id
                    ),
                };
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Deploy,
                    buckyos_api::InstallErrorCode::Conflict,
                    false,
                    message,
                )));
            }

            self.install_runner.spawn_run(task.task_id.clone());
            return Ok(InternalInstallOutcome {
                action: "replay".to_string(),
                task_id: Some(task.task_id),
                app_instance_id: app_instance_id.clone(),
                plan_fingerprint: plan_fingerprint.to_string(),
            });
        }

        Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
            buckyos_api::InstallStage::Inspect,
            buckyos_api::InstallErrorCode::Conflict,
            false,
            "internal install retry chain exceeds the supported depth",
        )))
    }

    /// Internal install entry for rootfs seeds and Agent runtime Apps. It uses
    /// the same inspect, action matrix, mutation ownership, TaskManager
    /// persistence and runner path as apps.submit.
    pub(crate) async fn submit_internal_install(
        &self,
        intent: InternalInstall<'_>,
        owner_user_id: &str,
        app_id: &buckyos_api::AppId,
        pikg_digest: &str,
        pikg_app_doc_object_id: &ObjId,
        pikg_app_doc: &buckyos_api::AppDoc,
        staging_handle: &str,
        seed: &buckyos_api::PreInstallPlanSeed,
    ) -> Result<InternalInstallOutcome, RPCErrors> {
        let canonical_app_id = buckyos_api::AppId::from_app_did(pikg_app_doc.app_did())
            .map_err(RPCErrors::ReasonError)?;
        let expected_owner = pikg_app_doc.app_did().upper_did().ok_or_else(|| {
            RPCErrors::ReasonError("internal install AppDID has no structural owner".to_string())
        })?;
        let app_doc_value = serde_json::to_value(pikg_app_doc).map_err(|error| {
            RPCErrors::ReasonError(format!("serialize internal install AppDoc failed: {error}"))
        })?;
        let (canonical_app_doc_object_id, _) =
            build_named_object_by_json(buckyos_api::OBJ_TYPE_APP_DOC, &app_doc_value);
        if &canonical_app_id != app_id
            || &canonical_app_doc_object_id != pikg_app_doc_object_id
            || pikg_app_doc.owner != expected_owner
        {
            return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Resolve,
                buckyos_api::InstallErrorCode::VerificationFailed,
                false,
                "internal install AppDID, structural owner or canonical AppDoc ObjectId is inconsistent",
            )));
        }
        let scope = match intent {
            InternalInstall::Preinstall => "rootfs-preinstall",
            InternalInstall::AgentRuntime { .. } => "agent-runtime",
        };
        register_app_doc_authority(pikg_app_doc.app_did(), app_doc_value, scope)?;
        let principal = RpcAuthPrincipal {
            username: owner_user_id.to_string(),
            owner_user_id: owner_user_id.to_string(),
            authenticated_app_id: "system:control-panel".to_string(),
            user_type: crate::UserType::Admin,
            owner_did: String::new(),
            is_user_session: false,
            is_control_panel_session: true,
            principal_kind: buckyos_api::TokenPrincipalKind::User,
            agent_permission_mode: None,
            session: crate::PrincipalSession::default(),
        };
        let mut options = serde_json::json!({
            "policy": "SYSTEM_INTERNAL",
            "auto_confirm": true,
        });
        if let Some(target) = seed.target.as_ref() {
            options["target"] = serde_json::to_value(target).map_err(|error| {
                RPCErrors::ReasonError(format!("serialize internal install target failed: {error}"))
            })?;
        }
        if let Some(install_params) = seed.install_params.as_ref() {
            options["install_params"] = serde_json::to_value(install_params).map_err(|error| {
                RPCErrors::ReasonError(format!("serialize internal install params failed: {error}"))
            })?;
        }
        let source = buckyos_api::InstallSource::local_pikg(staging_handle.to_string());
        let mut request = RPCRequest::new(
            "apps.submit",
            serde_json::json!({
                "source": source,
                "owner_user_id": owner_user_id,
                "options": options,
            }),
        );
        let planning_task_id =
            Self::internal_intent_id(intent, owner_user_id, app_id, pikg_digest, seed)?;
        let mut inspection = self
            .inspect_from_rpc(
                &request,
                &principal,
                buckyos_api::TASK_DATA_TYPE_APP_INSTALL,
                Some(planning_task_id.clone()),
                InstallPolicy::SystemInternal,
            )
            .await?;
        let installed = Self::find_spec_for_inspection(&inspection).await?;
        if installed.is_some() {
            inspection = self
                .inspect_from_rpc(
                    &request,
                    &principal,
                    buckyos_api::TASK_DATA_TYPE_APP_UPDATE,
                    Some(planning_task_id),
                    InstallPolicy::SystemInternal,
                )
                .await?;
        }
        if inspection.plan.app_instance_id.app_id() != app_id
            || inspection.plan.owner_user_id != owner_user_id
        {
            return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Inspect,
                buckyos_api::InstallErrorCode::VerificationFailed,
                false,
                "internal install AppId or owner scope does not match the inspected plan",
            )));
        }
        match &inspection.plan.source_identity {
            buckyos_api::InstallSourceIdentity::Pikg {
                app_doc_object_id,
                pikg_digest: inspected_digest,
            } if app_doc_object_id == pikg_app_doc_object_id
                && inspection.plan.app.object_id == *pikg_app_doc_object_id
                && inspected_digest == pikg_digest => {}
            _ => {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::VerificationFailed,
                    false,
                    "internal install PIKG digest or AppDoc identity does not bind the final plan",
                )))
            }
        }
        if inspection.plan.selected_packages.is_empty()
            || inspection.plan.required_contents.is_empty()
        {
            return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Inspect,
                buckyos_api::InstallErrorCode::InvalidPackage,
                false,
                "internal install plan has no selected packages or required contents",
            )));
        }

        if installed
            .as_ref()
            .is_some_and(|spec| spec.deployment.app_doc_object_id == inspection.plan.app.object_id)
        {
            return Ok(InternalInstallOutcome {
                action: "satisfied".to_string(),
                task_id: None,
                app_instance_id: inspection.plan.app_instance_id,
                plan_fingerprint: inspection.plan.plan_fingerprint,
            });
        }

        let idempotency_key = Self::internal_idempotency_key(
            intent,
            owner_user_id,
            app_id,
            pikg_digest,
            inspection.plan.plan_fingerprint.as_str(),
        );
        if let Some(task) = self
            .find_app_submit_replay(&principal, idempotency_key.as_str())
            .await?
        {
            return self
                .resume_internal_replay(
                    &principal,
                    owner_user_id,
                    &inspection.plan.app_instance_id,
                    inspection.plan.plan_fingerprint.as_str(),
                    task,
                    idempotency_key,
                )
                .await;
        }

        request.params["idempotency_key"] = Value::String(idempotency_key.clone());
        request.params["plan"] = serde_json::to_value(&inspection.plan).map_err(|error| {
            RPCErrors::ReasonError(format!("serialize internal install plan failed: {error}"))
        })?;
        request.params["approved_plan_fingerprint"] =
            Value::String(inspection.plan.plan_fingerprint.clone());
        self.submit_app(request, Some(&principal), intent.origin())
            .await?;
        let task = self
            .find_app_submit_replay(&principal, idempotency_key.as_str())
            .await?
            .ok_or_else(|| {
                RPCErrors::ReasonError(
                    "apps.submit succeeded without a persisted install task".to_string(),
                )
            })?;
        Ok(InternalInstallOutcome {
            action: if installed.is_some() {
                "upgrade".to_string()
            } else {
                "fresh_install".to_string()
            },
            task_id: Some(task.task_id),
            app_instance_id: inspection.plan.app_instance_id,
            plan_fingerprint: inspection.plan.plan_fingerprint,
        })
    }

    pub(crate) async fn handle_apps_submit(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        self.submit_app(req, principal, AppSubmitOrigin::Rpc).await
    }

    /// Authoritative six-cell action matrix for first install/upgrade/satisfied. Every package is bound to the
    /// plan the administrator approved before it is routed to its landing side (I1, S4).
    pub(crate) async fn submit_app(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
        origin: AppSubmitOrigin,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let actor = if origin.is_internal() {
            None
        } else {
            Some(crate::app_install_frontdoor::require_package_actor(
                principal,
                crate::app_install_frontdoor::PackageChange::COMMIT,
            )?)
        };
        let approver = actor
            .as_ref()
            .map(crate::app_install_frontdoor::PackageActor::approver)
            .unwrap_or_else(|| buckyos_api::PikgApprover {
                approved_by: principal.owner_user_id.clone(),
                acting_agent: None,
            });
        let idempotency_key = Self::require_param_str(&req, "idempotency_key")?;
        let submitted_plan: Option<buckyos_api::InstallPlan> = req
            .params
            .get("plan")
            .filter(|value| !value.is_null())
            .map(|value| {
                serde_json::from_value(value.clone())
                    .map_err(|error| RPCErrors::ParseRequestError(format!("invalid plan: {error}")))
            })
            .transpose()?;
        if let Some(task) = self
            .find_app_submit_replay(principal, idempotency_key.as_str())
            .await?
        {
            if !Self::app_submit_replay_matches(
                &task,
                &req,
                principal,
                idempotency_key.as_str(),
                &submitted_plan,
            )? {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::IdempotencyConflict,
                    false,
                    "idempotency key was already used for another immutable request",
                )));
            }
            self.install_runner.spawn_run(task.task_id.clone());
            return Ok(RPCResponse::new(
                RPCResult::Success(json!({
                    "action": "replay",
                    "task_id": task.task_id,
                    "phase": task.phase,
                    "outcome": task.outcome,
                })),
                req.seq,
            ));
        }
        if let Some(plan) = submitted_plan.as_ref() {
            if plan.schema_version != buckyos_api::APP_INSTALL_SCHEMA_VERSION
                || !plan.fingerprint_is_valid()
            {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::PlanStale,
                    false,
                    "submitted plan schema or fingerprint is invalid",
                )));
            }
        }

        let mut facts = self.package_facts(&req, principal, origin).await?;
        let submitted_task_type = match submitted_plan.as_ref().map(|plan| plan.plan_use) {
            Some(buckyos_api::InstallPlanUse::Upgrade) => buckyos_api::TASK_DATA_TYPE_APP_UPDATE,
            _ => buckyos_api::TASK_DATA_TYPE_APP_INSTALL,
        };
        let mut inspection = self
            .inspect_from_rpc(
                &req,
                principal,
                submitted_task_type,
                submitted_plan.as_ref().map(|plan| plan.task_id.clone()),
                facts.policy,
            )
            .await?;
        facts.settle_identifier_trust(&inspection);
        if actor.is_some() {
            crate::app_install_frontdoor::require_package_actor(
                principal,
                crate::app_install_frontdoor::PackageChange::commit(facts.trust.risk_level),
            )
            .map_err(|error| crate::app_install_frontdoor::with_signing_hint(error, &facts.trust))?;
        }
        if let Some(plan) = submitted_plan.as_ref() {
            if plan.plan_fingerprint != inspection.plan.plan_fingerprint {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::PlanStale,
                    false,
                    "submitted plan no longer matches authoritative source inspection",
                )));
            }
        }
        let approved_plan_fingerprint = Self::param_str(&req, "approved_plan_fingerprint");
        let require_approval = |inspection: &buckyos_api::InstallInspection| {
            if approved_plan_fingerprint.as_deref() != Some(inspection.plan.plan_fingerprint.as_str()) {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::PlanStale,
                    false,
                    "submit must bind the authoritative displayed plan fingerprint",
                )));
            }
            Ok(())
        };
        match app_submit_route(inspection.plan.app_doc.get_app_type(), origin) {
            AppSubmitRoute::Install => {}
            AppSubmitRoute::RegisterAgentTemplate => {
                require_approval(&inspection)?;
                if let Some(reader) = facts.reader.as_deref() {
                    let check = crate::app_install_frontdoor::agent_package_check(reader).await;
                    if !check.ok {
                        return Err(Self::install_error_to_rpc(
                            buckyos_api::InstallError::new(
                                buckyos_api::InstallStage::Inspect,
                                buckyos_api::InstallErrorCode::InvalidPackage,
                                false,
                                "an Agent built from this template would not start (package_check_failed)",
                            )
                            .with_details(json!({ "package_check": check })),
                        ));
                    }
                }
                let installed = Self::installed_version(
                    buckyos_api::PikgLandingKind::AgentTemplate,
                    &inspection,
                )
                .await?;
                let decision =
                    Self::version_rule(installed.as_ref(), &inspection, facts.version_options(origin))
                        .map_err(|rejection| {
                            Self::install_error_to_rpc(
                                crate::app_install_frontdoor::version_rejection_error(&rejection),
                            )
                        })?;
                let record = facts.record(&inspection, &approver, Some(decision));
                let mut result = self
                    .register_agent_template(&req, principal, &inspection, &record)
                    .await?;
                result["version_decision"] = json!(decision);
                if decision != buckyos_api::pikg_trust::PikgVersionDecision::Satisfied {
                    result["proof_id"] = json!(
                        Self::record_landing(
                            &self.app_installer,
                            &record,
                            buckyos_api::PikgLandingKind::AgentTemplate,
                            facts.reader.as_deref(),
                        )
                        .await
                    );
                }
                return Ok(RPCResponse::new(RPCResult::Success(result), req.seq));
            }
            AppSubmitRoute::RegisterAiwsPackage => {
                require_approval(&inspection)?;
                let mut result = self
                    .register_aiws_package(&req, principal, &inspection, &facts.source, &approver)
                    .await?;
                if result.get("action").and_then(Value::as_str) != Some("satisfied") {
                    let record = facts.record(&inspection, &approver, None);
                    result["proof_id"] = json!(
                        Self::record_landing(
                            &self.app_installer,
                            &record,
                            buckyos_api::PikgLandingKind::Aiws,
                            facts.reader.as_deref(),
                        )
                        .await
                    );
                }
                return Ok(RPCResponse::new(RPCResult::Success(result), req.seq));
            }
            AppSubmitRoute::Reject => {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::ConfigBlocked,
                    false,
                    "Agent templates and AI Workspace control packages are not pre-installed as Apps, cannot be rolled back or reconfigured as Apps, and Agent runtime installs must be Agent Apps",
                )));
            }
            AppSubmitRoute::RejectExtTools => {
                let denied = buckyos_api::AdmissionDenied::ExtToolsPackage;
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::UnsupportedTarget,
                    false,
                    format!("{denied} ({}); import it with ext_tools.import", denied.code()),
                )));
            }
            AppSubmitRoute::RejectAgentSkills => {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::UnsupportedTarget,
                    false,
                    "a skill package is installed on one Agent with that Agent's skills.install_plan and skills.install",
                )));
            }
        }
        // The product edition decides what may be added, by who asks: users
        // add static web apps and their own Deno script apps to Lite, only
        // the product its script apps and only Agent creation its Agent App.
        let product = crate::product::current_product().await?;
        let own_script = crate::product::own_script_facts(
            &product,
            &inspection.plan.app_doc,
            &inspection.plan.owner_user_id,
            None,
        )
        .await?;
        if let Err(denied) = product.admit_app_with(
            &inspection.plan.app_doc,
            origin.admission(),
            own_script.facts(),
        ) {
            return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Inspect,
                buckyos_api::InstallErrorCode::UnsupportedTarget,
                false,
                format!("{denied} ({})", denied.code()),
            )));
        }
        let installed = Self::find_spec_for_inspection(&inspection).await?;
        if submitted_plan.is_none() && installed.is_some() {
            inspection = self
                .inspect_from_rpc(
                    &req,
                    principal,
                    buckyos_api::TASK_DATA_TYPE_APP_UPDATE,
                    None,
                    facts.policy,
                )
                .await?;
        }
        let installed_version = installed.as_ref().map(|spec| buckyos_api::PikgInstalledVersion {
            version: spec.app_doc.version.clone(),
            app_doc_object_id: spec.deployment.app_doc_object_id.to_string(),
        });
        let decision = if origin.is_internal() {
            None
        } else {
            Some(
                Self::version_rule(installed_version.as_ref(), &inspection, facts.version_options(origin))
                    .map_err(|rejection| {
                        Self::install_error_to_rpc(
                            crate::app_install_frontdoor::version_rejection_error(&rejection),
                        )
                    })?,
            )
        };
        let expected = match origin {
            AppSubmitOrigin::Rollback => Some(buckyos_api::pikg_trust::PikgVersionDecision::RollbackToPrevious),
            AppSubmitOrigin::Reconfigure => Some(buckyos_api::pikg_trust::PikgVersionDecision::Satisfied),
            _ => None,
        };
        if expected.is_some() && decision != expected {
            return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Inspect,
                buckyos_api::InstallErrorCode::PlanNotApplicable,
                false,
                format!(
                    "this package is not what {} expects (rule 4 says {decision:?})",
                    if origin == AppSubmitOrigin::Rollback { "going back to the previous version" } else { "reconfiguring the installed version" }
                ),
            )));
        }
        let mut installed_document_version = None;
        if let Some(spec) = installed.as_ref() {
            let record_key =
                buckyos_api::install_record_key(spec.owner_user_id.as_str(), spec.app_id());
            let client = get_buckyos_api_runtime()?
                .get_system_config_client()
                .await?;
            if let Ok(value) = client.get(&record_key).await {
                let record: buckyos_api::InstallRecord = serde_json::from_str(&value.value)
                    .map_err(|error| {
                        RPCErrors::ReasonError(format!("invalid install record: {error}"))
                    })?;
                installed_document_version = record.resolution.document_version;
            }
        }
        let rollback = origin == AppSubmitOrigin::Rollback;
        let mut action = decide_app_submit_action(
            submitted_plan.as_ref().map(|plan| plan.plan_use),
            installed
                .as_ref()
                .map(|spec| &spec.deployment.app_doc_object_id),
            &inspection.plan.app.object_id,
            installed_document_version.filter(|_| !rollback),
            inspection.plan.resolution.document_version.filter(|_| !rollback),
        )
        .map_err(Self::install_error_to_rpc)?;
        if origin == AppSubmitOrigin::Reconfigure && action == AppSubmitAction::Satisfied {
            action = AppSubmitAction::Upgrade;
        }
        if action == AppSubmitAction::Satisfied {
            return Ok(RPCResponse::new(
                RPCResult::Success(serde_json::json!({
                    "action": "satisfied",
                    "task_id": null,
                    "app_instance_id": inspection.plan.app_instance_id,
                    "app_doc_object_id": inspection.plan.app.object_id,
                    "version_decision": decision,
                })),
                req.seq,
            ));
        }

        require_approval(&inspection)?;
        let mutation_key = Self::acquire_app_mutation(
            &inspection.plan.app_instance_id,
            principal.username.as_str(),
            principal.authenticated_app_id.as_str(),
            idempotency_key.as_str(),
        )
        .await?;
        let mut task_options = Self::merged_install_options(&req)?;
        if let Some(options) = task_options.as_object_mut() {
            options.insert(buckyos_api::INSTALL_OPTION_TRUST.to_string(), json!(facts.trust));
            options.insert(buckyos_api::INSTALL_OPTION_SOURCE.to_string(), json!(facts.source));
            if actor.is_some() {
                options.insert(buckyos_api::INSTALL_OPTION_APPROVER.to_string(), json!(approver));
            }
            if let Some(decision) = decision {
                options.insert(buckyos_api::INSTALL_OPTION_VERSION_DECISION.to_string(), json!(decision));
            }
        }
        let task_result = if action == AppSubmitAction::FreshInstall {
            let request = buckyos_api::AppInstallTaskRequest {
                source: Self::parse_install_source(&req)?,
                creator_user_id: principal.username.clone(),
                creator_app_id: principal.authenticated_app_id.clone(),
                owner_user_id: inspection.plan.owner_user_id.clone(),
                idempotency_key: idempotency_key.clone(),
                submitted_plan: Some(inspection.plan.clone()),
                approved_plan_fingerprint,
                policy: facts.policy,
                options: Some(task_options.clone()),
            };
            self.install_engine
                .create_install_task(request, inspection.plan.app.show_name.as_str())
                .await
        } else {
            let request = buckyos_api::AppUpdateTaskRequest {
                source: Self::parse_install_source(&req)?,
                creator_user_id: principal.username.clone(),
                creator_app_id: principal.authenticated_app_id.clone(),
                owner_user_id: inspection.plan.owner_user_id.clone(),
                idempotency_key: idempotency_key.clone(),
                submitted_plan: Some(inspection.plan.clone()),
                approved_plan_fingerprint,
                policy: facts.policy,
                options: Some(task_options),
            };
            self.install_engine
                .create_update_task(request, inspection.plan.app.show_name.as_str())
                .await
        };
        let task_id = match task_result {
            Ok(task_id) => task_id,
            Err(error) => {
                Self::release_app_mutation_key(&mutation_key).await;
                return Err(Self::install_error_to_rpc(error));
            }
        };
        Self::bind_app_mutation_task(&mutation_key, task_id.as_str()).await?;
        self.install_runner.spawn_run(task_id.clone());
        let action = match action {
            AppSubmitAction::FreshInstall => "fresh_install",
            AppSubmitAction::Upgrade => "upgrade",
            AppSubmitAction::Satisfied => unreachable!(),
        };
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::json!({
                "action": action,
                "task_id": task_id,
                "app_instance_id": inspection.plan.app_instance_id,
                "plan_fingerprint": inspection.plan.plan_fingerprint,
                "version_decision": decision,
            })),
            req.seq,
        ))
    }

    /// L1 for a landing side the front door completes itself: the `installed` action in this Zone's Repo.
    /// Best effort: the package is installed whether or not the Repo answers.
    async fn record_landing(
        installer: &AppInstaller,
        record: &buckyos_api::pikg_trust::PikgInstallRecord,
        landing: buckyos_api::PikgLandingKind,
        reader: Option<&crate::pikg::PikgReader>,
    ) -> Option<String> {
        let repo = installer.repo_client().await.ok()?;
        let base_on = match reader {
            Some(reader) => crate::app_install_frontdoor::store_attached_proofs(&repo, reader).await,
            None => None,
        };
        match buckyos_api::record_install_action(&repo, &record.approved_by, record, landing, base_on).await {
            Ok(proof_id) => Some(proof_id),
            Err(error) => {
                warn!("record the installed action of {} {}: {error}", record.app_id, record.version);
                None
            }
        }
    }

    fn parse_task_id(req: &RPCRequest) -> Result<String, RPCErrors> {
        let raw = Self::require_param_str(req, "task_id")?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(RPCErrors::ParseRequestError("invalid empty task_id".into()));
        }
        Ok(trimmed.to_string())
    }

    /// Rule A for approving or retrying an install task: an Agent is measured by the task's risk level.
    async fn task_actor(
        &self,
        principal: &RpcAuthPrincipal,
        task_id: &str,
    ) -> Result<crate::app_install_frontdoor::PackageActor, RPCErrors> {
        use crate::app_install_frontdoor::{require_package_actor, task_risk, PackageChange};
        let actor = require_package_actor(principal, PackageChange::COMMIT)?;
        if actor.acting_agent.is_some() {
            let status = self
                .install_engine
                .status(task_id, principal.username.as_str(), Self::principal_is_admin(principal))
                .await
                .map_err(Self::install_error_to_rpc)?;
            require_package_actor(principal, PackageChange::commit(task_risk(&status, actor.kind)))?;
        }
        Ok(actor)
    }

    /// The rule-3 record of an installed App (`None` when it was not installed by the App Installer or before
    /// records were kept).
    pub(crate) async fn installed_pikg_record(
        spec: &AppServiceSpec,
    ) -> Result<Option<buckyos_api::pikg_trust::PikgInstallRecord>, RPCErrors> {
        let key = buckyos_api::install_record_key(spec.owner_user_id.as_str(), spec.app_id());
        let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
        match client.get(&key).await {
            Ok(value) => Ok(serde_json::from_str::<buckyos_api::InstallRecord>(&value.value)
                .ok()
                .and_then(|record| record.pikg)),
            Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
            Err(error) => Err(RPCErrors::ReasonError(error.to_string())),
        }
    }

    /// apps.install.confirm { task_id, plan_fingerprint }
    pub(crate) async fn handle_apps_install_confirm(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let task_id = Self::parse_task_id(&req)?;
        let actor = self.task_actor(principal, &task_id).await?;
        let plan_fingerprint = Self::require_param_str(&req, "plan_fingerprint")?;

        self.install_engine
            .confirm(
                &task_id,
                actor.owner_user_id.as_str(),
                Self::principal_is_admin(principal),
                plan_fingerprint.as_str(),
                actor.acting_agent.as_deref(),
            )
            .await
            .map_err(Self::install_error_to_rpc)?;
        self.install_runner.spawn_run(task_id.clone());
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::json!({ "task_id": task_id.to_string() })),
            req.seq,
        ))
    }

    /// apps.install.retry { task_id }
    pub(crate) async fn handle_apps_install_retry(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let task_id = Self::parse_task_id(&req)?;
        self.task_actor(principal, &task_id).await?;
        let idempotency_key = Self::require_param_str(&req, "idempotency_key")?;
        let retry_task_id = self
            .install_engine
            .retry(
                &task_id,
                principal.username.as_str(),
                Self::principal_is_admin(principal),
                principal.authenticated_app_id.as_str(),
                idempotency_key.as_str(),
            )
            .await
            .map_err(Self::install_error_to_rpc)?;
        self.install_runner.spawn_run(retry_task_id.clone());
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::json!({
                "task_id": retry_task_id,
                "retry_of": task_id,
            })),
            req.seq,
        ))
    }

    /// apps.install.cancel { task_id }
    pub(crate) async fn handle_apps_install_cancel(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let task_id = Self::parse_task_id(&req)?;
        let force = match req.params.get("force") {
            None => false,
            Some(Value::Bool(force)) => *force,
            Some(_) => {
                return Err(RPCErrors::ParseRequestError(
                    "force must be a boolean".to_string(),
                ))
            }
        };
        let outcome = self
            .install_engine
            .cancel(
                &task_id,
                principal.username.as_str(),
                principal.authenticated_app_id.as_str(),
                Self::principal_is_admin(principal),
                force,
            )
            .await
            .map_err(Self::install_error_to_rpc)?;
        Ok(RPCResponse::new(
            RPCResult::Success(
                serde_json::json!({ "task_id": task_id, "task_phase": "Terminal", "task_outcome": "Canceled", "mutation_released": true, "cleanup_pending": outcome.cleanup_pending }),
            ),
            req.seq,
        ))
    }

    /// apps.install.model_failures {}: failed model App installations to retry or abandon (an administrator sees
    /// every user's).
    pub(crate) async fn handle_apps_install_model_failures(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let creator = (!Self::principal_is_admin(principal)).then_some(principal.username.as_str());
        let failures = crate::model_apps::model_install_failures(creator)
            .await
            .map_err(RPCErrors::ReasonError)?;
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::json!({ "failures": failures })),
            req.seq,
        ))
    }

    /// apps.install.abandon { task_id }: gives up a failed model App installation and releases its weights.
    pub(crate) async fn handle_apps_install_abandon(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let task_id = Self::parse_task_id(&req)?;
        let view = self
            .install_engine
            .store()
            .load(&task_id)
            .await
            .map_err(Self::install_error_to_rpc)?;
        if view.user_id != principal.username && !Self::principal_is_admin(principal) {
            return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                buckyos_api::InstallStage::Resolve,
                buckyos_api::InstallErrorCode::InvalidRequest,
                false,
                format!("task {task_id} belongs to another user"),
            )));
        }
        let data: buckyos_api::AppInstallTaskData = serde_json::from_value(view.data.clone())
            .map_err(|error| RPCErrors::ReasonError(format!("task {task_id} is not an install task: {error}")))?;
        let released = crate::model_apps::abandon_failed_install(&view, &data)
            .await
            .map_err(Self::install_error_to_rpc)?;
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::json!({ "ok": true, "task_id": task_id, "released": released })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_apps_uninstall(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let selector = Self::app_selector_from_req(&req)?;
        let data_disposition = match Self::param_str(&req, "data_disposition").as_deref() {
            Some("retain") => AppDataDisposition::Retain,
            Some("delete") => AppDataDisposition::Delete,
            _ => {
                return Err(RPCErrors::ParseRequestError(
                    "data_disposition must be `retain` or `delete`".to_string(),
                ))
            }
        };
        // Rule A: deleting the App's data always needs the owner's password; otherwise an Agent is measured by
        // the risk level recorded at install (below, once the installation is known).
        crate::app_install_frontdoor::require_package_actor(
            principal,
            if data_disposition == AppDataDisposition::Delete {
                crate::app_install_frontdoor::PackageChange {
                    sudo: true,
                    agent: crate::app_install_frontdoor::AgentGate::Password("deleting an App's data"),
                }
            } else {
                crate::app_install_frontdoor::PackageChange::COMMIT
            },
        )?;
        let idempotency_key = Self::require_param_str(&req, "idempotency_key")?;
        let requested_owner = Self::requested_app_owner(&req, principal, selector.as_str());
        if let Some(task) = self
            .find_app_submit_replay(principal, idempotency_key.as_str())
            .await?
        {
            let matches = if task.schema_id == APP_UNINSTALL_TASK_SCHEMA_ID {
                let data: AppUninstallTaskData = serde_json::from_value(task.input.clone())
                    .map_err(|error| {
                        RPCErrors::ReasonError(format!("invalid uninstall task input: {error}"))
                    })?;
                data.request.selector == selector
                    && data.request.app_instance_id.owner_user_id() == requested_owner
                    && data.request.creator_user_id == principal.username
                    && data.request.creator_app_id == principal.authenticated_app_id
                    && data.request.idempotency_key == idempotency_key
                    && data.request.data_disposition == data_disposition
            } else {
                false
            };
            if !matches {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::IdempotencyConflict,
                    false,
                    "idempotency key was already used for another immutable request",
                )));
            }
            self.app_installer
                .spawn_lifecycle_task(task.task_id.clone());
            return Ok(RPCResponse::new(
                RPCResult::Success(json!({
                    "action": "replay",
                    "task_id": task.task_id,
                    "phase": task.phase,
                    "outcome": task.outcome,
                })),
                req.seq,
            ));
        }
        let installation = self.resolve_app_selector(&req, principal).await?;
        let spec = installation.spec;
        Self::require_app_lifecycle_scope(principal, &spec)?;
        if crate::app_install_frontdoor::session_agent(principal).is_some() {
            crate::app_install_frontdoor::require_package_actor(
                principal,
                crate::app_install_frontdoor::PackageChange::recorded(
                    Self::installed_pikg_record(&spec).await?.as_ref(),
                ),
            )?;
        }
        let mutation_key = Self::acquire_app_mutation(
            &spec.app_instance_id,
            principal.username.as_str(),
            principal.authenticated_app_id.as_str(),
            idempotency_key.as_str(),
        )
        .await?;
        let task_id = match self
            .app_installer
            .uninstall_app(
                &spec,
                selector.as_str(),
                data_disposition,
                principal.username.as_str(),
                principal.authenticated_app_id.as_str(),
                idempotency_key.as_str(),
            )
            .await
        {
            Ok(task_id) => task_id,
            Err(error) => {
                Self::release_app_mutation_key(&mutation_key).await;
                return Err(error);
            }
        };
        Self::bind_app_mutation_task(&mutation_key, task_id.as_str()).await?;
        self.app_installer.spawn_lifecycle_task(task_id.clone());

        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::json!({
                "task_id": task_id.to_string(),
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_apps_start(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        self.handle_apps_lifecycle(req, principal, AppLifecycleAction::Start)
            .await
    }

    pub(crate) async fn handle_apps_stop(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        self.handle_apps_lifecycle(req, principal, AppLifecycleAction::Stop)
            .await
    }

    pub(crate) async fn handle_apps_restart(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        self.handle_apps_lifecycle(req, principal, AppLifecycleAction::Restart)
            .await
    }

    async fn handle_apps_lifecycle(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
        action: AppLifecycleAction,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let selector = Self::app_selector_from_req(&req)?;
        let restart_strategy = match Self::param_str(&req, "restart_strategy").as_deref() {
            None | Some("recreate") => RestartStrategy::Recreate,
            Some("rolling") => {
                return Err(RPCErrors::ReasonError(
                    "rolling restart is not supported by the current deployment strategy"
                        .to_string(),
                ))
            }
            Some(other) => {
                return Err(RPCErrors::ParseRequestError(format!(
                    "invalid restart_strategy `{other}`"
                )))
            }
        };
        let idempotency_key = Self::require_param_str(&req, "idempotency_key")?;
        let requested_owner = Self::requested_app_owner(&req, principal, selector.as_str());
        if let Some(task) = self
            .find_app_submit_replay(principal, idempotency_key.as_str())
            .await?
        {
            let matches = if task.schema_id == APP_START_TASK_SCHEMA_ID {
                let data: AppStartTaskData =
                    serde_json::from_value(task.input.clone()).map_err(|error| {
                        RPCErrors::ReasonError(format!("invalid lifecycle task input: {error}"))
                    })?;
                data.request.selector == selector
                    && data.request.app_instance_id.owner_user_id() == requested_owner
                    && data.request.creator_user_id == principal.username
                    && data.request.creator_app_id == principal.authenticated_app_id
                    && data.request.idempotency_key == idempotency_key
                    && data.request.action == action
                    && data.request.restart_strategy == restart_strategy
            } else {
                false
            };
            if !matches {
                return Err(Self::install_error_to_rpc(buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Inspect,
                    buckyos_api::InstallErrorCode::IdempotencyConflict,
                    false,
                    "idempotency key was already used for another immutable request",
                )));
            }
            self.app_installer
                .spawn_lifecycle_task(task.task_id.clone());
            return Ok(RPCResponse::new(
                RPCResult::Success(json!({
                    "action": "replay",
                    "task_id": task.task_id,
                    "phase": task.phase,
                    "outcome": task.outcome,
                })),
                req.seq,
            ));
        }
        let installation = self.resolve_app_selector(&req, principal).await?;
        let spec = installation.spec;
        Self::require_app_lifecycle_scope(principal, &spec)?;
        let mutation_key = Self::acquire_app_mutation(
            &spec.app_instance_id,
            principal.username.as_str(),
            principal.authenticated_app_id.as_str(),
            idempotency_key.as_str(),
        )
        .await?;
        let task_id = match self
            .app_installer
            .lifecycle_app(
                &spec,
                selector.as_str(),
                action,
                restart_strategy,
                principal.username.as_str(),
                principal.authenticated_app_id.as_str(),
                idempotency_key.as_str(),
            )
            .await
        {
            Ok(task_id) => task_id,
            Err(error) => {
                Self::release_app_mutation_key(&mutation_key).await;
                return Err(error);
            }
        };
        Self::bind_app_mutation_task(&mutation_key, task_id.as_str()).await?;
        self.app_installer.spawn_lifecycle_task(task_id.clone());

        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::json!({
                "task_id": task_id.to_string(),
                "action": action,
                "app_instance_id": spec.app_instance_id,
            })),
            req.seq,
        ))
    }
}

#[cfg(test)]
mod submit_action_tests {
    use super::*;
    use buckyos_api::AppId;
    use ndn_lib::NamedObject;

    #[tokio::test]
    async fn staging_object_requires_original_caller_token() {
        let source = ObjId::new_by_raw("cyfile".into(), vec![1; 32]);
        assert!(ControlPanelServer::authorize_staging_source(None, &source).await.is_err());
        assert!(ControlPanelServer::authorize_staging_source(Some(" "), &source).await.is_err());
    }

    #[test]
    fn uninstalled_specs_can_be_inspected_and_submitted_as_fresh_install() {
        let owner = name_lib::DID::new("bns", "alice");
        let app_doc = AppDoc::builder(AppType::Web, "notes", "0.1.2", "alice", &owner)
            .web_pkg(
                SubPkgDesc::new("all.web.notes.alice.bns.did#0.1.2")
                    .package_meta_object_id(ObjId::new_by_raw("pkg".into(), vec![1; 32])),
            )
            .build()
            .unwrap();
        let app_instance_id =
            AppInstanceId::new(AppId::from_app_did(app_doc.app_did()).unwrap(), "alice").unwrap();
        let object_id = app_doc.gen_obj_id().0;
        let mut spec = AppServiceSpec {
            app_instance_id: app_instance_id.clone(),
            app_did: app_doc.app_did().clone(),
            deployment: buckyos_api::DeploymentIdentity {
                app_instance_id: app_instance_id.clone(),
                task_id: "install-1".into(),
                app_doc_object_id: object_id.clone(),
                spec_generation: 1,
                pikg_digest: Some("digest-1".into()),
            },
            app_doc,
            app_name: "notes".into(),
            app_host_name: "notes".into(),
            app_index: 11,
            owner_user_id: "alice".into(),
            permission: Vec::new(),
            selected_components: Vec::new(),
            packages: Vec::new(),
            enable: true,
            expected_instance_count: 1,
            state: ServiceState::New,
            spec_config: buckyos_api::ServiceSpecConfig::default(),
            model: None,
        };
        let key = buckyos_api::user_app_spec_key("alice", spec.app_id());
        for state in [
            ServiceState::New,
            ServiceState::Running,
            ServiceState::Stopped,
            ServiceState::Stopping,
            ServiceState::Restarting,
            ServiceState::Updating,
            ServiceState::Deleted,
        ] {
            spec.state = state;
            let installed = parse_installed_spec(
                &key,
                &serde_json::to_string(&spec).unwrap(),
                &app_instance_id,
                &spec.app_did,
                "alice",
            )
            .unwrap();
            let action = decide_app_submit_action(
                Some(buckyos_api::InstallPlanUse::FreshInstall),
                installed
                    .as_ref()
                    .map(|spec| &spec.deployment.app_doc_object_id),
                &object_id,
                Some(1),
                Some(1),
            );
            if spec.state == ServiceState::Deleted {
                assert!(installed.is_none());
                assert_eq!(action.unwrap(), AppSubmitAction::FreshInstall);
            } else {
                assert!(installed.is_some());
                assert_eq!(
                    action.unwrap_err().code,
                    buckyos_api::InstallErrorCode::PlanNotApplicable
                );
            }
        }
        assert!(parse_installed_spec(
            &key,
            &serde_json::to_string(&spec).unwrap(),
            &app_instance_id,
            &spec.app_did,
            "bob"
        )
        .is_err());
        assert!(
            parse_installed_spec(&key, "{}", &app_instance_id, &spec.app_did, "alice").is_err()
        );
    }

    fn device_principal() -> RpcAuthPrincipal {
        RpcAuthPrincipal {
            username: "ood1".to_string(),
            owner_user_id: "devtest".to_string(),
            authenticated_app_id: "control-panel".to_string(),
            user_type: crate::UserType::Root,
            owner_did: "did:bns:devtest".to_string(),
            is_user_session: false,
            is_control_panel_session: false,
            principal_kind: buckyos_api::TokenPrincipalKind::User,
            agent_permission_mode: None,
            session: crate::PrincipalSession::default(),
        }
    }

    #[test]
    fn device_install_defaults_to_device_owner() {
        let principal = device_principal();
        let request = RPCRequest::new("apps.submit", json!({}));
        assert_eq!(
            ControlPanelServer::resolve_target_user_id(&request, &principal),
            "devtest"
        );

        let explicit = RPCRequest::new("apps.submit", json!({ "owner_user_id": "alice" }));
        assert_eq!(
            ControlPanelServer::resolve_target_user_id(&explicit, &principal),
            "alice"
        );

        assert_eq!(
            ControlPanelServer::requested_app_owner(
                &request,
                &principal,
                "filebrowser.buckyos.bns.did@ood1"
            ),
            "ood1"
        );
    }

    #[test]
    fn submitted_plan_use_selects_fresh_install_or_upgrade() {
        let installed = ObjId::new_by_raw("appdoc".to_string(), vec![1; 32]);
        let target = ObjId::new_by_raw("appdoc".to_string(), vec![2; 32]);

        assert_eq!(
            decide_app_submit_action(
                Some(buckyos_api::InstallPlanUse::FreshInstall),
                None,
                &target,
                None,
                Some(2),
            )
            .unwrap(),
            AppSubmitAction::FreshInstall
        );
        assert_eq!(
            decide_app_submit_action(
                Some(buckyos_api::InstallPlanUse::Upgrade),
                Some(&installed),
                &target,
                Some(1),
                Some(2),
            )
            .unwrap(),
            AppSubmitAction::Upgrade
        );
        assert_eq!(
            decide_app_submit_action(
                Some(buckyos_api::InstallPlanUse::FreshInstall),
                Some(&installed),
                &target,
                Some(1),
                Some(2),
            )
            .unwrap_err()
            .code,
            buckyos_api::InstallErrorCode::PlanNotApplicable
        );
        assert_eq!(
            decide_app_submit_action(
                Some(buckyos_api::InstallPlanUse::Upgrade),
                None,
                &target,
                None,
                Some(2),
            )
            .unwrap_err()
            .code,
            buckyos_api::InstallErrorCode::PlanNotApplicable
        );
    }

    #[test]
    fn implicit_submit_preserves_satisfied_and_downgrade_guards() {
        let installed = ObjId::new_by_raw("appdoc".to_string(), vec![1; 32]);
        let target = ObjId::new_by_raw("appdoc".to_string(), vec![2; 32]);

        assert_eq!(
            decide_app_submit_action(None, None, &target, None, Some(2))
                .unwrap_err()
                .code,
            buckyos_api::InstallErrorCode::PlanRequired
        );
        assert_eq!(
            decide_app_submit_action(None, Some(&installed), &installed, Some(1), Some(1),)
                .unwrap(),
            AppSubmitAction::Satisfied
        );
        assert_eq!(
            decide_app_submit_action(None, Some(&installed), &target, Some(2), Some(1))
                .unwrap_err()
                .code,
            buckyos_api::InstallErrorCode::DowngradeNotAllowed
        );
    }

    #[test]
    fn internal_intent_and_idempotency_bind_immutable_inputs() {
        let app_id = buckyos_api::AppId::parse("demo.buckyos.bns.did").unwrap();
        let seed = buckyos_api::PreInstallPlanSeed::default();
        let pre = InternalInstall::Preinstall;
        let first =
            ControlPanelServer::internal_intent_id(pre, "alice", &app_id, "digest-a", &seed)
                .unwrap();
        let replay =
            ControlPanelServer::internal_intent_id(pre, "alice", &app_id, "digest-a", &seed)
                .unwrap();
        let changed =
            ControlPanelServer::internal_intent_id(pre, "alice", &app_id, "digest-b", &seed)
                .unwrap();
        assert_eq!(first, replay);
        assert_ne!(first, changed);
        assert_eq!(first.len(), 34);
        assert!(first.starts_with("t-"));
        assert!(first[2..].bytes().all(|byte| byte.is_ascii_hexdigit()
            && (!byte.is_ascii_alphabetic() || byte.is_ascii_lowercase())));

        let first_key = ControlPanelServer::internal_idempotency_key(
            pre, "alice", &app_id, "digest-a", "plan-a",
        );
        let changed_key = ControlPanelServer::internal_idempotency_key(
            pre, "alice", &app_id, "digest-a", "plan-b",
        );
        assert_ne!(first_key, changed_key);

        let old_agent = ObjId::new_by_raw("agentdoc".to_string(), vec![1; 32]);
        let new_agent = ObjId::new_by_raw("agentdoc".to_string(), vec![2; 32]);
        let old_runtime = InternalInstall::AgentRuntime {
            agent_doc_object_id: &old_agent,
            supersedes: None,
        };
        let new_runtime = InternalInstall::AgentRuntime {
            agent_doc_object_id: &new_agent,
            supersedes: None,
        };
        let retried_runtime = InternalInstall::AgentRuntime {
            agent_doc_object_id: &old_agent,
            supersedes: Some("t-failed"),
        };
        assert_ne!(
            ControlPanelServer::internal_intent_id(
                old_runtime,
                "alice",
                &app_id,
                "digest-a",
                &seed
            )
            .unwrap(),
            ControlPanelServer::internal_intent_id(
                retried_runtime,
                "alice",
                &app_id,
                "digest-a",
                &seed
            )
            .unwrap()
        );
        assert_ne!(
            ControlPanelServer::internal_intent_id(
                old_runtime,
                "alice",
                &app_id,
                "digest-a",
                &seed
            )
            .unwrap(),
            ControlPanelServer::internal_intent_id(
                new_runtime,
                "alice",
                &app_id,
                "digest-a",
                &seed
            )
            .unwrap()
        );
        assert_ne!(
            ControlPanelServer::internal_idempotency_key(
                old_runtime,
                "alice",
                &app_id,
                "digest-a",
                "plan-a"
            ),
            ControlPanelServer::internal_idempotency_key(
                new_runtime,
                "alice",
                &app_id,
                "digest-a",
                "plan-a"
            )
        );
        assert_ne!(
            first_key,
            ControlPanelServer::internal_idempotency_key(
                old_runtime,
                "alice",
                &app_id,
                "digest-a",
                "plan-a"
            )
        );

        let retry = ControlPanelServer::internal_retry_idempotency_key("task-a", "plan-a");
        let retry_replay = ControlPanelServer::internal_retry_idempotency_key("task-a", "plan-a");
        let next_retry = ControlPanelServer::internal_retry_idempotency_key("task-b", "plan-a");
        assert_eq!(retry, retry_replay);
        assert_ne!(retry, next_retry);
    }

    #[test]
    fn agent_pikg_submit_registers_template_unless_it_is_the_agent_runtime() {
        assert_eq!(
            app_submit_route(AppType::Agent, AppSubmitOrigin::Rpc),
            AppSubmitRoute::RegisterAgentTemplate
        );
        assert_eq!(
            app_submit_route(AppType::Agent, AppSubmitOrigin::AgentRuntime),
            AppSubmitRoute::Install
        );
        assert_eq!(
            app_submit_route(AppType::Agent, AppSubmitOrigin::Preinstall),
            AppSubmitRoute::Reject
        );
        assert_eq!(
            app_submit_route(AppType::Web, AppSubmitOrigin::Rpc),
            AppSubmitRoute::Install
        );
        assert_eq!(
            app_submit_route(AppType::AppService, AppSubmitOrigin::Preinstall),
            AppSubmitRoute::Install
        );
        assert_eq!(
            app_submit_route(AppType::Aiws, AppSubmitOrigin::Rpc),
            AppSubmitRoute::RegisterAiwsPackage
        );
        assert_eq!(
            app_submit_route(AppType::Aiws, AppSubmitOrigin::Preinstall),
            AppSubmitRoute::Reject
        );
        assert_eq!(
            app_submit_route(AppType::Aiws, AppSubmitOrigin::AgentRuntime),
            AppSubmitRoute::Reject
        );
        assert_eq!(
            app_submit_route(AppType::Web, AppSubmitOrigin::AgentRuntime),
            AppSubmitRoute::Reject
        );
        for origin in [AppSubmitOrigin::Rpc, AppSubmitOrigin::Preinstall, AppSubmitOrigin::AgentRuntime] {
            assert_eq!(app_submit_route(AppType::ExtTools, origin), AppSubmitRoute::RejectExtTools);
            assert_eq!(app_submit_route(AppType::AgentSkills, origin), AppSubmitRoute::RejectAgentSkills);
        }
        for origin in [AppSubmitOrigin::Rollback, AppSubmitOrigin::Reconfigure] {
            assert_eq!(app_submit_route(AppType::Web, origin), AppSubmitRoute::Install);
            assert_eq!(app_submit_route(AppType::AppService, origin), AppSubmitRoute::Install);
            assert_eq!(app_submit_route(AppType::Agent, origin), AppSubmitRoute::Reject);
            assert_eq!(app_submit_route(AppType::Aiws, origin), AppSubmitRoute::Reject);
        }
    }
}

#[cfg(test)]
mod instance_wait_tests {
    use super::*;
    use crate::test_system_config::TestSystemConfig;
    use buckyos_api::{AppId, DeploymentHealth, DeploymentIdentity};
    use ndn_lib::NamedObject;

    fn model_spec() -> AppServiceSpec {
        let owner = name_lib::DID::new("bns", "buckyos");
        let mut desc = SubPkgDesc::new("all.model.tiny-q8-0.buckyos.bns.did#1.0.0");
        desc.pkg_objid = Some(ObjId::new_by_raw("pkg".into(), vec![1; 32]));
        let app_doc = AppDoc::builder(AppType::Model, "tiny-q8-0", "1.0.0", "buckyos", &owner)
            .other_pkg(buckyos_api::MODEL_SUB_PKG_KEY, desc)
            .build()
            .unwrap();
        let app_instance_id = AppInstanceId::new(AppId::from_app_did(app_doc.app_did()).unwrap(), "alice").unwrap();
        AppServiceSpec {
            app_instance_id: app_instance_id.clone(),
            app_did: app_doc.app_did().clone(),
            deployment: DeploymentIdentity {
                app_instance_id,
                task_id: "install-1".into(),
                app_doc_object_id: app_doc.gen_obj_id().0,
                spec_generation: 1,
                pikg_digest: None,
            },
            app_doc,
            app_name: "tiny-q8-0".into(),
            app_host_name: "tiny-q8-0".into(),
            app_index: 12,
            owner_user_id: "alice".into(),
            permission: Vec::new(),
            selected_components: Vec::new(),
            packages: Vec::new(),
            enable: true,
            expected_instance_count: 1,
            state: ServiceState::Stopped,
            spec_config: buckyos_api::ServiceSpecConfig::default(),
            model: None,
        }
    }

    fn report(spec: &AppServiceSpec, state: ServiceInstanceState) -> ServiceInstanceReportInfo {
        let now = buckyos_get_unix_timestamp();
        ServiceInstanceReportInfo {
            node_id: "ood1".into(),
            node_did: name_lib::DID::new("bns", "ood1"),
            state,
            service_ports: HashMap::new(),
            last_update_time: now,
            start_time: 0,
            pid: 0,
            deployment: Some(spec.deployment.clone()),
            instance_epoch: "epoch".into(),
            node_session_id: "session".into(),
            observed_at: now,
            expires_at: now + 600,
            health: DeploymentHealth::Unknown,
            deployment_error: None,
        }
    }

    /// U3: right after the installation the node downloads the engine in the background; uninstalling then must not
    /// wait for that download (the removal cancels it), but it still waits for a running engine.
    #[tokio::test]
    async fn uninstalling_a_deploying_model_instance_does_not_time_out() {
        let config = TestSystemConfig::start().await;
        let spec = model_spec();
        let key = format!("services/{}/instances/ood1", spec.app_instance_id());
        config.put(&key, &report(&spec, ServiceInstanceState::Deploying));
        let client = config.client();
        let (interval, timeout) = (Duration::from_millis(50), Duration::from_millis(500));
        tokio::time::timeout(
            Duration::from_secs(5),
            AppInstaller::wait_for_instances_removed_in(&client, &spec, interval, timeout),
        )
        .await
        .expect("the wait returns")
        .expect("a deploying model instance runs nothing");

        let config = TestSystemConfig::start().await;
        config.put(&key, &report(&spec, ServiceInstanceState::Started));
        let error = AppInstaller::wait_for_instances_removed_in(&config.client(), &spec, interval, timeout).await.unwrap_err();
        assert!(error.to_string().contains("Timed out"), "{error}");
    }
}
