//! Form A of the Node Executor (design/arch/node_exector.md): node_daemon hands
//! the scheduler snapshot to the embedded executor and keeps the gateway
//! device ACL in step with the same snapshot.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use buckyos_api::{
    get_buckyos_api_runtime, load_current_rbac_config, node_config_key, node_settings_key,
    validate_verify_hub_token_claims, AuthTarget, ComputerAccess, ExecutorCloseReason, ExecutorConfig, ExecutorSettings,
    NodeSettings, OwnerAgentsPolicy, TokenUse, NODE_EXECUTOR_SERVICE_PORT,
};
use cyfs_gateway_api::CONTROL_SERVER;
use log::*;
use node_executor::{
    default_shell, ExecutorHost, ExecutorIdentityMode, ExecutorOptions, NodeExecutor, RbacChecker,
    TokenVerifier, VerifiedSession, WorkerLauncher,
};
use serde_json::{json, Value};

use buckyos_api::node_control::OsUser;

use crate::gateway_tunnel_probe::build_local_gateway_token;

pub const EXECUTOR_ACL_FILE: &str = "node_executor_acl.json";
const TICK: Duration = Duration::from_secs(1);
const CONFIG_REFRESH: Duration = Duration::from_secs(5);
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(20);

/// The open executor, for the controller's own exit path.
static OPEN_EXECUTOR: OnceLock<NodeExecutor> = OnceLock::new();

/// Bounded close on a controlled node_daemon exit (SIGTERM from launchd or
/// systemd): stop admitting, cancel and wait for active commands. Run items
/// are not touched; a crash skips this and the ledger recovers as before.
pub async fn shutdown_node_executor() {
    let Some(executor) = OPEN_EXECUTOR.get() else {
        return;
    };
    let close = executor.shutdown(ExecutorCloseReason::Shutdown, "node_daemon stopping");
    if tokio::time::timeout(SHUTDOWN_LIMIT, close).await.is_err() {
        warn!(
            "node executor: {} operation(s) still active after {:?}",
            executor.active_operations(),
            SHUTDOWN_LIMIT
        );
    }
}

struct RuntimeVerifier;

#[async_trait]
impl TokenVerifier for RuntimeVerifier {
    async fn verify(&self, token: &str) -> Result<VerifiedSession, String> {
        let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
        let parsed = runtime
            .verify_trusted_session_token(token)
            .await
            .map_err(|e| e.to_string())?;
        let claims =
            validate_verify_hub_token_claims(&parsed, TokenUse::Session).map_err(|e| e.to_string())?;
        let subject = parsed.sub.clone().ok_or("token has no subject")?;
        let expires_at_ms = parsed.exp.ok_or("token has no expiry")?.saturating_mul(1000);
        let app_instance_id = match &claims.target {
            AuthTarget::App { app_instance_id } => Some(app_instance_id.clone()),
            _ => None,
        };
        Ok(VerifiedSession {
            subject,
            principal_kind: claims.principal_kind,
            token_use: claims.token_use,
            authorization_key: claims.target.authorization_key(),
            app_instance_id,
            expires_at_ms,
        })
    }
}

struct RuntimeRbac;

#[async_trait]
impl RbacChecker for RuntimeRbac {
    async fn allowed(&self, user_id: &str, app_key: &str, resource: &str, action: &str) -> bool {
        let Ok(runtime) = get_buckyos_api_runtime() else {
            return false;
        };
        let Ok(client) = runtime.get_system_config_client().await else {
            return false;
        };
        let Ok(config) = load_current_rbac_config(&client).await else {
            return false;
        };
        if rbac::apply_enforcer_policy(&config.model, &config.policy)
            .await
            .is_err()
        {
            return false;
        }
        rbac::enforce(user_id, app_key, resource, action, None).await
    }
}

/// Written before cyfs-gateway starts: the `EXECUTOR_ACL` collection must
/// exist, and without a snapshot it admits no device.
pub fn write_boot_executor_acl() -> std::io::Result<()> {
    write_acl(&None)
}

fn write_acl(acl: &Option<(String, Vec<String>)>) -> std::io::Result<()> {
    let (revision, devices) = acl.clone().unwrap_or_default();
    let allowed: serde_json::Map<String, Value> = devices
        .into_iter()
        .map(|d| (d, Value::String("allow".into())))
        .collect();
    let body = json!({ "revision": revision, "allowed": allowed });
    let path = buckyos_kit::get_buckyos_system_etc_dir().join(EXECUTOR_ACL_FILE);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&body).unwrap_or_default())?;
    std::fs::rename(&tmp, &path)
}

/// Ask the gateway to drop executor forwards from devices outside `keep`.
async fn close_gateway_forwards(keep: &BTreeSet<String>) {
    let Some(token) = build_local_gateway_token() else {
        warn!("node executor: no gateway control token, existing forwards stay open");
        return;
    };
    let client = kRPC::kRPC::new(CONTROL_SERVER, Some(token));
    let params = json!({
        "stack": "node_rtcp",
        "dest_port": NODE_EXECUTOR_SERVICE_PORT,
        "keep_source_devices": keep.iter().collect::<Vec<_>>(),
    });
    match client.call("close_connections", params).await {
        Ok(result) => info!("node executor: gateway closed revoked forwards: {result}"),
        Err(err) => warn!("node executor: gateway close_connections failed: {err:?}"),
    }
}

async fn load_executor_config(node_host_name: &str) -> Result<Option<ExecutorConfig>, String> {
    let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
    let client = runtime
        .get_system_config_client()
        .await
        .map_err(|e| e.to_string())?;
    let value = client
        .get(&node_config_key(node_host_name))
        .await
        .map_err(|e| e.to_string())?;
    let config: Value = serde_json::from_str(&value.value).map_err(|e| e.to_string())?;
    match config.get("executor") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone())
            .map(Some)
            .map_err(|e| format!("invalid executor config: {e}")),
    }
}

/// Form A-desktop (design/arch/node_exector.md §4.2): node_daemon runs as the
/// logged-in user in that user's interactive session, so it executes as
/// that user and can drive the desktop. Decided from the process, not the
/// installer: the Desktop build, a platform with a desktop Driver, and not
/// root (on macOS the user LaunchAgent of `BuckyOS Runtime.app`; a root
/// process stays form A-system).
pub(crate) fn desktop_mode(desktop_build: bool) -> bool {
    if !desktop_build || !computer_driver::SUPPORTED {
        return false;
    }
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() != 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn open_executor(
    node_host_name: &str,
    node_did: &str,
    desktop: bool,
    host_account: Option<&OsUser>,
) -> Result<NodeExecutor, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let host = ExecutorHost {
        node_id: node_host_name.to_string(),
        node_did: node_did.to_string(),
        store_dir: buckyos_kit::get_buckyos_service_local_data_dir("node_daemon").join("executor"),
        worker: WorkerLauncher {
            program,
            args: vec![node_executor::worker::WORKER_ARG.to_string()],
        },
        shell: default_shell(),
        verifier: Arc::new(RuntimeVerifier),
        rbac: Arc::new(RuntimeRbac),
    };
    let options = ExecutorOptions {
        identity_mode: if desktop || cfg!(windows) || crate::host_account::runs_as_node_daemon(host_account) {
            ExecutorIdentityMode::CurrentUser
        } else {
            ExecutorIdentityMode::SwitchUser
        },
        path_prefix: host_path_prefix(&buckyos_kit::get_buckyos_root_dir(), agent_tools_dir()),
        buckyos_root: Some(buckyos_kit::get_buckyos_root_dir()),
        ..ExecutorOptions::default()
    };
    #[cfg(any(target_os = "macos", windows))]
    if desktop {
        return NodeExecutor::open_with_computer(host, options, computer_driver::driver())
            .map_err(|e| e.to_string());
    }
    NodeExecutor::open_with_options(host, options).map_err(|e| e.to_string())
}

/// What a BuckyOS host puts first on the PATH of an Agent's commands: its
/// extension tools, then the standard ones. `tools/bin` is named even before
/// an extension package has created it: a package installed later needs no
/// executor restart.
fn host_path_prefix(root: &std::path::Path, agent_tools: Option<PathBuf>) -> Vec<PathBuf> {
    std::iter::once(root.join("tools").join("bin")).chain(agent_tools).collect()
}

/// The host's agent tool directory (`bin/agent-tools`), laid out now by the
/// installed multi-call `opendan` (`install-agent-tools`): the standard
/// commands an Agent's session on this node finds first on its PATH
/// (primary-runtime TODO §2.2). `None` when this install has no OpenDAN.
fn agent_tools_dir() -> Option<PathBuf> {
    let root = buckyos_kit::get_buckyos_root_dir();
    let program = root
        .join("bin")
        .join("opendan")
        .join(format!("opendan{}", std::env::consts::EXE_SUFFIX));
    if !program.is_file() {
        return None;
    }
    let dir = root.join("bin").join("agent-tools");
    match buckyos_api::hide_child_console(&mut std::process::Command::new(&program))
        .arg("install-agent-tools")
        .arg(&dir)
        .env("BUCKYOS_ROOT", &root)
        .output()
    {
        Ok(out) if out.status.success() => Some(dir),
        Ok(out) => {
            log::warn!(
                "node executor: agent tools not laid out: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
            dir.is_dir().then_some(dir)
        }
        Err(e) => {
            log::warn!("node executor: cannot run {}: {e}", program.display());
            dir.is_dir().then_some(dir)
        }
    }
}

/// The home of the user node_daemon runs as: the first root the owner's
/// Agents get on a desktop node.
fn interactive_home() -> Option<String> {
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE")
    } else {
        std::env::var_os("HOME")
    }?;
    let home = home.to_string_lossy().to_string();
    buckyos_api::is_absolute_node_path(&home).then_some(home)
}

/// Desktop activation seed (integration TODO §3.1): a desktop node opens
/// itself to the owner's Agents once, as the system — the administrator
/// may close or narrow it afterwards (`owner_agents.enabled = false` is
/// respected, the node is never re-opened). A Linux node does the same for
/// the OS account its owner chose at activation.
async fn seed_owner_agents(node_host_name: &str, host_account: Option<&OsUser>) -> Result<bool, String> {
    let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
    let client = runtime
        .get_system_config_client()
        .await
        .map_err(|e| e.to_string())?;
    let key = node_settings_key(node_host_name);
    let (mut settings, exists): (NodeSettings, bool) = match client.get(&key).await {
        Ok(value) => (
            serde_json::from_str(&value.value).map_err(|e| format!("invalid {key}: {e}"))?,
            true,
        ),
        Err(buckyos_api::SystemConfigError::KeyNotFound(_)) => (NodeSettings::default(), false),
        Err(e) => return Err(e.to_string()),
    };
    let executor = settings.executor.get_or_insert_with(ExecutorSettings::default);
    if executor.owner_agents.is_some() {
        return Ok(false);
    }
    executor.owner_agents = Some(match host_account {
        Some(account) => crate::host_account::owner_agents_policy(account),
        None => {
            let Some(home) = interactive_home() else {
                return Err("no absolute home directory for the interactive user".into());
            };
            OwnerAgentsPolicy {
                baseline: None,
                enabled: true,
                workdir_roots: vec![home],
                env: Default::default(),
                ops: Vec::new(),
                computer: ComputerAccess::Control,
                run_as: None,
            }
        }
    });
    executor.enabled = true;
    executor
        .validate()
        .map_err(|e| format!("seeded executor settings rejected: {e}"))?;
    let body = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
    if exists {
        client.set(&key, &body).await.map_err(|e| e.to_string())?;
    } else {
        client.create(&key, &body).await.map_err(|e| e.to_string())?;
    }
    Ok(true)
}

/// Opens the executor on the first snapshot, delivers snapshots every 5 s,
/// and keeps the gateway ACL equal to what the executor currently accepts.
/// `desktop_build`: the Desktop node_daemon (`--desktop_daemon`).
pub fn spawn_node_executor(node_host_name: String, node_did: String, desktop_build: bool) {
    let desktop = desktop_mode(desktop_build);
    let host_account = crate::host_account::load();
    tokio::spawn(async move {
        let mut executor: Option<NodeExecutor> = None;
        let mut last_fetch: Option<Instant> = None;
        let mut written: Option<(String, Vec<String>)> = None;
        let mut acl_written_once = false;
        let mut seeded = !desktop && host_account.is_none();
        let mut tick = tokio::time::interval(TICK);
        loop {
            tick.tick().await;
            if !seeded {
                match seed_owner_agents(&node_host_name, host_account.as_ref()).await {
                    Ok(wrote) => {
                        if wrote {
                            info!("node executor: node opened to the owner's Agents (owner_agents seeded)");
                        }
                        seeded = true;
                    }
                    Err(err) => warn!("node executor: owner_agents seed not written yet: {err}"),
                }
            }
            if last_fetch.map(|t| t.elapsed() >= CONFIG_REFRESH).unwrap_or(true) {
                last_fetch = Some(Instant::now());
                match load_executor_config(&node_host_name).await {
                    Ok(config) => {
                        if executor.is_none() && config.as_ref().map(|c| c.enabled).unwrap_or(false) {
                            match open_executor(&node_host_name, &node_did, desktop, host_account.as_ref()) {
                                Ok(exec) => {
                                    let local = exec.clone();
                                    let endpoint = buckyos_api::node_executor_ipc::local_executor_endpoint(&buckyos_kit::get_buckyos_root_dir());
                                    tokio::spawn(async move {
                                        let result: std::io::Result<()> = async {
                                            let mut listener = buckyos_api::node_executor_ipc::LocalExecutorListener::bind(&endpoint).await?;
                                            loop {
                                                let stream = listener.accept().await?;
                                                let executor = local.clone();
                                                tokio::spawn(async move { executor.serve(stream).await });
                                            }
                                        }.await;
                                        if let Err(err) = result {
                                            error!("local computer IPC listener stopped: {err}");
                                        }
                                    });
                                    let listener = exec.clone();
                                    let addr = SocketAddr::from(([127, 0, 0, 1], NODE_EXECUTOR_SERVICE_PORT));
                                    tokio::spawn(async move {
                                        if let Err(err) = listener.listen(addr).await {
                                            error!("node executor listener on {addr} stopped: {err}");
                                        }
                                    });
                                    info!(
                                        "node executor opened ({}), store_id={} caps={:?}",
                                        if desktop { "desktop mode, current user" } else { "system mode" },
                                        exec.store_id(),
                                        exec.host_capabilities()
                                    );
                                    let _ = OPEN_EXECUTOR.set(exec.clone());
                                    executor = Some(exec);
                                }
                                Err(err) => error!("node executor cannot open its ledger: {err}"),
                            }
                        }
                        if let Some(exec) = executor.as_ref() {
                            exec.apply_config(config).await;
                        }
                    }
                    Err(err) => debug!("node executor: reload node config failed: {err}"),
                }
            }
            let acl = executor.as_ref().and_then(|e| e.gateway_acl());
            if acl != written || !acl_written_once {
                if let Err(err) = write_acl(&acl) {
                    warn!("node executor: write gateway ACL failed: {err}");
                    continue;
                }
                acl_written_once = true;
                let before: BTreeSet<String> =
                    written.as_ref().map(|(_, d)| d.iter().cloned().collect()).unwrap_or_default();
                let after: BTreeSet<String> =
                    acl.as_ref().map(|(_, d)| d.iter().cloned().collect()).unwrap_or_default();
                if !before.is_subset(&after) {
                    close_gateway_forwards(&after).await;
                }
                written = acl;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_tools_come_before_the_standard_entries() {
        let root = std::path::Path::new("/opt/buckyos");
        assert_eq!(
            host_path_prefix(root, Some(root.join("bin/agent-tools"))),
            vec![root.join("tools/bin"), root.join("bin/agent-tools")]
        );
        assert_eq!(host_path_prefix(root, None), vec![root.join("tools/bin")], "a node without OpenDAN still has its extension tools");
    }
}
