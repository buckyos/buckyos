use super::{
    config_client, digest, forbidden, now_ms, record_key, records, secret, snapshot,
    verified_session, Connection,
};
use crate::agent_mgr::{get_typed, ZoneKv};
use crate::terminal::Device;
use crate::{ControlPanelServer, RpcAuthPrincipal};
use buckyos_api::{
    get_buckyos_api_runtime,
    terminal_diagnostic::{DiagnosticAction, DiagnosticReply, DiagnosticTask, DISPATCH},
    user_app_spec_key, AgentExecutorRecord, AppInstanceId, AppServiceSpec, ExecutorConfig,
    ExecutorErrorCode, ExecutorOp, AGENT_DAEMON_STREAM_TTL_MS,
};
use kRPC::{RPCErrors, RPCRequest};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, &'static str>;

struct Target {
    app: AppInstanceId,
    profile: String,
    cwd: String,
    store: String,
    generation: u64,
    revision: String,
    binding: String,
}

fn active(record: &AgentExecutorRecord) -> Result<()> {
    let now = now_ms();
    if record
        .device
        .expires_at_ms
        .is_some_and(|expiry| expiry <= now)
    {
        return Err("expired");
    }
    record.active(now).then_some(()).ok_or("revoked")
}

fn profile(config: &ExecutorConfig) -> Result<(AppInstanceId, String, String)> {
    let mut principals = config.principal_bindings.iter();
    let (did, binding) = principals.next().ok_or("unbound")?;
    if principals.next().is_some() || !binding.enabled || !binding.app_installed {
        return Err("unbound");
    }
    let (profile, settings) = config
        .profiles
        .iter()
        .find(|(id, _)| {
            let granted = config.granted_ops(id, did);
            [ExecutorOp::OpenStream, ExecutorOp::Exec, ExecutorOp::Query]
                .iter()
                .all(|op| granted.contains(op))
        })
        .ok_or("read_only")?;
    let cwd = settings.workdir_roots.first().ok_or("unavailable")?;
    Ok((
        binding.app_instance_id.clone(),
        profile.clone(),
        cwd.clone(),
    ))
}

fn target(
    record: &AgentExecutorRecord,
    config: &ExecutorConfig,
    connection: Option<&Connection>,
    expected: Option<&str>,
) -> Result<Target> {
    active(record)?;
    let generation = format!("{}/", record.device.generation);
    if expected.is_some_and(|old| !old.starts_with(&generation)) {
        return Err("reissued");
    }
    let (app, profile, cwd) = profile(config)?;
    let prefix = format!("{generation}{}/", config.revision);
    if expected.is_some_and(|old| !old.starts_with(&prefix)) {
        return Err("revoked");
    }
    let connection = connection.filter(|c| c.live()).ok_or("offline")?;
    let binding = format!("{prefix}{}", digest(&connection.store_id));
    if expected.is_some_and(|old| old != binding) {
        return Err("reissued");
    }
    if connection.config.revision != config.revision
        || connection.capabilities["command"]["ready"] != true
    {
        return Err("unavailable");
    }
    Ok(Target {
        app,
        profile,
        cwd,
        store: connection.store_id.clone(),
        generation: connection.generation,
        revision: config.revision.clone(),
        binding,
    })
}

async fn running(kv: &ZoneKv, target: Target) -> Result<Target> {
    let key = user_app_spec_key(target.app.owner_user_id(), target.app.app_id());
    let app = get_typed::<AppServiceSpec>(kv, &key)
        .await
        .map_err(|_| "unavailable")?
        .filter(|app| app.app_instance_id == target.app && app.is_installed())
        .ok_or("unbound")?;
    if !app.is_runtime_enabled() {
        return Err("unavailable");
    }
    Ok(target)
}

async fn resolve(
    server: &ControlPanelServer,
    owner: &str,
    id: &str,
    binding: &str,
) -> Result<Target> {
    let key = record_key(id).map_err(|_| "revoked")?;
    let kv = ZoneKv::connect().await.map_err(|_| "unavailable")?;
    let record = get_typed::<AgentExecutorRecord>(&kv, &key)
        .await
        .map_err(|_| "unavailable")?
        .filter(|r| r.device.owner_user_id == owner && r.device.executor_id == id)
        .ok_or("revoked")?;
    active(&record)?;
    let config = snapshot(&record, None).await.map_err(|_| "unavailable")?;
    let target = {
        let connections = server.agent_daemon.connections.lock().await;
        target(&record, &config, connections.get(id), Some(binding))?
    };
    running(&kv, target).await
}

pub(crate) async fn devices(
    server: &ControlPanelServer,
    p: &RpcAuthPrincipal,
) -> Result<Vec<Device>> {
    let mut devices = Vec::new();
    let kv = ZoneKv::connect().await.map_err(|_| "unavailable")?;
    for record in records().await.map_err(|_| "unavailable")? {
        if record.device.owner_user_id != p.owner_user_id {
            continue;
        }
        let config = snapshot(&record, None).await;
        let (os, resolved) = {
            let connections = server.agent_daemon.connections.lock().await;
            let connection = connections.get(&record.device.executor_id);
            let os = connection
                .and_then(|c| c.capabilities["platform"].as_str())
                .unwrap_or_default();
            let resolved = match config {
                Ok(config) => target(&record, &config, connection, None),
                Err(_) => Err("unavailable"),
            };
            (os.to_owned(), resolved)
        };
        let resolved = match resolved {
            Ok(target) => running(&kv, target).await,
            Err(reason) => Err(reason),
        };
        devices.push(Device {
            device_id: record.device.executor_id,
            kind: "remote".into(),
            name: record.device.name,
            os,
            reason: resolved.as_ref().err().map(|reason| reason.to_string()),
            binding: resolved.map(|t| t.binding).unwrap_or_default(),
        });
    }
    Ok(devices)
}

#[derive(Default)]
pub(super) struct Tickets(Mutex<HashMap<String, Pending>>);

struct Pending {
    issued: Instant,
    app: AppInstanceId,
    binding: String,
    task: DiagnosticTask,
}

struct Ticket<'a> {
    store: &'a Tickets,
    value: String,
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.store.0.lock().unwrap().remove(&self.value);
    }
}

impl Tickets {
    fn mint(&self, pending: Pending) -> Result<Ticket<'_>> {
        let mut entries = self.0.lock().unwrap();
        if entries.len() >= 64 {
            return Err("busy");
        }
        let value = secret();
        entries.insert(value.clone(), pending);
        Ok(Ticket { store: self, value })
    }

    fn take(&self, ticket: &str, app: &AppInstanceId) -> Option<Pending> {
        let mut entries = self.0.lock().unwrap();
        let entry = entries.get(ticket)?;
        if &entry.app != app
            || entry.issued.elapsed() >= Duration::from_millis(AGENT_DAEMON_STREAM_TTL_MS)
        {
            return None;
        }
        entries.remove(ticket)
    }
}

pub(super) async fn claim(
    server: &ControlPanelServer,
    req: &RPCRequest,
) -> std::result::Result<Value, RPCErrors> {
    let token = ControlPanelServer::extract_rpc_session_token(req).ok_or_else(forbidden)?;
    let session = verified_session(&token).await?;
    let app = session.app_instance_id.as_ref().ok_or_else(forbidden)?;
    let ticket = ControlPanelServer::require_param_str(req, "ticket")?;
    let pending = server
        .agent_daemon
        .diagnostics
        .take(&ticket, app)
        .ok_or_else(forbidden)?;
    if config_client()
        .await?
        .get_zone_owner_user_id()
        .await
        .as_deref()
        .ok()
        != Some(session.subject.as_str())
    {
        return Err(forbidden());
    }
    let current = resolve(
        server,
        &session.subject,
        &pending.task.executor_id,
        &pending.binding,
    )
    .await
    .map_err(|_| forbidden())?;
    if &current.app != app || current.generation != pending.task.generation {
        return Err(forbidden());
    }
    Ok(json!(pending.task))
}

async fn dispatch(
    server: &ControlPanelServer,
    device_id: &str,
    target: Target,
    action: DiagnosticAction,
) -> Result<Vec<Value>> {
    let runtime = get_buckyos_api_runtime().map_err(|_| "unavailable")?;
    let url = format!(
        "http://127.0.0.1:{}/kapi/{}",
        runtime.node_gateway_port,
        target.app.app_id()
    );
    let ticket = server.agent_daemon.diagnostics.mint(Pending {
        issued: Instant::now(),
        app: target.app,
        binding: target.binding,
        task: DiagnosticTask {
            executor_id: device_id.to_owned(),
            generation: target.generation,
            store_id: target.store,
            profile_id: target.profile,
            revision: target.revision,
            action,
        },
    })?;
    let agent = kRPC::kRPC::new_with_timeout_secs(&url, Some(ticket.value.clone()), 30);
    let answer = agent
        .call(DISPATCH, json!({}))
        .await
        .map_err(|_| "unavailable")?;
    let reply: DiagnosticReply = serde_json::from_value(answer).map_err(|_| "unavailable")?;
    match reply {
        Ok(results) => Ok(results.into_iter().map(|r| json!(r)).collect()),
        Err(ExecutorErrorCode::Busy | ExecutorErrorCode::CapacityExceeded) => Err("busy"),
        Err(ExecutorErrorCode::Forbidden | ExecutorErrorCode::Disabled) => Err("revoked"),
        Err(ExecutorErrorCode::StoreMismatch) => Err("reissued"),
        Err(_) => Err("unavailable"),
    }
}

pub(crate) async fn exec(
    server: &ControlPanelServer,
    p: &RpcAuthPrincipal,
    device_id: &str,
    binding: &str,
    operation_id: &str,
    command: &str,
) -> Result<()> {
    let target = resolve(server, &p.owner_user_id, device_id, binding).await?;
    let action = DiagnosticAction::Exec {
        id: operation_id.to_owned(),
        command: command.to_owned(),
        cwd: target.cwd.clone(),
    };
    dispatch(server, device_id, target, action).await?;
    Ok(())
}

pub(crate) async fn query(
    server: &ControlPanelServer,
    p: &RpcAuthPrincipal,
    device_id: &str,
    binding: &str,
    ids: &[String],
) -> Result<Vec<Value>> {
    let target = resolve(server, &p.owner_user_id, device_id, binding).await?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let action = DiagnosticAction::Query { ids: ids.to_vec() };
    let results = dispatch(server, device_id, target, action).await;
    resolve(server, &p.owner_user_id, device_id, binding).await?;
    let results = results?;
    if results.len() != ids.len()
        || results
            .iter()
            .zip(ids)
            .any(|(r, id)| r["id"].as_str() != Some(id))
    {
        return Err("unavailable");
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::super::tests::connection;
    use super::*;
    use buckyos_api::{AgentDaemonDevice, AgentPermissionMode};

    fn record(config: &ExecutorConfig) -> AgentExecutorRecord {
        AgentExecutorRecord {
            device: AgentDaemonDevice {
                executor_id: "device".into(),
                name: "dev-box".into(),
                owner_user_id: "alice".into(),
                enabled: true,
                expires_at_ms: None,
                generation: 1,
                profiles: config.profiles.clone(),
                limits: config.limits.clone(),
                created_at_ms: now_ms(),
            },
            credential_sha256: "issued".into(),
        }
    }

    #[test]
    fn diagnostic_requires_one_bound_agent_with_exec_and_query() {
        let mut config = connection(1).config;
        assert_eq!(profile(&config).unwrap().2, "/tmp");
        let ops = &mut config.profiles.get_mut("default").unwrap().ops;
        ops.retain(|op| *op != ExecutorOp::Query);
        assert_eq!(profile(&config).unwrap_err(), "read_only");
        config
            .profiles
            .get_mut("default")
            .unwrap()
            .ops
            .push(ExecutorOp::Query);
        config
            .principal_bindings
            .values_mut()
            .next()
            .unwrap()
            .permission_mode = AgentPermissionMode::ReadOnly;
        assert_eq!(profile(&config).unwrap_err(), "read_only");
        config.principal_bindings.clear();
        assert_eq!(profile(&config).unwrap_err(), "unbound");
    }

    #[test]
    fn diagnostic_follows_only_a_new_connection_for_the_same_authorization_and_store() {
        let mut conn = connection(1);
        conn.capabilities = json!({"command":{"ready":true}});
        let mut config = conn.config.clone();
        let mut record = record(&config);
        let first = target(&record, &config, Some(&conn), None).unwrap();
        let expected = Some(first.binding.as_str());
        assert_eq!(
            target(&record, &config, None, expected).err(),
            Some("offline")
        );
        conn.generation += 1;
        assert_eq!(
            target(&record, &config, Some(&conn), expected)
                .unwrap()
                .generation,
            2
        );
        conn.store_id = "replacement".to_owned();
        assert_eq!(
            target(&record, &config, Some(&conn), expected).err(),
            Some("reissued")
        );
        config.revision = "sha256:changed".to_owned();
        assert_eq!(
            target(&record, &config, None, expected).err(),
            Some("revoked")
        );
        record.device.generation += 1;
        assert_eq!(
            target(&record, &config, None, expected).err(),
            Some("reissued")
        );
        record.device.enabled = false;
        assert_eq!(
            target(&record, &config, None, expected).err(),
            Some("revoked")
        );
        record.device.expires_at_ms = Some(now_ms());
        assert_eq!(
            target(&record, &config, None, expected).err(),
            Some("expired")
        );
    }

    #[test]
    fn diagnostic_tickets_are_single_use_bound_to_the_exact_agent_and_released_on_drop() {
        let tickets = Tickets::default();
        let app = "test.buckyos@alice".parse::<AppInstanceId>().unwrap();
        let pending = || Pending {
            issued: Instant::now(),
            app: app.clone(),
            binding: "one".to_owned(),
            task: DiagnosticTask {
                executor_id: "device".to_owned(),
                generation: 7,
                store_id: "ledger".to_owned(),
                profile_id: "default".to_owned(),
                revision: "one".to_owned(),
                action: DiagnosticAction::Query {
                    ids: vec!["op".into()],
                },
            },
        };
        let ticket = tickets.mint(pending()).unwrap();
        for who in ["test.buckyos@bob", "other.buckyos@alice"] {
            assert!(tickets.take(&ticket.value, &who.parse().unwrap()).is_none());
        }
        assert!(tickets.take(&ticket.value, &app).is_some());
        assert!(tickets.take(&ticket.value, &app).is_none());
        let mut expired = pending();
        expired.issued -= Duration::from_millis(AGENT_DAEMON_STREAM_TTL_MS);
        let ticket = tickets.mint(expired).unwrap();
        assert!(tickets.take(&ticket.value, &app).is_none());
        let dropped = tickets.mint(pending()).unwrap().value.clone();
        assert!(tickets.take(&dropped, &app).is_none());
    }
}
