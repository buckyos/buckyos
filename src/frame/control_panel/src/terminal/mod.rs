mod local;
mod state;

use crate::agent_daemon::remote;
use crate::agent_mgr::{AgentKv, ZoneKv};
use crate::{ControlPanelServer, RpcAuthPrincipal};
use buckyos_api::terminal_layout::{valid_id, Kind, Status, Tab, PREFIX};
use buckyos_api::{
    get_buckyos_api_runtime, validate_zone_owner_user_id, AuthMethod, TokenPrincipalKind, UserType,
    ZONE_OWNER_USER_ID_KEY,
};
use kRPC::{RPCErrors, RPCRequest, RPCResponse, RPCResult};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use state::{Room, Store};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
pub(crate) struct Hub {
    rooms: Mutex<HashMap<String, Arc<Mutex<Room>>>>,
}

#[derive(serde::Serialize)]
pub(crate) struct Device {
    pub(crate) device_id: String,
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) os: String,
    pub(crate) reason: Option<String>,
    #[serde(skip)]
    pub(crate) binding: String,
}

pub(crate) fn owner_session(p: &RpcAuthPrincipal) -> bool {
    p.is_user_session
        && p.is_control_panel_session
        && p.principal_kind == TokenPrincipalKind::User
        && p.username == p.owner_user_id
        && !p.owner_did.is_empty()
        && !p.is_restricted()
        && p.user_type != UserType::Limited
        && p.session.auth_method != Some(AuthMethod::AppAccessToken)
}

async fn authorize(kv: &dyn AgentKv, p: &RpcAuthPrincipal) -> Result<()> {
    if !owner_session(p) {
        return Err("forbidden");
    }
    let (raw, _) = kv
        .get(ZONE_OWNER_USER_ID_KEY)
        .await
        .map_err(|_| "storage")?
        .ok_or("forbidden")?;
    if validate_zone_owner_user_id(&raw).as_deref().ok() != Some(&p.username) {
        return Err("forbidden");
    }
    Ok(())
}

fn ood_identity() -> Option<String> {
    let runtime = get_buckyos_api_runtime().ok()?;
    let zone = runtime.get_zone_config()?.zone_document().ok()?;
    let first = zone.oods.iter().find(|item| item.node_type.is_ood())?;
    let local = runtime.device_config.as_ref()?;
    if local.name != first.name
        || zone.id != runtime.zone_id
        || zone
            .get_device_document(&first.name)
            .is_some_and(|d| d.id != local.id)
    {
        return None;
    }
    Some(local.id.to_string())
}

fn local_device() -> Device {
    let identity = ood_identity();
    let reason = if identity.is_none() {
        Some("unavailable")
    } else {
        local::available().err()
    };
    Device {
        device_id: "ood1".into(),
        kind: "local".into(),
        name: "OOD1".into(),
        os: std::env::consts::OS.into(),
        reason: reason.map(str::to_owned),
        binding: identity.unwrap_or_default(),
    }
}

fn blocked(reason: &str) -> bool {
    matches!(
        reason,
        "unbound" | "revoked" | "expired" | "reissued" | "read_only" | "forbidden"
    )
}

fn operation_id(scope: &str, id: &str, op: &str) -> String {
    hex::encode(&Sha256::digest(format!("{scope}/{id}/{op}"))[..16])
}

struct Call<'a> {
    server: &'a ControlPanelServer,
    principal: &'a RpcAuthPrincipal,
    store: Store<'a>,
    room: Arc<Mutex<Room>>,
    client: &'a str,
    params: &'a Value,
    id: &'a str,
}

impl ControlPanelServer {
    pub(super) async fn handle_terminal(
        &self,
        req: RPCRequest,
        principal: Option<&RpcAuthPrincipal>,
    ) -> std::result::Result<RPCResponse, RPCErrors> {
        let principal = Self::require_rpc_principal(principal)?;
        let kv = ZoneKv::connect().await?;
        let seq = req.seq;
        let trace = req.trace_id.clone();
        let outcome = match authorize(&kv, principal).await {
            Err("forbidden") => return Err(RPCErrors::NoPermission("Zone Owner required".into())),
            Err(error) => Err(error),
            Ok(()) => {
                let zone = get_buckyos_api_runtime()?.zone_id.to_string();
                let scope = json!([zone, principal.username, principal.owner_did]).to_string();
                let key = format!("{PREFIX}{}", hex::encode(Sha256::digest(scope)));
                let room = self
                    .terminal
                    .rooms
                    .lock()
                    .await
                    .entry(key.clone())
                    .or_default()
                    .clone();
                let principal = principal.clone();
                let server = self.clone();
                let work = async move {
                    let params = &req.params;
                    let client = params["client_id"]
                        .as_str()
                        .filter(|s| valid_id(s))
                        .ok_or("invalid")?;
                    let id = params["id"].as_str().unwrap_or_default();
                    let call = Call {
                        server: &server,
                        principal: &principal,
                        store: Store { kv: &kv, key: &key },
                        room,
                        client,
                        params,
                        id,
                    };
                    call.run(&req.method).await
                };
                tokio::spawn(work).await.unwrap_or(Err("unavailable"))
            }
        };
        let answer = outcome.unwrap_or_else(|error| json!({"error":error}));
        let mut response = RPCResponse::new(RPCResult::Success(answer), seq);
        response.trace_id = trace;
        Ok(response)
    }
}

impl Call<'_> {
    async fn run(&self, method: &str) -> Result<Value> {
        let id = self.id;
        let params = self.params;
        if method == "terminal.devices" {
            let mut local = local_device();
            if self.room.lock().await.full() {
                local.reason = Some("limit".into());
            }
            let mut devices = vec![local];
            devices.extend(remote::devices(self.server, self.principal).await?);
            return Ok(json!({"devices":devices}));
        }
        if method == "terminal.detach" {
            self.room.lock().await.detach(self.client);
            return Ok(json!({"ok":true}));
        }
        let target = if method == "terminal.create" {
            let target = params["device_id"].as_str().ok_or("invalid")?;
            if target == "ood1" {
                Some(local_device())
            } else {
                Some(
                    remote::devices(self.server, self.principal)
                        .await?
                        .into_iter()
                        .find(|d| d.device_id == target)
                        .ok_or("unavailable")?,
                )
            }
        } else {
            None
        };
        let mut room = self.room.lock().await;
        room.load(
            &self.store,
            matches!(method, "terminal.layout" | "terminal.open"),
        )
        .await?;
        match method {
            "terminal.open" => room.open(&self.store, local_device).await?,
            "terminal.layout" => {}
            "terminal.create" => {
                room.add(&self.store, id, target.ok_or("invalid")?, false)
                    .await?
            }
            "terminal.retry" => room.add(&self.store, id, local_device(), true).await?,
            "terminal.select" | "terminal.rename" | "terminal.reorder" => {
                room.edit(&self.store, method, id, params).await?;
            }
            "terminal.close" => {
                room.close(&self.store, id, self.client, &params["lease"])
                    .await?
            }
            "terminal.read" => {
                drop(room);
                return self.read().await;
            }
            "terminal.takeover" => {
                let tab = room.tab(id)?;
                if tab.status != Status::Live {
                    return Err("unavailable");
                }
                if tab.kind == Kind::Local {
                    self.check_local(&mut room).await?;
                }
                return Ok(json!({"lease":room.lease(id,self.client,true)}));
            }
            "terminal.exec" => {
                let operation = params["operation_id"].as_str().ok_or("invalid")?;
                let command = params["command"]
                    .as_str()
                    .filter(|s| {
                        !s.trim().is_empty() && s.len() <= 65536 && !s.contains(['\r', '\n', '\0'])
                    })
                    .ok_or("invalid")?;
                room.control(id, self.client, &params["lease"])?;
                if !room.reserve(&self.store, id, operation).await? {
                    return Ok(json!({"ok":true}));
                }
                let tab = room.tab(id)?.clone();
                let op = operation_id(self.store.key, id, operation);
                drop(room);
                let outcome = remote::exec(
                    self.server,
                    self.principal,
                    &tab.device_id,
                    &tab.binding,
                    &op,
                    command,
                )
                .await;
                let mut room = self.room.lock().await;
                room.sending.remove(id);
                if let Err(reason) = outcome {
                    if blocked(reason) && room.tab(id).is_ok() {
                        room.block(&self.store, id, reason).await?;
                    }
                    return Err(reason);
                }
                return Ok(json!({"ok":true}));
            }
            "terminal.input" | "terminal.resize" => {
                room.control(id, self.client, &params["lease"])?;
                let session = self.check_local(&mut room).await?;
                if method == "terminal.input" {
                    session.input(params["data"].as_str().ok_or("invalid")?.as_bytes())?;
                } else {
                    let size = |name: &str| {
                        params[name]
                            .as_u64()
                            .and_then(|n| u16::try_from(n).ok())
                            .ok_or("invalid")
                    };
                    session.resize(size("cols")?, size("rows")?)?;
                }
                return Ok(json!({"ok":true}));
            }
            _ => return Err("invalid"),
        }
        Ok(room.view())
    }

    async fn check_local(&self, room: &mut Room) -> Result<Arc<local::Local>> {
        let tab = room.tab(self.id)?;
        if tab.kind != Kind::Local || tab.status != Status::Live {
            return Err("invalid");
        }
        let session = room.local(self.id).ok_or("lost")?;
        if ood_identity().as_ref() != Some(&tab.binding) || !session.authorized() {
            room.block(&self.store, self.id, "revoked").await?;
            return Err("revoked");
        }
        Ok(session)
    }

    async fn read(&self) -> Result<Value> {
        let id = self.id;
        let mut room = self.room.lock().await;
        let rev = room.layout.revision;
        let Ok(tab) = room.tab(id).cloned() else {
            return Ok(json!({"state":"removed", "revision":rev}));
        };
        match &tab.status {
            Status::Failed(reason) => {
                return Ok(json!({"state":"failed","reason":reason,"revision":rev}))
            }
            Status::Blocked(reason) => {
                return Ok(json!({"state":"blocked","reason":reason,"revision":rev}))
            }
            Status::PendingClose => {
                if let Some(session) = room.local(id) {
                    if !session.exited() {
                        session.terminate()?;
                        return Ok(json!({"state":"pending_close","revision":rev}));
                    }
                } else {
                    return Ok(json!({"state":"lost","revision":rev}));
                }
                room.remove(&self.store, id).await?;
                return Ok(json!({"state":"removed","revision":room.layout.revision}));
            }
            Status::Live => {}
        }
        let lease = room.lease(id, self.client, false);
        let outcome = match tab.kind {
            Kind::Local => {
                let session = self.check_local(&mut room).await;
                drop(room);
                match session {
                    Ok(session) => Ok(session
                        .snapshot(self.params["after"].as_u64(), self.params["wait"] == true)
                        .await),
                    Err(reason) => Err(reason),
                }
            }
            Kind::Remote => {
                let sending = room.sending.contains(id);
                let settled = room.settled.get(id) == tab.operations.last();
                drop(room);
                self.query(&tab, sending, settled).await
            }
        };
        let mut room = self.room.lock().await;
        let Ok(current) = room.tab(id) else {
            return Ok(json!({"state":"removed","revision":room.layout.revision}));
        };
        if current.status == Status::PendingClose {
            return Ok(json!({"state":"pending_close","revision":room.layout.revision}));
        }
        if let Status::Blocked(reason) = &current.status {
            return Ok(json!({"state":"blocked","reason":reason,"revision":room.layout.revision}));
        }
        let mut value = match outcome {
            Err("lost") => json!({"state":"lost"}),
            Err(reason) if blocked(reason) => {
                room.block(&self.store, id, reason).await?;
                json!({"state":"blocked","reason":reason})
            }
            Err(reason) => json!({"state":"offline","reason":reason}),
            Ok(value) => value,
        };
        if value["state"] == "running" {
            if let Some(token) = lease {
                if room.control(id, self.client, &json!(token)).is_ok() {
                    value["lease"] = json!(token);
                }
            }
            if let Some(last) = value["commands"].as_array().and_then(|cmds| cmds.last()) {
                if last["state"] != "running"
                    && !last["unchanged"].as_bool().unwrap_or(false)
                    && room.tab(id)?.operations.last() == tab.operations.last()
                    && !room.sending.contains(id)
                {
                    if let Some(operation) = tab.operations.last() {
                        room.settled.insert(id.into(), operation.clone());
                    }
                }
            }
        }
        value["revision"] = json!(room.layout.revision);
        Ok(value)
    }

    async fn query(&self, tab: &Tab, sending: bool, settled: bool) -> Result<Value> {
        let known = self.params["known"].as_array();
        let mut commands = Vec::new();
        let mut pending = Vec::new();
        let mut positions = Vec::new();
        for (idx, id) in tab.operations.iter().enumerate() {
            if sending && idx + 1 == tab.operations.len() {
                commands.push(json!({"id":id,"state":"running"}));
            } else if (settled || idx + 1 < tab.operations.len())
                && known.is_some_and(|known| known.iter().any(|v| v == id))
            {
                commands.push(json!({"id":id,"unchanged":true}));
            } else {
                positions.push(idx);
                pending.push(operation_id(self.store.key, &tab.id, id));
                commands.push(Value::Null);
            }
        }
        let results = remote::query(
            self.server,
            self.principal,
            &tab.device_id,
            &tab.binding,
            &pending,
        )
        .await?;
        for (idx, mut result) in positions.into_iter().zip(results) {
            result["id"] = json!(tab.operations[idx]);
            commands[idx] = result;
        }
        Ok(json!({"state":"running","commands":commands}))
    }
}

#[cfg(test)]
mod tests;
