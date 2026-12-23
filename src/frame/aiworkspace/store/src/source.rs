//! Sources and publication by path (内核架构改进 D12, D24, D26; M4).
//!
//! A data entity with a `source` attribute is read-only for Blocks and people: its content is written only by
//! a *refresh* — a run (`source.refresh@1`) whose candidate is validated and then committed with origin `source`,
//! one Source at a time (each refresh is its own atomic Commit). Publishing an entity (an inner-path publication,
//! 权限需求 R26) gives the publication's own subject (`@pub:<entity_id>`) `read` on it and registers a name; readers
//! come through the publication routes only, never into the Workspace. The link is the URL projection of the
//! reference object (D21), and another Workspace inserts it as a `source{kind: workspace}`. Referrers register
//! themselves (a weak record: it never blocks an unpublish; the consumer then reads `unavailable`).

mod contacts;

use crate::docdb::db_err;
use crate::acl::{AuditItem, PUB_PREFIX};
use crate::workspace::{random_id, Caller, CommitOpts, Workspace};
use aiworkspace_core::access::Cap;
use aiworkspace_core::canonical::{canonical_json, sha256_hex};
use aiworkspace_core::id::check_idempotency_key;
use aiworkspace_core::materialize::{content_object, ObjectSource};
use aiworkspace_core::model::*;
use aiworkspace_core::read::readable_entity;
use aiworkspace_core::types::{has_source, record_nested};
use aiworkspace_core::value::{format_utc_ms, FieldDef};
use aiworkspace_core::{Code, WsError, WsResult};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const SOURCE_PROGRAM: &str = "source.refresh@1";
pub const PUB_FORMAT: &str = "buckyos.ai-workspace/pub/1.0";
/// Types that can carry a Source and be published.
pub const SOURCED_TYPES: &[&str] = &[TYPE_TABLE, TYPE_RICHTEXT, TYPE_RECORD, TYPE_ASSET, TYPE_DIR];
const RECORDS_PER_OP: usize = 1000;
/// Referrer records one publication keeps (V3).
const MAX_REFERRERS: i64 = 256;

/// What a fetch produced for one entity.
#[derive(Debug, Clone)]
pub enum Fetched {
    /// `fields`: FieldDef values; `records`: `{ record_id, values }`.
    Table { fields: Vec<Value>, records: Vec<Value> },
    RichText { doc: Value },
    Asset { bytes: Vec<u8>, file_name: Option<String> },
}

/// A name in a published link: lower-case ASCII letters, digits and dashes.
/// First path segments a Workspace title may not take on its own host (see `workspace_slug`).
pub const RESERVED_WORKSPACE_SLUGS: &[&str] = &["home", "kapi", "api", "s3", "bucket", "ndm", "nfs", "assets", "aiworkspace", "messagehub"];

pub fn pub_name(s: &str) -> String {
    let ascii: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    ascii.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(64).collect()
}

/// The subject of the publication of `entity_id`.
pub fn publication_subject(entity_id: &str) -> String {
    format!("{PUB_PREFIX}{entity_id}")
}

impl Workspace {
    // ---- publishing (D26, T4-4)

    /// `ws.publish { entity_id, name? }` (`manage` on the entity): the publication's subject may read the entity; the
    /// name (default: the entity's own, slugified) becomes the last segment of the link. Publishing again under another
    /// name keeps the old name as an alias, so old links keep resolving. It does not open the Workspace to anyone.
    pub fn publish_entity(&mut self, caller: &Caller, entity_id: &str, name: Option<&str>) -> WsResult<Value> {
        self.require_on(caller, Some(entity_id), Cap::Manage)?;
        let now = self.now();
        let e = {
            let ctx = self.ctx(&now);
            ctx.entity(entity_id)?.filter(|e| e.alive()).ok_or_else(|| WsError::not_found(format!("entity {entity_id} not found")))?
        };
        if !SOURCED_TYPES.contains(&e.type_id.as_str()) {
            return Err(WsError::invalid_op(format!("{} cannot be published (data only)", e.type_id)));
        }
        let name = match name {
            Some(n) => pub_name(n),
            None => pub_name(e.name.as_deref().or(e.payload.get("title").and_then(Value::as_str)).unwrap_or(entity_id)),
        };
        let name = if name.is_empty() { pub_name(entity_id) } else { name };
        if name.is_empty() {
            return Err(WsError::invalid_op("the publication needs a name"));
        }
        let taken: Option<String> = self.local.query_row("SELECT entity_id FROM publications WHERE name = ?1", [&name], |r| r.get(0)).optional().map_err(db_err)?;
        if taken.as_deref().is_some_and(|t| t != entity_id) {
            return Err(WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", format!("{name} already names another publication")));
        }
        let subject = publication_subject(entity_id);
        self.acl_txn(caller, |tx| {
            tx.execute(
                "INSERT OR REPLACE INTO acl_entries (subject, scope_entity_id, allow, deny, updated_by, updated_at) VALUES (?1, ?2, ?3, \
                 COALESCE((SELECT deny FROM acl_entries WHERE subject = ?1 AND scope_entity_id = ?2), 0), ?4, ?5)",
                params![subject, entity_id, Cap::Read as u16, caller.principal, now],
            )
            .map_err(db_err)?;
            tx.execute("UPDATE publications SET current = 0 WHERE entity_id = ?1", [entity_id]).map_err(db_err)?;
            tx.execute("INSERT OR REPLACE INTO publications (name, entity_id, created_at, created_by, current) VALUES (?1, ?2, ?3, ?4, 1)", params![name, entity_id, now, caller.principal])
                .map_err(db_err)?;
            Ok(((), vec![AuditItem { action: "publish", target: json!({ "entity_id": entity_id, "subject": subject }), before: None, after: Some(json!({ "name": name })) }]))
        })?;
        Ok(self.publication_json(&name, entity_id, &now, &caller.principal)?)
    }

    /// `ws.unpublish { entity_id }` (`manage` on the entity): every name of the entity goes, and so does the
    /// publication's entry; referrers keep their records and read `unavailable` from now on.
    pub fn unpublish(&mut self, caller: &Caller, entity_id: &str) -> WsResult<Value> {
        let names: Vec<String> = {
            let mut st = self.local.prepare("SELECT name FROM publications WHERE entity_id = ?1").map_err(db_err)?;
            let rows = st.query_map([entity_id], |r| r.get(0)).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
            rows
        };
        if names.is_empty() {
            self.require_ws_any(caller)?;
            return Ok(json!({ "ok": true, "entity_id": entity_id, "removed": 0 }));
        }
        // a deleted entity's publication can still be taken down by a Workspace manager
        let now = self.now();
        let live = self.ctx(&now).entity(entity_id)?.is_some_and(|e| e.alive());
        self.require_on(caller, live.then_some(entity_id), Cap::Manage)?;
        let subject = publication_subject(entity_id);
        let (n, _) = self.acl_txn(caller, |tx| {
            let n = tx.execute("DELETE FROM publications WHERE entity_id = ?1", [entity_id]).map_err(db_err)?;
            tx.execute("DELETE FROM acl_entries WHERE subject = ?1", [&subject]).map_err(db_err)?;
            tx.execute("DELETE FROM publication_versions WHERE entity_id = ?1", [entity_id]).map_err(db_err)?;
            tx.execute("DELETE FROM publication_reads WHERE entity_id = ?1", [entity_id]).map_err(db_err)?;
            Ok((n, vec![AuditItem { action: "unpublish", target: json!({ "entity_id": entity_id, "subject": subject }), before: Some(json!({ "names": names })), after: None }]))
        })?;
        Ok(json!({ "ok": true, "entity_id": entity_id, "removed": n }))
    }

    fn publication_json(&self, name: &str, entity_id: &str, at: &str, by: &str) -> WsResult<Value> {
        let referrers: i64 = self.local.query_row("SELECT COUNT(*) FROM referrers WHERE entity_id = ?1", [entity_id], |r| r.get(0)).map_err(db_err)?;
        let (reads, last): (i64, Option<String>) = self
            .local
            .query_row("SELECT reads, last_read_at FROM publication_reads WHERE entity_id = ?1", [entity_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db_err)?
            .unwrap_or((0, None));
        Ok(json!({ "ok": true, "entity_id": entity_id, "name": name, "path": format!("/{}/{}", self.workspace_slug(), name), "kind": "inner_path",
                   "subject": publication_subject(entity_id),
                   "reference": { "workspace_id": self.workspace_id, "entity_id": entity_id, "mode": "live" },
                   "published_at": at, "published_by": by, "referrers": referrers, "reads": reads, "last_read_at": last }))
    }

    /// The workspace's own segment of a link (D21): its title, slugified; the id is in the host. Empty, or one of
    /// the first segments the Zone gateway routes elsewhere on every host (`/home/*` → HomeStation, `/kapi/*`,
    /// `/s3/*`, `/bucket/*`, `/ndm/*`, `/nfs/*`) or the Desktop build's own directories, becomes `workspace`.
    pub fn workspace_slug(&self) -> String {
        let s = pub_name(&self.title());
        if s.is_empty() || RESERVED_WORKSPACE_SLUGS.contains(&s.as_str()) { "workspace".into() } else { s }
    }

    /// `ws.list_publications` (any read): names, entities and how many referrers registered.
    pub fn list_publications(&self, caller: &Caller) -> WsResult<Value> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let mut st = self.local.prepare_cached("SELECT name, entity_id, created_at, created_by, current FROM publications ORDER BY created_at").map_err(db_err)?;
        let rows: Vec<(String, String, String, String, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        drop(st);
        let ctx = self.ctx(&now);
        let mut out = Vec::new();
        for (name, entity_id, at, by, current) in rows {
            if !ctx.entity(&entity_id)?.is_some_and(|e| access.can_read(&ctx, &e).unwrap_or(false)) {
                continue;
            }
            let mut v = self.publication_json(&name, &entity_id, &at, &by)?;
            v.as_object_mut().unwrap().remove("ok");
            v["current"] = json!(current == 1);
            out.push(v);
        }
        Ok(json!({ "ok": true, "publications": out }))
    }

    /// The entity a link's last segment names: a current name, an alias, or the entity id of a published entity.
    pub fn publication(&self, name_or_id: &str) -> WsResult<Option<(String, String)>> {
        let by_name: Option<(String, String)> = self.local.query_row("SELECT name, entity_id FROM publications WHERE name = ?1", [name_or_id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?;
        if by_name.is_some() {
            return Ok(by_name);
        }
        self.local.query_row("SELECT name, entity_id FROM publications WHERE entity_id = ?1 AND current = 1", [name_or_id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)
    }

    /// The published content of a name (no session: the publication's own subject reads it). `fixed` also names the
    /// entity's content object (D03 `{ content_root }`), the version a consumer can pin.
    pub fn public_content(&self, name_or_id: &str, fixed: bool, with_bytes: bool) -> WsResult<Value> {
        let (name, entity_id) = self.publication(name_or_id)?.ok_or_else(|| WsError::not_found("no such publication"))?;
        let reader = Caller::publication_reader(&entity_id);
        let access = self.require_ws_any(&reader).map_err(|_| WsError::not_found("no such publication"))?;
        // an inner-path publication's reads are counted here (权限需求 R26): what MyContent will be told
        self.local
            .execute(
                "INSERT INTO publication_reads (entity_id, reads, last_read_at) VALUES (?1, 1, ?2) \
                 ON CONFLICT (entity_id) DO UPDATE SET reads = reads + 1, last_read_at = excluded.last_read_at",
                params![entity_id, self.now()],
            )
            .map_err(db_err)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let e = readable_entity(&ctx, &access, &entity_id)?;
        if !e.alive() {
            return Err(WsError::not_found("no such publication"));
        }
        let content = match e.type_id.as_str() {
            TYPE_TABLE => {
                let fields: Vec<Value> = ctx.fields(&entity_id)?.into_iter().filter(|f| f.alive()).map(|f| f.def.to_value()).collect();
                let mut records = Vec::new();
                ctx.scan_records(&entity_id, &mut |r| {
                    if r.alive() {
                        records.push(json!({ "record_id": r.record_id, "values": r.values }));
                    }
                    Ok(true)
                })?;
                json!({ "fields": fields, "records": records })
            }
            TYPE_RICHTEXT => {
                let rt = ctx.richtext(&entity_id)?.ok_or_else(|| WsError::io("rich text state missing"))?;
                json!({ "doc": rt.meta.ast })
            }
            TYPE_RECORD => record_nested(&e.payload),
            TYPE_ASSET => {
                let mut c = Value::Object(e.payload.clone());
                if with_bytes {
                    use base64::Engine;
                    let bytes = self.objects.get_file(e.payload.get("object_id").and_then(Value::as_str).unwrap_or(""))?;
                    c["bytes"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
                }
                c
            }
            _ => Value::Object(e.payload.clone()),
        };
        let mut v = json!({ "format": PUB_FORMAT, "workspace_id": self.workspace_id, "entity_id": entity_id, "name": name, "title": e.payload.get("title").cloned().unwrap_or_else(|| json!(e.name)),
                            "type_id": e.type_id, "content_rev": e.content_rev, "head_seq": self.head_seq, "epoch": self.epoch,
                            "reference": { "workspace_id": self.workspace_id, "entity_id": entity_id, "mode": "live" }, "content": content });
        if fixed {
            let mut sink = crate::objects::StoreSink::new(&self.objects);
            let root = content_object(&ctx, &e, &mut sink)?;
            // a consumer pins this version: the owner's `exports` bucket keeps it a week past its last fixed read
            let mut members = std::collections::BTreeMap::new();
            self.objects.entity_members(&root, &e.type_id, &mut members)?;
            self.objects.retain(&self.bucket(crate::objects::EXPORTS)?, &format!("{}/fixed/{root}", self.workspace_id), &members)?;
            // the versions this publication handed out are the only fixed versions it serves (S1)
            self.local.execute("INSERT OR IGNORE INTO publication_versions (content_root, entity_id, created_at) VALUES (?1, ?2, ?3)", params![root, entity_id, self.now()]).map_err(db_err)?;
            v["content_root"] = json!(root);
            v["reference"] = json!({ "workspace_id": self.workspace_id, "entity_id": entity_id, "mode": "fixed", "version": { "content_root": root } });
        }
        Ok(v)
    }

    /// The content a consumer pinned (`version.content_root`) of the publication `name_or_id`, read back from the named
    /// store: only a version this publication handed out while it is published (S1, R26), and valid as long as it is
    /// there (its `exports` binding keeps it seven days after the last fixed read). Anything else is not found.
    pub fn public_fixed_content(&self, name_or_id: &str, content_root: &str) -> WsResult<Value> {
        let (_, entity_id) = self.publication(name_or_id)?.ok_or_else(|| WsError::not_found("no such publication"))?;
        let ours: bool = self
            .local
            .query_row("SELECT 1 FROM publication_versions WHERE content_root = ?1 AND entity_id = ?2", params![content_root, entity_id], |_| Ok(true))
            .optional()
            .map_err(db_err)?
            .unwrap_or(false);
        if !ours || self.require_ws_any(&Caller::publication_reader(&entity_id)).is_err() {
            return Err(WsError::not_found("no such publication version"));
        }
        if !self.objects.has_object(content_root) {
            return Err(WsError::new(Code::VersionNotRetained, "that fixed version is no longer retained"));
        }
        let obj = aiworkspace_core::canonical::parse_strict(&self.objects.get_object(content_root)?)?;
        let mut content = obj["content"].clone();
        if obj["ws_type"] == json!(TYPE_TABLE) {
            if let Some(file) = content.get("records").and_then(|r| r.get("file")).and_then(Value::as_str) {
                let bytes = self.objects.get_file(file)?;
                let lines: Vec<Value> = bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).map_err(|e| WsError::io(e.to_string()))).collect::<WsResult<_>>()?;
                content["records"] = Value::Array(lines);
            }
        }
        Ok(json!({ "format": PUB_FORMAT, "workspace_id": self.workspace_id, "type_id": obj["ws_type"], "content_root": content_root, "content": content }))
    }

    // ---- referrers (D26, T4-6)

    /// A consumer registered that it reads `entity_id` (same service: at insert; other Zones: over HTTP). Weak.
    /// Unauthenticated over HTTP (V3): a record is small, names a Workspace id, and a publication keeps at most
    /// `MAX_REFERRERS` of them (the oldest go) — a weak, bounded hint, never a grant.
    pub fn register_referrer(&self, entity_id: &str, referrer: &Value) -> WsResult<()> {
        let text = referrer.to_string();
        if text.len() > 2048 || !referrer["workspace_id"].as_str().is_some_and(aiworkspace_core::id::is_workspace_id) {
            return Err(WsError::invalid_op("a referrer names its workspace_id (ws_…) in under 2 KiB"));
        }
        let key = sha256_hex(canonical_json(referrer)?.as_bytes())[..32].to_string();
        self.local
            .execute(
                "DELETE FROM referrers WHERE entity_id = ?1 AND referrer_key IN (SELECT referrer_key FROM referrers WHERE entity_id = ?1 ORDER BY registered_at DESC LIMIT -1 OFFSET ?2)",
                params![entity_id, MAX_REFERRERS - 1],
            )
            .map_err(db_err)?;
        self.local
            .execute("INSERT OR REPLACE INTO referrers (entity_id, referrer_key, referrer_json, registered_at) VALUES (?1, ?2, ?3, ?4)", params![entity_id, key, referrer.to_string(), self.now()])
            .map_err(db_err)?;
        Ok(())
    }

    /// `ws.list_referrers { entity_id }` (read on the entity): who registered as reading it.
    pub fn list_referrers(&self, caller: &Caller, entity_id: &str) -> WsResult<Value> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        readable_entity(&self.ctx(&now), &access, entity_id)?;
        let mut st = self.local.prepare_cached("SELECT referrer_json, registered_at FROM referrers WHERE entity_id = ?1 ORDER BY registered_at").map_err(db_err)?;
        let rows: Vec<Value> = st
            .query_map([entity_id], |r| {
                let (j, at): (String, String) = (r.get(0)?, r.get(1)?);
                Ok(json!({ "referrer": serde_json::from_str::<Value>(&j).unwrap_or(Value::Null), "registered_at": at }))
            })
            .map_err(db_err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(db_err)?;
        Ok(json!({ "ok": true, "entity_id": entity_id, "referrers": rows }))
    }

    // ---- refresh runs (D12, D24, T4-1)

    /// The entity and its Source, when it has one.
    pub fn source_of(&self, entity_id: &str) -> WsResult<(EntityRow, Value)> {
        let now = self.now();
        let e = self.ctx(&now).entity(entity_id)?.filter(|e| e.alive()).ok_or_else(|| WsError::not_found(format!("entity {entity_id} not found")))?;
        if !has_source(&e) {
            return Err(WsError::invalid_op(format!("{entity_id} has no Source")));
        }
        let s = e.payload["source"].clone();
        Ok((e, s))
    }

    /// `proc.start { program: source.refresh@1, params: { entity_id } }`: a refresh run, `run` (or an editing right) on
    /// the entity — triggering a sync is not the owner's alone (B4-1, §6 Q13).
    pub fn source_refresh_start(&mut self, caller: &Caller, entity_id: &str, idem_key: &str) -> WsResult<Value> {
        check_idempotency_key(idem_key)?;
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let e = ctx.entity(entity_id)?.filter(|e| e.alive()).ok_or_else(|| WsError::not_found("source not found"))?;
        if !access.entity_caps(&ctx, &e)?.may_run() {
            return Err(WsError::denied("refreshing a Source needs run on its entity"));
        }
        let binding = self.contact_binding(&e)?;
        let source = binding.as_ref().map(|b| &b.source).or_else(|| e.payload.get("source")).ok_or_else(|| WsError::invalid_op("the entity has no Source"))?;
        if source["kind"] == "session" {
            return Err(WsError::invalid_op("a session feed is written by its session, not fetched"));
        }
        let mut params = json!({ "entity_id": entity_id, "source": source, "epoch": self.epoch, "source_rev": e.key_rev("source"), "life_rev": e.life_rev });
        if contacts::is_contacts(source) {
            let b = binding.ok_or_else(|| WsError::sub(Code::PermissionDenied, "CONTACTS_BINDING_REQUIRED", "the owner must bind this contacts table"))?;
            params["binding"] = json!(b.generation);
        }
        let mut existing = self.source_idempotent_run(&caller.principal, idem_key)?;
        if let Some(id) = &existing {
            let earlier = self.run_json(id)?;
            if earlier["program"] != SOURCE_PROGRAM || earlier["params"]["entity_id"] != entity_id {
                return Err(WsError::new(Code::IdempotencyMismatch, "the key named a different run"));
            }
        } else if let Some(generation) = params["binding"].as_str() {
            existing = self.local.query_row(
                "SELECT run_id FROM runs WHERE program = ?1 AND state IN ('queued','running','interrupted') AND json_extract(params_json, '$.binding') = ?2 LIMIT 1",
                params![SOURCE_PROGRAM, generation], |r| r.get(0)).optional().map_err(db_err)?;
        }
        if let Some(id) = existing {
            if params.get("binding").is_some() {
                local_set(&self.local, &source_alias_key(&caller.principal, idem_key), &id)?;
            }
            let mut run = self.run_json(&id)?;
            run["ok"] = json!(true);
            run["replayed"] = json!(true);
            return Ok(run);
        }
        let id = Self::insert_source_run(&self.local, &caller.principal, idem_key, &params, &now)?;
        let mut run = self.run_json(&id)?;
        run["ok"] = json!(true);
        Ok(run)
    }

    fn source_idempotent_run(&self, principal: &str, idem: &str) -> WsResult<Option<String>> {
        let direct = self.local.query_row("SELECT run_id FROM runs WHERE principal = ?1 AND idem_key = ?2", params![principal, idem], |r| r.get(0)).optional().map_err(db_err)?;
        match direct {
            Some(id) => Ok(Some(id)),
            None => local_get(&self.local, &source_alias_key(principal, idem)),
        }
    }

    fn insert_source_run(db: &rusqlite::Connection, principal: &str, idem: &str, params: &Value, now: &str) -> WsResult<String> {
        let id = random_id("run_");
        db.execute("INSERT INTO runs (run_id, program, principal, idem_key, state, params_json, created_at, updated_at) VALUES (?1,?2,?3,?4,'queued',?5,?6,?6)",
            params![id, SOURCE_PROGRAM, principal, idem, params.to_string(), now]).map_err(db_err)?;
        local_set(db, &format!("source.latest/{}", params["entity_id"].as_str().unwrap_or("")), &id)?;
        Ok(id)
    }

    pub fn source_run(&self, run_id: &str) -> WsResult<Value> {
        self.run_json(run_id)
    }

    /// `proc.get` of a refresh run: one's own, or any with `run` on the Workspace.
    pub fn source_run_get(&self, caller: &Caller, run_id: &str) -> WsResult<Value> {
        let mut run = self.visible_source_run(caller, run_id)?;
        run["ok"] = json!(true);
        Ok(run)
    }

    /// `proc.cancel` of a refresh run. A refresh that already committed says so truthfully.
    pub fn source_run_cancel(&mut self, caller: &Caller, run_id: &str) -> WsResult<Value> {
        let run = self.visible_source_run(caller, run_id)?;
        self.require_run(caller, run["params"]["entity_id"].as_str())?;
        if run["state"] == json!("succeeded") {
            return Ok(json!({ "ok": true, "state": "succeeded", "already_applied": true, "commit_id": run["result"]["commit_id"] }));
        }
        self.set_run(run_id, "cancelled", None)?;
        Ok(json!({ "ok": true, "state": "cancelled", "already_applied": false }))
    }

    /// A refresh run is seen by whoever may read its entity (B4-1).
    fn visible_source_run(&self, caller: &Caller, run_id: &str) -> WsResult<Value> {
        let access = self.require_ws_any(caller)?;
        let run = self.run_json(run_id)?;
        let now = self.now();
        let readable = match self.ctx(&now).entity(run["params"]["entity_id"].as_str().unwrap_or(""))? {
            Some(e) => access.can_read(&self.ctx(&now), &e)?,
            None => false,
        };
        if run["program"] != json!(SOURCE_PROGRAM) || (run["principal"] != json!(caller.principal) && !readable) {
            return Err(WsError::not_found("run not found"));
        }
        Ok(run)
    }

    /// The last refresh attempt of a sourced entity (`meta.data.attempt`, B0-2): `{ at, status: running | succeeded |
    /// failed, error?, run_id }`. Local state of this deployment: it never travels with an export.
    pub fn source_attempt(&self, entity_id: &str) -> WsResult<Option<Value>> {
        let mut row = self.latest_attempt(entity_id)?;
        if row.is_none() {
            row = self
                .local
                .query_row(
                    "SELECT run_id, state, result_json, updated_at FROM runs WHERE program = ?1 AND json_extract(params_json, '$.entity_id') = ?2 ORDER BY created_at DESC, updated_at DESC LIMIT 1",
                    params![SOURCE_PROGRAM, entity_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(db_err)?;
        }
        Ok(row.map(|(run_id, state, result, at)| {
            let result: Value = result.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(Value::Null);
            let status = match state.as_str() {
                "succeeded" => "succeeded",
                "failed" | "cancelled" => "failed",
                _ => "running",
            };
            let mut v = json!({ "at": at, "status": status, "run_id": run_id });
            match state.as_str() {
                "cancelled" => v["error"] = json!({ "code": "RUN_CANCELLED", "detail": "the refresh was cancelled" }),
                "failed" => v["error"] = result.get("error").cloned().or_else(|| result.get("errors").and_then(|e| e.get(0)).cloned()).unwrap_or(Value::Null),
                _ => {}
            }
            if let Some(c) = result.get("schema_changes").filter(|c| c.as_array().is_some_and(|a| !a.is_empty())) {
                v["schema_changes"] = c.clone();
            }
            v
        }))
    }

    /// The run the last start of a refresh left under `source.latest/<id>`: `(run_id, state, result, updated_at)`.
    fn latest_attempt(&self, entity_id: &str) -> WsResult<Option<(String, String, Option<String>, String)>> {
        let Some(run_id) = local_get(&self.local, &format!("source.latest/{entity_id}"))? else { return Ok(None) };
        self.local
            .query_row("SELECT run_id, state, result_json, updated_at FROM runs WHERE run_id = ?1", [run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()
            .map_err(db_err)
    }

    fn run_json(&self, run_id: &str) -> WsResult<Value> {
        self.local
            .query_row(
                "SELECT run_id, program, principal, state, params_json, inputs_json, candidate_json, warnings_json, result_json, created_at, updated_at \
                 FROM runs WHERE run_id = ?1",
                [run_id],
                |r| {
                    let parse = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
                    Ok(json!({ "run_id": r.get::<_, String>(0)?, "program": r.get::<_, String>(1)?, "principal": r.get::<_, String>(2)?,
                               "state": r.get::<_, String>(3)?, "params": parse(r.get(4)?), "inputs": parse(r.get(5)?),
                               "candidate": parse(r.get(6)?), "warnings": parse(r.get(7)?), "result": parse(r.get(8)?),
                               "created_at": r.get::<_, String>(9)?, "updated_at": r.get::<_, String>(10)? }))
                },
            )
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| WsError::not_found("run not found"))
    }

    fn set_run(&self, run_id: &str, state: &str, result: Option<&Value>) -> WsResult<()> {
        self.local
            .execute(
                "UPDATE runs SET state = ?2, result_json = COALESCE(?3, result_json), updated_at = ?4 WHERE run_id = ?1",
                params![run_id, state, result.map(Value::to_string), self.now()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn source_run_set(&self, run_id: &str, state: &str, result: Option<&Value>) -> WsResult<()> {
        if state == "running" && self.run_json(run_id)?["state"] != "queued" {
            return Err(WsError::new(Code::RunRevoked, "the refresh is no longer queued"));
        }
        self.set_run(run_id, state, result)
    }

    /// The fetched content becomes the entity's content in one Commit of origin `source` (D12): the diff
    /// against the current content and the new `data_version` (B0-2), written as the run's principal; on any failure
    /// nothing changes and the run says why (§11.2: a failed refresh keeps the last valid version). `version` is what
    /// the fetch knows of the data (`business_time`, `produced_at`, `program`, `truncated`); the same content and the
    /// same version but for the time it was synced is no new version: nothing is written.
    pub fn source_apply(&mut self, run_id: &str, fetched: &Fetched, bytes: u64, content_root: Option<&str>, version: &Value) -> WsResult<Value> {
        let run = self.run_json(run_id)?;
        if run["state"] != json!("queued") && run["state"] != json!("running") {
            return Err(WsError::invalid_op(format!("run is {}", run["state"].as_str().unwrap_or("?"))));
        }
        let principal = run["principal"].as_str().unwrap_or("").to_string();
        let entity_id = run["params"]["entity_id"].as_str().unwrap_or("").to_string();
        // the service writes a refresh in its own declared name for the owner (权限需求 R14, I3/I4): the trigger's
        // `update` on the entity was judged when the refresh started; the Commit is recorded as the trigger
        let caller = Caller::internal(&self.owner()?.unwrap_or_default());
        let now = self.now();
        let current = self.ctx(&now).entity(&entity_id)?.filter(|e| e.alive());
        let guard = || -> WsResult<_> {
            let e = current.as_ref().ok_or_else(|| WsError::not_found("the Source was deleted"))?;
            if run["params"]["epoch"] != self.epoch || run["params"]["source_rev"] != e.key_rev("source") || run["params"]["life_rev"] != e.life_rev {
                return Err(WsError::new(Code::RevisionConflict, "the source changed while it was being refreshed"));
            }
            if contacts::is_contacts(&run["params"]["source"]) {
                return self.binding_for_run(&run, e).map(Some);
            }
            Ok(None)
        };
        let binding = match guard() {
            Ok(b) => b,
            Err(err) => { self.source_fail(run_id, &err)?; return Err(err); }
        };
        let current = current.unwrap();
        let (mut ops, schema_changes) = match self.source_ops(&caller, &entity_id, fetched) {
            Ok(ops) => ops,
            Err(e) => {
                self.source_fail(run_id, &e)?;
                return Err(e);
            }
        };
        if let Some(b) = binding.as_ref().filter(|b| b.staged_rev.is_some()) {
            ops.insert(0, json!({ "op": "entity.set_keys", "entity_id": entity_id, "keys": [{ "key": "source", "value": b.source, "expect": { "rev": current.key_rev("source") } }] }));
        }
        let mut data_version = Map::new();
        for k in ["business_time", "produced_at", "program", "truncated"] {
            if let Some(v) = version.get(k).filter(|v| !v.is_null()) {
                data_version.insert(k.into(), v.clone());
            }
        }
        if let Fetched::Table { records, .. } = fetched {
            data_version.insert("records".into(), json!(records.len()));
            data_version.entry("truncated").or_insert(json!(false));
        }
        if let Some(r) = content_root {
            data_version.insert("content_root".into(), json!(r));
        }
        // when the program produced it is no new version: the same data, business time and program write nothing
        let same_version = current.payload.get("data_version").and_then(Value::as_object).is_some_and(|old| {
            let (mut old, mut new) = (old.clone(), data_version.clone());
            for k in ["synced_at", "produced_at"] {
                old.remove(k);
                new.remove(k);
            }
            old == new
        });
        if ops.is_empty() && same_version && !binding.as_ref().is_some_and(|b| b.once) {
            let result = json!({ "status": "unchanged", "bytes": bytes, "content_root": content_root, "at": now });
            self.source_succeeded(&run, &result, &now)?;
            return self.run_json(run_id);
        }
        data_version.insert("synced_at".into(), json!(now));
        ops.push(json!({ "op": "entity.set_keys", "entity_id": entity_id, "keys": [{ "key": "data_version", "value": data_version, "expect": { "rev": current.key_rev("data_version") } }] }));
        if let Some(b) = binding.as_ref().filter(|b| b.once) {
            let rev = if b.staged_rev.is_some() { self.head_seq + 1 } else { current.key_rev("source") };
            ops.push(json!({ "op": "entity.unset_keys", "entity_id": entity_id, "keys": [{ "key": "source", "expect": { "rev": rev } }] }));
        }
        let req = json!({ "protocol_version": PROTOCOL_VERSION, "workspace_id": self.workspace_id, "epoch": self.epoch, "idempotency_key": format!("source/{run_id}"),
                          "origin": "program", "run_id": run_id, "message": format!("refresh from source ({} bytes)", bytes), "operations": ops });
        let opts = CommitOpts { as_source: true, as_principal: Some(principal), ..CommitOpts::default() };
        let mut result = self.commit(&req, &caller, &opts);
        if binding.is_some() && result["status"] != "accepted" {
            if let Some((committed, _)) = self.committed_source_run(run_id)? {
                result = committed;
            }
        }
        result["bytes"] = json!(bytes);
        if let Some(r) = content_root {
            result["content_root"] = json!(r);
        }
        // fields the refresh deleted or retyped (B3-4): published, and every wish that reads them goes back to coding
        if !schema_changes.is_empty() {
            result["schema_changes"] = json!(schema_changes);
        }
        if result["status"] == "accepted" {
            self.source_succeeded(&run, &result, &now)?;
        } else {
            self.set_run(run_id, "failed", Some(&result))?;
        }
        self.run_json(run_id)
    }

    fn committed_source_run(&self, id: &str) -> WsResult<Option<(Value, String)>> {
        let row: Option<(String, String)> = self.doc.query_row(
            "SELECT result_json, accepted_at FROM commits WHERE origin = 'source' AND run_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))
        ).optional().map_err(db_err)?;
        row.map(|(s, at)| serde_json::from_str(&s).map(|v| (v, at)).map_err(|e| WsError::io(e.to_string()))).transpose()
    }

    fn source_succeeded(&self, run: &Value, result: &Value, at: &str) -> WsResult<()> {
        let tx = self.local.unchecked_transaction().map_err(db_err)?;
        if let Some(seq) = result["seq"].as_u64().filter(|_| run["params"]["binding"].is_string()) {
            self.finish_contact_binding(run, seq)?;
        }
        self.set_run(run["run_id"].as_str().unwrap_or(""), "succeeded", Some(result))?;
        let key = format!("source_refreshed:{}", run["params"]["entity_id"].as_str().unwrap_or(""));
        if local_get(&tx, &key)?.as_deref().is_none_or(|last| last <= at) {
            local_set(&tx, &key, at)?;
        }
        tx.commit().map_err(db_err)
    }

    pub fn source_fail(&self, run_id: &str, error: &WsError) -> WsResult<()> {
        if self.run_json(run_id)?["state"] == "cancelled" { return Ok(()); }
        self.set_run(run_id, "failed", Some(&json!({ "error": error.to_json() })))
    }

    /// Operations that turn the current content into `fetched`, and the fields they delete or retype.
    pub(crate) fn source_ops(&mut self, caller: &Caller, entity_id: &str, fetched: &Fetched) -> WsResult<(Vec<Value>, Vec<Value>)> {
        self.source_ops_within(caller, entity_id, fetched, None)
    }

    /// [`Self::source_ops`] where `fetched` is only the rows of a table whose field `within.0` is `within.1`: the others
    /// are neither read nor touched.
    pub(crate) fn source_ops_within(&mut self, caller: &Caller, entity_id: &str, fetched: &Fetched, within: Option<(&str, &str)>) -> WsResult<(Vec<Value>, Vec<Value>)> {
        let now = self.now();
        let (e, fields, records, ast, mut last_number) = {
            let ctx = self.ctx(&now);
            let e = ctx.entity(entity_id)?.filter(|e| e.alive()).ok_or_else(|| WsError::not_found(format!("entity {entity_id} not found")))?;
            let fields: Vec<FieldRow> = if e.type_id == TYPE_TABLE { ctx.fields(entity_id)?.into_iter().filter(|f| f.alive()).collect() } else { Vec::new() };
            let mut records: BTreeMap<String, RecordRow> = BTreeMap::new();
            let mut last_number = 0u64;
            if e.type_id == TYPE_TABLE {
                let keyed_ids: std::collections::BTreeSet<&str> = match fetched {
                    Fetched::Table { records, .. } => records.iter().filter_map(|r| r["record_id"].as_str()).collect(),
                    _ => Default::default(),
                };
                if let Some((field, value)) = within {
                    let current = ctx.holders(entity_id, field, &[json!(value)])?;
                    for id in current.iter().map(|(id, _)| id.as_str()).chain(keyed_ids) {
                        if let Some(r) = ctx.record(entity_id, id)? {
                            records.insert(r.record_id.clone(), r);
                        }
                    }
                } else {
                    ctx.scan_records(entity_id, &mut |r| {
                        // an auto-increment id is never given twice, a deleted record's included
                        if let Ok(n) = r.record_id.parse::<u64>() {
                            last_number = last_number.max(n);
                        }
                        if r.alive() || keyed_ids.contains(r.record_id.as_str()) {
                            records.insert(r.record_id.clone(), r.clone());
                        }
                        Ok(true)
                    })?;
                }
            }
            let ast = if e.type_id == TYPE_RICHTEXT { ctx.richtext(entity_id)? } else { None };
            (e, fields, records, ast, last_number)
        };
        let mut ops = Vec::new();
        let mut schema_changes = Vec::new();
        match (e.type_id.as_str(), fetched) {
            (TYPE_TABLE, Fetched::Table { fields: new_fields, records: new_records }) => {
                let current: BTreeMap<String, &FieldRow> = fields.iter().map(|f| (f.field_id.clone(), f)).collect();
                let mut wanted: BTreeMap<String, FieldDef> = BTreeMap::new();
                for f in new_fields {
                    let def = FieldDef::from_value(f)?;
                    wanted.insert(def.field_id.clone(), def);
                }
                if let Some(title_id) = e.payload.get("title_field_id").and_then(Value::as_str) {
                    if current.get(title_id).is_some_and(|f| wanted.get(title_id) != Some(&f.def)) {
                        ops.push(json!({ "op": "entity.unset_keys", "entity_id": entity_id, "keys": [{ "key": "title_field_id", "expect": { "rev": e.key_rev("title_field_id") } }] }));
                    }
                }
                for (id, f) in &current {
                    match wanted.get(id) {
                        Some(def) if def == &f.def => {}
                        other => {
                            schema_changes.push(match other {
                                Some(def) if def.ty == f.def.ty => json!({ "field_id": id, "change": "definition_changed" }),
                                Some(def) => json!({ "field_id": id, "change": "type_changed", "from": f.def.ty.as_str(), "to": def.ty.as_str() }),
                                None => json!({ "field_id": id, "change": "deleted", "from": f.def.ty.as_str() }),
                            });
                            ops.push(json!({ "op": "table.delete_field", "source_id": entity_id, "field_id": id, "expect": { "rev": f.def_rev } }));
                        }
                    }
                }
                for field in new_fields {
                    let id = field["field_id"].as_str().unwrap_or_default();
                    let def = &wanted[id];
                    if !current.get(id).is_some_and(|f| &f.def == def) {
                        ops.push(json!({ "op": "table.add_field", "source_id": entity_id, "field": def.to_value() }));
                    }
                }
                let mut seen = std::collections::BTreeSet::new();
                let (mut inserts, mut restores, mut sets, mut unsets) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
                // rows without a key keep the id of a current record with the same values, else take the next number
                let content = |vals: &mut dyn Iterator<Item = (&String, &Value)>| -> String {
                    let sorted: BTreeMap<&String, &Value> = vals.filter(|(k, v)| wanted.contains_key(*k) && !v.is_null()).collect();
                    serde_json::to_string(&sorted).unwrap_or_default()
                };
                let mut same_values: BTreeMap<String, Vec<String>> = BTreeMap::new();
                if new_records.iter().any(|r| r["record_id"].as_str().is_none()) {
                    for (id, r) in records.iter().rev().filter(|(_, r)| r.alive()) {
                        same_values.entry(content(&mut r.values.iter())).or_default().push(id.clone());
                    }
                }
                for r in new_records {
                    let values = r["values"].as_object().cloned().unwrap_or_default();
                    // a parsed 1.0 is the stored 1: compared as stored, or every refresh rewrites the row
                    let values: Map<String, Value> = values.into_iter().filter(|(k, _)| wanted.contains_key(k)).map(|(k, v)| (k, stored_number(v))).collect();
                    let rid = match r["record_id"].as_str() {
                        Some(id) => id.to_string(),
                        None => match same_values.get_mut(&content(&mut values.iter())).and_then(Vec::pop) {
                            Some(id) => id,
                            None => {
                                last_number += 1;
                                last_number.to_string()
                            }
                        },
                    };
                    if !seen.insert(rid.clone()) {
                        return Err(WsError::invalid_schema("duplicate source record ID"));
                    }
                    match records.get(&rid) {
                        None => inserts.push(json!({ "record_id": rid, "values": values })),
                        Some(cur) => {
                            if !cur.alive() {
                                restores.push(json!({ "record_id": rid, "expect": { "rev": cur.rev } }));
                            }
                            for (fid, v) in &values {
                                let same_def = current.get(fid).is_some_and(|f| f.def == wanted[fid]);
                                if cur.values.get(fid) != Some(v) || !same_def {
                                    sets.push(json!({ "record_id": rid, "field_id": fid, "value": v, "expect": { "rev": cur.value_rev(fid) } }));
                                }
                            }
                            for fid in cur.values.keys() {
                                if !values.contains_key(fid) && current.get(fid).is_some_and(|f| wanted.get(fid) == Some(&f.def)) {
                                    unsets.push(json!({ "record_id": rid, "field_id": fid, "expect": { "rev": cur.value_rev(fid) } }));
                                }
                            }
                        }
                    }
                }
                let deletes: Vec<Value> = records.values().filter(|r| r.alive() && !seen.contains(&r.record_id)).map(|r| json!({ "record_id": r.record_id, "expect": { "rev": r.rev } })).collect();
                for chunk in deletes.chunks(RECORDS_PER_OP) {
                    ops.push(json!({ "op": "table.delete_records", "source_id": entity_id, "records": chunk }));
                }
                for chunk in restores.chunks(RECORDS_PER_OP) {
                    ops.push(json!({ "op": "table.restore_records", "source_id": entity_id, "records": chunk }));
                }
                for chunk in sets.chunks(RECORDS_PER_OP) {
                    ops.push(json!({ "op": "table.set_values", "source_id": entity_id, "values": chunk }));
                }
                for chunk in unsets.chunks(RECORDS_PER_OP) {
                    ops.push(json!({ "op": "table.unset_values", "source_id": entity_id, "values": chunk }));
                }
                for chunk in inserts.chunks(RECORDS_PER_OP) {
                    ops.push(json!({ "op": "table.insert_records", "source_id": entity_id, "records": chunk }));
                }
            }
            (TYPE_RICHTEXT, Fetched::RichText { doc }) => {
                // a diff by block id: blocks the publisher kept are replaced when they changed, new ones are inserted
                // in order, gone ones are deleted last (the document never becomes empty on the way)
                let rt = ast.as_ref();
                let old_order: Vec<String> = rt.map(|rt| rt.meta.ast["content"].as_array().into_iter().flatten().filter_map(|b| b["attrs"]["block_id"].as_str().map(str::to_string)).collect()).unwrap_or_default();
                let old_node = |id: &str| rt.and_then(|rt| rt.meta.ast["content"].as_array()).into_iter().flatten().find(|b| b["attrs"]["block_id"].as_str() == Some(id)).cloned();
                let expect_of = |id: &str| rt.and_then(|rt| rt.meta.block_index.get(id)).map(|info| json!({ "hash": info.hash, "struct_rev": info.struct_rev }));
                let mut new_blocks: Vec<Value> = doc["content"].as_array().cloned().unwrap_or_default();
                for (i, b) in new_blocks.iter_mut().enumerate() {
                    if b["attrs"]["block_id"].as_str().is_none() {
                        b["attrs"]["block_id"] = json!(format!("src-{i}"));
                    }
                }
                let new_ids: Vec<String> = new_blocks.iter().filter_map(|b| b["attrs"]["block_id"].as_str().map(str::to_string)).collect();
                let mut prev: Option<String> = None;
                for b in &new_blocks {
                    let id = b["attrs"]["block_id"].as_str().unwrap_or("").to_string();
                    match (old_order.contains(&id), expect_of(&id)) {
                        (true, Some(expect)) => {
                            if old_node(&id).as_ref() != Some(b) {
                                ops.push(json!({ "op": "richtext.replace_block", "entity_id": entity_id, "block_id": id, "node": b, "expect": expect }));
                            }
                        }
                        _ => {
                            let position = match &prev { Some(p) => json!({ "after": p }), None => json!({ "start": true }) };
                            ops.push(json!({ "op": "richtext.insert_blocks", "entity_id": entity_id, "position": position, "blocks": [b] }));
                        }
                    }
                    prev = Some(id);
                }
                let gone: Vec<Value> = old_order.iter().filter(|id| !new_ids.contains(id)).filter_map(|id| expect_of(id).map(|e| json!({ "block_id": id, "expect": e }))).collect();
                if !gone.is_empty() {
                    ops.push(json!({ "op": "richtext.delete_blocks", "entity_id": entity_id, "blocks": gone }));
                }
            }
            (TYPE_ASSET, Fetched::Asset { bytes, file_name }) => {
                let staged = self.stage_asset(caller, bytes)?;
                let object_id = staged["object_id"].clone();
                if e.payload.get("object_id") != Some(&object_id) {
                    let mut keys = vec![json!({ "key": "object_id", "value": object_id, "expect": { "rev": e.key_rev("object_id") } })];
                    if let Some(n) = file_name {
                        keys.push(json!({ "key": "file_name", "value": n, "expect": { "rev": e.key_rev("file_name") } }));
                    }
                    ops.push(json!({ "op": "entity.set_keys", "entity_id": entity_id, "keys": keys }));
                }
            }
            (t, _) => return Err(WsError::invalid_op(format!("fetched content does not fit a {t}"))),
        }
        Ok((ops, schema_changes))
    }

    /// Sourced entities whose `refresh.interval_s` elapsed since their last refresh, whether it succeeded or not (the
    /// timer's list). One the service's restart interrupted was no answer of the other side: it does not count.
    pub fn due_sources(&self) -> WsResult<Vec<String>> {
        let mut st = self.doc.prepare_cached("SELECT entity_id, payload_json FROM entities WHERE deleted_seq IS NULL AND payload_json LIKE '%\"refresh\"%'").map_err(db_err)?;
        let rows: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        drop(st);
        let now_ms = (self.clock)();
        let mut due = Vec::new();
        for (id, payload) in rows {
            let p: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            if contacts::is_contacts(&p["source"]) {
                let (entity, _) = self.source_of(&id)?;
                if self.contact_binding(&entity)?.is_none() { continue; }
            }
            let Some(secs) = p["source"]["refresh"]["interval_s"].as_u64() else { continue };
            let refreshed = local_get(&self.local, &format!("source_refreshed:{id}"))?;
            let tried = self.latest_attempt(&id)?.filter(|(_, state, ..)| state != "interrupted").map(|(.., at)| at);
            let last = [refreshed, tried].iter().flatten().filter_map(|s| aiworkspace_core::value::parse_datetime_ms(s)).max();
            if last.map_or(true, |l| now_ms - l >= secs as i64 * 1000) {
                due.push(id);
            }
        }
        Ok(due)
    }

    // ---- traffic (D24, D19)

    /// Bytes fetched for this Workspace's Sources (cumulative); refused beyond `traffic_quota`.
    pub fn add_traffic(&self, bytes: u64) -> WsResult<u64> {
        let used = self.traffic()? + bytes;
        if let Some(q) = self.traffic_quota {
            if used > q {
                return Err(WsError::new(Code::QuotaLimit, format!("the workspace's Source traffic quota ({q} bytes) is used up"))
                    .with_data(json!({ "quota_bytes": q, "used_bytes": used, "owner": self.owner()?.unwrap_or_default() })));
            }
        }
        local_set(&self.local, "traffic_bytes", &used.to_string())?;
        Ok(used)
    }

    pub fn traffic(&self) -> WsResult<u64> {
        Ok(local_get(&self.local, "traffic_bytes")?.and_then(|s| s.parse().ok()).unwrap_or(0))
    }
}

impl Workspace {
    /// The Surface a link names (D21 `/<workspace_name>/<surface_name>`): by name, else by title.
    /// Only a Surface anyone may read is named here (the page route has no session; 权限需求 V2): anything else is left to
    /// the page, which resolves it once signed in.
    pub fn surface_by_name(&self, name: &str) -> WsResult<Option<String>> {
        let anyone = self.access(&Caller::anonymous())?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let wanted = pub_name(name);
        for e in aiworkspace_core::plan::canvas_surfaces(&ctx)? {
            if !anyone.can_read(&ctx, &e)? {
                continue;
            }
            let title = e.payload.get("title").and_then(Value::as_str).unwrap_or("");
            if e.name.as_deref() == Some(name) || e.entity_id == name || pub_name(title) == wanted || pub_name(e.name.as_deref().unwrap_or("")) == wanted {
                return Ok(Some(e.entity_id));
            }
        }
        Ok(None)
    }
}

fn source_alias_key(principal: &str, key: &str) -> String {
    format!("source.alias/{}", sha256_hex(json!([principal, key]).to_string().as_bytes()))
}

fn local_get(conn: &rusqlite::Connection, key: &str) -> WsResult<Option<String>> {
    conn.query_row("SELECT value FROM local_meta WHERE key = ?1", [key], |r| r.get(0)).optional().map_err(db_err)
}

fn local_set(conn: &rusqlite::Connection, key: &str, value: &str) -> WsResult<()> {
    conn.execute("INSERT OR REPLACE INTO local_meta (key, value) VALUES (?1, ?2)", params![key, value]).map_err(db_err)?;
    Ok(())
}

/// `source_refreshed:<id>` is a `format_utc_ms` timestamp.
/// A whole number parsed as a float is the integer the store keeps.
fn stored_number(v: Value) -> Value {
    match v.as_f64() {
        Some(f) if v.is_f64() && f.fract() == 0.0 && f.abs() < 9.0e15 => json!(f as i64),
        _ => v,
    }
}

pub fn refreshed_at(ws: &Workspace, entity_id: &str) -> WsResult<Option<String>> {
    local_get(&ws.local, &format!("source_refreshed:{entity_id}"))
}

fn _format(ms: i64) -> String {
    format_utc_ms(ms)
}
