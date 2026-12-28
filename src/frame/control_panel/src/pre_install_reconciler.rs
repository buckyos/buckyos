use crate::app_installer::InternalInstall;
use crate::ControlPanelServer;
use buckyos_api::pikg_trust::{decide_version, PikgVersionRejection, PikgVersionRuleOptions};
use buckyos_api::{
    get_buckyos_api_runtime, AppId, AppInstanceId, AppType, InstallPlanExecutionKey,
    PreInstallAppConfig, SystemConfigClient, SystemInstallSettings,
};
use buckyos_kit::{buckyos_get_unix_timestamp, get_buckyos_root_dir};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const INSTALL_SETTINGS_KEY: &str = "system/install_settings";
pub(crate) const PREINSTALL_PIKG_DIR: &str = "data/cache";
const SWEEP_INTERVAL: Duration = Duration::from_secs(10 * 60);
const DEPENDENCY_RETRY_INTERVAL: Duration = Duration::from_secs(5);
const SCHEDULER_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

fn next_sweep_interval(stable_interval: Duration, needs_follow_up: bool) -> Duration {
    if needs_follow_up {
        DEPENDENCY_RETRY_INTERVAL
    } else {
        stable_interval
    }
}

/// Rule 4 for the packages that come with the release: they upgrade what is installed, and two builds of one
/// version replace each other, but a higher version the user installed stays.
fn keeps_installed(installed: (&str, &str), bundled: (&str, &str)) -> bool {
    let options = PikgVersionRuleOptions {
        allow_dev_overwrite: true,
        ..Default::default()
    };
    matches!(
        decide_version(Some(installed), bundled.0, bundled.1, options),
        Err(PikgVersionRejection::Downgrade { .. })
    )
}

#[derive(Debug)]
pub(crate) struct PreInstallError {
    pub(crate) code: &'static str,
    pub(crate) retryable: bool,
    pub(crate) message: String,
}

impl PreInstallError {
    pub(crate) fn new(code: &'static str, retryable: bool, message: impl Into<String>) -> Self {
        Self {
            code,
            retryable,
            message: message.into(),
        }
    }

    fn submit_failed(error: kRPC::RPCErrors) -> Self {
        let retryable = match &error {
            kRPC::RPCErrors::ReasonError(raw) => {
                serde_json::from_str::<buckyos_api::InstallError>(raw).map_or(true, |install| install.retryable)
            }
            _ => true,
        };
        Self::new("INSTALL_SUBMIT_FAILED", retryable, error.to_string())
    }
}

pub(crate) struct PreInstallReconciler {
    server: Arc<ControlPanelServer>,
    sweep_interval: Duration,
}

impl PreInstallReconciler {
    pub(crate) fn new(server: Arc<ControlPanelServer>) -> Arc<Self> {
        Arc::new(Self {
            server,
            sweep_interval: SWEEP_INTERVAL,
        })
    }

    pub(crate) fn start(self: &Arc<Self>) {
        let reconciler = self.clone();
        tokio::spawn(async move {
            loop {
                let delay = match reconciler.reconcile_once().await {
                    Ok(needs_follow_up) => {
                        next_sweep_interval(reconciler.sweep_interval, needs_follow_up)
                    }
                    Err(error) => {
                        log::warn!("pre-install reconcile sweep deferred: {error}");
                        DEPENDENCY_RETRY_INTERVAL
                    }
                };
                tokio::time::sleep(delay).await;
            }
        });
    }

    async fn reconcile_once(&self) -> Result<bool, String> {
        let runtime = get_buckyos_api_runtime().map_err(|error| error.to_string())?;
        let system_config = runtime
            .get_system_config_client()
            .await
            .map_err(|error| format!("system-config unavailable: {error}"))?;
        let settings_value = system_config
            .get(INSTALL_SETTINGS_KEY)
            .await
            .map_err(|error| format!("read {INSTALL_SETTINGS_KEY} failed: {error}"))?;
        let settings: SystemInstallSettings = serde_json::from_str(&settings_value.value)
            .map_err(|error| format!("invalid {INSTALL_SETTINGS_KEY}: {error}"))?;
        let owner_user_id = system_config
            .get_zone_owner_user_id()
            .await
            .map_err(|error| format!("zone owner unavailable: {error}"))?;

        runtime
            .get_task_mgr_client()
            .await
            .map_err(|error| format!("TaskManager unavailable: {error}"))?;
        runtime
            .get_local_named_store()
            .await
            .map_err(|error| format!("NamedStore unavailable: {error}"))?;
        let scheduler = runtime
            .get_scheduler_client()
            .await
            .map_err(|error| format!("Scheduler client unavailable: {error}"))?;
        let probe_key = InstallPlanExecutionKey {
            app_instance_id: AppInstanceId::new(
                AppId::parse("preinstall-probe.buckyos.bns.did")?,
                owner_user_id.clone(),
            )?,
            task_id: "t-00000000000000000000000000000000".to_string(),
            plan_fingerprint: format!("planfp:{}", "0".repeat(64)),
        };
        match tokio::time::timeout(
            SCHEDULER_PROBE_TIMEOUT,
            scheduler.get_install_plan_status(probe_key),
        )
        .await
        {
            Ok(Ok(_)) => {}
            Ok(Err(error)) if !scheduler_transport_unavailable(error.to_string().as_str()) => {}
            Ok(Err(error)) => return Err(format!("Scheduler endpoint unavailable: {error}")),
            Err(_) => return Err("Scheduler endpoint readiness probe timed out".to_string()),
        }
        // Staged PIKGs are bound in control-panel's bucket.
        let buckets = runtime
            .get_bucket_client()
            .await
            .map_err(|error| format!("bucket service unavailable: {error}"))?;
        match tokio::time::timeout(
            SCHEDULER_PROBE_TIMEOUT,
            buckets.list(
                Some(buckyos_api::bucket_client::BucketScope::Zone),
                Some(buckyos_api::CONTROL_PANEL_SERVICE_NAME),
            ),
        )
        .await
        {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => return Err(format!("bucket service unavailable: {error}")),
            Err(_) => return Err("bucket service readiness probe timed out".to_string()),
        }

        let mut apps = settings.pre_install_apps.into_iter().collect::<Vec<_>>();
        apps.sort_by(|(left, _), (right, _)| left.cmp(right));
        let mut retry_needed = false;
        let mut follow_up_needed = false;
        for (raw_app_id, config) in apps {
            let app_id = match AppId::parse(&raw_app_id) {
                Ok(app_id) if app_id.as_str() == raw_app_id => app_id,
                Ok(_) | Err(_) => {
                    log::error!(
                        "pre-install app_id={} path={} error_code=INVALID_APP_ID",
                        raw_app_id,
                        config.pikg_path
                    );
                    continue;
                }
            };
            match self
                .reconcile_app(&system_config, owner_user_id.as_str(), &app_id, &config)
                .await
            {
                Ok(needs_follow_up) => follow_up_needed |= needs_follow_up,
                Err(error) => {
                    retry_needed |= error.retryable;
                    let state = json!({
                        "schema_version": 1,
                        "app_id": app_id,
                        "pikg_path": config.pikg_path,
                        "updated_at": buckyos_get_unix_timestamp(),
                        "error": {
                            "code": error.code,
                            "retryable": error.retryable,
                            "message": error.message,
                        }
                    });
                    if let Err(write_error) =
                        Self::write_state(&system_config, &app_id, state).await
                    {
                        log::warn!(
                            "pre-install app_id={} path={} error_code={} state_write_error={}",
                            app_id,
                            config.pikg_path,
                            error.code,
                            write_error
                        );
                    } else {
                        log::error!(
                            "pre-install app_id={} path={} error_code={} retryable={} error={}",
                            app_id,
                            config.pikg_path,
                            error.code,
                            error.retryable,
                            error.message
                        );
                    }
                }
            }
        }
        if let Err(error) = self
            .server
            .reconcile_agent_template_updates(&settings.agent_templates)
            .await
        {
            log::warn!("agent template update sweep failed: {error}");
        }
        if retry_needed {
            Err("one or more pre-install apps need a dependency retry".to_string())
        } else {
            Ok(follow_up_needed)
        }
    }

    async fn reconcile_app(
        &self,
        system_config: &Arc<SystemConfigClient>,
        owner_user_id: &str,
        app_id: &AppId,
        config: &PreInstallAppConfig,
    ) -> Result<bool, PreInstallError> {
        config
            .validate()
            .map_err(|error| PreInstallError::new("INVALID_CONFIG", false, error))?;
        let spec_key = format!("users/{owner_user_id}/apps/{app_id}/spec");
        let installed = match system_config.get(&spec_key).await {
            Ok(value) => {
                let spec: buckyos_api::AppServiceSpec = serde_json::from_str(&value.value)
                    .map_err(|error| {
                        PreInstallError::new("INVALID_SPEC", false, error.to_string())
                    })?;
                if spec.state == buckyos_api::ServiceState::Deleted {
                    Self::write_state(
                        system_config,
                        app_id,
                        json!({
                            "schema_version": 1, "app_id": app_id,
                            "app_instance_id": spec.app_instance_id,
                            "pikg_path": config.pikg_path, "action": "user_removed",
                            "updated_at": buckyos_get_unix_timestamp(), "error": null,
                        }),
                    )
                    .await
                    .map_err(|error| PreInstallError::new("STATE_WRITE_FAILED", true, error))?;
                    return Ok(false);
                }
                Some(spec)
            }
            Err(buckyos_api::SystemConfigError::KeyNotFound(_)) => None,
            Err(error) => {
                return Err(PreInstallError::new(
                    "SPEC_READ_FAILED",
                    true,
                    error.to_string(),
                ))
            }
        };
        let root = get_buckyos_root_dir();
        let source_path =
            canonical_pikg_path(&root, config.pikg_path.as_str(), PREINSTALL_PIKG_DIR).await?;
        let runtime = get_buckyos_api_runtime().map_err(|error| {
            PreInstallError::new("RUNTIME_UNAVAILABLE", true, error.to_string())
        })?;
        let metadata = self
            .server
            .staging_store
            .stage_preinstall_file(
                &source_path,
                owner_user_id,
                "system:control-panel",
                &runtime.zone_id,
            )
            .await
            .map_err(|error| PreInstallError::new("PIKG_STAGE_FAILED", false, error.to_string()))?;
        let (_, staged) = self
            .server
            .staging_store
            .resolve(
                metadata.handle.as_str(),
                owner_user_id,
                "system:control-panel",
                &runtime.zone_id,
                buckyos_api::PikgStagingPurpose::Install,
                None,
            )
            .await
            .map_err(|error| {
                PreInstallError::new("PIKG_STAGE_RESOLVE_FAILED", true, error.to_string())
            })?;
        let reader = self
            .server
            .staging_store
            .reader(&staged, metadata.pikg_digest.as_str())
            .await
            .map_err(|error| PreInstallError::new("INVALID_PIKG", false, error.to_string()))?;
        let inspection = reader.inspection();
        let canonical_app_id = AppId::from_app_did(inspection.app_doc.app_did())
            .map_err(|error| PreInstallError::new("INVALID_APP_ID", false, error))?;
        if &canonical_app_id != app_id {
            return Err(PreInstallError::new(
                "APP_ID_MISMATCH",
                false,
                format!("map key {app_id} != PIKG AppDID-derived AppId {canonical_app_id}"),
            ));
        }
        if inspection.app_doc.get_app_type() == AppType::Agent {
            return Err(PreInstallError::new(
                "AGENT_TEMPLATE_IN_PRE_INSTALL",
                false,
                "Agent PIKGs are templates; list them in agent_templates instead of pre_install_apps",
            ));
        }
        if let Some(spec) = installed.filter(|spec| {
            keeps_installed(
                (&spec.app_doc.version, &spec.deployment.app_doc_object_id.to_string()),
                (&inspection.app_doc.version, &inspection.app_doc_object_id.to_string()),
            )
        }) {
            Self::write_state(
                system_config,
                app_id,
                json!({
                    "schema_version": 1, "app_id": app_id,
                    "app_instance_id": spec.app_instance_id,
                    "pikg_path": config.pikg_path, "action": "newer_installed",
                    "installed_version": spec.app_doc.version,
                    "bundled_version": inspection.app_doc.version,
                    "updated_at": buckyos_get_unix_timestamp(), "error": null,
                }),
            )
            .await
            .map_err(|error| PreInstallError::new("STATE_WRITE_FAILED", true, error))?;
            return Ok(false);
        }

        let outcome = self
            .server
            .submit_internal_install(
                InternalInstall::Preinstall,
                owner_user_id,
                app_id,
                metadata.pikg_digest.as_str(),
                &inspection.app_doc_object_id,
                &inspection.app_doc,
                metadata.handle.as_str(),
                &config.install_plan,
            )
            .await
            .map_err(PreInstallError::submit_failed)?;
        let needs_follow_up = outcome.task_id.is_some();
        let state = json!({
            "schema_version": 1,
            "app_id": app_id,
            "app_instance_id": outcome.app_instance_id,
            "pikg_path": config.pikg_path,
            "pikg_digest": metadata.pikg_digest,
            "task_id": outcome.task_id,
            "plan_fingerprint": outcome.plan_fingerprint,
            "action": outcome.action,
            "updated_at": buckyos_get_unix_timestamp(),
            "error": null,
        });
        Self::write_state(system_config, app_id, state)
            .await
            .map_err(|error| PreInstallError::new("STATE_WRITE_FAILED", true, error))?;
        log::info!(
            "pre-install app_id={} path={} digest={} task_id={} plan_fingerprint={} action={}",
            app_id,
            config.pikg_path,
            metadata.pikg_digest,
            outcome.task_id.as_deref().unwrap_or("none"),
            outcome.plan_fingerprint,
            outcome.action
        );
        Ok(needs_follow_up)
    }

    async fn write_state(
        client: &Arc<SystemConfigClient>,
        app_id: &AppId,
        value: Value,
    ) -> Result<(), String> {
        let key = format!("system/control_panel/pre_install_apps/{app_id}");
        let raw = serde_json::to_string(&value).map_err(|error| error.to_string())?;
        if client.set(&key, &raw).await.is_err() {
            client
                .create(&key, &raw)
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

fn scheduler_transport_unavailable(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    [
        "502 bad gateway",
        "503 service unavailable",
        "504 gateway timeout",
        "connection refused",
        "failed to connect",
        "connection reset",
        "transport error",
        "timed out",
    ]
    .iter()
    .any(|marker| message.contains(marker))
}

/// Resolves a `$BUCKYOS_ROOT`-relative PIKG path that must stay inside
/// `allowed_dir` (rootfs seeds below `data/cache`, user Agent templates below
/// the control-panel template store).
pub(crate) async fn canonical_pikg_path(
    buckyos_root: &Path,
    raw: &str,
    allowed_dir: &str,
) -> Result<PathBuf, PreInstallError> {
    let relative = Path::new(raw);
    if raw.contains('\\')
        || raw.contains('\0')
        || relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir
                    | Component::RootDir
                    | Component::Prefix(_)
                    | Component::CurDir
            )
        })
        || !raw.starts_with(&format!("{allowed_dir}/"))
        || !raw.ends_with(".pikg")
    {
        return Err(PreInstallError::new(
            "UNSAFE_PIKG_PATH",
            false,
            format!("PIKG path `{raw}` must name a .pikg below {allowed_dir}"),
        ));
    }
    let cache_root = tokio::fs::canonicalize(buckyos_root.join(allowed_dir))
        .await
        .map_err(|error| {
            PreInstallError::new(
                "CACHE_ROOT_UNAVAILABLE",
                true,
                format!("canonicalize {allowed_dir} failed: {error}"),
            )
        })?;
    let candidate = buckyos_root.join(raw);
    let canonical = tokio::fs::canonicalize(&candidate).await.map_err(|error| {
        PreInstallError::new(
            "PIKG_UNAVAILABLE",
            false,
            format!("canonicalize {} failed: {error}", candidate.display()),
        )
    })?;
    if !canonical.starts_with(&cache_root) {
        return Err(PreInstallError::new(
            "PIKG_PATH_ESCAPE",
            false,
            format!("PIKG escapes $BUCKYOS_ROOT/{allowed_dir}"),
        ));
    }
    let metadata = tokio::fs::metadata(&canonical).await.map_err(|error| {
        PreInstallError::new(
            "PIKG_UNAVAILABLE",
            false,
            format!("stat {} failed: {error}", canonical.display()),
        )
    })?;
    if !metadata.is_file() {
        return Err(PreInstallError::new(
            "PIKG_NOT_REGULAR_FILE",
            false,
            "PIKG is not a regular file",
        ));
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduler_probe_distinguishes_transport_failure_from_reachable_rpc_error() {
        assert!(scheduler_transport_unavailable(
            "rpc call error: 502 Bad Gateway"
        ));
        assert!(scheduler_transport_unavailable("connection refused"));
        assert!(!scheduler_transport_unavailable(
            "system config key not found"
        ));
    }

    #[test]
    fn a_submit_failure_keeps_the_install_error_retryable_flag() {
        let failure = |retryable| {
            PreInstallError::submit_failed(ControlPanelServer::install_error_to_rpc(
                buckyos_api::InstallError::new(
                    buckyos_api::InstallStage::Resolve,
                    buckyos_api::InstallErrorCode::VerificationFailed,
                    retryable,
                    "AppDoc does not serialize back to its package ObjectId",
                ),
            ))
        };
        assert!(!failure(false).retryable);
        assert!(failure(true).retryable);
        assert_eq!(failure(false).code, "INSTALL_SUBMIT_FAILED");
        assert!(PreInstallError::submit_failed(kRPC::RPCErrors::ReasonError("timeout".into())).retryable);
    }

    #[test]
    fn submitted_or_retried_install_gets_fast_follow_up() {
        let stable_interval = Duration::from_secs(600);
        assert_eq!(
            next_sweep_interval(stable_interval, true),
            DEPENDENCY_RETRY_INTERVAL
        );
        assert_eq!(next_sweep_interval(stable_interval, false), stable_interval);
    }

    #[test]
    fn a_bundled_app_never_replaces_a_higher_installed_version() {
        assert!(keeps_installed(("0.2.0", "appdoc:a"), ("0.1.1", "appdoc:b")));
        assert!(!keeps_installed(("0.1.0", "appdoc:a"), ("0.1.1", "appdoc:b")));
        assert!(!keeps_installed(("0.1.1", "appdoc:a"), ("0.1.1", "appdoc:a")));
        assert!(!keeps_installed(("0.1.1", "appdoc:a"), ("0.1.1", "appdoc:b")));
    }

    #[tokio::test]
    async fn canonical_path_accepts_cache_file_and_rejects_escape() {
        let root = std::env::temp_dir().join(format!(
            "buckyos-preinstall-path-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let cache = root.join("data").join("cache");
        tokio::fs::create_dir_all(&cache).await.unwrap();
        tokio::fs::write(cache.join("demo.pikg"), b"demo")
            .await
            .unwrap();
        assert_eq!(
            canonical_pikg_path(&root, "data/cache/demo.pikg", PREINSTALL_PIKG_DIR)
                .await
                .unwrap(),
            cache.join("demo.pikg").canonicalize().unwrap()
        );
        let missing = canonical_pikg_path(&root, "data/cache/gone.pikg", PREINSTALL_PIKG_DIR)
            .await
            .unwrap_err();
        assert_eq!((missing.code, missing.retryable), ("PIKG_UNAVAILABLE", false), "left to the next sweep");
        assert!(
            canonical_pikg_path(&root, "data/cache/../demo.pikg", PREINSTALL_PIKG_DIR)
                .await
                .is_err()
        );
        assert!(
            canonical_pikg_path(&root, "data/cache/demo.pikg", "data/srv/templates")
                .await
                .is_err()
        );
        let templates = root
            .join("data")
            .join("srv")
            .join("templates")
            .join("alice");
        tokio::fs::create_dir_all(&templates).await.unwrap();
        tokio::fs::write(templates.join("t.pikg"), b"t")
            .await
            .unwrap();
        assert_eq!(
            canonical_pikg_path(
                &root,
                "data/srv/templates/alice/t.pikg",
                "data/srv/templates"
            )
            .await
            .unwrap(),
            templates.join("t.pikg").canonicalize().unwrap()
        );
        let _ = tokio::fs::remove_dir_all(root).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn canonical_path_rejects_symlink_escape() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!(
            "buckyos-preinstall-symlink-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let cache = root.join("data").join("cache");
        tokio::fs::create_dir_all(&cache).await.unwrap();
        let outside = root.join("outside.pikg");
        tokio::fs::write(&outside, b"outside").await.unwrap();
        symlink(&outside, cache.join("escape.pikg")).unwrap();
        let error = canonical_pikg_path(&root, "data/cache/escape.pikg", PREINSTALL_PIKG_DIR)
            .await
            .unwrap_err();
        assert_eq!(error.code, "PIKG_PATH_ESCAPE");
        let _ = tokio::fs::remove_dir_all(root).await;
    }
}
