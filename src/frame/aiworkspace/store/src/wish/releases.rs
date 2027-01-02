use super::plan::GUARDED_KEYS;
use super::runs::active_states_sql;
use crate::acl::{judge, AuditItem};
use crate::docdb::db_err;
use crate::workspace::{random_id, Caller, Workspace};
use aiworkspace_core::access::Cap;
use aiworkspace_core::canonical::{canonical_json, sha256_hex};
use aiworkspace_core::model::*;
use aiworkspace_core::filter::live_fields;
use aiworkspace_core::commands::{command_names, has_commands, FILE_COPY, MAX_CALLS};
use aiworkspace_core::{Code, WsError, WsResult};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const RELEASE_TRIAL: &str = "trial";
pub const RELEASE_READY: &str = "ready";
pub const RELEASE_OPEN: &str = "open";
pub const RELEASE_SUPERSEDED: &str = "superseded";
pub const RELEASE_STOPPED: &str = "stopped";

pub const MIN_SCHEDULE_SECS: u64 = 300;
pub const MAX_SCHEDULE_SECS: u64 = 7 * 86_400;

const RELEASE_COLUMNS: &str = "release_id, wish_id, version, state, digest, body_json, created_by, created_at, opened_by, opened_at, ended_by, ended_at";
const STEP_COLUMNS: &str = "run_id, step_key, seq, attempt, kind, target, action, op_id, device_json, request_json, state, result_json, started_at, ended_at";
const INLINE_RESULT_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runner {
    Owner,
    Member,
}

pub struct StepRequest<'a> {
    pub key: &'a str,
    pub attempt: u64,
    pub target: &'a str,
    pub action: &'a str,
    pub device: &'a Value,
    pub request: &'a Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub name: String,
    pub line: String,
}

/// The commands of a workspace: who runs its background macros, the custom commands, and what the owner allowed. An
/// approval is of a name with its command line: another line asks again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandTable {
    #[serde(skip)]
    pub revision: String,
    pub agent: Option<CommandAgent>,
    pub commands: Vec<Command>,
    pub allowed: Vec<Command>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandAgent {
    pub agent_id: String,
    pub did: String,
}

impl CommandTable {
    pub fn command(&self, name: &str) -> Command {
        self.commands.iter().find(|c| c.name == name).cloned().unwrap_or_else(|| Command { name: name.into(), line: name.into() })
    }

    pub fn allows(&self, name: &str) -> bool {
        self.allowed.contains(&self.command(name))
    }

    pub fn commands_hold(&self, manifest: &Value) -> WsResult<()> {
        let missing: Vec<&str> = command_names(manifest).filter(|n| !self.allows(n)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(WsError::sub(Code::PermissionDenied, "COMMAND_DENIED", format!("the owner has not allowed {} in this workspace", missing.join(", ")))
            .with_data(json!({ "commands": missing })))
    }
}

fn granted(commands: Value) -> WsResult<Vec<Command>> {
    serde_json::from_value(commands).map_err(|e| WsError::io(e.to_string()))
}

pub fn frozen_payload(payload: &JsonMap) -> JsonMap {
    payload.iter().filter(|(k, _)| k.as_str() != "last_run" && GUARDED_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

pub fn released_payload(live: &JsonMap, frozen: &JsonMap) -> JsonMap {
    let mut out: JsonMap = live.iter().filter(|(k, _)| k.as_str() == "last_run" || !GUARDED_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    out.extend(frozen.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

fn parsed(s: Option<String>) -> Value {
    s.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

fn release_of(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({ "release_id": r.get::<_, String>(0)?, "wish_id": r.get::<_, String>(1)?, "version": r.get::<_, i64>(2)?, "state": r.get::<_, String>(3)?,
               "digest": r.get::<_, String>(4)?, "body": parsed(r.get(5)?), "created_by": r.get::<_, String>(6)?, "created_at": r.get::<_, String>(7)?,
               "opened_by": r.get::<_, Option<String>>(8)?, "opened_at": r.get::<_, Option<String>>(9)?, "ended_by": r.get::<_, Option<String>>(10)?, "ended_at": r.get::<_, Option<String>>(11)? }))
}

fn step_of(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({ "run_id": r.get::<_, String>(0)?, "step_key": r.get::<_, String>(1)?, "seq": r.get::<_, i64>(2)?, "attempt": r.get::<_, i64>(3)?, "kind": r.get::<_, String>(4)?,
               "target": r.get::<_, String>(5)?, "action": r.get::<_, String>(6)?, "op_id": r.get::<_, String>(7)?, "device": parsed(r.get(8)?), "request": parsed(r.get(9)?),
               "state": r.get::<_, String>(10)?, "result": parsed(r.get(11)?), "started_at": r.get::<_, String>(12)?, "ended_at": r.get::<_, Option<String>>(13)? }))
}

fn schedule_of(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({ "wish_id": r.get::<_, String>(0)?, "release_id": r.get::<_, String>(1)?, "every_secs": r.get::<_, i64>(2)?, "params": parsed(r.get(3)?), "state": r.get::<_, String>(4)?,
               "reason": parsed(r.get(5)?), "last_window": r.get::<_, Option<i64>>(6)?, "last_run_id": r.get::<_, Option<String>>(7)?, "updated_by": r.get::<_, String>(8)?, "updated_at": r.get::<_, String>(9)? }))
}

fn owner_only(detail: &str) -> WsError {
    WsError::sub(Code::PermissionDenied, "OWNER_ONLY", detail)
}

impl Workspace {
    pub fn require_macro_owner(&self, caller: &Caller) -> WsResult<()> {
        let access = self.require_ws_any(caller)?;
        let person = !caller.is_agent() && caller.acting_for.is_none() && caller.macro_of.is_none() && caller.run_scope.is_none();
        if access.is_owner() && person {
            return Ok(());
        }
        Err(owner_only("only the workspace's owner, signed in as themselves, decides what a macro may run"))
    }

    pub fn macro_runner(&self, caller: &Caller, wish_id: &str) -> WsResult<Option<Runner>> {
        if self.require_macro_owner(caller).is_ok() {
            return Ok(Some(Runner::Owner));
        }
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        if !access.can(&self.ctx(&now), wish_id, Cap::Run)? {
            return Ok(None);
        }
        let data = self.acl_data()?;
        let j = judge(&data, caller)?;
        if j.agent_as_owner || j.guest || j.publication.is_some() {
            return Ok(None);
        }
        let named = data.entries.iter().any(|e| {
            e.scope == wish_id && e.allow.has(Cap::Run) && (e.subject == j.principal || e.subject.strip_prefix('@').is_some_and(|g| j.groups.contains_key(g)))
        });
        Ok(named.then_some(Runner::Member))
    }

    pub fn asset_text(&self, object_id: &str) -> WsResult<String> {
        use aiworkspace_core::materialize::ObjectSource;
        String::from_utf8(self.objects.get_file(object_id)?).map_err(|_| WsError::invalid_op("the macro's source is not text"))
    }

    fn macro_wish(&self, wish_id: &str) -> WsResult<EntityRow> {
        let now = self.now();
        self.ctx(&now).entity(wish_id)?.filter(|e| e.alive() && e.type_id == TYPE_WISH).ok_or_else(|| WsError::not_found(format!("wish {wish_id} not found")))
    }

    pub fn release(&self, release_id: &str) -> WsResult<Value> {
        self.local
            .query_row(&format!("SELECT {RELEASE_COLUMNS} FROM macro_releases WHERE release_id = ?1"), [release_id], release_of)
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| WsError::not_found("the macro's release was not found"))
    }

    pub fn releases(&self, wish_id: &str) -> WsResult<Vec<Value>> {
        let mut st = self.local.prepare_cached(&format!("SELECT {RELEASE_COLUMNS} FROM macro_releases WHERE wish_id = ?1 AND state != 'trial' ORDER BY version DESC")).map_err(db_err)?;
        let out = st.query_map([wish_id], release_of).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        Ok(out)
    }

    pub fn active_release(&self, wish_id: &str, runner: Runner) -> WsResult<Option<Value>> {
        let states = match runner {
            Runner::Owner => "'ready','open'",
            Runner::Member => "'open'",
        };
        self.local
            .query_row(&format!("SELECT {RELEASE_COLUMNS} FROM macro_releases WHERE wish_id = ?1 AND state IN ({states}) ORDER BY version DESC LIMIT 1"), [wish_id], release_of)
            .optional()
            .map_err(db_err)
    }

    pub fn released_wishes(&self) -> WsResult<Vec<String>> {
        let mut st = self.local.prepare_cached("SELECT DISTINCT wish_id FROM macro_releases WHERE state IN ('ready','open') ORDER BY wish_id").map_err(db_err)?;
        let out = st.query_map([], |r| r.get(0)).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        Ok(out)
    }

    pub(crate) fn is_background_macro(&self, wish_id: &str) -> WsResult<bool> {
        let now = self.now();
        let declared = self.ctx(&now).entity(wish_id)?.is_some_and(|e| e.type_id == TYPE_WISH && e.payload.get("program").is_some_and(|p| has_commands(&p["manifest"])));
        Ok(declared || self.active_release(wish_id, Runner::Owner)?.is_some())
    }

    pub fn command_table(&self) -> WsResult<CommandTable> {
        let row: Option<(String, String)> = self
            .local
            .query_row("SELECT revision, grants_json FROM macro_grants WHERE singleton = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db_err)?;
        let Some((revision, text)) = row else {
            return Ok(CommandTable { revision: "0".into(), agent: None, commands: Vec::new(), allowed: Vec::new() });
        };
        let table: CommandTable = serde_json::from_str(&text).map_err(|e| WsError::io(e.to_string()))?;
        Ok(CommandTable { revision, ..table })
    }

    fn save_command_table(&mut self, caller: &Caller, action: &'static str, revision: &str, change: impl FnOnce(&mut CommandTable) -> WsResult<()>) -> WsResult<CommandTable> {
        let old = self.command_table()?;
        if revision != old.revision {
            return Err(WsError::sub(Code::DelegationStale, "GRANTS_CHANGED", "the commands of this workspace changed: look at them again"));
        }
        let mut new = CommandTable { revision: random_id("rev_"), ..old.clone() };
        change(&mut new)?;
        let now = self.now();
        self.acl_txn(caller, |tx| {
            tx.execute(
                "INSERT INTO macro_grants VALUES (1, ?1, ?2, ?3, ?4) ON CONFLICT(singleton) DO UPDATE SET revision = ?1, grants_json = ?2, updated_by = ?3, updated_at = ?4",
                params![new.revision, json!(new).to_string(), caller.principal, now],
            )
            .map_err(db_err)?;
            Ok(((), vec![AuditItem { action, target: json!({ "revision": new.revision }), before: Some(json!(old)), after: Some(json!(new)) }]))
        })?;
        Ok(new)
    }

    /// The custom commands of the workspace, `[{ name, line }]`.
    pub fn set_commands(&mut self, caller: &Caller, revision: &str, commands: &Value) -> WsResult<CommandTable> {
        self.require_macro_owner(caller)?;
        let commands = granted(json!(aiworkspace_core::commands::check_table(commands)?))?;
        self.save_command_table(caller, "macro.commands", revision, |t| {
            t.commands = commands;
            Ok(())
        })
    }

    /// The owner's approval: these commands with the lines they have now, run by `agent`.
    pub fn allow_commands(&mut self, caller: &Caller, revision: &str, agent: CommandAgent, commands: &Value) -> WsResult<CommandTable> {
        self.require_macro_owner(caller)?;
        let commands: Vec<Command> = serde_json::from_value(commands.clone()).map_err(|_| WsError::invalid_op("commands is a list of { name, line }"))?;
        self.save_command_table(caller, "macro.grant", revision, |t| {
            if let Some(c) = commands.iter().find(|c| t.command(&c.name) != **c) {
                return Err(WsError::sub(Code::DelegationStale, "GRANTS_CHANGED", format!("the command line of {} is another one now: look at it again", c.name)));
            }
            t.agent = Some(agent);
            t.allowed = commands;
            Ok(())
        })
    }

    /// The custom commands a template or a copied workspace brings. None of them is allowed, and what this workspace has
    /// or allowed stays as it is.
    pub(crate) fn bring_commands(&mut self, caller: &Caller, commands: &Value) -> WsResult<()> {
        let table = self.command_table()?;
        let mut new = granted(json!(aiworkspace_core::commands::check_table(commands)?))?;
        new.retain(|c| !table.commands.iter().chain(&table.allowed).any(|x| x.name == c.name));
        if new.is_empty() {
            return Ok(());
        }
        self.save_command_table(caller, "macro.commands", &table.revision, |t| {
            t.commands.extend(new);
            Ok(())
        })
        .map(|_| ())
    }

    /// Approvals and releases of the format before command names: they allow nothing here and are cleared.
    pub(crate) fn clear_old_command_grants(&self) -> WsResult<()> {
        let old = "json_type(body_json, '$.grants') IS NOT NULL";
        self.local
            .execute_batch(&format!(
                "BEGIN;
                 DELETE FROM macro_grants WHERE json_type(grants_json) = 'array';
                 DELETE FROM macro_schedules WHERE release_id IN (SELECT release_id FROM macro_releases WHERE {old});
                 UPDATE runs SET state = 'failed' WHERE state IN ({}, 'interrupted')
                     AND json_extract(params_json, '$.release_id') IN (SELECT release_id FROM macro_releases WHERE {old});
                 DELETE FROM macro_releases WHERE {old} AND NOT EXISTS (SELECT 1 FROM runs WHERE json_extract(params_json, '$.release_id') = macro_releases.release_id);
                 UPDATE macro_releases SET state = 'stopped' WHERE {old} AND state != 'stopped';
                 COMMIT;",
                active_states_sql()
            ))
            .map_err(db_err)
    }

    pub fn release_create(&mut self, caller: &Caller, wish_id: &str, body: &Value, trial: bool) -> WsResult<Value> {
        self.require_macro_owner(caller)?;
        let draft = self.macro_wish(wish_id)?;
        if body["payload"].as_object() != Some(&frozen_payload(&draft.payload)) {
            return Err(WsError::sub(Code::DelegationStale, "CONFIRMATION_STALE", "the draft changed during publication"));
        }
        self.command_table()?.commands_hold(&body["payload"]["program"]["manifest"])?;
        let digest = sha256_hex(canonical_json(body)?.as_bytes());
        if trial {
            let id = random_id("rl_");
            let now = self.now();
            self.local
                .execute(
                    "DELETE FROM macro_releases WHERE wish_id = ?1 AND state = 'trial' AND NOT EXISTS (SELECT 1 FROM runs WHERE json_extract(params_json, '$.release_id') = macro_releases.release_id)",
                    [wish_id],
                )
                .map_err(db_err)?;
            self.local
                .execute(
                    "INSERT INTO macro_releases (release_id, wish_id, version, state, digest, body_json, created_by, created_at) VALUES (?1, ?2, 0, 'trial', ?3, ?4, ?5, ?6)",
                    params![id, wish_id, digest, body.to_string(), caller.principal, now],
                )
                .map_err(db_err)?;
            return self.release(&id);
        }
        let latest = self.active_release(wish_id, Runner::Owner)?;
        if let Some(l) = latest.filter(|l| l["digest"] == json!(digest)) {
            return Ok(l);
        }
        let version: i64 = self.local.query_row("SELECT COALESCE(MAX(version), 0) + 1 FROM macro_releases WHERE wish_id = ?1", [wish_id], |r| r.get(0)).map_err(db_err)?;
        let (id, now, by) = (random_id("rl_"), self.now(), caller.principal.clone());
        let after = json!({ "release_id": id, "version": version, "digest": digest, "commands": body["payload"]["program"]["manifest"]["commands"], "limits": body["limits"] });
        self.acl_txn(caller, |tx| {
            tx.execute("UPDATE macro_releases SET state = 'superseded', ended_by = ?2, ended_at = ?3 WHERE wish_id = ?1 AND state = 'ready'", params![wish_id, by, now]).map_err(db_err)?;
            tx.execute(
                "INSERT INTO macro_releases (release_id, wish_id, version, state, digest, body_json, created_by, created_at) VALUES (?1, ?2, ?3, 'ready', ?4, ?5, ?6, ?7)",
                params![id, wish_id, version, digest, body.to_string(), by, now],
            )
            .map_err(db_err)?;
            tx.execute("UPDATE macro_schedules SET state = 'off', reason = ?2, updated_by = ?3, updated_at = ?4 WHERE wish_id = ?1 AND state = 'on'", params![wish_id, json!({ "code": "REPUBLISHED" }).to_string(), by, now]).map_err(db_err)?;
            Ok(((), vec![AuditItem { action: "macro.publish", target: json!({ "wish_id": wish_id }), before: None, after: Some(after) }]))
        })?;
        self.release(&id)
    }

    pub fn release_open(&mut self, caller: &Caller, release_id: &str) -> WsResult<Value> {
        self.require_macro_owner(caller)?;
        let release = self.release(release_id)?;
        let wish_id = release["wish_id"].as_str().unwrap_or("").to_string();
        self.macro_wish(&wish_id)?;
        self.command_table()?.commands_hold(&release["body"]["payload"]["program"]["manifest"])?;
        match release["state"].as_str() {
            Some(RELEASE_OPEN) => return Ok(release),
            Some(RELEASE_READY) => {}
            s => return Err(WsError::invalid_op(format!("the release is {}: publish the macro again", s.unwrap_or("?")))),
        }
        let (now, by) = (self.now(), caller.principal.clone());
        self.acl_txn(caller, |tx| {
            tx.execute("UPDATE macro_releases SET state = 'superseded', ended_by = ?2, ended_at = ?3 WHERE wish_id = ?1 AND state = 'open'", params![wish_id, by, now]).map_err(db_err)?;
            tx.execute("UPDATE macro_releases SET state = 'open', opened_by = ?2, opened_at = ?3 WHERE release_id = ?1", params![release_id, by, now]).map_err(db_err)?;
            Ok(((), vec![AuditItem { action: "macro.open", target: json!({ "wish_id": wish_id }), before: None, after: Some(json!({ "release_id": release_id, "version": release["version"] })) }]))
        })?;
        self.release(release_id)
    }

    pub fn release_stop(&mut self, caller: &Caller, wish_id: &str) -> WsResult<Vec<String>> {
        if self.require_macro_owner(caller).is_err() {
            self.require_on(caller, Some(wish_id), Cap::Manage)?;
        }
        let active: Vec<String> = self.releases(wish_id)?.iter().filter(|r| matches!(r["state"].as_str(), Some(RELEASE_READY | RELEASE_OPEN))).filter_map(|r| r["release_id"].as_str().map(str::to_string)).collect();
        if active.is_empty() {
            return Ok(active);
        }
        let (now, by) = (self.now(), caller.principal.clone());
        self.acl_txn(caller, |tx| {
            tx.execute("UPDATE macro_releases SET state = 'stopped', ended_by = ?2, ended_at = ?3 WHERE wish_id = ?1 AND state IN ('ready','open')", params![wish_id, by, now]).map_err(db_err)?;
            tx.execute("UPDATE macro_schedules SET state = 'off', reason = ?2, updated_by = ?3, updated_at = ?4 WHERE wish_id = ?1 AND state = 'on'", params![wish_id, json!({ "code": "STOPPED" }).to_string(), by, now]).map_err(db_err)?;
            Ok(((), vec![AuditItem { action: "macro.stop", target: json!({ "wish_id": wish_id }), before: Some(json!({ "releases": active })), after: None }]))
        })?;
        Ok(active)
    }

    pub fn run_release(&self, run: &Value) -> WsResult<Option<Value>> {
        match run["params"]["release_id"].as_str() {
            Some(id) => self.release(id).map(Some),
            None => Ok(None),
        }
    }

    pub fn run_payload(&self, run: &Value, live: &JsonMap) -> WsResult<JsonMap> {
        Ok(match self.run_release(run)? {
            Some(r) => released_payload(live, r["body"]["payload"].as_object().unwrap_or(&JsonMap::new())),
            None => live.clone(),
        })
    }

    pub fn release_holds(&self, run: &Value) -> WsResult<()> {
        let Some(release) = self.run_release(run)? else { return Ok(()) };
        let wish_id = release["wish_id"].as_str().unwrap_or("");
        let revoked = |d: String| WsError::sub(Code::RunRevoked, "RELEASE_REVOKED", d).with_data(json!({ "release_id": release["release_id"], "state": release["state"] }));
        self.macro_wish(wish_id).map_err(|e| if e.code == Code::NotFound { revoked("the macro was deleted".into()) } else { e })?;
        if !matches!(release["state"].as_str(), Some(RELEASE_TRIAL | RELEASE_READY | RELEASE_OPEN)) {
            return Err(revoked("the owner stopped this macro".into()));
        }
        let allowed = self.command_table()?.allowed;
        match run["detail"]["delegation"]["commands"].as_array().into_iter().flatten().filter_map(|c| c["name"].as_str()).find(|n| !allowed.iter().any(|a| a.name == *n)) {
            Some(name) => Err(WsError::sub(Code::RunRevoked, "GRANT_REVOKED", format!("the owner no longer allows {name} in this workspace"))),
            None => Ok(()),
        }
    }

    pub fn background_runs(&self, wish_id: &str) -> WsResult<Vec<Value>> {
        self.runs_where(&format!("json_extract(params_json, '$.wish_id') = ?1 AND json_extract(params_json, '$.release_id') IS NOT NULL AND state IN ({})", active_states_sql()), wish_id)
    }

    pub fn macro_wishes(&self, caller: &Caller) -> WsResult<Vec<EntityRow>> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let mut st = self.doc.prepare_cached("SELECT entity_id FROM entities WHERE type_id = ?1 ORDER BY created_seq, entity_id").map_err(db_err)?;
        let ids: Vec<String> = st.query_map([TYPE_WISH], |r| r.get(0)).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        drop(st);
        let mut out = Vec::new();
        for id in ids {
            let Some(e) = ctx.entity(&id)?.filter(|e| e.alive()) else { continue };
            if self.is_background_macro(&id)? && access.can_read(&ctx, &e)? {
                out.push(e);
            }
        }
        Ok(out)
    }

    pub fn macro_record(&self, caller: &Caller, manifest: &Value, spec: &Value, record_id: &str) -> WsResult<Value> {
        let input = &manifest["inputs"][spec["input"].as_str().unwrap_or("")];
        let table = input["entity_id"].as_str().unwrap_or("");
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        aiworkspace_core::read::readable_entity(&ctx, &access, table)?;
        let rec = ctx.record(table, record_id)?.filter(|r| r.alive()).ok_or_else(|| WsError::not_found(format!("record {record_id} not found")))?;
        let live = live_fields(&ctx, table)?;
        let shown: Vec<&str> = spec["show"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let (mut values, mut all) = (Vec::new(), JsonMap::new());
        for f in input["fields"].as_array().into_iter().flatten() {
            let name = f["name"].as_str().unwrap_or("");
            let Some(def) = live.iter().find(|x| Some(x.field_id.as_str()) == f["field_id"].as_str()) else { continue };
            let v = rec.values.get(&def.field_id).map(|v| super::profile::plain_value(&def.def, v)).unwrap_or(Value::Null);
            all.insert(name.to_string(), v.clone());
            if shown.contains(&name) || shown.is_empty() && values.len() < 12 {
                values.push(json!({ "name": name, "value": v }));
            }
        }
        values.sort_by_key(|v| shown.iter().position(|s| Some(*s) == v["name"].as_str()).unwrap_or(usize::MAX));
        let digest = sha256_hex(canonical_json(&json!({ "table": table, "record": record_id, "values": all }))?.as_bytes());
        Ok(json!({ "record_id": record_id, "table_id": table, "show": values, "fields": all, "digest": digest }))
    }

    pub fn exclusive_run(&self, key: &str) -> WsResult<Option<Value>> {
        Ok(self.runs_where(&format!("json_extract(params_json, '$.exclusive') = ?1 AND state IN ({},'interrupted')", active_states_sql()), key)?.into_iter().next())
    }

    fn runs_where(&self, clause: &str, arg: &str) -> WsResult<Vec<Value>> {
        let mut st = self.local.prepare_cached(&format!("SELECT run_id FROM runs WHERE {clause} ORDER BY created_at, run_id")).map_err(db_err)?;
        let ids: Vec<String> = st.query_map([arg], |r| r.get(0)).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        drop(st);
        ids.iter().map(|id| self.wish_row(id)).collect()
    }

    pub fn delegated_runs(&self) -> WsResult<Vec<Value>> {
        self.runs_where(&format!("json_extract(params_json, '$.release_id') IS NOT NULL AND ?1 = '' AND state IN ({},'interrupted')", active_states_sql()), "")
    }

    pub fn schedule(&self, wish_id: &str) -> WsResult<Option<Value>> {
        self.local
            .query_row("SELECT wish_id, release_id, every_secs, params_json, state, reason, last_window, last_run_id, updated_by, updated_at FROM macro_schedules WHERE wish_id = ?1", [wish_id], schedule_of)
            .optional()
            .map_err(db_err)
    }

    pub fn schedule_set(&mut self, caller: &Caller, wish_id: &str, on: Option<(u64, &Value)>) -> WsResult<Value> {
        self.require_macro_owner(caller)?;
        let (now, by) = (self.now(), caller.principal.clone());
        let before = self.schedule(wish_id)?;
        let release = match on {
            Some((every, params)) => {
                if !(MIN_SCHEDULE_SECS..=MAX_SCHEDULE_SECS).contains(&every) {
                    return Err(WsError::invalid_op(format!("every_secs is {MIN_SCHEDULE_SECS} to {MAX_SCHEDULE_SECS}")));
                }
                let r = self.active_release(wish_id, Runner::Owner)?.ok_or_else(|| WsError::sub(Code::InvalidOperation, "NOT_PUBLISHED", "publish the macro before scheduling it"))?;
                self.command_table()?.commands_hold(&r["body"]["payload"]["program"]["manifest"])?;
                if params["release_id"] != r["release_id"] || r["body"]["payload"]["program"]["manifest"]["confirm"] == json!(true) {
                    return Err(WsError::sub(Code::InvalidOperation, "NEEDS_PERSON", "a macro that asks a person to confirm each run cannot be scheduled"));
                }
                Some(r)
            }
            None => None,
        };
        self.acl_txn(caller, |tx| {
            match (on, &release) {
                (Some((every, params)), Some(r)) => tx.execute(
                    "INSERT INTO macro_schedules (wish_id, release_id, every_secs, params_json, state, updated_by, updated_at) VALUES (?1, ?2, ?3, ?4, 'on', ?5, ?6) \
                     ON CONFLICT(wish_id) DO UPDATE SET release_id = ?2, every_secs = ?3, params_json = ?4, state = 'on', reason = NULL, updated_by = ?5, updated_at = ?6",
                    params![wish_id, r["release_id"].as_str(), every as i64, params.to_string(), by, now],
                ),
                _ => tx.execute("UPDATE macro_schedules SET state = 'off', reason = NULL, updated_by = ?2, updated_at = ?3 WHERE wish_id = ?1", params![wish_id, by, now]),
            }
            .map_err(db_err)?;
            Ok(((), vec![AuditItem { action: "macro.schedule", target: json!({ "wish_id": wish_id }), before, after: Some(json!({ "every_secs": on.map(|o| o.0) })) }]))
        })?;
        Ok(self.schedule(wish_id)?.unwrap_or(Value::Null))
    }

    pub fn schedules_due(&self) -> WsResult<Vec<(Value, i64)>> {
        let mut st = self
            .local
            .prepare_cached("SELECT wish_id, release_id, every_secs, params_json, state, reason, last_window, last_run_id, updated_by, updated_at FROM macro_schedules WHERE state = 'on' ORDER BY wish_id")
            .map_err(db_err)?;
        let all: Vec<Value> = st.query_map([], schedule_of).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        let secs = (self.clock)() / 1000;
        Ok(all
            .into_iter()
            .filter_map(|s| {
                let window = secs / s["every_secs"].as_i64().unwrap_or(1).max(1);
                (s["last_window"].as_i64() != Some(window)).then_some((s, window))
            })
            .collect())
    }

    pub fn schedule_note(&mut self, wish_id: &str, window: i64, run_id: Option<&str>, reason: &Value, off: bool) -> WsResult<()> {
        self.local
            .execute(
                "UPDATE macro_schedules SET last_window = ?2, last_run_id = COALESCE(?3, last_run_id), reason = ?4, state = CASE WHEN ?5 THEN 'off' ELSE state END WHERE wish_id = ?1",
                params![wish_id, window, run_id, (!reason.is_null()).then(|| reason.to_string()), off],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn run_steps(&self, run_id: &str) -> WsResult<Vec<Value>> {
        let mut st = self.local.prepare_cached(&format!("SELECT {STEP_COLUMNS} FROM run_steps WHERE run_id = ?1 ORDER BY seq")).map_err(db_err)?;
        let out = st.query_map([run_id], step_of).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        Ok(out)
    }

    pub fn run_step(&self, run_id: &str, key: &str) -> WsResult<Option<Value>> {
        self.local.query_row(&format!("SELECT {STEP_COLUMNS} FROM run_steps WHERE run_id = ?1 AND step_key = ?2"), params![run_id, key], step_of).optional().map_err(db_err)
    }

    pub fn step_result(&self, step: &Value) -> WsResult<Value> {
        match step["result"]["file"].as_str() {
            Some(f) => {
                let path = self.dir.join("runs").join(step["run_id"].as_str().unwrap_or("")).join("steps").join(f);
                let text = std::fs::read_to_string(&path).map_err(|e| WsError::io(format!("the result of step {}: {e}", step["seq"])))?;
                serde_json::from_str(&text).map_err(|e| WsError::io(e.to_string()))
            }
            None => Ok(step["result"].clone()),
        }
    }

    pub fn step_begin(&mut self, run_id: &str, s: &StepRequest) -> WsResult<Value> {
        if let Some(step) = self.run_step(run_id, s.key)? {
            if matches!(step["state"].as_str(), Some("done" | "unknown")) {
                self.local.execute("UPDATE run_steps SET attempt = ?3 WHERE run_id = ?1 AND step_key = ?2", params![run_id, s.key, s.attempt as i64]).map_err(db_err)?;
            }
            return match step["state"].as_str() {
                Some("done") => Ok(json!({ "ok": true, "state": "done", "seq": step["seq"], "result": self.step_result(&step)? })),
                Some("unknown") => Ok(json!({ "ok": true, "state": "unknown", "seq": step["seq"], "result": step["result"] })),
                _ if step["device"]["store_id"] != s.device["store_id"] || step["device"]["runtime_id"] != s.device["runtime_id"] || step["device"]["source_store_id"] != s.device["source_store_id"] => {
                    self.step_end(run_id, s.key, "unknown", &json!({ "error": { "code": "OUTCOME_UNKNOWN", "detail": "the device's operation ledger is another one than when this step was dispatched" } }))?;
                    Ok(json!({ "ok": true, "state": "unknown", "seq": step["seq"] }))
                }
                _ => {
                    self.local.execute("UPDATE run_steps SET attempt = ?3 WHERE run_id = ?1 AND step_key = ?2", params![run_id, s.key, s.attempt as i64]).map_err(db_err)?;
                    Ok(json!({ "ok": true, "state": "repeat", "seq": step["seq"], "op_id": step["op_id"], "request": step["request"] }))
                }
            };
        }
        let count = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> WsResult<i64> { self.local.query_row(sql, p, |r| r.get(0)).map_err(db_err) };
        let left = count("SELECT count(*) FROM run_steps WHERE run_id = ?1 AND attempt < ?2", &[&run_id, &(s.attempt as i64)])?;
        if left > 0 {
            return Err(WsError::sub(Code::InvalidOperation, "REPLAY_DIVERGED", format!("{left} steps an earlier attempt already dispatched were not asked for again: the data or the macro's decisions changed; check what was done and start a new run"))
                .with_data(json!({ "steps": left })));
        }
        if count("SELECT count(*) FROM run_steps WHERE run_id = ?1", &[&run_id])? as u64 >= MAX_CALLS {
            return Err(WsError::sub(Code::LimitExceeded, "COMMAND_CALLS_EXCEEDED", format!("a run makes at most {MAX_CALLS} calls")));
        }
        let seq = count("SELECT COALESCE(MAX(seq), 0) + 1 FROM run_steps WHERE run_id = ?1", &[&run_id])?;
        let op_id = format!("{run_id}.{seq}.{}", &sha256_hex(s.key.as_bytes())[..16]);
        self.local
            .execute(
                &format!("INSERT INTO run_steps ({STEP_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'started', NULL, ?11, NULL)"),
                params![run_id, s.key, seq, s.attempt as i64, "command", s.target, s.action, op_id, s.device.to_string(), s.request.to_string(), self.now()],
            )
            .map_err(db_err)?;
        Ok(json!({ "ok": true, "state": "new", "seq": seq, "op_id": op_id, "request": s.request }))
    }

    pub fn copy_progress(&mut self, run_id: &str, key: &str, size: u64, offset: u64) -> WsResult<()> {
        let progress = json!({"size":size,"bytes_copied":offset});
        let changed = self.local.execute(
            "UPDATE run_steps SET result_json = ?3 WHERE run_id = ?1 AND step_key = ?2 AND action = ?4 AND state = 'started'",
            params![run_id, key, progress.to_string(), FILE_COPY],
        ).map_err(db_err)?;
        if changed == 0 {
            return Err(WsError::invalid_op("copy step is no longer active"));
        }
        Ok(())
    }

    /// What a command has printed so far, while its step is at work: the end of each stream, for whoever follows the run.
    /// The step's own result replaces it.
    pub fn output_progress(&mut self, run_id: &str, key: &str, stdout: &str, stderr: &str) -> WsResult<()> {
        let progress = json!({"result":{"stdout":stdout,"stderr":stderr}});
        let changed = self.local.execute(
            "UPDATE run_steps SET result_json = ?3 WHERE run_id = ?1 AND step_key = ?2 AND action <> ?4 AND state = 'started'",
            params![run_id, key, progress.to_string(), FILE_COPY],
        ).map_err(db_err)?;
        if changed == 0 {
            return Err(WsError::invalid_op("command step is no longer active"));
        }
        Ok(())
    }

    pub fn step_end(&mut self, run_id: &str, key: &str, state: &str, result: &Value) -> WsResult<Value> {
        let step = self.run_step(run_id, key)?.ok_or_else(|| WsError::not_found("the step was not started"))?;
        if step["state"] == json!("done") {
            return self.step_result(&step);
        }
        let text = result.to_string();
        let kept = if text.len() > INLINE_RESULT_BYTES {
            let dir = self.dir.join("runs").join(run_id).join("steps");
            std::fs::create_dir_all(&dir).map_err(|e| WsError::io(e.to_string()))?;
            let name = format!("{}.json", step["seq"]);
            std::fs::write(dir.join(&name), &text).map_err(|e| WsError::io(e.to_string()))?;
            json!({ "file": name, "exit_code": result["exit_code"], "duration_ms": result["duration_ms"], "truncated": result["truncated"], "error": result["error"] })
        } else {
            result.clone()
        };
        self.local
            .execute("UPDATE run_steps SET state = ?3, result_json = ?4, ended_at = ?5 WHERE run_id = ?1 AND step_key = ?2", params![run_id, key, state, kept.to_string(), self.now()])
            .map_err(db_err)?;
        Ok(result.clone())
    }

    pub fn steps_unsettled(&self, run_id: &str) -> WsResult<Vec<Value>> {
        Ok(self.run_steps(run_id)?.into_iter().filter(|s| s["state"] == json!("started")).collect())
    }
}
