use ::kRPC::{RPCContext, RPCErrors, Result};
use async_trait::async_trait;
use buckyos_api::*;
use buckyos_kit::{buckyos_get_unix_timestamp, KVAction};
use ndn_lib::NamedObject;
use package_lib::PackageId;
use std::collections::{BTreeSet, HashMap};

use crate::scheduler_server::SchedulerServer;
use crate::system_config_agent::{refresh_rbac, schedule_once};

#[path = "install_plan_upgrade.rs"]
mod upgrade;

const EXECUTION_ROOT: &str = "system/scheduler/install_plan_executions";
const MAX_CAS_RETRIES: usize = 8;

fn install_error(
    code: InstallErrorCode,
    retryable: bool,
    message: impl Into<String>,
) -> InstallError {
    InstallError::new(InstallStage::Deploy, code, retryable, message)
}

fn rpc_error(error: impl ToString) -> RPCErrors {
    RPCErrors::ReasonError(error.to_string())
}

fn read_install_record(key: &str, raw: &str) -> Result<InstallRecord> {
    let unreadable = |found: String| {
        rpc_error(completed_install::pre_release_data(
            key,
            found,
            format!("schema_version {APP_INSTALL_SCHEMA_VERSION}"),
        ))
    };
    let record: InstallRecord = serde_json::from_str(raw)
        .map_err(|error| unreadable(format!("an unknown layout ({error})")))?;
    if record.schema_version != APP_INSTALL_SCHEMA_VERSION {
        return Err(unreadable(format!("schema_version {}", record.schema_version)));
    }
    Ok(record)
}

fn read_execution_record(path: &str, raw: &str) -> Result<InstallPlanExecutionRecord> {
    let unreadable = |found: String| {
        rpc_error(completed_install::pre_release_data(
            path,
            found,
            format!("schema_version {INSTALL_PLAN_EXECUTION_SCHEMA_VERSION}"),
        ))
    };
    let record: InstallPlanExecutionRecord = serde_json::from_str(raw)
        .map_err(|error| unreadable(format!("an unknown layout ({error})")))?;
    if record.schema_version != INSTALL_PLAN_EXECUTION_SCHEMA_VERSION {
        return Err(unreadable(format!("schema_version {}", record.schema_version)));
    }
    if record.key.storage_key() != path {
        return Err(rpc_error(format!(
            "corrupt scheduler InstallPlan execution record at {path}"
        )));
    }
    Ok(record)
}

fn validate_install_target(
    plan_use: InstallPlanUse,
    current_spec: Option<&AppServiceSpec>,
) -> std::result::Result<(), InstallError> {
    let installed = current_spec.is_some_and(AppServiceSpec::is_installed);
    match plan_use {
        InstallPlanUse::FreshInstall if installed => Err(install_error(
            InstallErrorCode::PlanNotApplicable,
            false,
            "FreshInstall cannot replace an existing AppSpec",
        )),
        InstallPlanUse::Upgrade if !installed => Err(install_error(
            InstallErrorCode::PlanNotApplicable,
            false,
            "Upgrade requires an existing AppSpec",
        )),
        _ => Ok(()),
    }
}

fn carried_model_section(
    current_spec: Option<&AppServiceSpec>,
    app_doc: &AppDoc,
) -> Option<ModelSpecSection> {
    if app_doc.get_app_type() != AppType::Model {
        return None;
    }
    current_spec.and_then(|spec| spec.model.clone())
}

/// An installed model App's spec written field by field, all but `model`: local-models writes
/// that section at any time, and the commit's only CAS is on the registry (the cancel fence).
fn spec_fields_but_model(
    current: &AppServiceSpec,
    spec: &AppServiceSpec,
) -> Result<HashMap<String, Option<serde_json::Value>>> {
    let fields = |spec: &AppServiceSpec| {
        serde_json::to_value(spec)
            .and_then(serde_json::from_value::<serde_json::Map<String, serde_json::Value>>)
            .map_err(rpc_error)
    };
    let mut paths: HashMap<_, _> = fields(current)?
        .into_iter()
        .map(|(field, _)| (field, None))
        .collect();
    paths.extend(
        fields(spec)?
            .into_iter()
            .map(|(field, value)| (field, Some(value))),
    );
    paths.remove("model");
    Ok(paths)
}

fn execution_owns_installation(
    execution: &InstallPlanExecutionRecord,
    spec: &AppServiceSpec,
    installed: &InstallRecord,
) -> bool {
    spec.is_installed()
        && spec.app_instance_id == execution.key.app_instance_id
        && spec.deployment.task_id == execution.key.task_id
        && spec.deployment.app_doc_object_id == execution.plan.app.object_id
        && installed.app_instance_id == execution.key.app_instance_id
        && installed.task_id == execution.key.task_id
        && installed.plan_fingerprint == execution.key.plan_fingerprint
        && installed.target_deployment.as_ref() == Some(&spec.deployment)
}

fn serialize<T: serde::Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(rpc_error)
}

fn validate_dns_label(value: &str) -> std::result::Result<(), InstallError> {
    if value.is_empty()
        || value.len() > 63
        || value.starts_with('-')
        || value.ends_with('-')
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(install_error(
            InstallErrorCode::InvalidRequest,
            false,
            format!("invalid shortcut hostname `{value}`"),
        ));
    }
    Ok(())
}

fn validate_plan(plan: &InstallPlan) -> std::result::Result<Vec<DeploymentPackage>, InstallError> {
    if plan.schema_version != APP_INSTALL_SCHEMA_VERSION {
        return Err(install_error(
            InstallErrorCode::UnsupportedSchemaVersion,
            false,
            format!(
                "unsupported InstallPlan schema_version {}",
                plan.schema_version
            ),
        ));
    }
    if !plan.fingerprint_is_valid() {
        return Err(install_error(
            InstallErrorCode::PlanStale,
            false,
            "InstallPlan fingerprint does not match its immutable material",
        ));
    }
    let app_doc_binding_valid = plan.resolution.app_doc_object_id.as_ref()
        == Some(&plan.app.object_id)
        || plan
            .resolution
            .has_local_developer_authority_for(&plan.source_identity);
    if plan.owner_user_id != plan.app_instance_id.owner_user_id()
        || plan.app.did != *plan.app_doc.app_did()
        || plan.resolution.app_did != plan.app.did
        || !app_doc_binding_valid
        || AppId::from_app_did(&plan.app.did).as_ref() != Ok(plan.app_instance_id.app_id())
    {
        return Err(install_error(
            InstallErrorCode::InvalidRequest,
            false,
            "InstallPlan AppDID/AppInstance/owner identity is inconsistent",
        ));
    }
    plan.app_doc.validate().map_err(|error| {
        install_error(
            InstallErrorCode::VerificationFailed,
            false,
            error.to_string(),
        )
    })?;
    let (app_doc_object_id, _) = plan.app_doc.gen_obj_id();
    if app_doc_object_id != plan.app.object_id {
        return Err(install_error(
            InstallErrorCode::VerificationFailed,
            false,
            "InstallPlan AppDoc snapshot ObjectId does not match AppDocumentRef",
        ));
    }

    plan.selected_packages
        .iter()
        .map(|package| {
            let meta_id = package.package_meta_id.clone().ok_or_else(|| {
                install_error(
                    InstallErrorCode::InvalidPackage,
                    false,
                    format!(
                        "deployment package `{}` does not pin a Package Meta ObjectId",
                        package.sub_pkg_name
                    ),
                )
            })?;
            let parsed = PackageId::parse(&package.pkg_id).map_err(|error| {
                install_error(
                    InstallErrorCode::InvalidPackage,
                    false,
                    format!("invalid exact PackageId `{}`: {error}", package.pkg_id),
                )
            })?;
            if parsed.objid.as_deref() != Some(meta_id.to_string().as_str()) {
                return Err(install_error(
                    InstallErrorCode::InvalidPackage,
                    false,
                    format!(
                        "PackageId `{}` does not pin Package Meta ObjectId `{meta_id}`",
                        package.pkg_id
                    ),
                ));
            }
            Ok(DeploymentPackage {
                sub_pkg_name: package.sub_pkg_name.clone(),
                pkg_id: package.pkg_id.clone(),
                package_meta_object_id: meta_id,
                docker_image_name: package.docker_image_name.clone(),
                docker_image_digest: package.docker_image_digest.clone(),
            })
        })
        .collect()
}

fn default_reserved_hostnames(settings: &ZoneGatewaySettings) -> BTreeSet<String> {
    let mut reserved = BTreeSet::from([
        "_".to_string(),
        "www".to_string(),
        "sys".to_string(),
        "jump".to_string(),
        "homestation".to_string(),
        "share".to_string(),
        "s3".to_string(),
    ]);
    reserved.extend(settings.shortcuts.keys().cloned());
    reserved
}

fn apply_default_hostname(config: &mut ServiceSpecConfig, hostname: &str) {
    for expose in config.expose_config.values_mut() {
        if matches!(
            &expose.route,
            ServiceExposeRouteConfig::Web { sub_hostname, .. } if sub_hostname.is_empty()
        ) {
            expose.set_sub_hostname(vec![hostname.to_string()]);
        }
    }
}

fn initial_guest_availability_policy(
    app_instance_id: &AppInstanceId,
    config: &ServiceSpecConfig,
    updated_by: &str,
    updated_at: u64,
) -> Option<AppAvailabilityPolicy> {
    config
        .expose_config
        .values()
        .any(|expose| expose.allow_guest)
        .then(|| AppAvailabilityPolicy {
            schema_version: APP_AVAILABILITY_SCHEMA_VERSION,
            app_instance_id: app_instance_id.clone(),
            default_effect: AvailabilityEffect::Deny,
            group_rules: vec![AppAvailabilityGroupRule {
                group_id: "guest".to_string(),
                effect: AvailabilityEffect::Allow,
            }],
            user_rules: Vec::new(),
            revision: 1,
            updated_by: updated_by.to_string(),
            updated_at,
        })
}

/// The availability policy an install writes from the App's declaration (`allow_guest` on an
/// exposed service), with the revision it replaces (0: none). A first install creates it; a
/// reinstall after an uninstall (which reset the policy to deny-all, M4) initializes it again
/// from the declaration. An upgrade keeps whatever the owner set.
fn initial_policy_write(
    initial: Option<AppAvailabilityPolicy>,
    existing: Option<&AppAvailabilityPolicy>,
    reinstall: bool,
) -> Option<(AppAvailabilityPolicy, u64)> {
    let mut policy = initial?;
    match existing {
        None => Some((policy, 0)),
        Some(existing) if reinstall => {
            policy.revision = existing.revision + 1;
            Some((policy, existing.revision))
        }
        Some(_) => None,
    }
}

impl SchedulerServer {
    async fn load_gateway_settings(&self) -> Result<(ZoneGatewaySettings, u64)> {
        match self.system_config_client.get(ZONE_GATEWAY_SETTINGS_KEY).await {
            Ok(value) => Ok((
                ZoneGatewaySettings::parse(&value.value).map_err(rpc_error)?,
                value.version,
            )),
            Err(SystemConfigError::KeyNotFound(_)) => Err(rpc_error(completed_install::pre_release_data(
                ZONE_GATEWAY_SETTINGS_KEY,
                "no settings",
                "the settings the scheduler writes at boot",
            ))),
            Err(error) => Err(rpc_error(error)),
        }
    }

    async fn load_execution(
        &self,
        key: &InstallPlanExecutionKey,
    ) -> Result<(InstallPlanExecutionRecord, u64)> {
        let path = key.storage_key();
        let value = self
            .system_config_client
            .get(&path)
            .await
            .map_err(rpc_error)?;
        let record = read_execution_record(&path, &value.value)?;
        if record.key != *key {
            return Err(rpc_error("corrupt scheduler InstallPlan execution record"));
        }
        Ok((record, value.version))
    }

    async fn update_execution(
        &self,
        path: &str,
        record: &InstallPlanExecutionRecord,
        expected_revision: u64,
    ) -> Result<()> {
        let mut actions = HashMap::new();
        actions.insert(path.to_string(), KVAction::Update(serialize(record)?));
        self.system_config_client
            .exec_tx(actions, Some((path.to_string(), expected_revision)))
            .await
            .map_err(rpc_error)?;
        Ok(())
    }

    async fn load_current_deployment(
        &self,
        record: &InstallPlanExecutionRecord,
    ) -> Result<Option<(String, u64, InstallRecord)>> {
        let spec_path = user_app_spec_key(
            record.key.app_instance_id.owner_user_id(),
            record.key.app_instance_id.app_id(),
        );
        let spec_value = match self.system_config_client.get(&spec_path).await {
            Ok(value) => value,
            Err(SystemConfigError::KeyNotFound(_)) => return Ok(None),
            Err(error) => return Err(rpc_error(error)),
        };
        let spec: AppServiceSpec = serde_json::from_str(&spec_value.value).map_err(rpc_error)?;
        let installed_path = install_record_key(
            record.key.app_instance_id.owner_user_id(),
            record.key.app_instance_id.app_id(),
        );
        let value = match self.system_config_client.get(&installed_path).await {
            Ok(value) => value,
            Err(SystemConfigError::KeyNotFound(_)) => return Ok(None),
            Err(error) => return Err(rpc_error(error)),
        };
        let installed = read_install_record(&installed_path, &value.value)?;
        Ok(
            execution_owns_installation(record, &spec, &installed).then_some((
                spec_path,
                spec_value.version,
                installed,
            )),
        )
    }

    async fn fail_superseded_execution(
        &self,
        record: InstallPlanExecutionRecord,
        revision: u64,
    ) -> Result<InstallPlanExecutionRecord> {
        self.fail_execution(
            &record.key.storage_key(),
            record,
            revision,
            install_error(
                InstallErrorCode::PlanNotApplicable,
                false,
                "installation has been uninstalled or replaced by another deployment",
            ),
        )
        .await
    }

    async fn fail_execution(
        &self,
        path: &str,
        mut record: InstallPlanExecutionRecord,
        revision: u64,
        error: InstallError,
    ) -> Result<InstallPlanExecutionRecord> {
        if matches!(
            record.state,
            InstallPlanExecutionState::Completed | InstallPlanExecutionState::Canceled
        ) {
            return Ok(record);
        }
        record.state = InstallPlanExecutionState::Failed;
        record.error = Some(error);
        record.updated_at = buckyos_get_unix_timestamp();
        if record.commit_point.is_committed() {
            let mut conflict = None;
            for _ in 0..MAX_CAS_RETRIES {
                let Some((spec_path, spec_revision, mut installed)) =
                    self.load_current_deployment(&record).await?
                else {
                    conflict = None;
                    break;
                };
                let (current, current_revision) = self.load_execution(&record.key).await?;
                if current_revision != revision {
                    return Ok(current);
                }
                installed.state = InstallRecordState::DeployedButActivationFailed;
                installed.last_error = record.error.clone();
                installed.updated_at = record.updated_at;
                let actions = HashMap::from([
                    (path.to_string(), KVAction::Update(serialize(&record)?)),
                    (
                        install_record_key(
                            &record.plan.owner_user_id,
                            record.key.app_instance_id.app_id(),
                        ),
                        KVAction::Update(serialize(&installed)?),
                    ),
                ]);
                match self
                    .system_config_client
                    .exec_tx(actions, Some((spec_path, spec_revision)))
                    .await
                {
                    Ok(_) => return Ok(record),
                    Err(error) => conflict = Some(error),
                }
            }
            if let Some(error) = conflict {
                return Err(rpc_error(error));
            }
        }
        self.update_execution(path, &record, revision).await?;
        Ok(record)
    }

    async fn publish_committed_install(
        &self,
        key: &InstallPlanExecutionKey,
    ) -> Result<InstallPlanExecutionRecord> {
        let path = key.storage_key();
        let (record, revision) = self.load_execution(key).await?;
        if self.load_current_deployment(&record).await?.is_none() {
            return self.fail_superseded_execution(record, revision).await;
        }
        match schedule_once(&self.system_config_client, None).await {
            Ok(_) => Box::pin(self.complete_install_execution(key)).await,
            Err(error) => {
                log::error!("install schedule failed: {error:#}");
                let (record, revision) = self.load_execution(key).await?;
                self.fail_execution(
                    &path,
                    record,
                    revision,
                    install_error(
                        InstallErrorCode::ActivationFailed,
                        true,
                        error.root_cause().to_string(),
                    ),
                )
                .await
            }
        }
    }

    async fn complete_install_execution(
        &self,
        key: &InstallPlanExecutionKey,
    ) -> Result<InstallPlanExecutionRecord> {
        let path = key.storage_key();
        let mut conflict = None;
        for _ in 0..MAX_CAS_RETRIES {
            let (mut record, record_revision) = self.load_execution(key).await?;
            if matches!(record.state, InstallPlanExecutionState::Completed | InstallPlanExecutionState::Canceled)
                || record.error.as_ref().is_some_and(|error| !error.retryable)
            {
                return Ok(record);
            }
            let install_record_path = install_record_key(
                &record.plan.owner_user_id,
                record.plan.app_instance_id.app_id(),
            );
            let Some((spec_path, spec_revision, mut install_record)) =
                self.load_current_deployment(&record).await?
            else {
                return self
                    .fail_superseded_execution(record, record_revision)
                    .await;
            };
            let (current, current_revision) = self.load_execution(key).await?;
            if current_revision != record_revision
                || matches!(
                    current.state,
                    InstallPlanExecutionState::Completed | InstallPlanExecutionState::Canceled
                )
            {
                return Ok(current);
            }
            if record.plan.service_spec_config.rdb_upgrade.is_some() {
                if let Some(waiting_or_restored) = Box::pin(self.check_upgrade_activation(
                    &record,
                    &spec_path,
                    spec_revision,
                    &install_record,
                ))
                .await?
                {
                    return Ok(waiting_or_restored);
                }
            }
            install_record.state = InstallRecordState::Installed;
            install_record.updated_at = buckyos_get_unix_timestamp();
            install_record.last_error = None;
            record.state = InstallPlanExecutionState::Completed;
            record.error = None;
            record.commit_point = InstallPlanCommitPoint::NodeConfigPublished;
            record.updated_at = install_record.updated_at;
            let mut actions = HashMap::new();
            actions.insert(path.clone(), KVAction::Update(serialize(&record)?));
            actions.insert(
                install_record_path,
                KVAction::Update(serialize(&install_record)?),
            );
            match self
                .system_config_client
                .exec_tx(actions, Some((spec_path, spec_revision)))
                .await
            {
                Ok(_) => return Ok(record),
                Err(error) => conflict = Some(error),
            }
        }
        Err(rpc_error(conflict.unwrap()))
    }

    async fn execute_install_plan(
        &self,
        key: &InstallPlanExecutionKey,
        resume_claimed: bool,
    ) -> Result<InstallPlanExecutionRecord> {
        let record = Box::pin(self.commit_install_plan(key, resume_claimed)).await?;
        if record.state == InstallPlanExecutionState::Committed {
            return Box::pin(self.publish_committed_install(key)).await;
        }
        Ok(record)
    }

    async fn commit_install_plan(
        &self,
        key: &InstallPlanExecutionKey,
        resume_claimed: bool,
    ) -> Result<InstallPlanExecutionRecord> {
        let path = key.storage_key();
        let (mut record, mut record_revision) = self.load_execution(key).await?;
        if record.state == InstallPlanExecutionState::Pending {
            record.state = InstallPlanExecutionState::Claimed;
            record.commit_point = InstallPlanCommitPoint::Claimed;
            record.claimed_at = buckyos_get_unix_timestamp();
            record.updated_at = record.claimed_at;
            self.update_execution(&path, &record, record_revision)
                .await?;
            let loaded = self.load_execution(key).await?;
            record = loaded.0;
            record_revision = loaded.1;
        } else if record.state == InstallPlanExecutionState::Claimed && resume_claimed {
            record.claimed_at = buckyos_get_unix_timestamp();
            record.updated_at = record.claimed_at;
            self.update_execution(&path, &record, record_revision)
                .await?;
            let loaded = self.load_execution(key).await?;
            record = loaded.0;
            record_revision = loaded.1;
        } else {
            return Ok(record);
        }

        let packages = match validate_plan(&record.plan) {
            Ok(packages) => packages,
            Err(error) => {
                return self
                    .fail_execution(&path, record, record_revision, error)
                    .await
            }
        };

        for _ in 0..MAX_CAS_RETRIES {
            let registry_value = self
                .system_config_client
                .get(APP_REGISTRY_KEY)
                .await
                .map_err(rpc_error)?;
            let loaded = self.load_execution(key).await?;
            record = loaded.0;
            record_revision = loaded.1;
            if record.state != InstallPlanExecutionState::Claimed
                || record.commit_point != InstallPlanCommitPoint::Claimed
            {
                return Ok(record);
            }
            let mut registry: AppRegistry =
                serde_json::from_str(&registry_value.value).map_err(rpc_error)?;
            let (gateway_settings, _) = self.load_gateway_settings().await?;
            let reserved = default_reserved_hostnames(&gateway_settings);
            let zone_owner = self
                .system_config_client
                .get_zone_owner_user_id()
                .await
                .map_err(rpc_error)?;
            let (_, allocation) = match registry.allocate(
                &record.plan.app.did,
                &record.plan.owner_user_id,
                &zone_owner,
                &reserved,
                buckyos_get_unix_timestamp(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    return self
                        .fail_execution(
                            &path,
                            record,
                            record_revision,
                            install_error(InstallErrorCode::ConfigBlocked, false, error),
                        )
                        .await
                }
            };
            let app_allocation = registry.apps[record.plan.app_instance_id.app_id()].clone();
            let spec_key = user_app_spec_key(
                &record.plan.owner_user_id,
                record.plan.app_instance_id.app_id(),
            );
            let current_spec = match self.system_config_client.get(&spec_key).await {
                Ok(value) => Some((
                    serde_json::from_str::<AppServiceSpec>(&value.value).map_err(rpc_error)?,
                    value.version,
                )),
                Err(SystemConfigError::KeyNotFound(_)) => None,
                Err(error) => return Err(rpc_error(error)),
            };
            if let Err(error) = validate_install_target(
                record.plan.plan_use,
                current_spec.as_ref().map(|(spec, _)| spec),
            ) {
                return self
                    .fail_execution(&path, record, record_revision, error)
                    .await;
            }
            if matches!(record.plan.plan_use, InstallPlanUse::Satisfied) {
                record.state = InstallPlanExecutionState::Completed;
                record.commit_point = InstallPlanCommitPoint::DesiredStateCommitted;
                record.updated_at = buckyos_get_unix_timestamp();
                self.update_execution(&path, &record, record_revision)
                    .await?;
                return Ok(record);
            }

            if let Err(error) =
                Box::pin(self.check_approved_upgrade(
                    &record.plan,
                    current_spec.as_ref().map(|(spec, _)| spec),
                ))
                .await
            {
                return self
                    .fail_execution(&path, record, record_revision, error)
                    .await;
            }

            let generation = current_spec
                .as_ref()
                .map(|(spec, _)| spec.deployment.spec_generation + 1)
                .unwrap_or(1);
            let pikg_digest = match &record.plan.source_identity {
                InstallSourceIdentity::Pikg { pikg_digest, .. } => Some(pikg_digest.clone()),
                InstallSourceIdentity::Catalog { .. } => None,
            };
            let deployment = DeploymentIdentity {
                app_instance_id: record.plan.app_instance_id.clone(),
                task_id: record.plan.task_id.clone(),
                app_doc_object_id: record.plan.app.object_id.clone(),
                spec_generation: generation,
                pikg_digest: pikg_digest.clone(),
            };
            let mut spec_config = record.plan.service_spec_config.clone();
            apply_default_hostname(&mut spec_config, &allocation.app_host_name);
            let spec = AppServiceSpec {
                app_instance_id: record.plan.app_instance_id.clone(),
                app_did: record.plan.app.did.clone(),
                deployment: deployment.clone(),
                app_doc: record.plan.app_doc.clone(),
                app_name: app_allocation.app_name,
                app_host_name: allocation.app_host_name,
                app_index: allocation.app_index,
                owner_user_id: record.plan.owner_user_id.clone(),
                permission: record.plan.install_params.permissions.clone(),
                selected_components: record.plan.install_params.selected_components.clone(),
                packages: packages.clone(),
                enable: record.plan.install_params.auto_start,
                expected_instance_count: record.plan.install_params.expected_instance_count,
                state: if record.plan.install_params.auto_start {
                    ServiceState::New
                } else {
                    ServiceState::Stopped
                },
                spec_config: spec_config.clone(),
                model: carried_model_section(
                    current_spec.as_ref().map(|(spec, _)| spec),
                    &record.plan.app_doc,
                ),
            };
            let install_record_key = install_record_key(
                &record.plan.owner_user_id,
                record.plan.app_instance_id.app_id(),
            );
            let current_install_record =
                match self.system_config_client.get(&install_record_key).await {
                    Ok(value) => Some(read_install_record(&install_record_key, &value.value)?),
                    Err(SystemConfigError::KeyNotFound(_)) => None,
                    Err(error) => return Err(rpc_error(error)),
                };
            let now = buckyos_get_unix_timestamp();
            let initial_guest_policy = initial_guest_availability_policy(
                &record.plan.app_instance_id,
                &spec_config,
                &record.plan.owner_user_id,
                now,
            );
            let policy_key = app_availability_policy_key(&record.plan.app_instance_id);
            let reinstall = current_spec
                .as_ref()
                .is_some_and(|(spec, _)| spec.state == ServiceState::Deleted);
            let policy_write = if initial_guest_policy.is_some() {
                let existing = match self.system_config_client.get(&policy_key).await {
                    Ok(value) => Some(
                        serde_json::from_str::<AppAvailabilityPolicy>(&value.value)
                            .map_err(rpc_error)?,
                    ),
                    Err(SystemConfigError::KeyNotFound(_)) => None,
                    Err(error) => return Err(rpc_error(error)),
                };
                initial_policy_write(initial_guest_policy.clone(), existing.as_ref(), reinstall)
            } else {
                None
            };
            let removal_key = app_removal_request_key(
                &record.plan.owner_user_id,
                record.plan.app_instance_id.app_id(),
            );
            let stale_removal = reinstall
                && match self.system_config_client.get(&removal_key).await {
                    Ok(_) => true,
                    Err(SystemConfigError::KeyNotFound(_)) => false,
                    Err(error) => return Err(rpc_error(error)),
                };
            let install_record = InstallRecord {
                schema_version: APP_INSTALL_SCHEMA_VERSION,
                app: record.plan.app.clone(),
                owner_user_id: record.plan.owner_user_id.clone(),
                app_instance_id: record.plan.app_instance_id.clone(),
                resolution: record.plan.resolution.clone(),
                package_meta_ids: packages
                    .iter()
                    .map(|package| package.package_meta_object_id.clone())
                    .collect(),
                pikg_digest,
                target: record.plan.target.clone(),
                install_params: record.plan.install_params.clone(),
                service_spec_config: spec_config,
                target_deployment: Some(deployment.clone()),
                previous_deployment: current_spec
                    .as_ref()
                    .map(|(spec, _)| spec.deployment.clone()),
                state: InstallRecordState::Deploying,
                task_id: record.plan.task_id.clone(),
                proof_id: None,
                plan_fingerprint: record.plan.plan_fingerprint.clone(),
                created_at: current_install_record
                    .as_ref()
                    .map(|current| current.created_at)
                    .unwrap_or(now),
                updated_at: now,
                last_error: None,
                pikg_obj_id: None,
                pikg: None,
                previous: current_install_record
                    .as_ref()
                    .filter(|_| !reinstall)
                    .and_then(|current| {
                        if current.app.object_id != record.plan.app.object_id {
                            Some(buckyos_api::InstallRecordPrevious::of(current))
                        } else {
                            current.previous.clone()
                        }
                    }),
            };

            record.state = InstallPlanExecutionState::Committed;
            record.commit_point = InstallPlanCommitPoint::DesiredStateCommitted;
            record.registry_revision = Some(registry_value.version + 1);
            record.app_spec_revision = Some(
                current_spec
                    .as_ref()
                    .map(|(_, revision)| revision + 1)
                    .unwrap_or(1),
            );
            record.registry = Some(registry.clone());
            record.updated_at = now;

            let mut actions = HashMap::new();
            if record.plan.service_spec_config.rdb_upgrade.is_some() {
                let snapshot = AppUpgradeSnapshot {
                    schema_version: APP_UPGRADE_SNAPSHOT_SCHEMA_VERSION,
                    key: key.clone(),
                    target_deployment: deployment.clone(),
                    prior_spec: current_spec.as_ref().map(|(spec, _)| spec.clone()),
                    prior_install_record: current_install_record.clone(),
                };
                actions.insert(
                    key.upgrade_snapshot_key(),
                    KVAction::Create(serialize(&snapshot)?),
                );
            }
            actions.insert(
                APP_REGISTRY_KEY.to_string(),
                KVAction::Update(serialize(&registry)?),
            );
            actions.insert(
                spec_key,
                match &current_spec {
                    Some((current, _)) if spec.app_doc.get_app_type() == AppType::Model => {
                        KVAction::SetByJsonPath(spec_fields_but_model(current, &spec)?)
                    }
                    Some(_) => KVAction::Update(serialize(&spec)?),
                    None => KVAction::Create(serialize(&spec)?),
                },
            );
            actions.insert(
                install_record_key,
                if current_install_record.is_some() {
                    KVAction::Update(serialize(&install_record)?)
                } else {
                    KVAction::Create(serialize(&install_record)?)
                },
            );
            if stale_removal {
                actions.insert(removal_key, KVAction::Remove);
            }
            if let Some((policy, old_revision)) = &policy_write {
                actions.insert(
                    policy_key,
                    if *old_revision == 0 {
                        KVAction::Create(serialize(policy)?)
                    } else {
                        KVAction::Update(serialize(policy)?)
                    },
                );
                actions.insert(
                    app_availability_audit_key(&record.plan.app_instance_id, policy.revision),
                    KVAction::Create(
                        serde_json::json!({
                            "schema_version": APP_AVAILABILITY_SCHEMA_VERSION,
                            "app_instance_id": record.plan.app_instance_id,
                            "updated_by": policy.updated_by,
                            "updated_at": policy.updated_at,
                            "old_revision": old_revision,
                            "new_revision": policy.revision,
                            "change": "install_default",
                            "group_rule_count": policy.group_rules.len(),
                            "user_rule_count": policy.user_rules.len(),
                            "guest_allowed": true,
                        })
                        .to_string(),
                    ),
                );
            }
            actions.insert(path.clone(), KVAction::Update(serialize(&record)?));
            match self
                .system_config_client
                .exec_tx(
                    actions,
                    Some((APP_REGISTRY_KEY.to_string(), registry_value.version)),
                )
                .await
            {
                Ok(_) => {
                    let loaded = self.load_execution(key).await?;
                    record = loaded.0;
                    record_revision = loaded.1;
                    break;
                }
                Err(_) => continue,
            }
        }

        if record.commit_point != InstallPlanCommitPoint::DesiredStateCommitted {
            return self
                .fail_execution(
                    &path,
                    record,
                    record_revision,
                    install_error(
                        InstallErrorCode::AppMutationInProgress,
                        true,
                        "AppRegistry CAS conflict retry budget exhausted",
                    ),
                )
                .await;
        }

        Ok(record)
    }

    pub async fn recover_install_plan_executions(&self) -> Result<()> {
        let entries = match self.system_config_client.list(EXECUTION_ROOT).await {
            Ok(entries) => entries,
            Err(SystemConfigError::KeyNotFound(_)) => return Ok(()),
            Err(error) => return Err(rpc_error(error)),
        };
        for entry in entries {
            let path = format!("{EXECUTION_ROOT}/{entry}");
            let value = match self.system_config_client.get(&path).await {
                Ok(value) => value,
                Err(SystemConfigError::KeyNotFound(_)) => continue,
                Err(error) => return Err(rpc_error(error)),
            };
            let record = read_execution_record(&path, &value.value)?;
            if record.state == InstallPlanExecutionState::Scheduled {
                if let Err(error) = self.complete_install_execution(&record.key).await {
                    log::warn!("pending RDB upgrade {}: {error}", record.key.app_instance_id);
                }
                continue;
            }
            if matches!(
                record.state,
                InstallPlanExecutionState::Pending | InstallPlanExecutionState::Claimed
            ) {
                let _ = Box::pin(self.execute_install_plan(&record.key, true)).await;
            } else if record.commit_point == InstallPlanCommitPoint::DesiredStateCommitted
                && matches!(
                    record.state,
                    InstallPlanExecutionState::Committed | InstallPlanExecutionState::Failed
                )
                && record.error.as_ref().is_none_or(|error| error.retryable)
            {
                let _ = Box::pin(self.publish_committed_install(&record.key)).await;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_and_nfs_hosts_are_reserved() {
        let reserved = default_reserved_hostnames(&ZoneGatewaySettings::default());
        assert!(reserved.contains("jump"));
        for host in crate::system_config_agent::NFS_SERVER_HOSTS {
            assert!(reserved.contains(host), "{host}");
        }
    }

    #[test]
    fn deleted_installations_allow_fresh_install_but_not_upgrade() {
        let mut spec = crate::system_config_agent::app_lifecycle_tests::app_spec();
        for state in [
            ServiceState::New,
            ServiceState::Running,
            ServiceState::Stopped,
            ServiceState::Stopping,
            ServiceState::Restarting,
            ServiceState::Updating,
        ] {
            spec.state = state;
            assert_eq!(
                validate_install_target(InstallPlanUse::FreshInstall, Some(&spec))
                    .unwrap_err()
                    .code,
                InstallErrorCode::PlanNotApplicable
            );
            assert!(validate_install_target(InstallPlanUse::Upgrade, Some(&spec)).is_ok());
        }
        spec.state = ServiceState::Deleted;
        assert!(validate_install_target(InstallPlanUse::FreshInstall, Some(&spec)).is_ok());
        assert_eq!(
            validate_install_target(InstallPlanUse::Upgrade, Some(&spec))
                .unwrap_err()
                .code,
            InstallErrorCode::PlanNotApplicable
        );
        assert!(validate_install_target(InstallPlanUse::FreshInstall, None).is_ok());
        assert!(validate_install_target(InstallPlanUse::Upgrade, None).is_err());
    }

    fn app_instance_id() -> AppInstanceId {
        AppInstanceId::new(AppId::parse("demo.buckyos.bns.did").unwrap(), "alice").unwrap()
    }

    #[test]
    fn public_expose_seeds_guest_policy() {
        let app_instance_id = app_instance_id();
        let mut config = ServiceSpecConfig::default();
        config.expose_config.insert(
            "www".to_string(),
            ServiceExposeConfig::web(Vec::new(), String::new(), true),
        );

        let policy =
            initial_guest_availability_policy(&app_instance_id, &config, "alice", 42).unwrap();
        assert_eq!(policy.app_instance_id, app_instance_id);
        assert_eq!(policy.default_effect, AvailabilityEffect::Deny);
        assert_eq!(policy.revision, 1);
        assert_eq!(policy.updated_by, "alice");
        assert_eq!(policy.updated_at, 42);
        assert_eq!(policy.group_rules.len(), 1);
        assert_eq!(policy.group_rules[0].group_id, "guest");
        assert_eq!(policy.group_rules[0].effect, AvailabilityEffect::Allow);
    }

    #[test]
    fn a_reinstall_initializes_availability_from_the_declaration_again() {
        let app_instance_id = app_instance_id();
        let mut config = ServiceSpecConfig::default();
        config.expose_config.insert(
            "www".to_string(),
            ServiceExposeConfig::web(Vec::new(), String::new(), true),
        );
        let initial = initial_guest_availability_policy(&app_instance_id, &config, "alice", 42);
        let (created, old) = initial_policy_write(initial.clone(), None, false).unwrap();
        assert_eq!((created.revision, old), (1, 0));

        let mut reset = created.clone();
        reset.revision = 3;
        reset.group_rules.clear();
        assert!(
            initial_policy_write(initial.clone(), Some(&reset), false).is_none(),
            "an upgrade keeps the owner's policy"
        );
        let (restored, old) = initial_policy_write(initial, Some(&reset), true).unwrap();
        assert_eq!((restored.revision, old), (4, 3));
        assert_eq!(restored.group_rules, created.group_rules);
        assert!(initial_policy_write(None, Some(&reset), true).is_none());
    }

    #[test]
    fn private_expose_does_not_seed_guest_policy() {
        let app_instance_id = app_instance_id();
        let mut config = ServiceSpecConfig::default();
        config.expose_config.insert(
            "www".to_string(),
            ServiceExposeConfig::web(Vec::new(), String::new(), false),
        );

        assert!(
            initial_guest_availability_policy(&app_instance_id, &config, "alice", 42).is_none()
        );
        assert!(initial_guest_availability_policy(
            &app_instance_id,
            &ServiceSpecConfig::default(),
            "alice",
            42,
        )
        .is_none());
    }
}

#[async_trait]
impl SchedulerHandler for SchedulerServer {
    async fn handle_run_thunk(
        &self,
        request: SchedulerRunThunkRequest,
        _ctx: RPCContext,
    ) -> Result<SchedulerRunThunkResponse> {
        self.thunk_runner
            .run_thunk(request.task_id, request.thunk, request.function_object, request.registration)
            .await
            .map_err(rpc_error)
    }

    async fn handle_refresh_rbac(&self, _ctx: RPCContext) -> Result<SchedulerRefreshRbacResponse> {
        refresh_rbac().await.map_err(rpc_error)
    }

    async fn handle_submit_install_plan(
        &self,
        plan: InstallPlan,
        _ctx: RPCContext,
    ) -> Result<InstallPlanExecutionRecord> {
        let key = InstallPlanExecutionKey::from_plan(&plan);
        let path = key.storage_key();
        let record = InstallPlanExecutionRecord::new(plan);
        match self
            .system_config_client
            .create(&path, &serialize(&record)?)
            .await
        {
            Ok(_) => Box::pin(self.execute_install_plan(&key, false)).await,
            Err(_) => {
                let (existing, _) = self.load_execution(&key).await?;
                if !existing.plan.same_execution(&record.plan) {
                    return Err(rpc_error("InstallPlan idempotency key collision"));
                }
                Ok(existing)
            }
        }
    }

    async fn handle_get_install_plan_status(
        &self,
        key: InstallPlanExecutionKey,
        _ctx: RPCContext,
    ) -> Result<InstallPlanExecutionRecord> {
        let (record, _) = self.load_execution(&key).await?;
        if record.state == InstallPlanExecutionState::Scheduled {
            return self.complete_install_execution(&key).await;
        }
        Ok(record)
    }

    async fn handle_cancel_install_plan(
        &self,
        plan: InstallPlan,
        _ctx: RPCContext,
    ) -> Result<InstallPlanExecutionRecord> {
        if plan.schema_version != APP_INSTALL_SCHEMA_VERSION || !plan.fingerprint_is_valid() {
            return Err(rpc_error("invalid cancellation plan schema or fingerprint"));
        }
        let mut canceled = InstallPlanExecutionRecord::new(plan);
        canceled.state = InstallPlanExecutionState::Canceled;
        let path = canceled.key.storage_key();
        if self
            .system_config_client
            .create(&path, &serialize(&canceled)?)
            .await
            .is_ok()
        {
            return Ok(canceled);
        }
        let (existing, _) = self.load_execution(&canceled.key).await?;
        if !existing.plan.same_execution(&canceled.plan) {
            return Err(rpc_error("InstallPlan idempotency key collision"));
        }
        if existing.state == InstallPlanExecutionState::Canceled {
            return Ok(existing);
        }
        for _ in 0..MAX_CAS_RETRIES {
            let registry_value = self
                .system_config_client
                .get(APP_REGISTRY_KEY)
                .await
                .map_err(rpc_error)?;
            let (mut record, _) = self.load_execution(&canceled.key).await?;
            if !record.plan.same_execution(&canceled.plan) {
                return Err(rpc_error("InstallPlan idempotency key collision"));
            }
            if record.state == InstallPlanExecutionState::Scheduled
                && record.plan.service_spec_config.rdb_upgrade.is_some()
            {
                return self.cancel_pending_upgrade(&record).await;
            }
            if record.commit_point.is_committed() {
                return Err(rpc_error(
                    "InstallPlan cannot be canceled after desired-state commit",
                ));
            }
            if record.state == InstallPlanExecutionState::Canceled {
                return Ok(record);
            }
            record.state = InstallPlanExecutionState::Canceled;
            record.error = None;
            record.updated_at = buckyos_get_unix_timestamp();
            let actions = HashMap::from([
                (
                    APP_REGISTRY_KEY.to_string(),
                    KVAction::Update(registry_value.value),
                ),
                (path.clone(), KVAction::Update(serialize(&record)?)),
            ]);
            if self
                .system_config_client
                .exec_tx(
                    actions,
                    Some((APP_REGISTRY_KEY.to_string(), registry_value.version)),
                )
                .await
                .is_ok()
            {
                return Ok(record);
            }
        }
        Err(rpc_error(
            "InstallPlan cancellation CAS retry budget exhausted",
        ))
    }

    async fn handle_retry_install_plan(
        &self,
        key: InstallPlanExecutionKey,
        _ctx: RPCContext,
    ) -> Result<InstallPlanExecutionRecord> {
        let path = key.storage_key();
        let (mut record, revision) = self.load_execution(&key).await?;
        match record.state {
            InstallPlanExecutionState::Scheduled => return self.complete_install_execution(&key).await,
            InstallPlanExecutionState::Completed | InstallPlanExecutionState::Canceled => {
                return Ok(record)
            }
            InstallPlanExecutionState::Pending | InstallPlanExecutionState::Claimed => {
                return Box::pin(self.execute_install_plan(&key, true)).await;
            }
            InstallPlanExecutionState::Failed
                if record.error.as_ref().is_some_and(|error| !error.retryable) =>
            {
                return Ok(record);
            }
            _ => {}
        }
        record.error = None;
        record.updated_at = buckyos_get_unix_timestamp();
        if !record.commit_point.is_committed() {
            record.state = InstallPlanExecutionState::Pending;
            record.commit_point = InstallPlanCommitPoint::BeforeClaim;
            self.update_execution(&path, &record, revision).await?;
            Box::pin(self.execute_install_plan(&key, false)).await
        } else {
            Box::pin(self.publish_committed_install(&key)).await
        }
    }

    async fn handle_mutate_shortcut(
        &self,
        plan: SchedulerShortcutMutationPlan,
        _ctx: RPCContext,
    ) -> Result<SchedulerShortcutMutationRecord> {
        validate_dns_label(&plan.shortcut_hostname).map_err(rpc_error)?;
        if plan.schema_version != INSTALL_PLAN_EXECUTION_SCHEMA_VERSION
            || !plan.fingerprint_is_valid()
        {
            return Err(rpc_error("invalid shortcut mutation schema or fingerprint"));
        }
        let path = plan.storage_key();
        let now = buckyos_get_unix_timestamp();
        let mut record = SchedulerShortcutMutationRecord {
            schema_version: INSTALL_PLAN_EXECUTION_SCHEMA_VERSION,
            plan: plan.clone(),
            state: SchedulerShortcutMutationState::Claimed,
            settings_revision: None,
            error: None,
            claimed_at: now,
            updated_at: now,
        };
        let created = self
            .system_config_client
            .create(&path, &serialize(&record)?)
            .await
            .is_ok();
        if !created {
            let value = self
                .system_config_client
                .get(&path)
                .await
                .map_err(rpc_error)?;
            let existing = serde_json::from_str::<SchedulerShortcutMutationRecord>(&value.value)
                .map_err(rpc_error)?;
            if existing.plan != plan {
                return Err(rpc_error("shortcut mutation idempotency key collision"));
            }
            if existing.state != SchedulerShortcutMutationState::Claimed {
                return Ok(existing);
            }
        }

        for _ in 0..MAX_CAS_RETRIES {
            let record_value = self
                .system_config_client
                .get(&path)
                .await
                .map_err(rpc_error)?;
            record = serde_json::from_str(&record_value.value).map_err(rpc_error)?;
            if record.state != SchedulerShortcutMutationState::Claimed {
                return Ok(record);
            }
            let (mut settings, settings_revision) = self.load_gateway_settings().await?;
            let registry_value = self
                .system_config_client
                .get(APP_REGISTRY_KEY)
                .await
                .map_err(rpc_error)?;
            let registry: AppRegistry =
                serde_json::from_str(&registry_value.value).map_err(rpc_error)?;
            let reserved = BTreeSet::from([
                "_".to_string(),
                "www".to_string(),
                "sys".to_string(),
                "jump".to_string(),
                "homestation".to_string(),
                "share".to_string(),
                "s3".to_string(),
            ]);
            let collides = plan.target_app_instance_id.is_some()
                && (reserved.contains(&plan.shortcut_hostname)
                    || registry
                        .apps
                        .values()
                        .any(|allocation| allocation.app_name == plan.shortcut_hostname)
                    || registry
                        .instances
                        .values()
                        .any(|allocation| allocation.app_host_name == plan.shortcut_hostname));
            if collides {
                record.state = SchedulerShortcutMutationState::Failed;
                record.error = Some(install_error(
                    InstallErrorCode::ConfigBlocked,
                    false,
                    "shortcut hostname collides with the scheduler-owned default namespace",
                ));
                record.updated_at = buckyos_get_unix_timestamp();
                let mut actions = HashMap::new();
                actions.insert(path.clone(), KVAction::Update(serialize(&record)?));
                self.system_config_client
                    .exec_tx(actions, Some((path, record_value.version)))
                    .await
                    .map_err(rpc_error)?;
                return Ok(record);
            }
            if let Some(target) = &plan.target_app_instance_id {
                let spec_key = user_app_spec_key(target.owner_user_id(), target.app_id());
                let spec_value = self
                    .system_config_client
                    .get(&spec_key)
                    .await
                    .map_err(rpc_error)?;
                let spec: AppServiceSpec =
                    serde_json::from_str(&spec_value.value).map_err(rpc_error)?;
                if spec.app_instance_id != *target {
                    return Err(rpc_error("shortcut target AppSpec identity mismatch"));
                }
                settings.shortcuts.insert(
                    plan.shortcut_hostname.clone(),
                    ShortcutTarget::App {
                        app_instance_id: target.clone(),
                    },
                );
            } else {
                settings.shortcuts.remove(&plan.shortcut_hostname);
            }
            record.state = SchedulerShortcutMutationState::Committed;
            record.settings_revision = Some(settings_revision + 1);
            record.updated_at = buckyos_get_unix_timestamp();
            let mut actions = HashMap::new();
            actions.insert(
                APP_REGISTRY_KEY.to_string(),
                KVAction::Update(serialize(&registry)?),
            );
            actions.insert(
                ZONE_GATEWAY_SETTINGS_KEY.to_string(),
                KVAction::Update(serialize(&settings)?),
            );
            actions.insert(path.clone(), KVAction::Update(serialize(&record)?));
            if self
                .system_config_client
                .exec_tx(
                    actions,
                    Some((APP_REGISTRY_KEY.to_string(), registry_value.version)),
                )
                .await
                .is_ok()
            {
                return Ok(record);
            }
        }

        let value = self
            .system_config_client
            .get(&path)
            .await
            .map_err(rpc_error)?;
        record = serde_json::from_str(&value.value).map_err(rpc_error)?;
        record.state = SchedulerShortcutMutationState::Failed;
        record.error = Some(install_error(
            InstallErrorCode::AppMutationInProgress,
            true,
            "shortcut mutation CAS retry budget exhausted",
        ));
        record.updated_at = buckyos_get_unix_timestamp();
        let mut actions = HashMap::new();
        actions.insert(path.clone(), KVAction::Update(serialize(&record)?));
        self.system_config_client
            .exec_tx(actions, Some((path, value.version)))
            .await
            .map_err(rpc_error)?;
        Ok(record)
    }
}

#[cfg(test)]
#[path = "install_plan_recovery_tests.rs"]
mod recovery_tests;
