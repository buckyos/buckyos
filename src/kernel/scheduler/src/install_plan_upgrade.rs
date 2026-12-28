use super::*;
use buckyos_kit::get_buckyos_root_dir;

#[derive(Debug, PartialEq)]
enum Activation {
    Pending,
    Active,
    Failed(String),
}

fn activation(
    target: &DeploymentIdentity,
    status: Option<&AppUpgradeStatus>,
) -> Result<Activation> {
    let Some(status) = status else {
        return Ok(Activation::Pending);
    };
    if status.active_deployment.as_ref() == Some(target) {
        return Ok(Activation::Active);
    }
    if &status.target_deployment != target {
        return Ok(Activation::Pending);
    }
    if status.task_id != target.task_id {
        return Err(rpc_error("inconsistent upgrade task identity"));
    }
    match status.phase.as_str() {
        "preparing" => Ok(Activation::Pending),
        "failed" => Ok(Activation::Failed(
            status
                .error
                .clone()
                .unwrap_or_else(|| "RDB preparation failed".into()),
        )),
        _ => Err(rpc_error("inconsistent active RDB deployment")),
    }
}

impl SchedulerServer {
    pub(super) async fn check_approved_upgrade(
        &self,
        plan: &InstallPlan,
        installed: Option<&AppServiceSpec>,
    ) -> std::result::Result<(), InstallError> {
        let current = plan
            .inspect_rdb_upgrade(&get_buckyos_root_dir(), installed)
            .and_then(|current| {
                plan.verify_rdb_upgrade(current.as_ref())?;
                Ok(current)
            })
            .map_err(|error| install_error(InstallErrorCode::PlanStale, false, error))?;
        if current.is_some() {
            let nodes = self
                .system_config_client
                .list("nodes")
                .await
                .map_err(|error| {
                    install_error(InstallErrorCode::DeployFailed, true, error.to_string())
                })?;
            let runtime = get_buckyos_api_runtime().map_err(|error| {
                install_error(InstallErrorCode::DeployFailed, true, error.to_string())
            })?;
            let local = runtime.device_config.as_ref().map(|device| &device.name);
            if nodes.len() != 1 || nodes.first() != local || plan.target.node_id.as_ref() != local {
                return Err(install_error(
                    InstallErrorCode::UnsupportedTarget,
                    false,
                    "RDB migration requires the single node holding this application's data",
                ));
            }
        }
        Ok(())
    }

    pub(super) async fn cancel_pending_upgrade(
        &self,
        record: &InstallPlanExecutionRecord,
    ) -> Result<InstallPlanExecutionRecord> {
        let Some((_, _, installed)) = self.load_current_deployment(record).await? else {
            return Err(rpc_error("superseded deployment"));
        };
        let target = installed
            .target_deployment
            .as_ref()
            .ok_or_else(|| rpc_error("missing deployment"))?;
        cancel_app_upgrade(&get_buckyos_root_dir(), target).map_err(|error| {
            rpc_error(format!(
                "InstallPlan cannot be canceled after desired-state commit: {error}"
            ))
        })?;
        self.complete_install_execution(&record.key).await
    }

    pub(super) async fn check_upgrade_activation(
        &self,
        record: &InstallPlanExecutionRecord,
        spec_path: &str,
        spec_revision: u64,
        installed: &InstallRecord,
    ) -> Result<Option<InstallPlanExecutionRecord>> {
        let id = &record.key.app_instance_id;
        let status = read_app_upgrade_status(&get_buckyos_root_dir(), id).map_err(rpc_error)?;
        self.apply_upgrade_status(record, spec_path, spec_revision, installed, status.as_ref())
            .await
    }

    pub(super) async fn apply_upgrade_status(
        &self,
        record: &InstallPlanExecutionRecord,
        spec_path: &str,
        spec_revision: u64,
        installed: &InstallRecord,
        status: Option<&AppUpgradeStatus>,
    ) -> Result<Option<InstallPlanExecutionRecord>> {
        let id = &record.key.app_instance_id;
        let target = installed
            .target_deployment
            .as_ref()
            .ok_or_else(|| rpc_error("missing deployment"))?;
        let outcome = activation(target, status)?;
        if outcome == Activation::Active {
            return Ok(None);
        }
        if outcome == Activation::Pending && record.state == InstallPlanExecutionState::Scheduled {
            return Ok(Some(record.clone()));
        }
        let mut next = record.clone();
        next.commit_point = InstallPlanCommitPoint::NodeConfigPublished;
        next.updated_at = buckyos_get_unix_timestamp();
        let mut actions = HashMap::new();
        if let Activation::Failed(message) = outcome {
            let path = record.key.upgrade_snapshot_key();
            let value = self
                .system_config_client
                .get(&path)
                .await
                .map_err(rpc_error)?;
            let prior: AppUpgradeSnapshot =
                serde_json::from_str(&value.value).map_err(rpc_error)?;
            if prior.schema_version != APP_UPGRADE_SNAPSHOT_SCHEMA_VERSION
                || prior.key != record.key
                || prior.target_deployment != *target
                || prior
                    .prior_spec
                    .as_ref()
                    .is_some_and(|s| &s.app_instance_id != id)
                || prior
                    .prior_install_record
                    .as_ref()
                    .is_some_and(|r| &r.app_instance_id != id)
            {
                return Err(rpc_error("invalid RDB activation snapshot"));
            }
            let active = status.and_then(|s| s.active_deployment.as_ref());
            if prior
                .prior_spec
                .as_ref()
                .filter(|s| s.is_installed())
                .is_some_and(|spec| active != Some(&spec.deployment))
            {
                return Err(rpc_error(
                    "active RDB deployment differs from the previous installation",
                ));
            }
            let canceled = message == "canceled";
            next.state = if canceled {
                InstallPlanExecutionState::Canceled
            } else {
                InstallPlanExecutionState::Failed
            };
            next.error = Some(install_error(
                if canceled {
                    InstallErrorCode::Canceled
                } else {
                    InstallErrorCode::ActivationFailed
                },
                false,
                message,
            ));
            actions.insert(
                spec_path.into(),
                match prior.prior_spec {
                    Some(spec) => KVAction::Update(serialize(&spec)?),
                    None => KVAction::Remove,
                },
            );
            actions.insert(
                install_record_key(id.owner_user_id(), id.app_id()),
                match prior.prior_install_record {
                    Some(previous) => KVAction::Update(serialize(&previous)?),
                    None => KVAction::Remove,
                },
            );
            actions.insert(path, KVAction::Remove);
        } else {
            next.state = InstallPlanExecutionState::Scheduled;
            next.error = None;
        }
        actions.insert(
            record.key.storage_key(),
            KVAction::Update(serialize(&next)?),
        );
        self.system_config_client
            .exec_tx(actions, Some((spec_path.into(), spec_revision)))
            .await
            .map_err(rpc_error)?;
        if next.state != InstallPlanExecutionState::Scheduled {
            if let Err(error) = Box::pin(schedule_once(&self.system_config_client, None)).await {
                log::warn!("waiting for scheduler to republish restored {id}: {error:#}");
            }
        }
        Ok(Some(next))
    }
}
