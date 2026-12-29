use crate::{ControlPanelServer, RpcAuthPrincipal};
use ::kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use buckyos_api::{
    aggregate_deployment, app_availability_audit_key, app_availability_policy_key,
    app_doc_state_for, app_doc_state_key, get_buckyos_api_runtime, upgrade_interrupts_service,
    validate_availability_rules, AppAvailabilityGroupRule, AppAvailabilityPolicy,
    AppAvailabilityResolver, AppAvailabilityUserRule, AppDeploymentInputs, AppDeploymentState,
    AppDeploymentStatus,
    AppDocState, AppDocStateRecord, AppInstallationStatusSnapshot, AppInstanceId,
    AppManagementOrigin, AppPreviousVersion, AppScheduledInstanceStatus, AppServiceSpec,
    AvailabilityEffect, AvailabilityMatch, DeploymentIdentity, InstallPolicy, InstallRecord, InstallRecordState,
    ReadinessState,
    ResolvedAppInstallation, ServiceInstanceReportInfo, ServiceState,
    StaticWebDeploymentEvidence, SystemConfigClient, SystemConfigError,
    APP_AVAILABILITY_SCHEMA_VERSION, APP_INSTALL_SCHEMA_VERSION, APP_INSTALL_TASK_SCHEMA_ID,
    APP_UPDATE_TASK_SCHEMA_ID,
};
use buckyos_kit::{buckyos_get_unix_timestamp, KVAction};
use log::{info, warn};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// M5: how often the installed Apps' DID documents are re-checked, and the delay after start.
const DOC_STATE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);
const DOC_STATE_FIRST_CHECK_DELAY: Duration = Duration::from_secs(120);

fn rpc_reason(error: impl std::fmt::Display) -> RPCErrors {
    RPCErrors::ReasonError(error.to_string())
}

async fn list_keys(client: &SystemConfigClient, key: &str) -> Result<Vec<String>, RPCErrors> {
    match client.list(key).await {
        Ok(values) => Ok(values),
        Err(SystemConfigError::KeyNotFound(_)) => Ok(Vec::new()),
        Err(error) => Err(rpc_reason(error)),
    }
}

async fn get_json<T: DeserializeOwned>(
    client: &SystemConfigClient,
    key: &str,
) -> Result<Option<T>, RPCErrors> {
    match client.get(key).await {
        Ok(value) => serde_json::from_str(&value.value)
            .map(Some)
            .map_err(|error| rpc_reason(format!("invalid `{key}`: {error}"))),
        Err(SystemConfigError::KeyNotFound(_)) => Ok(None),
        Err(error) => Err(rpc_reason(error)),
    }
}

/// Every node's NodeConfig, read once for all the Apps a request looks at.
pub(crate) async fn load_node_configs(
    client: &SystemConfigClient,
) -> Result<Vec<(String, buckyos_api::NodeConfig)>, RPCErrors> {
    let mut configs = Vec::new();
    for node_id in list_keys(client, "nodes").await? {
        if let Ok(value) = client.get(&format!("nodes/{node_id}/config")).await {
            if let Ok(config) = serde_json::from_str::<buckyos_api::NodeConfig>(&value.value) {
                configs.push((node_id, config));
            }
        }
    }
    Ok(configs)
}

fn scheduled_instances_of(
    node_configs: &[(String, buckyos_api::NodeConfig)],
    spec: &AppServiceSpec,
) -> Vec<AppScheduledInstanceStatus> {
    let mut scheduled = Vec::new();
    for (node_id, config) in node_configs {
        for instance in config.apps.values() {
            if instance.node_execution_spec.app_instance_id == spec.app_instance_id {
                scheduled.push(AppScheduledInstanceStatus {
                    node_id: node_id.clone(),
                    target_state: instance.target_state.clone(),
                    deployment: instance.deployment.clone(),
                });
            }
        }
    }
    scheduled
}

/// What the nodes reported of one App instance: runtime reports and static web evidence.
async fn load_node_reports(
    client: &SystemConfigClient,
    spec: &AppServiceSpec,
) -> Result<(Vec<ServiceInstanceReportInfo>, Vec<StaticWebDeploymentEvidence>), RPCErrors> {
    let mut reports = Vec::new();
    let instances_root = format!("services/{}/instances", spec.app_instance_id());
    for node_id in list_keys(client, &instances_root).await? {
        if let Ok(value) = client.get(&format!("{instances_root}/{node_id}")).await {
            if let Ok(report) = serde_json::from_str::<ServiceInstanceReportInfo>(&value.value) {
                reports.push(report);
            }
        }
    }
    Ok((reports, load_static_evidence(client, spec, false).await?))
}

/// `fresh` reads past the client's cache, which may hold a report for 10 seconds.
async fn load_static_evidence(
    client: &SystemConfigClient,
    spec: &AppServiceSpec,
    fresh: bool,
) -> Result<Vec<StaticWebDeploymentEvidence>, RPCErrors> {
    let mut evidence = Vec::new();
    let static_root = format!("services/{}/static_evidence", spec.app_instance_id());
    for node_id in list_keys(client, &static_root).await? {
        let key = format!("{static_root}/{node_id}");
        if fresh {
            client.invalidate_cache(&key).await;
        }
        if let Ok(value) = client.get(&key).await {
            if let Ok(item) = serde_json::from_str::<StaticWebDeploymentEvidence>(&value.value) {
                evidence.push(item);
            }
        }
    }
    Ok(evidence)
}

pub(crate) fn app_should_run(spec: &AppServiceSpec) -> bool {
    spec.enable
        && !matches!(
            spec.state,
            ServiceState::Stopped | ServiceState::Stopping | ServiceState::Deleted
        )
}

fn deployment_of(
    spec: &AppServiceSpec,
    scheduled: &[AppScheduledInstanceStatus],
    reports: &[ServiceInstanceReportInfo],
    evidence: &[StaticWebDeploymentEvidence],
    now: u64,
) -> AppDeploymentStatus {
    let mut deployment = aggregate_deployment(&AppDeploymentInputs {
        desired: &spec.deployment,
        app_type: spec.app_doc.get_app_type(),
        should_run: app_should_run(spec),
        expected_instance_count: spec.expected_instance_count,
        scheduled,
        reports,
        static_evidence: evidence,
        now,
    });
    if deployment.should_run && spec.spec_config.rdb_upgrade.is_some() {
        let status = upgrade_status(spec);
        if !status.as_ref().is_ok_and(|value| {
            value
                .as_ref()
                .is_some_and(|status| status.active_deployment.as_ref() == Some(&spec.deployment))
        }) {
            deployment.healthy = false;
            deployment.ready_instance_count = 0;
            if deployment.state == AppDeploymentState::Running {
                deployment.state = AppDeploymentState::ConfigPublished;
            }
        }
    }
    deployment
}

pub(crate) fn upgrade_status(
    spec: &AppServiceSpec,
) -> Result<Option<buckyos_api::AppUpgradeStatus>, RPCErrors> {
    if spec.app_doc.pkg_list.script.is_none() && spec.spec_config.rdb_upgrade.is_none() {
        return Ok(None);
    }
    buckyos_api::read_app_upgrade_status(
        &buckyos_kit::get_buckyos_root_dir(),
        spec.app_instance_id(),
    )
    .map_err(rpc_reason)
}

pub(crate) async fn check_rdb_rollback(
    client: &SystemConfigClient,
    spec: &AppServiceSpec,
    installed: &InstallRecord,
) -> Result<(), RPCErrors> {
    let Some(_) = &spec.spec_config.rdb_upgrade else {
        return Ok(());
    };
    let active = upgrade_status(spec)?.and_then(|s| s.active_deployment);
    if active.as_ref() != Some(&spec.deployment) {
        return Err(rpc_reason(
            "Rollback blocked until the current RDB migration is resolved",
        ));
    }
    let previous = installed
        .previous
        .as_ref()
        .ok_or_else(|| rpc_reason("Rollback blocked: no previous application package"))?;
    let mut deployment = spec.deployment.clone();
    let mut fingerprint = installed.plan_fingerprint.clone();
    let prior = loop {
        let key = buckyos_api::InstallPlanExecutionKey {
            app_instance_id: spec.app_instance_id.clone(),
            task_id: deployment.task_id.clone(),
            plan_fingerprint: fingerprint,
        };
        let snapshot =
            get_json::<buckyos_api::AppUpgradeSnapshot>(client, &key.upgrade_snapshot_key())
                .await?
                .filter(|s| {
                    s.key == key
                        && s.schema_version == buckyos_api::APP_UPGRADE_SNAPSHOT_SCHEMA_VERSION
                        && s.target_deployment == deployment
                })
                .ok_or_else(|| {
                    rpc_reason("Rollback blocked: missing data compatibility information")
                })?;
        let prior = snapshot
            .prior_spec
            .filter(|s| {
                s.is_installed()
                    && s.app_instance_id == spec.app_instance_id
                    && s.deployment.spec_generation < deployment.spec_generation
            })
            .ok_or_else(|| {
                rpc_reason("Rollback blocked: missing previous application declaration")
            })?;
        if prior.deployment.app_doc_object_id == previous.app.object_id {
            break prior;
        }
        fingerprint = snapshot
            .prior_install_record
            .filter(|r| {
                prior.deployment.app_doc_object_id == spec.deployment.app_doc_object_id
                    && r.target_deployment.as_ref() == Some(&prior.deployment)
            })
            .ok_or_else(|| rpc_reason("Rollback blocked: incompatible installation history"))?
            .plan_fingerprint;
        deployment = prior.deployment;
    };
    buckyos_api::inspect_app_upgrade(
        &buckyos_kit::get_buckyos_root_dir(),
        spec.app_instance_id(),
        Some(spec),
        &prior.app_doc,
        &prior.spec_config.rdb_instances,
    )
    .map_err(|error| {
        rpc_reason(format!(
            "Rollback blocked: {error}. Repair the application or explicitly restore a backup"
        ))
    })?;
    Ok(())
}

async fn load_doc_state(
    client: &SystemConfigClient,
    spec: &AppServiceSpec,
) -> Result<AppDocState, RPCErrors> {
    let record = get_json::<AppDocStateRecord>(
        client,
        &app_doc_state_key(&spec.owner_user_id, spec.app_id()),
    )
    .await
    .unwrap_or(None);
    Ok(app_doc_state_for(
        record.as_ref(),
        &spec.deployment.app_doc_object_id,
    ))
}

/// One App instance's deployment, as `apps.status` reports it.
pub(crate) async fn app_deployment(
    spec: &AppServiceSpec,
) -> Result<AppDeploymentStatus, RPCErrors> {
    let client = ControlPanelServer::app_service_system_config_client().await?;
    let (reports, evidence) = load_node_reports(&client, spec).await?;
    Ok(deployment_of(
        spec,
        &scheduled_instances_of(&load_node_configs(&client).await?, spec),
        &reports,
        &evidence,
        buckyos_get_unix_timestamp(),
    ))
}

/// Whether the Gateways already serve the installed deployment of a static web App. Every Gateway that still reports
/// must have left the previous one; whether it is served here is what this node last reported, however old, because
/// a Gateway keeps its files while its node is busy.
pub(crate) fn static_web_serving(
    desired: &DeploymentIdentity,
    this_node: &str,
    evidence: &[StaticWebDeploymentEvidence],
    now: u64,
) -> AppDeploymentState {
    let switching = evidence.iter().any(|item| {
        item.deployment != *desired && (item.node_id == this_node || item.expires_at > now)
    });
    match evidence.iter().find(|item| item.node_id == this_node) {
        Some(item) if !switching && item.deployment_error.is_some() => {
            AppDeploymentState::DeployFailed
        }
        Some(_) if !switching => AppDeploymentState::Running,
        _ => AppDeploymentState::ConfigPublished,
    }
}

pub(crate) async fn static_web_state(
    spec: &AppServiceSpec,
) -> Result<AppDeploymentState, RPCErrors> {
    if !app_should_run(spec) {
        return Ok(AppDeploymentState::Stopped);
    }
    let runtime = get_buckyos_api_runtime()?;
    let this_node = runtime
        .device_config
        .as_ref()
        .map(|device| device.name.as_str())
        .ok_or_else(|| rpc_reason("this node has no device document"))?;
    let client = ControlPanelServer::app_service_system_config_client().await?;
    let evidence = load_static_evidence(&client, spec, true).await?;
    Ok(static_web_serving(
        &spec.deployment,
        this_node,
        &evidence,
        buckyos_get_unix_timestamp(),
    ))
}

/// The lifecycle facts an App card carries: `deployment` (I6) and `doc_state` (M5).
async fn card_lifecycle(
    client: &SystemConfigClient,
    node_configs: &[(String, buckyos_api::NodeConfig)],
    spec: &AppServiceSpec,
) -> Result<(AppDeploymentStatus, AppDocState), RPCErrors> {
    let (reports, evidence) = load_node_reports(client, spec).await?;
    let deployment = deployment_of(
        spec,
        &scheduled_instances_of(node_configs, spec),
        &reports,
        &evidence,
        buckyos_get_unix_timestamp(),
    );
    Ok((deployment, load_doc_state(client, spec).await?))
}

fn insert_card_lifecycle(summary: &mut Value, deployment: &AppDeploymentStatus, doc_state: AppDocState) {
    if let Some(object) = summary.as_object_mut() {
        object.insert("deployment".to_string(), json!(deployment));
        object.insert("doc_state".to_string(), json!(doc_state));
    }
}

/// M5: re-check the DID document of every installed App every few hours and keep the answer at
/// `users/<owner>/apps/<app_id>/doc_state`. A revoked document is shown on the App card and in the upgrade check;
/// nothing stops the App (§8 #18).
pub(crate) fn spawn_app_doc_state_checker() {
    tokio::spawn(async move {
        tokio::time::sleep(DOC_STATE_FIRST_CHECK_DELAY).await;
        loop {
            if let Err(error) = check_installed_app_docs().await {
                warn!("app document re-check failed: {error}");
            }
            tokio::time::sleep(DOC_STATE_CHECK_INTERVAL).await;
        }
    });
}

async fn check_installed_app_docs() -> Result<(), RPCErrors> {
    use crate::app_install_resolver::AppDidResolver;
    let client = get_buckyos_api_runtime()?.get_system_config_client().await?;
    let resolver = crate::app_install_resolver::NameClientAppResolver::new();
    for owner in list_keys(&client, "users").await? {
        for app_id in list_keys(&client, &format!("users/{owner}/apps")).await? {
            let spec_key = format!("users/{owner}/apps/{app_id}/spec");
            let Ok(Some(spec)) = get_json::<AppServiceSpec>(&client, &spec_key).await else {
                continue;
            };
            if spec.state == ServiceState::Deleted {
                continue;
            }
            let status = match resolver.resolve_app(&spec.app_did, InstallPolicy::Normal).await {
                Ok(resolved) => resolved.snapshot.document_status,
                Err(_) => buckyos_api::DocumentStatus::Unknown,
            };
            let key = app_doc_state_key(&owner, spec.app_id());
            let previous = get_json::<AppDocStateRecord>(&client, &key).await.unwrap_or(None);
            let record = next_doc_state_record(
                previous.as_ref(),
                status,
                &spec.deployment.app_doc_object_id,
                buckyos_get_unix_timestamp(),
            );
            if record.state == AppDocState::Revoked
                && previous.as_ref().map(|value| value.state) != Some(AppDocState::Revoked)
            {
                info!(
                    "the DID document of installed app {} is {:?}; the app keeps running",
                    spec.app_instance_id, status
                );
            }
            let raw = serde_json::to_string(&record).map_err(rpc_reason)?;
            client.set(&key, &raw).await.map_err(rpc_reason)?;
        }
    }
    Ok(())
}

fn next_doc_state_record(
    previous: Option<&AppDocStateRecord>,
    status: buckyos_api::DocumentStatus,
    installed: &ndn_lib::ObjId,
    now: u64,
) -> AppDocStateRecord {
    let state = AppDocState::of(status);
    let since = previous
        .filter(|value| value.state == state && value.app_doc_object_id == *installed)
        .map(|value| value.since)
        .unwrap_or(now);
    AppDocStateRecord {
        state,
        document_status: status,
        app_doc_object_id: installed.clone(),
        checked_at: now,
        since,
    }
}

fn principal_is_admin(principal: &RpcAuthPrincipal) -> bool {
    principal.user_type.is_privileged()
}

fn require_self_or_admin(
    principal: &RpcAuthPrincipal,
    target_user_id: &str,
) -> Result<(), RPCErrors> {
    if principal.username == target_user_id || principal_is_admin(principal) {
        Ok(())
    } else {
        Err(RPCErrors::NoPermission(
            "ordinary users cannot list another user's apps".to_string(),
        ))
    }
}

fn policy_guest_allowed(policy: &AppAvailabilityPolicy) -> bool {
    policy.group_rules.iter().any(|rule| {
        rule.group_id == buckyos_api::ANONYMOUS_AVAILABILITY_GROUP
            && rule.effect == AvailabilityEffect::Allow
    })
}

pub(crate) fn app_web_hosts(installation: &ResolvedAppInstallation) -> Vec<String> {
    let mut service_names = installation
        .spec
        .spec_config
        .expose_config
        .keys()
        .collect::<Vec<_>>();
    service_names.sort_by_key(|name| (name.as_str() != "www", name.as_str()));

    let mut seen = HashSet::new();
    let mut hosts = Vec::new();
    for service_name in service_names {
        let Some(expose) = installation
            .spec
            .spec_config
            .expose_config
            .get(service_name)
        else {
            continue;
        };
        for host in expose.sub_hostname() {
            let host = host.trim();
            if !host.is_empty() && seen.insert(host.to_string()) {
                hosts.push(host.to_string());
            }
        }
    }
    hosts
}

impl ControlPanelServer {
    fn build_app_summary(
        installation: &ResolvedAppInstallation,
        availability_match: Option<AvailabilityMatch>,
    ) -> Value {
        let spec = &installation.spec;
        let state = serde_json::to_value(&spec.state)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string());
        json!({
            "app_id": spec.app_id(),
            "app_instance_id": spec.app_instance_id,
            "app_did": spec.app_did,
            "runtime_type": spec.app_doc.get_app_type().to_string(),
            "owner_user_id": spec.owner_user_id,
            "availability_match": availability_match,
            "name": spec.app_doc.name,
            "categories": spec.app_doc.categories,
            "show_name": spec.app_doc.show_name,
            "version": spec.app_doc.version,
            "app_icon_url": spec.app_doc.app_icon_url(),
            "presentation": spec.app_doc.presentation.as_ref().map(|presentation| json!({
                "title": presentation.title,
                "summary": presentation.summary,
                "description": presentation.description,
            })),
            "author": spec.app_doc.author,
            "app_index": spec.app_index,
            "enable": spec.enable,
            "state": state,
            "expected_instance_count": spec.expected_instance_count,
            "spec_path": installation.spec_path,
            "web_hosts": app_web_hosts(installation),
            "window": spec.app_doc.window,
        })
    }

    pub(crate) async fn app_service_system_config_client(
    ) -> Result<Arc<SystemConfigClient>, RPCErrors> {
        get_buckyos_api_runtime()?.get_system_config_client().await
    }

    pub(crate) async fn app_availability_resolver() -> Result<AppAvailabilityResolver, RPCErrors> {
        Ok(AppAvailabilityResolver::new(
            Self::app_service_system_config_client().await?,
        ))
    }

    pub(crate) async fn resolve_app_selector(
        &self,
        req: &RPCRequest,
        principal: &RpcAuthPrincipal,
    ) -> Result<ResolvedAppInstallation, RPCErrors> {
        let selector = Self::app_selector_from_req(req)?;
        let resolver = Self::app_availability_resolver().await?;
        let selector = selector.trim();
        if let Ok(app_instance_id) = selector.parse::<AppInstanceId>() {
            let owner_user_id = Self::param_str(req, "owner_user_id")
                .unwrap_or_else(|| app_instance_id.owner_user_id().to_string());
            require_self_or_admin(principal, owner_user_id.as_str())?;
            if app_instance_id.owner_user_id() != owner_user_id {
                return Err(RPCErrors::ParseRequestError(format!(
                    "selector owner `{}` does not match requested owner `{owner_user_id}`",
                    app_instance_id.owner_user_id()
                )));
            }
            return resolver.resolve_installation(&app_instance_id).await;
        }
        let owner_user_id = Self::param_str(req, "owner_user_id")
            .unwrap_or_else(|| principal.owner_user_id.clone());
        require_self_or_admin(principal, owner_user_id.as_str())?;
        let mut candidates = resolver
            .list_user_installations(owner_user_id.as_str())
            .await?
            .into_iter()
            .map(|(installation, _)| installation)
            .collect::<Vec<_>>();
        let has_direct_match = candidates.iter().any(|candidate| {
            selector == candidate.spec.app_instance_id.to_string()
                || selector == candidate.spec.app_id().as_str()
        });
        let did_selector = if !has_direct_match
            && (selector.starts_with("did:") || selector.contains('.'))
        {
            match crate::app_install_resolver::normalize_identifier(selector) {
                Ok(crate::app_install_resolver::NormalizedIdentifier::AppDid(did)) => Some(did),
                Ok(crate::app_install_resolver::NormalizedIdentifier::DomainAlias(alias)) => Some(
                    crate::app_install_resolver::resolve_domain_alias(alias.as_str())
                        .await
                        .map_err(|error| RPCErrors::ReasonError(error.to_string()))?,
                ),
                _ => None,
            }
        } else {
            None
        };
        candidates.retain(|candidate| {
            let spec = &candidate.spec;
            if has_direct_match {
                selector == spec.app_instance_id.to_string() || selector == spec.app_id().as_str()
            } else {
                did_selector.as_ref() == Some(&spec.app_did)
                    || (did_selector.is_none() && selector == spec.app_doc.show_name)
            }
        });
        candidates
            .sort_by(|left, right| left.spec.app_instance_id.cmp(&right.spec.app_instance_id));
        candidates.dedup_by(|left, right| left.spec.app_instance_id == right.spec.app_instance_id);
        match candidates.len() {
            0 => Err(RPCErrors::ReasonError(format!(
                "APP_NOT_INSTALLED: no visible installation matches `{selector}`"
            ))),
            1 => Ok(candidates.remove(0)),
            _ => {
                let choices = candidates
                    .iter()
                    .map(|candidate| {
                        json!({
                            "app_instance_id": candidate.spec.app_instance_id,
                            "owner_user_id": candidate.spec.owner_user_id,
                        })
                    })
                    .collect::<Vec<_>>();
                Err(RPCErrors::ReasonError(
                    json!({
                        "code": "AMBIGUOUS_APP_TARGET",
                        "selector": selector,
                        "candidates": choices,
                    })
                    .to_string(),
                ))
            }
        }
    }

    pub(crate) fn app_selector_from_req(req: &RPCRequest) -> Result<String, RPCErrors> {
        Self::param_str(req, "selector")
            .or_else(|| Self::param_str(req, "app_instance_id"))
            .or_else(|| Self::param_str(req, "app_did"))
            .or_else(|| Self::param_str(req, "identifier"))
            .ok_or_else(|| RPCErrors::ParseRequestError("selector is required".to_string()))
    }

    pub(crate) async fn handle_apps_status(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let installation = self.resolve_app_selector(&req, principal).await?;
        let spec = &installation.spec;
        let can_manage = principal_is_admin(principal) || spec.owner_user_id == principal.username;
        if !can_manage {
            let decision = Self::app_availability_resolver()
                .await?
                .check_user(&principal.username, spec.app_instance_id())
                .await?;
            if !decision.allowed {
                return Err(RPCErrors::NoPermission("AppAccessDenied".to_string()));
            }
        }

        let client = Self::app_service_system_config_client().await?;
        let record_key =
            buckyos_api::install_record_key(spec.owner_user_id.as_str(), spec.app_id());
        let install_record = match client.get(&record_key).await {
            Ok(value) => Some(serde_json::from_str::<InstallRecord>(&value.value).map_err(
                |error| RPCErrors::ReasonError(format!("invalid install record: {error}")),
            )?),
            Err(SystemConfigError::KeyNotFound(_)) => None,
            Err(error) => return Err(RPCErrors::ReasonError(error.to_string())),
        };
        let management_origin = if install_record.is_some() {
            AppManagementOrigin::InstallerManaged
        } else {
            AppManagementOrigin::BootstrapManaged
        };

        let now = buckyos_get_unix_timestamp();
        let (runtime_instances, static_web_evidence) = load_node_reports(&client, spec).await?;
        let scheduled_instances =
            scheduled_instances_of(&load_node_configs(&client).await?, spec);
        let deployment = deployment_of(
            spec,
            &scheduled_instances,
            &runtime_instances,
            &static_web_evidence,
            now,
        );
        let ready_instance_count = deployment.ready_instance_count;
        let doc_state = load_doc_state(&client, spec).await?;

        let mut active_tasks = Vec::new();
        let task_client = get_buckyos_api_runtime()?.get_task_mgr_client().await?;
        for schema_id in [APP_INSTALL_TASK_SCHEMA_ID, APP_UPDATE_TASK_SCHEMA_ID] {
            let page = task_client
                .list_tasks(buckyos_api::ListTasksReq {
                    schema_id: Some(schema_id.to_string()),
                    runner_app_id: Some(buckyos_api::CONTROL_PANEL_SERVICE_NAME.to_string()),
                    limit: Some(100),
                    ..Default::default()
                })
                .await?;
            for task in page
                .tasks
                .into_iter()
                .filter(|task| !task.phase.is_terminal())
            {
                if let Ok(status) = self
                    .install_engine
                    .status(
                        task.task_id.as_str(),
                        principal.username.as_str(),
                        principal_is_admin(principal),
                    )
                    .await
                {
                    if status.app_instance_id.as_ref() == Some(&spec.app_instance_id) {
                        active_tasks.push(status);
                    }
                }
            }
        }

        let stopped = matches!(spec.state, buckyos_api::ServiceState::Stopped);
        let readiness = if stopped {
            ReadinessState::from_bool(ready_instance_count == 0)
        } else {
            ReadinessState::from_bool(ready_instance_count >= spec.expected_instance_count.max(1))
        };
        let rdb_upgrade = upgrade_status(spec)?;
        let serving_version = if !deployment.should_run {
            None
        } else if deployment.healthy {
            Some(spec.app_doc.version.clone())
        } else {
            let candidate = spec.spec_config.rdb_upgrade.as_ref();
            let active = rdb_upgrade
                .as_ref()
                .and_then(|s| s.active_deployment.as_ref())
                .or_else(|| candidate.and_then(|p| p.previous_deployment.as_ref()));
            let previous_running = !rdb_upgrade.as_ref().is_some_and(|s| s.phase == "preparing")
                && active.is_some()
                && runtime_instances.iter().any(|report| {
                    report.deployment.as_ref() == active
                        && report.deployment_error.is_none()
                        && report.observed_at <= now
                        && report.expires_at > now
                        && report.state == buckyos_api::ServiceInstanceState::Started
                        && report.health == buckyos_api::DeploymentHealth::Healthy
                });
            if previous_running {
                rdb_upgrade
                    .as_ref()
                    .and_then(|s| s.active_version.clone())
                    .or_else(|| candidate.and_then(|p| p.previous_version.clone()))
            } else {
                None
            }
        };
        let mut previous_version = install_record.as_ref().and_then(AppPreviousVersion::of);
        if let (Some(previous), Some(record)) = (previous_version.as_mut(), install_record.as_ref())
        {
            previous.rollback_available &= check_rdb_rollback(&client, spec, record).await.is_ok();
        }
        let available_actions = match management_origin {
            AppManagementOrigin::SystemBuiltin => Vec::new(),
            _ if can_manage => {
                let mut actions = vec!["status".to_string(), "uninstall".to_string()];
                if stopped {
                    actions.push("start".to_string());
                } else {
                    actions.push("stop".to_string());
                    actions.push("restart".to_string());
                }
                if principal_is_admin(principal)
                    && previous_version
                        .as_ref()
                        .is_some_and(|previous| previous.rollback_available)
                {
                    actions.push("rollback".to_string());
                }
                actions
            }
            _ => vec!["status".to_string()],
        };
        let upgrade_interrupts_service =
            upgrade_interrupts_service(spec.app_doc.get_app_type(), deployment.should_run);
        let last_successful_deployment = match install_record.as_ref() {
            Some(record) if record.state == InstallRecordState::Installed => {
                record.target_deployment.clone()
            }
            Some(record) => record.previous_deployment.clone(),
            None => Some(spec.deployment.clone()),
        };
        let rollback_from_deployment = install_record
            .as_ref()
            .filter(|record| record.state == InstallRecordState::RolledBack)
            .and_then(|record| record.target_deployment.clone());
        let snapshot = AppInstallationStatusSnapshot {
            schema_version: APP_INSTALL_SCHEMA_VERSION,
            app_instance_id: spec.app_instance_id.clone(),
            app_did: spec.app_did.clone(),
            app_name: spec.app_name.clone(),
            app_version: spec.app_doc.version.clone(),
            management_origin,
            desired_spec: spec.clone(),
            desired_deployment: spec.deployment.clone(),
            rdb_upgrade,
            serving_version,
            last_successful_deployment,
            rollback_from_deployment,
            install_record,
            active_tasks,
            scheduled_instance_count: scheduled_instances.len() as u32,
            scheduled_instances,
            runtime_instances,
            static_web_evidence,
            desired_instance_count: spec.expected_instance_count,
            ready_instance_count,
            readiness,
            available_actions,
            observed_at: now,
            deployment,
            doc_state,
            previous_version,
            upgrade_interrupts_service,
        };
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::to_value(snapshot).map_err(|error| {
                RPCErrors::ReasonError(format!("serialize app status failed: {error}"))
            })?),
            req.seq,
        ))
    }

    pub(crate) async fn handle_apps_list(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let user_id =
            Self::param_str(&req, "user_id").unwrap_or_else(|| principal.owner_user_id.clone());
        require_self_or_admin(principal, &user_id)?;

        let resolver = Self::app_availability_resolver().await?;
        let client = Self::app_service_system_config_client().await?;
        let node_configs = load_node_configs(&client).await?;
        let mut apps = Vec::new();
        for (installation, decision) in resolver.list_user_installations(&user_id).await? {
            let Some(matched) = decision.availability_match else {
                continue;
            };
            let mut summary = Self::build_app_summary(&installation, Some(matched));
            let (deployment, doc_state) =
                card_lifecycle(&client, &node_configs, &installation.spec).await?;
            insert_card_lifecycle(&mut summary, &deployment, doc_state);
            apps.push(summary);
        }
        apps.sort_by(|left, right| {
            left.get("app_index")
                .and_then(Value::as_u64)
                .unwrap_or_default()
                .cmp(
                    &right
                        .get("app_index")
                        .and_then(Value::as_u64)
                        .unwrap_or_default(),
                )
                .then_with(|| {
                    left.get("app_instance_id")
                        .and_then(Value::as_str)
                        .cmp(&right.get("app_instance_id").and_then(Value::as_str))
                })
        });

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "user_id": user_id,
                "is_zone_owner": crate::terminal::owner_session(principal)
                    && principal.username == user_id
                    && client.get_zone_owner_user_id().await.ok().as_deref() == Some(user_id.as_str()),
                "has_sn": crate::sn_account::zone_sn().is_some(),
                "total": apps.len(),
                "apps": apps,
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_app_detials(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let installation = self.resolve_app_selector(&req, principal).await?;
        let app_instance_id = installation.spec.app_instance_id();
        let resolver = Self::app_availability_resolver().await?;
        let can_manage =
            principal_is_admin(principal) || installation.spec.owner_user_id == principal.username;
        let availability_match = if can_manage {
            resolver
                .check_user(&principal.username, app_instance_id)
                .await
                .ok()
                .and_then(|decision| decision.availability_match)
        } else {
            let decision = resolver
                .check_user(&principal.username, app_instance_id)
                .await?;
            if !decision.allowed {
                return Err(RPCErrors::NoPermission("AppAccessDenied".to_string()));
            }
            decision.availability_match
        };
        let mut summary = Self::build_app_summary(&installation, availability_match);
        let client = Self::app_service_system_config_client().await?;
        let (deployment, doc_state) = card_lifecycle(
            &client,
            &load_node_configs(&client).await?,
            &installation.spec,
        )
        .await?;
        insert_card_lifecycle(&mut summary, &deployment, doc_state);
        let spec = serde_json::to_value(&installation.spec).map_err(|error| {
            RPCErrors::ReasonError(format!("failed to serialize app spec: {error}"))
        })?;

        Ok(RPCResponse::new(
            RPCResult::Success(json!({
                "app_id": installation.spec.app_id(),
                "app_instance_id": installation.spec.app_instance_id(),
                "owner_user_id": installation.spec.owner_user_id,
                "spec_path": installation.spec_path,
                "summary": summary,
                "spec": spec,
            })),
            req.seq,
        ))
    }

    pub(crate) async fn handle_app_availability_get(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let app_instance_id = Self::require_param_str(&req, "app_instance_id")?
            .parse::<AppInstanceId>()
            .map_err(RPCErrors::ParseRequestError)?;
        let resolver = Self::app_availability_resolver().await?;
        let installation = resolver.resolve_installation(&app_instance_id).await?;
        if !principal_is_admin(principal) && installation.spec.owner_user_id != principal.username {
            return Err(RPCErrors::NoPermission(
                "only the app owner or an admin can inspect the policy".to_string(),
            ));
        }
        let policy = resolver
            .load_policy(&app_instance_id)
            .await?
            .map(|(policy, _)| policy)
            .unwrap_or_else(|| AppAvailabilityPolicy::owner_default(app_instance_id));
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::to_value(policy).map_err(|error| {
                RPCErrors::ReasonError(format!("failed to serialize policy: {error}"))
            })?),
            req.seq,
        ))
    }

    pub(crate) async fn handle_app_availability_set(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        if !principal.is_user_session || !principal.is_control_panel_session {
            return Err(RPCErrors::NoPermission(
                "availability changes require a user-authenticated Control Panel session"
                    .to_string(),
            ));
        }
        let app_instance_id = Self::require_param_str(&req, "app_instance_id")?
            .parse::<AppInstanceId>()
            .map_err(RPCErrors::ParseRequestError)?;
        let expected_revision = Self::param_u64(&req, "expected_revision")
            .ok_or_else(|| RPCErrors::ParseRequestError("missing expected_revision".to_string()))?;
        let group_rules: Vec<AppAvailabilityGroupRule> = serde_json::from_value(
            req.params
                .get("group_rules")
                .cloned()
                .unwrap_or_else(|| json!([])),
        )
        .map_err(|error| RPCErrors::ParseRequestError(format!("invalid group_rules: {error}")))?;
        let user_rules: Vec<AppAvailabilityUserRule> = serde_json::from_value(
            req.params
                .get("user_rules")
                .cloned()
                .unwrap_or_else(|| json!([])),
        )
        .map_err(|error| RPCErrors::ParseRequestError(format!("invalid user_rules: {error}")))?;
        validate_availability_rules(&group_rules, &user_rules)?;

        let client = Self::app_service_system_config_client().await?;
        let resolver = AppAvailabilityResolver::new(client.clone());
        let installation = resolver.resolve_installation(&app_instance_id).await?;
        if installation.spec.owner_user_id != principal.username {
            return Err(RPCErrors::NoPermission(
                "only the app owner can modify availability".to_string(),
            ));
        }
        let referenced_groups: Vec<&str> = group_rules
            .iter()
            .filter_map(|rule| {
                rule.group_id
                    .strip_prefix(buckyos_api::USER_GROUP_REF_PREFIX)
            })
            .collect();
        if !referenced_groups.is_empty() {
            let defined = crate::user_group_mgr::load_user_group_directory()
                .await?
                .defined_group_ids();
            if let Some(missing) = referenced_groups
                .iter()
                .find(|group_id| !defined.contains(**group_id))
            {
                return Err(RPCErrors::ParseRequestError(format!(
                    "user group '{missing}' does not exist"
                )));
            }
        }
        for rule in &user_rules {
            resolver.get_user_settings(&rule.user_id).await?;
        }

        let current = resolver.load_policy(&app_instance_id).await?;
        let (current_revision, system_revision) = match current {
            Some((policy, revision)) => (policy.revision, Some(revision)),
            None => (0, None),
        };
        if current_revision != expected_revision {
            return Err(RPCErrors::ReasonError(format!(
                "availability revision conflict: expected {expected_revision}, current {current_revision}"
            )));
        }

        let next_revision = current_revision + 1;
        let policy = AppAvailabilityPolicy {
            schema_version: APP_AVAILABILITY_SCHEMA_VERSION,
            app_instance_id: app_instance_id.clone(),
            default_effect: AvailabilityEffect::Deny,
            group_rules,
            user_rules,
            revision: next_revision,
            updated_by: principal.username.clone(),
            updated_at: buckyos_get_unix_timestamp(),
        };
        let policy_key = app_availability_policy_key(&app_instance_id);
        let policy_value = serde_json::to_string(&policy).map_err(|error| {
            RPCErrors::ReasonError(format!("failed to serialize availability policy: {error}"))
        })?;
        let audit_key = app_availability_audit_key(&app_instance_id, next_revision);
        let audit_value = json!({
            "schema_version": APP_AVAILABILITY_SCHEMA_VERSION,
            "app_instance_id": app_instance_id,
            "updated_by": principal.username,
            "updated_at": policy.updated_at,
            "old_revision": current_revision,
            "new_revision": next_revision,
            "group_rule_count": policy.group_rules.len(),
            "user_rule_count": policy.user_rules.len(),
            "guest_allowed": policy_guest_allowed(&policy),
        })
        .to_string();

        let mut actions = HashMap::new();
        actions.insert(
            policy_key.clone(),
            if system_revision.is_some() {
                KVAction::Update(policy_value)
            } else {
                KVAction::Create(policy_value)
            },
        );
        actions.insert(audit_key, KVAction::Create(audit_value));

        client
            .exec_tx(
                actions,
                system_revision.map(|revision| (policy_key, revision)),
            )
            .await
            .map_err(|error| {
                RPCErrors::ReasonError(format!("availability CAS update failed: {error}"))
            })?;

        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::to_value(policy).map_err(|error| {
                RPCErrors::ReasonError(format!("failed to serialize policy: {error}"))
            })?),
            req.seq,
        ))
    }

    pub(crate) async fn handle_app_availability_check(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let app_instance_id = Self::require_param_str(&req, "app_instance_id")?
            .parse::<AppInstanceId>()
            .map_err(RPCErrors::ParseRequestError)?;
        let user_id =
            Self::param_str(&req, "user_id").unwrap_or_else(|| principal.owner_user_id.clone());
        let resolver = Self::app_availability_resolver().await?;
        let installation = resolver.resolve_installation(&app_instance_id).await?;
        let can_diagnose = principal_is_admin(principal)
            || principal.username == user_id
            || installation.spec.owner_user_id == principal.username;
        if !can_diagnose {
            return Err(RPCErrors::NoPermission(
                "not allowed to diagnose this app availability relation".to_string(),
            ));
        }
        let decision = if user_id == "guest" {
            resolver.check_guest(&app_instance_id).await?
        } else {
            resolver.check_user(&user_id, &app_instance_id).await?
        };
        Ok(RPCResponse::new(
            RPCResult::Success(serde_json::to_value(decision).map_err(|error| {
                RPCErrors::ReasonError(format!("failed to serialize decision: {error}"))
            })?),
            req.seq,
        ))
    }
}
