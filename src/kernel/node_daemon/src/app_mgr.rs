use crate::app_loader::{process_node_session_id, AppLoader, NodePackageUse};
use crate::run_item::*;
use async_trait::async_trait;
use buckyos_api::AppServiceInstanceConfig;
use buckyos_api::*;
use buckyos_kit::buckyos_get_unix_timestamp;

// 统一交给 Rust AppLoader 处理 app runtime 的 deploy/start/stop/status。
pub struct AppRunItem {
    pub app_instance_config: AppServiceInstanceConfig,
    pub app_loader: AppLoader,
}

impl AppRunItem {
    pub fn new(
        app_instance_id: &AppInstanceId,
        app_service_config: AppServiceInstanceConfig,
    ) -> Self {
        AppRunItem {
            app_instance_config: app_service_config.clone(),
            app_loader: AppLoader::new_for_service(
                &app_instance_id.to_string(),
                app_service_config,
            ),
        }
    }

    async fn report_state(
        &self,
        state: ServiceInstanceState,
        health: DeploymentHealth,
        deployment_error: Option<DeploymentError>,
    ) {
        let Ok(runtime) = get_buckyos_api_runtime() else {
            return;
        };
        let Some(device) = runtime.device_config.as_ref() else {
            return;
        };
        let Ok(client) = runtime.get_system_config_client().await else {
            return;
        };
        let now = buckyos_get_unix_timestamp();
        let report = ServiceInstanceReportInfo {
            node_id: self.app_instance_config.node_id.clone(),
            node_did: device.id.clone(),
            state,
            service_ports: self.app_instance_config.service_ports_config.clone(),
            last_update_time: now,
            start_time: 0,
            pid: 0,
            deployment: Some(self.app_instance_config.deployment.clone()),
            instance_epoch: format!(
                "node-daemon:{}:{}",
                std::process::id(),
                self.app_instance_config
                    .node_execution_spec
                    .app_instance_id
                    .runtime_key()
            ),
            node_session_id: process_node_session_id().to_string(),
            observed_at: now,
            expires_at: now.saturating_add(90),
            health,
            deployment_error,
        };
        let key = format!(
            "services/{}/instances/{}",
            self.app_instance_config.node_execution_spec.app_instance_id,
            self.app_instance_config.node_id
        );
        if let Ok(raw) = serde_json::to_string(&report) {
            let _ = client.set(&key, &raw).await;
        }
    }

    /// M4: once the uninstalled instance is stopped, remove what it left on this node and report it
    /// at `services/<app_instance_id>/removal/<node>`. Done once per uninstall task.
    pub async fn carry_out_removal(&self, node_apps: &[AppServiceInstanceConfig]) {
        let Some(request) = self.app_instance_config.removal.as_ref() else {
            return;
        };
        if self.app_instance_config.target_state == ServiceInstanceState::Started
            || self.app_loader.removal_done(&request.task_id)
        {
            return;
        }
        let app_instance_id = &self.app_instance_config.node_execution_spec.app_instance_id;
        let in_use = NodePackageUse::of_others(node_apps.iter(), app_instance_id);
        let report = self
            .app_loader
            .remove_instance(request, &self.app_instance_config.node_id, &in_use)
            .await;
        let Ok(runtime) = get_buckyos_api_runtime() else {
            return;
        };
        let Ok(client) = runtime.get_system_config_client().await else {
            return;
        };
        let key = app_removal_report_key(app_instance_id, &self.app_instance_config.node_id);
        let Ok(raw) = serde_json::to_string(&report) else {
            return;
        };
        match client.set(&key, &raw).await {
            Ok(_) => {
                log::info!(
                    "removed app {app_instance_id} from this node: {} paths, {} volumes, {} packages, {} images, {} errors",
                    report.deleted_paths.len(),
                    report.removed_volumes.len(),
                    report.removed_packages.len(),
                    report.removed_images.len(),
                    report.errors.len()
                );
                self.app_loader.mark_removal_done(&request.task_id);
            }
            Err(error) => log::warn!("report removal of {app_instance_id} failed: {error}"),
        }
    }

    fn fail_upgrade(&self, code: &str) {
        if let Err(error) = fail_app_upgrade(
            &buckyos_kit::get_buckyos_root_dir(), &self.app_instance_config, code,
        ) {
            log::warn!("unable to record RDB preparation failure: {error}");
        }
    }

    async fn report_deployment_failure(&self, code: &str, message: &str) {
        self.fail_upgrade(code);
        self.report_state(
            ServiceInstanceState::Exited,
            DeploymentHealth::Unhealthy,
            Some(DeploymentError {
                code: code.to_string(),
                message: message.to_string(),
                detail: None,
            }),
        )
        .await;
    }
}

#[async_trait]
impl RunItemControl for AppRunItem {
    fn get_item_name(&self) -> Result<String> {
        Ok(self
            .app_instance_config
            .node_execution_spec
            .app_instance_id
            .runtime_key())
    }

    fn get_item_kind(&self) -> &'static str {
        "app_service"
    }

    fn deploys_in_background(&self) -> bool {
        self.app_instance_config.node_execution_spec.app_type == AppType::Model
    }

    async fn deploy(&self, _params: Option<&Vec<String>>) -> Result<()> {
        match self.app_loader.deploy().await {
            Ok(()) => Ok(()),
            Err(error) => {
                let message = error.to_string();
                self.report_deployment_failure("deploy_failed", &message)
                    .await;
                Err(error)
            }
        }
    }

    async fn start(&self, _params: Option<&Vec<String>>) -> Result<()> {
        match self.app_loader.start().await {
            Ok(()) => Ok(()),
            Err(error) => {
                // A native app keeps why it does not run (port_conflict,
                // exited, ...) across retries; report that, not the retry.
                match self.app_loader.native_failure() {
                    Some(failure) => {
                        if failure.code != crate::native_app::ERR_EXITED {
                            self.fail_upgrade(&failure.code);
                        }
                        self.report_state(
                            ServiceInstanceState::Exited,
                            DeploymentHealth::Unhealthy,
                            Some(failure),
                        )
                        .await
                    }
                    None => {
                        self.report_deployment_failure("start_failed", &error.to_string())
                            .await
                    }
                }
                Err(error)
            }
        }
    }

    async fn stop(&self, _params: Option<&Vec<String>>) -> Result<()> {
        self.app_loader.stop().await
    }

    async fn get_state(&self, _params: Option<&Vec<String>>) -> Result<ServiceInstanceState> {
        let observation = self.app_loader.observe_deployment().await?;
        self.report_state(
            observation.state.clone(),
            observation.health,
            observation.deployment_error.clone(),
        )
        .await;
        Ok(observation.state)
    }
}
