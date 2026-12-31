//! Commit planning (design doc §2.5–§2.7): turn one Commit request into a
//! candidate state layered over the current one, without touching storage.
//!
//! Planning runs inside the single writer, so `expect` checks are evaluated
//! here against the current state. All detectable conflicts of a batch are
//! collected; any hard error rejects the whole batch.

use crate::access::{direct_grants_only, own_note_block, own_note_payload, read_hinge, Access, Cap};
use crate::canonical::{canonical_json, sha256_hex};
use crate::error::{Code, WsError, WsResult};
use crate::id::{check_id, check_idempotency_key, check_name};
use crate::model::*;
use crate::naming::Sibling;
use crate::order_key::check_order_key;
use crate::richtext;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_ops: usize,
    /// One assembled Commit (staged parts + the final request), and a compensating Commit.
    pub max_commit_total_bytes: usize,
    pub max_set_values: usize,
    pub max_migrate_rows: usize,
    pub max_inverse_bytes: usize,
    pub richtext: richtext::Limits,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_ops: 50_000,
            max_commit_total_bytes: 32 * 1024 * 1024,
            max_set_values: 50_000,
            max_migrate_rows: 100_000,
            max_inverse_bytes: 64 * 1024 * 1024,
            richtext: richtext::Limits::default(),
        }
    }
}

/// Everything non-deterministic is injected, so the backend, the WASM replica
/// and tests compute identical plans.
#[derive(Debug, Clone)]
pub struct PlanEnv {
    /// The `seq` this Commit will get if accepted.
    pub seq: u64,
    pub principal: String,
    pub origin: String,
    pub run_id: Option<String>,
    /// Acceptance time, `YYYY-MM-DDTHH:MM:SS.mmmZ`.
    pub now: String,
    /// Internal callers (undo, import) may use internal operations and `expect: "any"`.
    pub internal: bool,
    /// Loading a package: reference targets may be created later in the same
    /// batch (checked once at the end) and listed-missing assets are tolerated.
    pub import: bool,
    /// Admission runs the business Schema validators (D01); replay of an accepted Commit only checks the
    /// primitives' shape (`false`).
    pub schema_checks: bool,
    /// Re-applying an already accepted operation (a replica advancing its
    /// confirmed layer): CRDT bytes the backend produced are imported as they
    /// are instead of being re-generated.
    pub replay: bool,
    /// CRDT peer used for backend-authored rich text operations.
    pub peer_id: u64,
    pub limits: Limits,
    /// Who new entities are recorded as created by (R6, R16): the principal the writer was judged as; `None` = the
    /// writer.
    pub creator: Option<String>,
    /// An import whose HTML code is trusted only when the writer manages the definition (a template of a package whose
    /// risk level is not low, PIKG §3.13 S3); other imports vouch for what they bring.
    pub import_trust_needs_manage: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitRequest {
    pub protocol_version: String,
    pub workspace_id: String,
    pub epoch: String,
    pub idempotency_key: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default = "default_origin")]
    pub origin: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub undo_group: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub preconditions: Vec<Value>,
    /// Digests of the parts `doc.stage` holds for this key, in order; they come before `operations`.
    #[serde(default)]
    pub staged: Vec<String>,
    pub operations: Vec<Value>,
}

fn default_origin() -> String {
    "human".into()
}

impl CommitRequest {
    pub fn parse(v: &Value) -> WsResult<CommitRequest> {
        let req: CommitRequest =
            serde_json::from_value(v.clone()).map_err(|e| WsError::invalid_schema(format!("bad commit request: {e}")))?;
        if !supports_protocol(&req.protocol_version) {
            return Err(WsError::new(Code::UnsupportedVersion, format!("protocol_version {} not supported", req.protocol_version)));
        }
        check_idempotency_key(&req.idempotency_key)?;
        if let Some(s) = &req.session_id {
            check_id("session_id", s)?;
        }
        if !matches!(req.origin.as_str(), "human" | "agent" | "program" | "import" | "system") {
            return Err(WsError::invalid_op("unknown origin"));
        }
        Ok(req)
    }

    /// `sha256(JCS(request without session_id and message))`
    pub fn digest(v: &Value) -> WsResult<String> {
        let mut o = v.as_object().cloned().unwrap_or_default();
        o.remove("session_id");
        o.remove("message");
        Ok(sha256_hex(canonical_json(&Value::Object(o))?.as_bytes()))
    }
}

#[derive(Debug, Clone)]
pub struct Conflict {
    pub op_index: usize,
    pub item_index: Option<usize>,
    pub code: Code,
    pub entity_id: String,
    pub selector: Option<Value>,
    pub expected: Value,
    pub current: Value,
    /// Only filled when the principal may read the target.
    pub current_value: Option<Value>,
    pub detail: Option<String>,
}

impl Conflict {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("op_index".into(), json!(self.op_index));
        if let Some(i) = self.item_index {
            m.insert("item_index".into(), json!(i));
        }
        m.insert("code".into(), json!(self.code.as_str()));
        m.insert("entity_id".into(), json!(self.entity_id));
        if let Some(s) = &self.selector {
            m.insert("selector".into(), s.clone());
        }
        m.insert("expected_rev".into(), self.expected.clone());
        m.insert("current_rev".into(), self.current.clone());
        if let Some(v) = &self.current_value {
            m.insert("current_value".into(), v.clone());
        }
        if let Some(d) = &self.detail {
            m.insert("detail".into(), json!(d));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Touched {
    pub entity_id: String,
    pub selector: Option<Value>,
    /// created | deleted | restored | renamed | moved | placed | value | schema | view | text | derived
    pub change: &'static str,
    pub rev: u64,
}

impl Touched {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("entity_id".into(), json!(self.entity_id));
        if let Some(s) = &self.selector {
            m.insert("selector".into(), s.clone());
        }
        m.insert("change".into(), json!(self.change));
        m.insert("rev".into(), json!(self.rev));
        Value::Object(m)
    }
    /// Changes that make results derived from the entity's data stale (V19).
    pub fn invalidates_data(change: &str) -> bool {
        matches!(change, "value" | "schema" | "text" | "deleted")
    }
}

#[derive(Debug, Clone)]
pub struct PlannedOp {
    /// Normalized operation as stored in history and replayed by replicas
    /// (rich text ops carry the CRDT bytes the backend produced).
    pub op: Value,
    /// `None` = not compensable by the backend.
    pub inverse: Option<Vec<Value>>,
    pub touched: Vec<Touched>,
}

pub enum CommitFailure {
    Conflict(Vec<Conflict>),
    Rejected { error: WsError, op_index: Option<usize> },
}

impl CommitFailure {
    pub fn to_json(&self) -> Value {
        match self {
            CommitFailure::Conflict(c) => {
                let code = c.first().map(|x| x.code).unwrap_or(Code::RevisionConflict);
                json!({ "status": "conflict", "code": code.as_str(), "retryable": false,
                        "conflicts": c.iter().map(Conflict::to_json).collect::<Vec<_>>() })
            }
            CommitFailure::Rejected { error, op_index } => {
                let mut e = error.to_json();
                if let Some(i) = op_index {
                    e["op_index"] = json!(i);
                }
                let mut out = json!({ "status": "rejected", "code": error.code.as_str(),
                                      "retryable": error.code.retryable(), "errors": [e] });
                if let Some(s) = error.sub {
                    out["sub_code"] = json!(s);
                }
                out
            }
        }
    }
}

pub struct CommitPlan<'a> {
    pub overlay: Overlay<'a>,
    pub ops: Vec<PlannedOp>,
    /// Entities with `write_policy = lock_required` whose lock this Commit needs.
    pub lock_targets: BTreeSet<String>,
    /// Extra reports for `prepare` (migration pre-checks).
    pub reports: Vec<Value>,
    pub warnings: Vec<Value>,
    /// Record ids inserted without read permission on their table.
    pub read_denied: BTreeSet<String>,
    pub comment_images: BTreeSet<String>,
}

pub struct Planner<'a> {
    viewport_protocol: bool,
    pub(crate) image_protocol: bool,
    comment_images: BTreeSet<String>,
    pub ov: Overlay<'a>,
    pub env: &'a PlanEnv,
    pub access: &'a Access,
    pub conflicts: Vec<Conflict>,
    pub op_index: usize,
    pub touched: Vec<Touched>,
    /// What `touched` holds of the current operation, for `touch`.
    touched_seen: HashSet<(String, Option<String>, &'static str)>,
    pub lock_targets: BTreeSet<String>,
    pub reports: Vec<Value>,
    pub warnings: Vec<Value>,
    /// Records inserted by an append-only principal (the only ones it may see back).
    pub read_denied: BTreeSet<String>,
    /// Records of standard tables this Commit wrote, with the last operation that did (`standard::check_records`).
    pub standard_records: BTreeMap<(String, String), usize>,
    /// Record references this Commit wrote, `(table, record, field)` with the last operation that did and whether the
    /// target must exist (`tree::check_records`).
    pub record_refs: BTreeMap<(String, String, String), (usize, bool)>,
    /// Tables whose `base_date` this Commit took away (`standard::check_base_dates`).
    pub base_dropped: BTreeMap<String, usize>,
    /// Siblings by parent, for naming; [`Planner::put_entity`] and [`Planner::put_moved`] keep them right.
    sibling_cache: BTreeMap<String, Siblings>,
    /// Who added the files this Commit took out of a directory, by object: a rename or move puts them back as theirs.
    pub dir_removed: BTreeMap<String, (Value, Option<Value>)>,
}

/// What naming sees under one parent.
#[derive(Default)]
struct Siblings {
    list: Vec<Sibling>,
    /// The entities the visibility of some child hangs on (`access::read_hinge`).
    hinges: BTreeSet<String>,
}

pub type OpResult = WsResult<(Value, Option<Vec<Value>>)>;

pub fn sel(v: Value) -> Option<Value> {
    Some(v)
}

pub fn selector_string(v: &Value) -> String {
    canonical_json(v).unwrap_or_default()
}

pub fn get_str<'v>(op: &'v Value, key: &str) -> WsResult<&'v str> {
    op.get(key).and_then(Value::as_str).ok_or_else(|| WsError::invalid_op(format!("{key} required")).at(format!("/{key}")))
}

pub fn get_array<'v>(op: &'v Value, key: &str) -> WsResult<&'v Vec<Value>> {
    op.get(key).and_then(Value::as_array).ok_or_else(|| WsError::invalid_op(format!("{key} must be an array")).at(format!("/{key}")))
}

pub fn only_keys(op: &Value, allowed: &[&str]) -> WsResult<()> {
    for k in op.as_object().map(|o| o.keys()).into_iter().flatten() {
        if k != "op" && !allowed.contains(&k.as_str()) {
            return Err(WsError::invalid_op(format!("unknown parameter {k}")).at(format!("/{k}")));
        }
    }
    Ok(())
}

impl<'a> Planner<'a> {
    pub fn new(base: &'a dyn ReadCtx, env: &'a PlanEnv, access: &'a Access) -> Self {
        Planner {
            viewport_protocol: false,
            image_protocol: false,
            comment_images: BTreeSet::new(),
            ov: Overlay::new(base),
            env,
            access,
            conflicts: vec![],
            op_index: 0,
            touched: vec![],
            touched_seen: HashSet::new(),
            lock_targets: BTreeSet::new(),
            reports: vec![],
            warnings: vec![],
            read_denied: BTreeSet::new(),
            standard_records: BTreeMap::new(),
            record_refs: BTreeMap::new(),
            base_dropped: BTreeMap::new(),
            sibling_cache: BTreeMap::new(),
            dir_removed: BTreeMap::new(),
        }
    }

    pub fn seq(&self) -> u64 {
        self.env.seq
    }

    /// The entity if it exists and is visible to the caller's scope.
    pub fn entity_opt(&self, id: &str) -> WsResult<Option<EntityRow>> {
        let Some(e) = self.ov.entity(id)?.filter(|e| self.access.sees_scope(e)) else { return Ok(None) };
        if crate::access::direct_grants_only(&e) && !self.access.can_read(&self.ov, &e)? {
            return Ok(None);
        }
        if !self.env.import && !self.env.internal && e.type_id == TYPE_ANNOTATION
            && crate::anchor::photo_range(&e.payload).is_some() && !self.access.can_read(&self.ov, &e)? {
            return Ok(None);
        }
        Ok(Some(e))
    }

    pub fn entity_alive(&self, id: &str) -> WsResult<EntityRow> {
        match self.entity_opt(id)? {
            None => Err(WsError::not_found(format!("entity {id} not found")).with_data(json!({ "entity_id": id }))),
            Some(e) if !e.alive() => {
                Err(WsError::deleted(format!("entity {id} is deleted")).with_data(json!({ "entity_id": id })))
            }
            Some(e) => Ok(e),
        }
    }

    pub fn require(&self, entity_id: &str, cap: Cap) -> WsResult<()> {
        self.access.require(&self.ov, entity_id, cap)
    }

    pub fn can(&self, entity_id: &str, cap: Cap) -> WsResult<bool> {
        self.access.can(&self.ov, entity_id, cap)
    }

    /// A write to `e` that needs `cap` on `on`, made by the author of `e` holding only `comment` there: its own
    /// note Block (and, with `annotations`, its own annotation) — see [`own_note_block`]. Such a write takes
    /// no lock. False when the caller holds `cap` or `e` is not its own writing: the usual checks apply.
    fn by_comment(&self, e: &EntityRow, on: &str, cap: Cap, annotations: bool) -> WsResult<bool> {
        if self.can(on, cap)? {
            return Ok(false);
        }
        let mine = if e.type_id == TYPE_ANNOTATION {
            annotations && crate::types::annotation_author(e) == Some(self.env.principal.as_str())
        } else {
            own_note_block(&self.ov, &self.env.principal, e)?
        };
        if mine {
            self.require(on, Cap::Comment)?;
        }
        Ok(mine)
    }

    /// Writing `e`'s content (or, for containers, its direct membership) needs
    /// its lock when the entity demands one.
    pub fn need_lock(&mut self, e: &EntityRow) {
        if e.write_policy == POLICY_LOCK {
            self.lock_targets.insert(e.entity_id.clone());
        }
    }

    pub fn need_parent_lock(&mut self, child_id: &str) -> WsResult<()> {
        if let Some(edge) = self.ov.edge(child_id)? {
            if let Some(p) = self.ov.entity(&edge.parent_id)? {
                self.need_lock(&p);
            }
        }
        Ok(())
    }

    fn begin_op(&mut self, index: usize) {
        self.op_index = index;
        self.touched.clear();
        self.touched_seen.clear();
    }

    pub fn touch(&mut self, entity_id: &str, selector: Option<Value>, change: &'static str) {
        if self.touched_seen.insert((entity_id.to_string(), selector.as_ref().map(Value::to_string), change)) {
            self.touched.push(Touched { entity_id: entity_id.to_string(), selector, change, rev: self.env.seq });
        }
    }

    pub fn conflict(
        &mut self,
        code: Code,
        item_index: Option<usize>,
        entity_id: &str,
        selector: Option<Value>,
        expected: Value,
        current: Value,
        current_value: Option<Value>,
    ) {
        let readable = self.can(entity_id, Cap::Read).unwrap_or(false);
        self.conflicts.push(Conflict {
            op_index: self.op_index,
            item_index,
            code,
            entity_id: entity_id.to_string(),
            selector,
            expected,
            current,
            current_value: current_value.filter(|_| readable),
            detail: None,
        });
    }

    /// Check a mandatory `expect` against a version cell. Returns `false` (and
    /// records a conflict) on mismatch. A cell written earlier in this same
    /// batch (`rev == seq`) always passes: the batch is one atomic intent.
    pub fn check_rev(
        &mut self,
        expect: Option<&Value>,
        current: u64,
        item_index: Option<usize>,
        entity_id: &str,
        selector: Option<Value>,
        current_value: impl FnOnce() -> Option<Value>,
    ) -> WsResult<bool> {
        let expect = expect.ok_or_else(|| WsError::invalid_op("expect required").at("/expect"))?;
        self.check_rev_opt(Some(expect), current, item_index, entity_id, selector, current_value)
    }

    /// Like [`check_rev`] but a missing `expect` means "no check" (auto-merge operations).
    pub fn check_rev_opt(
        &mut self,
        expect: Option<&Value>,
        current: u64,
        item_index: Option<usize>,
        entity_id: &str,
        selector: Option<Value>,
        current_value: impl FnOnce() -> Option<Value>,
    ) -> WsResult<bool> {
        let Some(expect) = expect else { return Ok(true) };
        if expect == &json!("any") {
            return if self.env.internal {
                Ok(true)
            } else {
                Err(WsError::invalid_op("expect: \"any\" is not available to this caller").at("/expect"))
            };
        }
        let want = expect
            .as_object()
            .filter(|o| o.len() == 1)
            .and_then(|o| o.get("rev"))
            .and_then(Value::as_u64)
            .ok_or_else(|| WsError::invalid_op("expect must be { \"rev\": N }").at("/expect"))?;
        if want == current || current == self.env.seq {
            return Ok(true);
        }
        let cv = current_value();
        self.conflict(Code::RevisionConflict, item_index, entity_id, selector, json!(want), json!(current), cv);
        Ok(false)
    }

    pub fn bump_content(&self, e: &mut EntityRow) {
        e.content_rev = self.env.seq;
    }

    /// The siblings under `parent` the caller can read: names are unique among what one reader sees, so a sibling the
    /// caller cannot read never answers `NAME_CONFLICT` nor pushes a name aside (权限需求 V4); a reader of both reaches
    /// the second by `~<id>` (path shadowing).
    pub fn siblings(&mut self, parent: &str) -> WsResult<&[Sibling]> {
        if !self.sibling_cache.contains_key(parent) {
            let mut s = Siblings::default();
            let mut photos = BTreeMap::new();
            for edge in self.ov.children(parent)? {
                let Some(e) = self.ov.entity(&edge.child_id)? else { continue };
                s.hinges.extend(read_hinge(&e).map(str::to_string));
                if self.access.can_read_cached(&self.ov, &e, Some(&mut photos))? {
                    s.list.push(Sibling::of(&e));
                }
            }
            self.sibling_cache.insert(parent.to_string(), s);
        }
        Ok(&self.sibling_cache[parent].list)
    }

    /// Put the candidate row of an entity whose name, life or visibility this operation may have changed.
    pub fn put_entity(&mut self, e: EntityRow) -> WsResult<()> {
        let id = e.entity_id.clone();
        self.sibling_cache.retain(|_, s| !s.hinges.contains(&id));
        let parent = if self.sibling_cache.is_empty() { None } else { self.ov.edge(&id)?.map(|edge| edge.parent_id).filter(|p| self.sibling_cache.contains_key(p)) };
        let Some(parent) = parent else {
            self.ov.put_entity(e);
            return Ok(());
        };
        let before = self.ov.entity(&id)?;
        let judge = before.as_ref().is_some_and(|b| read_hinge(b).is_some() || read_hinge(&e).is_some() || direct_grants_only(b) != direct_grants_only(&e));
        self.ov.put_entity(e);
        self.note_sibling(&parent, &id, before.is_none(), judge)
    }

    /// Put the edge of an entity that moved from under `from`. Visibility comes down the tree, so of the cached siblings
    /// only the two lists it left and joined stay.
    fn put_moved(&mut self, from: &str, edge: TreeEdge) -> WsResult<()> {
        let (id, to) = (edge.child_id.clone(), edge.parent_id.clone());
        self.ov.put_edge(edge);
        if from == to {
            return Ok(());
        }
        self.sibling_cache.retain(|parent, s| (parent == from || *parent == to) && s.hinges.is_empty());
        if let Some(s) = self.sibling_cache.get_mut(from) {
            s.list.retain(|x| x.entity_id != id);
        }
        if self.sibling_cache.contains_key(&to) {
            self.note_sibling(&to, &id, true, true)?;
        }
        Ok(())
    }

    /// `id` as it is now in the cached list of `parent`. `joined`: it was not under it before; `judge`: whether the caller
    /// can read it is asked again (otherwise it stays as it was, and what the caller creates counts).
    fn note_sibling(&mut self, parent: &str, id: &str, joined: bool, judge: bool) -> WsResult<()> {
        let Some(e) = self.ov.entity(id)? else { return Ok(()) };
        let readable = !judge || self.access.can_read(&self.ov, &e)?;
        let Some(s) = self.sibling_cache.get_mut(parent) else { return Ok(()) };
        s.hinges.extend(read_hinge(&e).map(str::to_string));
        let at = if joined { None } else { s.list.iter().position(|x| x.entity_id == id) };
        match at {
            Some(i) if readable => s.list[i] = Sibling::of(&e),
            Some(i) => {
                s.list.swap_remove(i);
            }
            None if readable && (joined || judge) => s.list.push(Sibling::of(&e)),
            None => {}
        }
        Ok(())
    }

    /// Is `name` used by a live sibling under `parent` that an entity of `scope` meets (excluding `except`)?
    pub fn name_taken(&mut self, parent: &str, name: &str, except: &str, scope: &str) -> WsResult<bool> {
        Ok(crate::naming::taken(self.siblings(parent)?, name, scope, except))
    }

    /// A name for `e` under `parent` that follows it (`keep`: its current name, kept when still right and free).
    pub fn follow_name(&mut self, parent: &str, e: &EntityRow, keep: Option<&str>) -> WsResult<String> {
        let sibs = self.siblings(parent)?;
        Ok(crate::naming::free_name(sibs, &crate::naming::base_of(&e.type_id, &e.payload), &e.scope, &e.entity_id, keep))
    }

    /// A local reference target must exist, be alive, be readable by the caller
    /// and (optionally) have one of the given types.
    pub fn check_ref_target(&self, reference: &Value, types: Option<&[&str]>) -> WsResult<Option<EntityRow>> {
        if !crate::value::reference_is_local(reference) {
            return Ok(None); // cross-Workspace targets are authorized when resolved, not here
        }
        if reference["version"]["mode"] == json!("published_channel") {
            return Ok(None);
        }
        let id = crate::value::reference_entity_id(reference).unwrap_or("");
        if self.env.import && self.ov.entity(id)?.is_none() {
            return Ok(None); // verified by `check_deferred_refs` once the whole package is staged
        }
        let target = match self.entity_opt(id)? {
            Some(t) if t.alive() && self.access.can_read(&self.ov, &t)? => t,
            // unreadable targets are indistinguishable from missing ones
            _ => {
                return Err(WsError::new(Code::ReferenceBroken, format!("reference target {id} not found"))
                    .with_data(json!({ "entity_id": id })))
            }
        };
        if let Some(types) = types {
            if !types.contains(&target.type_id.as_str()) {
                return Err(WsError::invalid_schema(format!("reference target {id} has type {}", target.type_id)));
            }
        }
        Ok(Some(target))
    }
}

/// The version cell (or content token) a selector names — used by Commit-level
/// read-set preconditions.
/// The selector kinds `resolve_cell` knows (D04, frozen; `schemas/commit-request.schema.json` lists the same).
pub const SELECTOR_KINDS: &[&str] = &[
    "entity", "doc_key", "table_members", "table_field", "table_field_type", "table_field_values", "table_record", "table_cell",
    "tree_children", "tree_edge", "richtext_block", "folder_member", "entity_prop", "table_view", "table_query",
];

pub fn resolve_cell(ctx: &dyn ReadCtx, target: &Value) -> WsResult<Value> {
    let entity_id = get_str(target, "entity_id")?;
    let e = ctx.entity(entity_id)?.ok_or_else(|| WsError::not_found(format!("entity {entity_id} not found")))?;
    if !e.alive() {
        return Err(WsError::deleted(format!("entity {entity_id} is deleted")));
    }
    // both `{entity_id, selector:{kind,..}}` and the flat `{entity_id, record_id, field_id}` form are accepted
    let flat = target.get("selector").is_none();
    let s = if flat { target } else { &target["selector"] };
    let kind = match s.get("kind").and_then(Value::as_str) {
        Some(k) => k,
        None if s.get("record_id").is_some() && s.get("field_id").is_some() => "table_cell",
        None if s.get("record_id").is_some() => "table_record",
        None if s.get("field_id").is_some() => "table_field",
        None if s.get("key").is_some() => "doc_key",
        None if s.get("block_id").is_some() => "richtext_block",
        None => "entity",
    };
    let field = |need_alive: bool| -> WsResult<FieldRow> {
        let f = get_str(s, "field_id")?;
        match ctx.field(entity_id, f)? {
            Some(row) if row.alive() || !need_alive => Ok(row),
            Some(_) => Err(WsError::deleted(format!("field {f} is deleted"))),
            None => Err(WsError::not_found(format!("field {f} not found"))),
        }
    };
    let record = || -> WsResult<RecordRow> {
        let r = get_str(s, "record_id")?;
        match ctx.record(entity_id, r)? {
            Some(row) if row.alive() => Ok(row),
            Some(_) => Err(WsError::deleted(format!("record {r} is deleted"))),
            None => Err(WsError::not_found(format!("record {r} not found"))),
        }
    };
    Ok(match kind {
        "entity" => json!(e.content_rev),
        "doc_key" => json!(e.key_rev(get_str(s, "key")?)),
        "table_members" => json!(e.key_rev(MEMBERS_KEY)),
        "table_field" => json!(field(true)?.def_rev),
        "table_field_type" => json!(field(true)?.type_rev),
        "table_field_values" => json!(field(true)?.values_rev),
        "table_record" => json!(record()?.rev),
        "table_cell" => {
            let f = field(true)?;
            json!(record()?.value_rev(&f.field_id))
        }
        // the identities of the live direct children (a folder input: a new member makes it stale)
        "tree_children" => {
            let mut ids: Vec<String> = Vec::new();
            for edge in ctx.children(entity_id)? {
                if ctx.entity(&edge.child_id)?.is_some_and(|c| c.alive()) {
                    ids.push(edge.child_id);
                }
            }
            ids.sort();
            json!(crate::canonical::sha256_hex(ids.join("\n").as_bytes())[..32].to_string())
        }
        // where the node sits (parent, order, placement)
        "tree_edge" => json!(ctx.edge(entity_id)?.map_or(0, |e| e.struct_rev)),
        "richtext_block" => {
            let b = get_str(s, "block_id")?;
            let rt = ctx.richtext(entity_id)?.ok_or_else(|| WsError::invalid_op("not a rich text"))?;
            match rt.meta.block_index.get(b) {
                Some(info) => json!(info.hash),
                None => return Err(WsError::deleted(format!("block {b} not found"))),
            }
        }
        // one member of a resource directory (D01): its own version cell; a removed member is gone
        "folder_member" => {
            let name = get_str(s, "name")?;
            if e.type_id != TYPE_DIR {
                return Err(WsError::invalid_op(format!("{entity_id} is not a directory")));
            }
            if e.payload.get("members").and_then(|m| m.get(name)).is_none() {
                return Err(WsError::deleted(format!("member {name} is not in {entity_id}")));
            }
            json!(e.key_rev(&format!("m:{name}")))
        }
        // one property of an object key of a Block or container (扩展控件 P2, Q28): its own cell, 0 when never written
        "entity_prop" => {
            let key = get_str(s, "key")?;
            if !PROP_KEYS.contains(&key) {
                return Err(WsError::invalid_op(format!("entity_prop key must be one of {}", PROP_KEYS.join(", "))));
            }
            json!(e.key_rev(&prop_cell(key, get_str(s, "name")?)))
        }
        // a saved table view (`entity_id` = the table, `cell_id` = the view Block): the view's configuration
        // keys plus the table's membership and every live field's type and values — the coarse token a wish
        // input declares (D04); the read set still records the fine cells
        "table_view" => {
            let cell_id = get_str(s, "cell_id")?;
            let c = ctx.entity(cell_id)?.filter(|c| c.alive()).ok_or_else(|| WsError::deleted(format!("view {cell_id} not found")))?;
            if c.type_id != TYPE_CELL
                || c.payload.get("view").and_then(|v| v["type"].as_str()) != Some("table")
                || c.payload.get("source_ref").and_then(crate::value::reference_entity_id) != Some(entity_id)
            {
                return Err(WsError::invalid_op(format!("{cell_id} is not a table view of {entity_id}")));
            }
            let mut parts: Vec<String> = ["filter", "sorts", "group", "fields", "row_order", "source_ref"].iter().map(|k| format!("{k}={}", c.key_rev(k))).collect();
            if c.payload.get("filter").is_some_and(crate::params::dynamic) {
                params_token(ctx, cell_id, &mut parts)?;
            }
            table_token(ctx, &e, None, &mut parts)?;
            token(&parts)
        }
        // a table query (`filter? / sorts? / fields?`): the table's membership plus the type and values of the
        // fields it projects (every live field without `fields`)
        "table_query" => {
            let fields: Option<Vec<String>> = s.get("fields").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
            let mut parts = Vec::new();
            if s.get("filter").is_some_and(crate::params::dynamic) {
                params_token(ctx, s["surface_id"].as_str().unwrap_or(""), &mut parts)?;
            }
            table_token(ctx, &e, fields.as_deref(), &mut parts)?;
            token(&parts)
        }
        _ => return Err(WsError::new(Code::MissingExtension, format!("unknown selector kind {kind}"))),
    })
}

fn params_token(ctx: &dyn ReadCtx, at: &str, parts: &mut Vec<String>) -> WsResult<()> {
    if let Some(s) = surface_of(ctx, at)? {
        parts.push(format!("params={}@{}:{}", s.entity_id, s.key_rev("config"), s.key_rev("p:config.params")));
    }
    Ok(())
}

fn token(parts: &[String]) -> Value {
    json!(sha256_hex(parts.join("\n").as_bytes())[..32].to_string())
}

/// The version parts of a table's rows as a selector sees them: membership, then each field's type and values.
fn table_token(ctx: &dyn ReadCtx, table: &EntityRow, fields: Option<&[String]>, parts: &mut Vec<String>) -> WsResult<()> {
    if table.type_id != TYPE_TABLE {
        return Err(WsError::invalid_op(format!("{} is not a table", table.entity_id)));
    }
    parts.push(format!("members={}", table.key_rev(MEMBERS_KEY)));
    let live: Vec<FieldRow> = match fields {
        Some(ids) => {
            let mut rows = Vec::new();
            for f in ids {
                match ctx.field(&table.entity_id, f)? {
                    Some(row) if row.alive() => rows.push(row),
                    Some(_) => return Err(WsError::deleted(format!("field {f} is deleted"))),
                    None => return Err(WsError::not_found(format!("field {f} not found"))),
                }
            }
            rows
        }
        None => crate::filter::live_fields(ctx, &table.entity_id)?,
    };
    for f in live {
        parts.push(format!("{}={}/{}", f.field_id, f.type_rev, f.values_rev));
    }
    Ok(())
}

fn check_preconditions(p: &mut Planner, pre: &[Value]) -> WsResult<()> {
    for (i, c) in pre.iter().enumerate() {
        let target = c.get("target").ok_or_else(|| WsError::invalid_op("precondition needs target"))?;
        let expect = c.get("expect").ok_or_else(|| WsError::invalid_op("precondition needs expect"))?;
        let entity_id = get_str(target, "entity_id")?.to_string();
        let want = expect.get("rev").or_else(|| expect.get("hash")).cloned().ok_or_else(|| {
            WsError::invalid_op("precondition expect must be { rev } or { hash }")
        })?;
        let (code, current) = match resolve_cell(&p.ov, target) {
            Ok(cur) => (Code::RevisionConflict, cur),
            Err(e) if e.code == Code::TargetDeleted || e.code == Code::NotFound => (Code::TargetDeleted, Value::Null),
            Err(e) => return Err(e),
        };
        if current != want {
            p.op_index = usize::MAX;
            let selector = target.get("selector").cloned().or_else(|| Some(target.clone()));
            p.conflict(code, Some(i), &entity_id, selector, want, current, None);
            if let Some(last) = p.conflicts.last_mut() {
                last.detail = Some("read-set precondition failed".into());
            }
        }
    }
    Ok(())
}

/// Version of the planner's normalization (内核架构改进 D20): accepted Commits are applied from their
/// recorded row delta, so a replica never needs this to match; `ws.get_info` reports it for diagnostics.
pub const PLANNER_VERSION: u32 = 1;

/// The entity types each operation acts on (its `entity_id` / `source_id`; the parent for `entity.create`): `"*"` any
/// entity, empty for internal operations. `schemas/operations.json` mirrors it (`types`); `meta.ops` filters it.
pub const OPERATION_TYPES: &[(&str, &[&str])] = &[
    ("entity.create", &["buckyos.container", "buckyos.cell", "buckyos.table-source"]),
    ("entity.delete", &["*"]),
    ("entity.restore", &["*"]),
    ("entity.rename", &["*"]),
    ("entity.set_keys", &["*"]),
    ("entity.unset_keys", &["*"]),
    ("entity.set_props", &["buckyos.cell", "buckyos.container"]),
    ("entity.set_write_policy", &["*"]),
    ("entity.set_derived", &["*"]),
    ("tree.move", &["*"]),
    ("tree.place", &["*"]),
    ("tree.clone", &["buckyos.cell", "buckyos.container"]),
    ("entity.clone", &["buckyos.table-source", "buckyos.richtext", "buckyos.record", "buckyos.asset-ref", "buckyos.annotation", "buckyos.wish", "buckyos.block-def", "buckyos.dir"]),
    ("data.pin", &["buckyos.table-source", "buckyos.richtext", "buckyos.record", "buckyos.asset-ref", "buckyos.annotation", "buckyos.wish", "buckyos.block-def", "buckyos.dir"]),
    ("dir.set_member", &["buckyos.dir"]),
    ("dir.link", &["buckyos.dir"]),
    ("dir.remove_member", &["buckyos.dir"]),
    ("dir.replace", &["buckyos.dir"]),
    ("table.put_footprint", &["buckyos.table-source"]),
    ("table.import_footprint", &["buckyos.table-source"]),
    ("table.insert_records", &["buckyos.table-source"]),
    ("table.delete_records", &["buckyos.table-source"]),
    ("table.set_values", &["buckyos.table-source"]),
    ("table.unset_values", &["buckyos.table-source"]),
    ("table.set_body", &["buckyos.table-source"]),
    ("table.add_field", &["buckyos.table-source"]),
    ("table.update_field", &["buckyos.table-source"]),
    ("table.delete_field", &["buckyos.table-source"]),
    ("table.add_option", &["buckyos.table-source"]),
    ("table.update_option", &["buckyos.table-source"]),
    ("table.delete_option", &["buckyos.table-source"]),
    ("table.migrate_field", &["buckyos.table-source"]),
    ("richtext.apply_update", &["buckyos.richtext"]),
    ("richtext.insert_blocks", &["buckyos.richtext"]),
    ("richtext.replace_block", &["buckyos.richtext"]),
    ("richtext.delete_blocks", &["buckyos.richtext"]),
    ("richtext.move_block", &["buckyos.richtext"]),
    ("table.restore_records", &["buckyos.table-source"]),
    ("table.restore_field", &["buckyos.table-source"]),
    ("table.restore_migration", &["buckyos.table-source"]),
    ("data.restore_owns", &[]),
    ("entity.purge", &[]),
    ("system.ensure", &[]),
];

/// The operations an entity of `type_id` accepts (`meta.ops`).
pub fn operations_for(type_id: &str) -> Vec<&'static str> {
    OPERATION_TYPES.iter().filter(|(_, t)| t.iter().any(|x| *x == "*" || *x == type_id)).map(|(o, _)| *o).collect()
}

/// The operation catalogue: `(name, class, undo, capability)` — part of the
/// protocol (design doc §2.5.3). `schemas/operations.json` mirrors it.
pub const OPERATIONS: &[(&str, &str, &str, &str)] = &[
    ("entity.create", "create", "compensable", "structure"),
    ("entity.delete", "structural", "compensable", "delete"),
    ("entity.restore", "structural", "compensable", "delete"),
    ("entity.rename", "overwrite", "compensable", "structure"),
    ("entity.set_keys", "overwrite", "compensable", "update"),
    ("entity.unset_keys", "overwrite", "compensable", "update"),
    ("entity.set_props", "overwrite", "compensable", "update"),
    ("entity.set_write_policy", "overwrite", "compensable", "manage"),
    ("entity.set_derived", "merge", "compensable", "update"),
    ("tree.move", "merge", "compensable", "structure"),
    ("tree.place", "merge", "compensable", "structure"),
    ("tree.clone", "create", "compensable", "structure"),
    ("entity.clone", "create", "compensable", "structure"),
    ("data.pin", "merge", "compensable", "structure"),
    ("dir.set_member", "overwrite", "compensable", "append"),
    ("dir.link", "overwrite", "compensable", "append"),
    ("dir.remove_member", "overwrite", "compensable", "append"),
    ("dir.replace", "overwrite", "compensable", "update"),
    ("table.put_footprint", "overwrite", "compensable", "append"),
    ("table.import_footprint", "append", "compensable", "append"),
    ("table.insert_records", "append", "compensable", "append"),
    ("table.delete_records", "structural", "compensable", "delete"),
    ("table.set_values", "overwrite", "compensable", "update"),
    ("table.unset_values", "overwrite", "compensable", "update"),
    ("table.set_body", "overwrite", "compensable", "update"),
    ("table.add_field", "structural", "compensable", "structure"),
    ("table.update_field", "structural", "compensable", "structure"),
    ("table.delete_field", "structural", "compensable", "structure"),
    ("table.add_option", "structural", "compensable", "structure"),
    ("table.update_option", "structural", "compensable", "structure"),
    ("table.delete_option", "structural", "compensable", "structure"),
    ("table.migrate_field", "structural", "compensable", "structure"),
    ("richtext.apply_update", "merge", "session_local", "update"),
    ("richtext.insert_blocks", "overwrite", "compensable", "update"),
    ("richtext.replace_block", "overwrite", "compensable", "update"),
    ("richtext.delete_blocks", "overwrite", "compensable", "update"),
    ("richtext.move_block", "overwrite", "compensable", "update"),
    // internal: produced by the undo path only
    ("table.restore_records", "internal", "compensable", "delete"),
    ("table.restore_field", "internal", "compensable", "structure"),
    ("table.restore_migration", "internal", "compensable", "structure"),
    ("data.restore_owns", "internal", "compensable", "structure"),
    ("entity.purge", "internal", "none", "manage"),
    // the session service (第四期规划 §5.3): origins `session` / `source` and internal paths only
    ("system.ensure", "session", "none", "structure"),
];

/// Operations only the undo path / import may submit.
fn is_internal_op(name: &str) -> bool {
    matches!(name, "table.restore_records" | "table.restore_field" | "table.restore_migration" | "data.restore_owns" | "entity.purge")
}

/// `system.ensure { id }`: the `session` system folder under `data`, created the first time a session needs it
/// (第四期规划 §5.3, Q20). Only the session service submits it; an existing folder leaves nothing to do.
fn system_ensure(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["id"])?;
    let id = get_str(op, "id")?;
    if id != SESSION_ID {
        return Err(WsError::invalid_op("system.ensure creates the session folder only"));
    }
    if !(matches!(p.env.origin.as_str(), "session" | "source") || p.env.internal || p.env.import) {
        return Err(WsError::invalid_op("system.ensure is submitted by the session service"));
    }
    if p.ov.entity(id)?.is_some() {
        return Ok((op.clone(), Some(vec![])));
    }
    p.require(DATA_ID, Cap::Structure)?;
    let seq = p.seq();
    let mut row = system_container(SESSION_ID, "folder", Some("session"), Some("Session"));
    row.created_seq = seq;
    row.meta_rev = seq;
    row.content_rev = seq;
    row.life_rev = seq;
    for v in row.key_revs.values_mut() {
        *v = seq;
    }
    p.ov.put_edge(TreeEdge { child_id: id.to_string(), parent_id: DATA_ID.to_string(), order_key: "zx".to_string(), placement: None, struct_rev: seq });
    p.put_entity(row)?;
    p.touch(id, None, "created");
    Ok((op.clone(), Some(vec![])))
}

/// Tasks, responses and results change only through the session service (第四期规划 §5.2): `session.*` methods
/// check who may answer, claim or publish, then write them with origin `session`.
fn require_session_writer(p: &Planner, e: &EntityRow) -> WsResult<()> {
    if is_session_type(&e.type_id) && !(p.env.origin == "session" || p.env.internal || p.env.import) {
        return Err(WsError::sub(Code::InvalidOperation, "SESSION_ONLY", format!("{} is written by the session service", e.entity_id)));
    }
    Ok(())
}

/// Marker a purged entity keeps in its (otherwise emptied) payload.
pub const PURGED_KEY: &str = "#purged";

/// `entity.purge { entity_id }` (internal, the maintenance channel D19): a deleted entity gives up its
/// content and references for good — its resources become reclaimable at once and it can never be
/// restored (`RESOURCE_RECLAIMED`). Not compensable.
fn entity_purge(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id"])?;
    let id = get_str(op, "entity_id")?;
    let mut e = p.entity_opt(id)?.ok_or_else(|| WsError::not_found(format!("entity {id} not found")))?;
    if e.alive() {
        return Err(WsError::invalid_op(format!("entity {id} is not deleted")));
    }
    let seq = p.seq();
    let old = crate::types::entity_refs(&e)?;
    p.ov.set_refs(&old, &BTreeSet::new());
    for r in p.ov.refs_from(id)? {
        p.ov.del_ref(r);
    }
    e.payload = Map::new();
    e.payload.insert(PURGED_KEY.into(), json!(seq));
    e.key_revs = BTreeMap::new();
    e.derived = None;
    e.content_rev = seq;
    p.put_entity(e)?;
    p.touch(id, None, "purged");
    Ok((op.clone(), None))
}

/// Own data (内核架构改进 D05): a Block created in this Commit together with the data it shows, under the
/// canvas content folder, owns that data — unless the Block declares `data_ownership: "shared"`. The
/// `owns` edge is added beside `bind`; data of the data tree (inserted in data mode) is never owned. A control owns
/// the data of its `bindings` created with it the same way: a data control (to-do, calendar), a composite, an extension
/// Cell (控件 on_bind TODO §2.1: what its on_bind creates).
fn add_owns_edges(p: &mut Planner) -> WsResult<()> {
    let seq = p.seq();
    let created: Vec<EntityRow> = p
        .ov
        .entities
        .values()
        .filter(|e| e.created_seq == seq && e.alive())
        .filter(|e| e.type_id == TYPE_CELL || (e.type_id == TYPE_CONTAINER && (crate::types::is_data_control(container_kind(e)) || container_kind(e) == crate::types::COMPOSITE)))
        .cloned()
        .collect();
    for block in created {
        if block.payload.get("data_ownership").and_then(Value::as_str) == Some("shared") {
            continue;
        }
        let bound = block.payload.get("bindings").and_then(Value::as_object).into_iter().flat_map(|b| b.values()).flat_map(crate::types::binding_targets);
        let targets: Vec<&Value> = match block.type_id.as_str() {
            TYPE_CELL => block.payload.get("source_ref").into_iter().chain(bound).collect(),
            _ => bound.collect(),
        };
        for r in targets {
            let Some(target) = Some(r).filter(|r| crate::value::reference_is_local(r)).and_then(crate::value::reference_entity_id).map(str::to_string) else { continue };
            let Some(data) = p.ov.entity(&target)? else { continue };
            let detached = data.type_id == TYPE_ANNOTATION && data.key_rev("target") == seq && !data.payload.contains_key("target")
                && block.payload.get("view").is_some_and(|v| v["type"] == "note")
                && p.ov.base.entity(&target)?.is_some_and(|old| old.payload.contains_key("target"));
            if (data.created_seq != seq && !detached) || !data.alive() || !under_canvas_content(&p.ov, &target)? {
                continue;
            }
            p.ov.add_ref(RefEdge::local(&block.entity_id, "", "owns", &target));
        }
    }
    // a picture put into a text in the same Commit is that text's own
    let texts: Vec<String> = p.ov.richtexts.keys().cloned().collect();
    for text in texts {
        for r in p.ov.refs_from(&text)?.into_iter().filter(|r| r.kind == "embed" && r.dst_workspace_id.is_empty()) {
            if p.ov.entity(&r.dst_entity_id)?.is_some_and(|d| d.type_id == TYPE_ASSET && d.alive() && d.created_seq == seq) {
                p.ov.add_ref(RefEdge::local(&text, "", "owns", &r.dst_entity_id));
            }
        }
    }
    Ok(())
}

fn under_canvas_content(ctx: &dyn ReadCtx, id: &str) -> WsResult<bool> {
    is_under(ctx, id, CANVAS_CONTENT_ID)
}

/// Own data nobody shows any more goes with the last Block that showed it (D05): the data the
/// `doomed` entities bind that was ever owned (an `owns` edge from any Block, deleted ones included —
/// the index keeps them) and keeps no `bind` from an alive entity outside `doomed`. A rich text shows the pictures in
/// it (`embed`) the same way.
fn orphaned_own_data(p: &Planner, doomed: &BTreeSet<String>) -> WsResult<Vec<String>> {
    let mut out = Vec::new();
    let mut judged = BTreeSet::new();
    for src in doomed {
        for r in p.ov.refs_from(src)? {
            if !matches!(r.kind.as_str(), "bind" | "owns" | "embed") || !r.dst_workspace_id.is_empty() || r.dst_entity_id.is_empty() || doomed.contains(&r.dst_entity_id)
                || !judged.insert(r.dst_entity_id.clone()) {
                continue;
            }
            let Some(data) = p.ov.entity(&r.dst_entity_id)? else { continue };
            if !data.alive() {
                continue;
            }
            let (mut owned, mut shown) = (false, false);
            for b in p.ov.refs_to(&r.dst_entity_id)? {
                if b.kind == "owns" {
                    owned = true;
                } else if matches!(b.kind.as_str(), "bind" | "embed") && !doomed.contains(&b.src_entity_id) && p.ov.entity(&b.src_entity_id)?.is_some_and(|s| s.alive()) {
                    shown = true;
                    break;
                }
            }
            if data.type_id == TYPE_ANNOTATION && data.payload.get("target").and_then(|t| t["entity_id"].as_str())
                .map(|id| p.ov.entity(id)).transpose()?.flatten().is_some_and(|t| t.type_id == TYPE_CELL) {
                continue;
            }
            if owned && !shown {
                out.push(r.dst_entity_id.clone());
            }
        }
    }
    Ok(out)
}

/// `data.pin { entity_id }`: the data stops being any Block's own (its `owns` edges go); it is shared
/// data of the data tree from now on and never follows a Block's deletion.
fn data_pin(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let e = p.entity_alive(id)?;
    p.require(id, Cap::Structure)?;
    if !p.check_rev_opt(op.get("expect"), e.meta_rev, None, id, None, || None)? {
        return Ok((op.clone(), None));
    }
    let owners: Vec<String> = p.ov.refs_to(id)?.into_iter().filter(|r| r.kind == "owns").map(|r| r.src_entity_id).collect();
    for o in &owners {
        p.ov.del_ref(RefEdge::local(o, "", "owns", id));
    }
    p.touch(id, None, "pinned");
    let inverse = json!({ "op": "data.restore_owns", "entity_id": id, "owners": owners });
    Ok((op.clone(), Some(vec![inverse])))
}

fn data_restore_owns(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "owners"])?;
    let id = get_str(op, "entity_id")?;
    p.entity_alive(id)?;
    let owners: Vec<String> = op.get("owners").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    for o in &owners {
        if p.ov.entity(o)?.is_some_and(|s| s.alive()) {
            p.ov.add_ref(RefEdge::local(o, "", "owns", id));
        }
    }
    p.touch(id, None, "pinned");
    Ok((op.clone(), Some(vec![json!({ "op": "data.pin", "entity_id": id })])))
}

fn member_sel(name: &str) -> Option<Value> {
    Some(json!({ "kind": "folder_member", "name": name }))
}

/// The directory an operation writes: alive, a `buckyos.dir` that is not mounted on a folder, `cap` on it (`append`:
/// its own members only, see [`dir_may_change`]), locked by this session when its policy asks for it. Returns the row
/// and its member map.
fn dir_target(p: &mut Planner, id: &str, cap: Cap) -> WsResult<(EntityRow, Map<String, Value>)> {
    let e = p.entity_alive(id)?;
    if e.type_id != TYPE_DIR {
        return Err(WsError::invalid_op(format!("{id} is not a directory")));
    }
    if let Some(d) = e.degraded() {
        return Err(WsError::new(Code::UnsupportedVersion, format!("directory {id} cannot be edited ({d})")));
    }
    if crate::types::dir_mount(&e).is_some() {
        return Err(WsError::sub(Code::InvalidOperation, "DIR_MOUNTED", format!("{id} is mounted on a folder: its files change through the workspace's directory routes"))
            .with_data(json!({ "entity_id": id })));
    }
    if cap == Cap::Append && p.can(id, Cap::Update)? {
        // `update` moves any member
    } else {
        p.require(id, cap)?;
    }
    crate::types::require_source_writable(p, &e)?;
    p.need_lock(&e);
    let members = e.payload.get("members").and_then(Value::as_object).cloned().unwrap_or_default();
    Ok((e, members))
}

/// Write the member map back: validation, references, revisions, touch.
fn dir_write(p: &mut Planner, before: &EntityRow, mut e: EntityRow, members: Map<String, Value>, changed: &[String]) -> WsResult<()> {
    let seq = p.seq();
    let mut links = before.payload.get("links").and_then(Value::as_object).cloned().unwrap_or_default();
    for name in changed {
        let next = members.get(name).and_then(|m| m["object_id"].as_str());
        let old = before.payload.get("members").and_then(|m| m.get(name)).and_then(|m| m["object_id"].as_str());
        if next != old {
            links.remove(name);
            if let Some((_, Some(link))) = next.and_then(|oid| p.dir_removed.get(oid)) {
                links.insert(name.clone(), link.clone());
            }
        }
    }
    if !links.is_empty() || before.payload.contains_key("links") {
        e.payload.insert("links".into(), Value::Object(links));
        e.key_revs.insert("links".into(), seq);
    }
    e.payload.insert("members".into(), Value::Object(members));
    crate::types::validate_dir(p, &mut e)?;
    for name in changed {
        e.key_revs.insert(format!("m:{name}"), seq);
        p.touch(&e.entity_id, member_sel(name), "value");
    }
    e.key_revs.insert("members".into(), seq);
    e.content_rev = seq;
    let old = crate::types::entity_refs(before)?;
    let new = crate::types::entity_refs(&e)?;
    p.ov.set_refs(&old, &new);
    p.put_entity(e)?;
    Ok(())
}

/// The service fills who added a member (目录控件 C1); undo, import and replay keep what was recorded.
fn dir_service_fills(p: &Planner) -> bool {
    !(p.env.internal || p.env.import || p.env.replay)
}

/// Changing or removing member `name` (`old`): `update` on the directory moves any member, `append` only the caller's
/// own (§3.1, Q1). A member nobody is recorded for (added before uploaders were recorded) is the owner's.
fn dir_may_change(p: &Planner, id: &str, name: &str, old: &Value) -> WsResult<()> {
    if !dir_service_fills(p) || p.can(id, Cap::Update)? || crate::types::member_added_by(old) == Some(p.env.principal.as_str()) {
        return Ok(());
    }
    Err(WsError::denied(format!("{name} was added by someone else: changing it needs update on {id}"))
        .with_data(json!({ "entity_id": id, "name": name, "added_by": crate::types::member_added_by(old) })))
}

/// A member as the service records it: a child directory needs `update`; a file or folder is recorded as added by the
/// writer, unless it is what this Commit took out of a directory (a rename or move: who added it stays) or the member
/// it replaces holds the same file or is the same folder.
fn dir_member_in(p: &Planner, id: &str, member: &Value, old: Option<&Value>) -> WsResult<Value> {
    let mut m = member.clone();
    if !dir_service_fills(p) {
        return Ok(m);
    }
    let Some(o) = m.as_object_mut() else { return Ok(m) };
    o.remove("added_by");
    o.remove("added_at");
    let by = match o.get("kind").and_then(Value::as_str) {
        Some("dir") => {
            p.require(id, Cap::Update)?;
            return Ok(m);
        }
        Some("file") => {
            let oid = o.get("object_id").and_then(Value::as_str).unwrap_or("");
            let same = old.filter(|x| x["kind"] == json!("file") && x["object_id"].as_str() == Some(oid));
            let prev = p.dir_removed.get(oid).map(|x| &x.0).or(same);
            let at = prev.and_then(|m| m.get("added_at")).cloned().unwrap_or_else(|| json!(p.env.now));
            o.insert("added_at".into(), at);
            prev.and_then(crate::types::member_added_by).map(str::to_string)
        }
        Some("folder") => old.filter(|x| x["kind"] == json!("folder")).and_then(crate::types::member_added_by).map(str::to_string),
        _ => return Ok(m),
    };
    o.insert("added_by".into(), json!(by.unwrap_or_else(|| p.env.principal.clone())));
    Ok(m)
}

fn dir_link(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "name", "link", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let name = get_str(op, "name")?;
    crate::types::check_member_name(name)?;
    let mut e = p.entity_alive(id)?;
    if e.type_id != TYPE_DIR {
        return Err(WsError::invalid_op("expected directory"));
    }
    crate::types::require_source_writable(p, &e)?;
    p.need_lock(&e);
    let file = e.payload.get("members").and_then(|m| m.get(name)).filter(|m| m["kind"] == "file");
    let mounted = crate::types::dir_mount(&e).is_some();
    if !mounted && file.is_none() {
        return Err(WsError::not_found("missing file"));
    }
    if !p.can(id, Cap::Update)? {
        p.require(id, Cap::Append)?;
        let by = file.and_then(crate::types::member_added_by).or_else(|| e.payload.get("mount_uploads")?.get(name)?.as_str());
        if by != Some(&p.env.principal) {
            return Err(WsError::denied("changing another member's links needs update"));
        }
    }
    let key = format!("m:{name}");
    let mut links = e.payload.get("links").and_then(Value::as_object).cloned().unwrap_or_default();
    let old = links.remove(name).unwrap_or(Value::Null);
    if !p.check_rev(op.get("expect"), e.key_rev(&key), None, id, member_sel(name), || Some(old.clone()))? {
        return Ok((op.clone(), None));
    }
    let link = op.get("link").ok_or_else(|| WsError::invalid_op("link required"))?;
    if !link.is_null() {
        crate::types::validate_photo_link(link)?;
        if dir_service_fills(p) {
            for r in ["place", "item"].into_iter().filter_map(|k| link.get(k)) {
                let table = r["entity_id"].as_str().unwrap();
                p.require(table, Cap::Read)?;
                if !p.ov.record(table, r["selector"]["record_id"].as_str().unwrap())?.is_some_and(|r| r.alive()) {
                    return Err(WsError::not_found("missing linked record"));
                }
            }
        }
        links.insert(name.into(), link.clone());
    }
    if links.len() > crate::types::MAX_DIR_MEMBERS {
        return Err(WsError::limit("too many file links"));
    }
    let seq = p.seq();
    e.payload.insert("links".into(), Value::Object(links));
    e.key_revs.insert("links".into(), seq);
    e.key_revs.insert(key, seq);
    e.content_rev = seq;
    p.touch(id, member_sel(name), "value");
    p.put_entity(e)?;
    Ok((op.clone(), Some(vec![json!({"op":"dir.link","entity_id":id,"name":name,"link":old,"expect":{"rev":seq}})])))
}

fn restore_links(before: &EntityRow, names: &[String], inverse: Value, seq: u64) -> Vec<Value> {
    let mut operations = vec![inverse];
    if let Some(links) = before.payload.get("links") {
        for name in names {
            if let Some(link) = links.get(name) {
                operations.push(json!({"op":"dir.link","entity_id":before.entity_id,"name":name,"link":link,"expect":{"rev":seq}}));
            }
        }
    }
    operations
}

/// `dir.set_member { entity_id, name, member, expect }`: add or replace one member; `expect` is the member's
/// cell (`{ rev: 0 }` for a new name). Replacing a member someone else added needs `update`.
fn dir_set_member(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "name", "member", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let name = get_str(op, "name")?;
    crate::types::check_member_name(name)?;
    let (before, mut members) = dir_target(p, id, Cap::Append)?;
    let old = members.get(name).cloned();
    if !p.check_rev(op.get("expect"), before.key_rev(&format!("m:{name}")), None, id, member_sel(name), || old.clone())? {
        return Ok((op.clone(), None));
    }
    if let Some(o) = &old {
        dir_may_change(p, id, name, o)?;
    }
    let member = op.get("member").cloned().filter(Value::is_object).ok_or_else(|| WsError::invalid_schema("member must be an object").at("/member"))?;
    let member = dir_member_in(p, id, &member, old.as_ref())?;
    members.insert(name.to_string(), member.clone());
    let seq = p.seq();
    dir_write(p, &before, before.clone(), members, &[name.to_string()])?;
    let inverse = match old {
        Some(m) => json!({ "op": "dir.set_member", "entity_id": id, "name": name, "member": m, "expect": { "rev": seq } }),
        None => json!({ "op": "dir.remove_member", "entity_id": id, "name": name, "expect": { "rev": seq } }),
    };
    let mut norm = op.clone();
    norm["member"] = member;
    Ok((norm, Some(restore_links(&before, &[name.to_string()], inverse, seq))))
}

/// `dir.remove_member { entity_id, name, expect }`. Removing a member someone else added needs `update`.
fn dir_remove_member(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "name", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let name = get_str(op, "name")?;
    let (before, mut members) = dir_target(p, id, Cap::Append)?;
    let Some(old) = members.remove(name) else { return Err(WsError::not_found(format!("member {name} is not in {id}"))) };
    if !p.check_rev(op.get("expect"), before.key_rev(&format!("m:{name}")), None, id, member_sel(name), || Some(old.clone()))? {
        return Ok((op.clone(), None));
    }
    dir_may_change(p, id, name, &old)?;
    if let Some(oid) = old["object_id"].as_str() {
        p.dir_removed.insert(oid.to_string(), (old.clone(), before.payload.get("links").and_then(|l| l.get(name)).cloned()));
    }
    let seq = p.seq();
    dir_write(p, &before, before.clone(), members, &[name.to_string()])?;
    let inverse = json!({ "op": "dir.set_member", "entity_id": id, "name": name, "member": old, "expect": { "rev": seq } });
    Ok((op.clone(), Some(restore_links(&before, &[name.to_string()], inverse, seq))))
}

/// `dir.replace { entity_id, members, expect }`: the whole map at once (a switch to another DirObject), with `update`;
/// `expect` is the directory's `content_rev`. A file the map held before keeps who added it.
fn dir_replace(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "members", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let (before, old) = dir_target(p, id, Cap::Update)?;
    if !p.check_rev(op.get("expect"), before.content_rev, None, id, None, || Some(Value::Object(old.clone())))? {
        return Ok((op.clone(), None));
    }
    let given = op.get("members").and_then(Value::as_object).cloned().ok_or_else(|| WsError::invalid_schema("members must be an object").at("/members"))?;
    for (name, m) in &old {
        if let Some(oid) = m["object_id"].as_str() {
            p.dir_removed.entry(oid.to_string()).or_insert_with(|| (m.clone(), before.payload.get("links").and_then(|l| l.get(name)).cloned()));
        }
    }
    let mut members = Map::new();
    for (name, m) in &given {
        members.insert(name.clone(), dir_member_in(p, id, m, old.get(name))?);
    }
    let mut changed: Vec<String> = old.keys().chain(members.keys()).cloned().collect();
    changed.sort();
    changed.dedup();
    let seq = p.seq();
    dir_write(p, &before, before.clone(), members.clone(), &changed)?;
    let inverse = json!({ "op": "dir.replace", "entity_id": id, "members": Value::Object(old), "expect": { "rev": seq } });
    let mut norm = op.clone();
    norm["members"] = Value::Object(members);
    Ok((norm, Some(restore_links(&before, &changed, inverse, seq))))
}

/// `entity.clone { entity_id, new_entity_id, parent_id, order_key, name?, placement? }`: a deep copy of a
/// data entity (payload, table fields and live records, rich text content as a new lineage) — the one
/// place copy semantics live (D05): the Desktop and Agents clone own data through it. Record bodies and
/// children are not copied; generation records are not carried over.
fn entity_clone(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "new_entity_id", "parent_id", "order_key", "name", "placement"])?;
    clone_data(p, op, &BTreeMap::new(), false)
}

/// `ids`: what was copied before it, which its references follow. `fresh`: a table keeps its fields without the records,
/// a rich text starts empty.
fn clone_data(p: &mut Planner, op: &Value, ids: &BTreeMap<String, String>, fresh: bool) -> OpResult {
    let id = get_str(op, "entity_id")?;
    let new_id = get_str(op, "new_entity_id")?;
    let src = p.entity_alive(id)?;
    if !p.access.can_read(&p.ov, &src)? {
        return Err(WsError::not_found(format!("entity {id} not found")));
    }
    if crate::access::direct_grants_only(&src) {
        return Err(WsError::denied("private sources cannot be cloned into shared data"));
    }
    if is_system_id(id) || src.type_id == TYPE_CONTAINER || src.type_id == TYPE_CELL {
        return Err(WsError::invalid_op("entity.clone copies data entities; Blocks and containers are copied by creating them"));
    }
    let mut payload = src.payload.clone();
    let payload = match src.type_id.as_str() {
        TYPE_RECORD => crate::types::record_nested(&payload),
        TYPE_RICHTEXT => {
            let rt = p.ov.richtext(id)?.ok_or_else(|| WsError::invalid_op("rich text state missing"))?;
            let mut payload = if fresh { json!({}) } else { json!({ "content": rt.meta.ast }) };
            remap_ids(&mut payload, ids);
            payload
        }
        TYPE_TABLE => {
            payload.remove("source_ref");
            // what points into the table itself follows the copy (树形表格 TODO H1): a parent field, a base date kept in
            // one of its own records
            if payload.get("base_date").and_then(|b| b["ref"]["entity_id"].as_str()) == Some(id) {
                payload["base_date"]["ref"]["entity_id"] = json!(new_id);
            }
            let fields: Vec<Value> = p.ov.fields(id)?.into_iter().filter(|f| f.alive()).map(|f| {
                let mut v = f.def.to_value();
                v["order_key"] = json!(f.order_key);
                if f.def.ref_table.as_deref() == Some(id) {
                    v["ref_table"] = json!(new_id);
                } else {
                    remap_ids(&mut v, ids);
                }
                v
            }).collect();
            payload.insert("fields".into(), Value::Array(fields));
            Value::Object(payload)
        }
        TYPE_WISH => {
            for k in ["last_run", "analysis", "history"] {
                payload.remove(k);
            }
            // a macro is made for its wish; what an Agent may update goes with the request
            let program = payload.remove("program").filter(|p| p["language"] == crate::wish::LANGUAGE_AGENT);
            let mut payload = Value::Object(payload);
            remap_ids(&mut payload, ids);
            if let Some(mut program) = program {
                remap_ids(&mut program["manifest"], ids);
                program["digest"] = json!(crate::wish::macro_digest("", &program["manifest"]));
                payload["program"] = program;
            }
            payload
        }
        TYPE_ANNOTATION => {
            payload.remove("author");
            payload.remove("reaction_order");
            Value::Object(payload)
        }
        TYPE_DIR => {
            if payload.remove("mount").is_some() { payload.remove("links"); }
            payload.remove("mount_uploads");
            Value::Object(payload)
        }
        _ => Value::Object(payload),
    };
    let mut create = json!({ "op": "entity.create", "entity_id": new_id, "type_id": src.type_id, "schema_version": src.schema_version,
                             "parent_id": op["parent_id"], "order_key": op["order_key"], "payload": payload });
    for k in ["name", "placement"] {
        if let Some(v) = op.get(k) {
            create[k] = v.clone();
        }
    }
    let (_, inverse) = entity_create(p, &create)?;
    if src.type_id == TYPE_TABLE && !fresh {
        let own: Vec<String> = p.ov.fields(id)?.into_iter().filter(|f| f.alive() && f.def.ref_table.as_deref() == Some(id)).map(|f| f.field_id).collect();
        let mut records = Vec::new();
        p.ov.scan_records(id, &mut |r| {
            if r.alive() {
                let mut values = r.values.clone();
                values.values_mut().for_each(|v| remap_ids(v, ids));
                for f in &own {
                    if let Some(v) = values.get_mut(f).filter(|v| v["entity_id"] == json!(id)) {
                        v["entity_id"] = json!(new_id);
                    }
                }
                let mut rec = json!({ "record_id": r.record_id, "values": values });
                if !r.meta.is_empty() {
                    rec["meta"] = Value::Object(r.meta.clone());
                }
                records.push(rec);
            }
            Ok(true)
        })?;
        if !records.is_empty() {
            crate::plan_table::dispatch(p, "table.insert_records", &json!({ "op": "table.insert_records", "source_id": new_id, "records": records }))?;
        }
    }
    let mut norm = op.clone();
    norm["cloned_from_rev"] = json!(src.content_rev);
    Ok((norm, inverse))
}

/// The id a copy of `old` gets in a `tree.clone` seeded with `seed`: the same request plans the same ids everywhere.
pub fn clone_id(seed: &str, old: &str) -> String {
    format!("c{}", &sha256_hex(format!("{seed}\n{old}").as_bytes())[..26])
}

/// Where a definition names another entity: references and bindings (a Block's `source_ref`, connector ends, note anchors,
/// record bodies and values — a record reference names its table, the parent of a tree table's record that table itself —,
/// a table's `base_date.ref`, rich text links, dependencies), a Surface's content folder and its way back, a wish's output,
/// a selector's Cell, what a button gives a front-end macro, a result's wish, the table a record reference field points
/// into (`ref_table`).
const ID_KEYS: &[&str] = &["entity_id", "content_folder_id", "surface_id", "container_id", "cell_id", "wish_id", "ref_table", "default_surface"];

/// Every entity id `v` names, as `ids` maps it; another Workspace's references (`workspace_id`) are left as they are.
pub fn remap_ids(v: &mut Value, ids: &BTreeMap<String, String>) {
    match v {
        Value::Object(o) if !o.contains_key("workspace_id") => {
            for (k, x) in o.iter_mut() {
                match x {
                    Value::String(id) if ID_KEYS.contains(&k.as_str()) => {
                        if let Some(n) = ids.get(id.as_str()) {
                            *id = n.clone();
                        }
                    }
                    _ => remap_ids(x, ids),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| remap_ids(x, ids)),
        _ => {}
    }
}

/// `tree.clone { source_id, parent_id, order_key?, placement?, slot?, content?: "private", id_seed?, title?, params? }`
/// (扩展控件 P1, Q17): a deep copy of a Block subtree — a Cell, a group or a control with everything under it — or of a
/// canvas, or a canvas folder with its canvases, under `parent_id`, in one operation the service, the WASM replica and an
/// offline client plan alike. Every copy gets the id `clone_id(id_seed, old id)` (`id_seed` defaults to
/// `<seq>.<op index>`; a client passes its own to know the ids beforehand); parents, order and placements carry over,
/// `slot`s too, and the root takes `order_key` (default: last), `placement` and `slot` (`null` drops it) when given.
/// `def_ref` is kept: instances share their definition, and macros are shared as well. Data a copied Block owns (`owns`,
/// `content: "private"`) is cloned with `entity.clone` into the target Surface's content folder and the copy's
/// `source_ref` / `bindings` follow it (the copy owns the clone); data bound from elsewhere stays shared. A connector
/// inside the subtree is copied when each bound end is in the subtree (rebound to the copies) and left out when one
/// crosses its border.
///
/// A canvas gets a content folder of its own; what its Blocks show from the original's is cloned into it, unless the Block
/// says `data_ownership: "shared"`, and starts empty where it says `"fresh"`. Macros stay shared; a wish the Agent carries
/// out without one is copied, reading and updating the copied tables. References between copied canvases follow the
/// copies. `title` names the root, `params` sets the defaults of the page parameters the copied canvases declare.
///
/// Rights: `structure` on the target, `read` on the source. The normalized operation records `id_seed` and
/// `new_ids { <old>: <new> }` (data clones included); the Commit result lists them.
fn tree_clone(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "parent_id", "order_key", "placement", "slot", "content", "id_seed", "new_ids", "title", "params"])?;
    let source_id = get_str(op, "source_id")?;
    let parent_id = get_str(op, "parent_id")?;
    if op.get("content").is_some_and(|c| c != "private") {
        return Err(WsError::invalid_op("content must be \"private\" (owned data is cloned, shared data stays shared)"));
    }
    let seed = match op.get("id_seed") {
        None | Some(Value::Null) => format!("{}.{}", p.env.seq, p.op_index),
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 64 => s.clone(),
        Some(_) => return Err(WsError::invalid_schema("id_seed must be a string of 1…64 bytes").at("/id_seed")),
    };
    let src = p.entity_alive(source_id)?;
    if !p.access.can_read(&p.ov, &src)? {
        return Err(WsError::not_found(format!("entity {source_id} not found")));
    }
    let canvas = src.type_id == TYPE_CONTAINER && (container_kind(&src) == "surface" || is_canvas_folder(&p.ov, &src)?);
    if is_system_id(source_id) || !(canvas || src.type_id == TYPE_CELL || crate::types::is_block_container(&src)) {
        return Err(WsError::invalid_op("tree.clone copies a Block, a group, a control, a canvas or a canvas folder with its subtree"));
    }
    if !canvas && (op.get("title").is_some() || op.get("params").is_some()) {
        return Err(WsError::invalid_op("title and params belong to a copied canvas"));
    }
    // the subtree, parents first; another person's personal entities are not the caller's to copy
    let mut rows = vec![src.clone()];
    alive_descendants(p, source_id, &mut rows)?;
    rows.retain(|r| p.access.sees_scope(r));
    if canvas {
        for r in &rows {
            if !p.access.can_read(&p.ov, r)? {
                return Err(WsError::denied("a canvas in this folder is not yours to read"));
            }
        }
    }
    let inside: BTreeSet<String> = rows.iter().map(|r| r.entity_id.clone()).collect();
    let crosses = |r: &EntityRow| {
        crate::types::is_connector(&r.type_id, &r.payload)
            && ["start", "end"].iter().any(|k| r.payload.get(*k).and_then(|b| b.get("entity_id")).and_then(Value::as_str).is_some_and(|id| !inside.contains(id)))
    };
    rows.retain(|r| !crosses(r));
    let mut ids: BTreeMap<String, String> = rows.iter().map(|r| (r.entity_id.clone(), clone_id(&seed, &r.entity_id))).collect();
    let mut inverse = Vec::new();
    let (tree, blocks): (Vec<EntityRow>, Vec<EntityRow>) = rows.into_iter().partition(|r| r.type_id == TYPE_CONTAINER && matches!(container_kind(r), "surface" | "folder"));
    // the canvases with their content folders
    let mut folders: BTreeMap<String, String> = BTreeMap::new();
    for r in &tree {
        let Some(folder) = r.payload.get("content_folder_id").and_then(Value::as_str) else { continue };
        let new_id = clone_id(&seed, folder);
        let title = op.get("title").filter(|_| r.entity_id == source_id).or(r.payload.get("title")).cloned();
        let last = p.ov.children(CANVAS_CONTENT_ID)?.last().map(|e| e.order_key.clone());
        let mut payload = json!({ "kind": "folder", "system": "surface_content", "surface_id": ids[&r.entity_id] });
        if let Some(t) = title {
            payload["title"] = t;
        }
        let (_, inv) = entity_create(p, &json!({ "op": "entity.create", "entity_id": new_id, "type_id": TYPE_CONTAINER, "parent_id": CANVAS_CONTENT_ID,
            "order_key": crate::order_key::order_key_between(last.as_deref(), None)?, "payload": payload }))?;
        inverse.push(inv.unwrap_or_default());
        folders.insert(folder.to_string(), new_id.clone());
        ids.insert(folder.to_string(), new_id);
    }
    let mut unset: BTreeSet<&str> = op.get("params").and_then(Value::as_object).into_iter().flat_map(|o| o.keys()).map(String::as_str).collect();
    if op.get("params").is_some_and(|v| !v.is_object()) {
        return Err(WsError::invalid_schema("params must be an object").at("/params"));
    }
    for r in &tree {
        let mut payload = r.payload.clone();
        if let Some(title) = op.get("title").filter(|_| r.entity_id == source_id) {
            payload.insert("title".into(), title.clone());
        }
        if let Some(params) = payload.get_mut("config").and_then(|c| c.get_mut("params")) {
            let declared: BTreeSet<String> = params["definitions"].as_array().into_iter().flatten().filter_map(|d| d["id"].as_str()).map(str::to_string).collect();
            for (id, value) in op.get("params").and_then(Value::as_object).into_iter().flatten().filter(|(id, _)| declared.contains(*id)) {
                params["defaults"][id] = value.clone();
                unset.remove(id.as_str());
            }
        }
        inverse.push(copy_row(p, op, r, payload, &ids)?);
    }
    if let Some(id) = unset.first() {
        return Err(WsError::invalid_op(format!("no copied canvas declares the parameter {id}")));
    }
    // own data of the copied Blocks: cloned next to the target Surface's other own data
    let mut owned: Vec<String> = Vec::new();
    let mut fresh: BTreeSet<String> = BTreeSet::new();
    for r in &blocks {
        let ownership = r.payload.get("data_ownership").and_then(Value::as_str);
        for e in p.ov.refs_from(&r.entity_id)? {
            if !e.dst_workspace_id.is_empty() || !(e.kind == "owns" || canvas && e.kind == "bind" && ownership != Some("shared")) {
                continue;
            }
            let Some(d) = p.ov.entity(&e.dst_entity_id)?.filter(|d| d.alive()) else { continue };
            if canvas && (!is_canvas_data(&d) || home_folder(p, &d.entity_id)?.is_none_or(|f| !folders.contains_key(&f))) {
                continue;
            }
            if ownership == Some("fresh") {
                fresh.insert(d.entity_id.clone());
            }
            if !owned.contains(&d.entity_id) {
                owned.push(d.entity_id);
            }
        }
    }
    let mut inverse_data = Vec::new();
    if !owned.is_empty() {
        let shared_folder = match (canvas, surface_of(&p.ov, parent_id)?.and_then(|s| s.payload.get("content_folder_id").and_then(Value::as_str).map(str::to_string))) {
            (true, _) => None,
            (_, Some(f)) => Some(f),
            _ => Some(p.ov.edge(&owned[0])?.map(|e| e.parent_id).ok_or_else(|| WsError::invalid_op("owned data has no folder"))?),
        };
        // a table after the tables its records refer to, a wish after what it reads
        while !owned.is_empty() {
            let mut next = 0;
            for (i, id) in owned.iter().enumerate() {
                let reads = p.ov.entity(id)?.filter(|e| e.type_id == TYPE_WISH).and_then(|e| e.payload.get("inputs").cloned());
                let waits = p.ov.fields(id)?.into_iter().any(|f| f.alive() && f.def.ref_table.as_ref().is_some_and(|t| t != id && owned.contains(t)))
                    || reads.iter().flat_map(|i| i.as_array()).flatten().any(|i| i["entity_id"].as_str().is_some_and(|t| owned.iter().any(|o| o == t)));
                if !waits {
                    next = i;
                    break;
                }
            }
            let data_id = owned.remove(next);
            let folder = match &shared_folder {
                Some(f) => f.clone(),
                None => home_folder(p, &data_id)?.and_then(|f| folders.get(&f).cloned()).ok_or_else(|| WsError::invalid_op("owned data has no folder"))?,
            };
            let last = p.ov.children(&folder)?.last().map(|e| e.order_key.clone());
            let new_id = clone_id(&seed, &data_id);
            let mut clone = json!({ "op": "entity.clone", "entity_id": data_id, "new_entity_id": new_id, "parent_id": folder,
                "order_key": crate::order_key::order_key_between(last.as_deref(), None)? });
            if canvas {
                if let Some(row) = p.ov.entity(&data_id)? {
                    if let Some(n) = row.name.as_deref().filter(|n| !crate::naming::entity_follows(&row) && !n.is_empty()) {
                        if !p.name_taken(&folder, n, "", SCOPE_SHARED)? {
                            clone["name"] = json!(n);
                        }
                    }
                }
            }
            let (_, inv) = clone_data(p, &clone, &ids, fresh.contains(&data_id))?;
            inverse_data.extend(inv.unwrap_or_default());
            ids.insert(data_id, new_id);
        }
    }
    let mut inverse_blocks = Vec::new();
    for r in &blocks {
        inverse_blocks.extend(copy_row(p, op, r, r.payload.clone(), &ids)?);
    }
    inverse_blocks.reverse();
    inverse_blocks.extend(inverse_data);
    inverse_blocks.extend(inverse.into_iter().rev().flatten());
    let mut norm = op.clone();
    norm["id_seed"] = json!(seed);
    norm["new_ids"] = json!(ids);
    Ok((norm, Some(inverse_blocks)))
}

/// What a canvas shows and a copy of it may get a copy of: not its macros or definitions, which are shared.
fn is_canvas_data(e: &EntityRow) -> bool {
    matches!(e.type_id.as_str(), TYPE_TABLE | TYPE_RICHTEXT | TYPE_RECORD | TYPE_ASSET | TYPE_ANNOTATION) || e.type_id == TYPE_WISH && crate::wish::is_agent_only(&e.payload)
}

/// The canvas content folder `id` lies in.
fn home_folder(p: &Planner, id: &str) -> WsResult<Option<String>> {
    let mut at = id.to_string();
    for step in ancestors(&p.ov, id) {
        let step = step?;
        if step == CANVAS_CONTENT_ID {
            return Ok(Some(at));
        }
        at = step;
    }
    Ok(None)
}

/// Create the copy of one entity of a `tree.clone`: the root goes where the operation says, the rest under its parent's
/// copy.
fn copy_row(p: &mut Planner, op: &Value, r: &EntityRow, payload: JsonMap, ids: &BTreeMap<String, String>) -> WsResult<Vec<Value>> {
    let root = r.entity_id == get_str(op, "source_id")?;
    let edge = p.ov.edge(&r.entity_id)?.ok_or_else(|| WsError::invalid_op("entity has no tree edge"))?;
    let mut payload = Value::Object(payload);
    let kept = (payload["data_ownership"] == "shared").then(|| (payload["source_ref"].clone(), payload["bindings"].clone()));
    remap_ids(&mut payload, ids);
    if let Some((source, bindings)) = kept {
        for (key, value) in [("source_ref", source), ("bindings", bindings)] {
            if !value.is_null() {
                payload[key] = value;
            }
        }
    }
    let mut create = json!({ "op": "entity.create", "entity_id": ids[&r.entity_id], "type_id": r.type_id, "schema_version": r.schema_version });
    if root {
        let parent_id = get_str(op, "parent_id")?;
        create["parent_id"] = json!(parent_id);
        create["order_key"] = match op.get("order_key").filter(|v| !v.is_null()) {
            Some(k) => k.clone(),
            None => json!(crate::order_key::order_key_between(p.ov.children(parent_id)?.last().map(|e| e.order_key.as_str()), None)?),
        };
        if let Some(pl) = op.get("placement").filter(|v| !v.is_null()).cloned().or(edge.placement.clone()) {
            let mut pl = pl;
            if pl.get("viewport").is_some() && parent_id == edge.parent_id && op.get("placement").is_none_or(Value::is_null) {
                for k in ["dx", "dy"] {
                    pl["viewport"][k] = json!(pl["viewport"][k].as_f64().unwrap_or(0.0) + 16.0);
                }
            }
            create["placement"] = pl;
        }
        match (op.get("slot"), payload.as_object_mut()) {
            (Some(Value::Null), Some(o)) => {
                o.remove("slot");
            }
            (Some(s), Some(o)) => {
                o.insert("slot".into(), s.clone());
            }
            _ => {}
        }
        if let Some(n) = r.name.as_deref().filter(|_| op.get("title").is_none()) {
            if !p.name_taken(parent_id, n, "", &r.scope)? && !crate::naming::entity_follows(r) {
                create["name"] = json!(n);
            }
        }
    } else {
        create["parent_id"] = json!(ids.get(&edge.parent_id).ok_or_else(|| WsError::invalid_op("subtree parent missing"))?);
        create["order_key"] = json!(edge.order_key);
        if let Some(pl) = &edge.placement {
            create["placement"] = pl.clone();
        }
        if let Some(n) = &r.name {
            create["name"] = json!(n);
        }
    }
    if let Some(sid) = &r.schema_id {
        create["schema_id"] = json!(sid);
    }
    create["payload"] = payload;
    Ok(entity_create(p, &create)?.1.unwrap_or_default())
}

/// Plan a whole Commit. On success the returned overlay is the candidate state.
pub fn plan_commit<'a>(
    base: &'a dyn ReadCtx,
    req: &CommitRequest,
    env: &'a PlanEnv,
    access: &'a Access,
) -> Result<CommitPlan<'a>, CommitFailure> {
    let reject = |error: WsError, op_index: Option<usize>| CommitFailure::Rejected { error, op_index };
    if req.operations.is_empty() {
        return Err(reject(WsError::invalid_op("a commit needs at least one operation"), None));
    }
    if req.operations.len() > env.limits.max_ops {
        return Err(reject(WsError::limit(format!("more than {} operations", env.limits.max_ops)), None));
    }
    let mut p = Planner::new(base, env, access);
    p.viewport_protocol = !matches!(req.protocol_version.as_str(), "1.0" | "1.1" | "1.2");
    p.image_protocol = p.viewport_protocol && !matches!(req.protocol_version.as_str(), "1.3" | "1.4");
    check_preconditions(&mut p, &req.preconditions).map_err(|e| reject(e, None))?;
    let mut ops = Vec::with_capacity(req.operations.len());
    for (i, op) in req.operations.iter().enumerate() {
        p.begin_op(i);
        let name = op.get("op").and_then(Value::as_str).unwrap_or("");
        let result = if is_internal_op(name) && !env.internal && !(env.origin == "source" && name == "table.restore_records") {
            Err(WsError::invalid_op(format!("{name} is an internal operation")))
        } else {
            dispatch(&mut p, name, op)
        };
        match result {
            Ok((op, inverse)) => ops.push(PlannedOp { op, inverse, touched: std::mem::take(&mut p.touched) }),
            Err(e) if e.code.is_conflict() => {
                // a competing change (deleted target, stale schema): report with the collected conflicts
                let entity_id = e.data.as_ref().and_then(|d| d["entity_id"].as_str()).unwrap_or("").to_string();
                p.conflicts.push(Conflict {
                    op_index: i,
                    item_index: None,
                    code: e.code,
                    entity_id,
                    selector: e.data.as_ref().and_then(|d| d.get("selector").cloned()),
                    expected: Value::Null,
                    current: Value::Null,
                    current_value: None,
                    detail: Some(e.detail.clone()),
                });
                return Err(CommitFailure::Conflict(p.conflicts));
            }
            Err(e) => {
                // once a conflict is known, later errors are usually its consequence
                if !p.conflicts.is_empty() {
                    return Err(CommitFailure::Conflict(p.conflicts));
                }
                return Err(reject(e, Some(i)));
            }
        }
    }
    if !p.conflicts.is_empty() {
        return Err(CommitFailure::Conflict(p.conflicts));
    }
    if env.schema_checks && !env.replay {
        if let Some(clear) = crate::plan_table::selection_update(&p).map_err(|e| reject(e, None))? {
            if ops.len() >= env.limits.max_ops {
                return Err(reject(WsError::limit("no room to clear the selection"), None));
            }
            p.begin_op(ops.len());
            let (op, inverse) = dispatch(&mut p, "table.unset_values", &clear).map_err(|e| reject(e, None))?;
            if !p.conflicts.is_empty() { return Err(CommitFailure::Conflict(p.conflicts)); }
            ops.push(PlannedOp { op, inverse, touched: std::mem::take(&mut p.touched) });
        }
    }
    crate::standard::check_records(&p).map_err(|(e, i)| reject(e, Some(i)))?;
    if env.schema_checks {
        crate::tree::check_records(&p).map_err(|(e, i)| reject(e, Some(i)))?;
        crate::standard::check_base_dates(&p).map_err(|(e, i)| reject(e, Some(i)))?;
        crate::tableview::check_views(&p).map_err(|e| reject(e, None))?;
    }
    crate::types::check_open_targets(&p).map_err(|e| reject(e, None))?;
    crate::types::check_reading(&p).map_err(|e| reject(e, None))?;
    crate::types::check_note_walls(&p).map_err(|e| reject(e, None))?;
    check_viewport_edges(&p).map_err(|e| reject(e, None))?;
    crate::theme::check_themes(&p).map_err(|e| reject(e, None))?;
    add_owns_edges(&mut p).map_err(|e| reject(e, None))?;
    if env.import {
        check_deferred_refs(&p).map_err(|e| reject(e, None))?;
    }
    let mut comment_images = BTreeSet::new();
    for id in &p.comment_images {
        let asset = &p.ov.entities[id];
        if !asset.alive() || asset.scope != SCOPE_SHARED || !crate::types::is_note_image(asset)
            || asset.payload.keys().any(|key| !matches!(key.as_str(), "object_id" | "file_name" | "image" | "media_type" | "size")) {
            return Err(reject(WsError::denied("comment only permits a note image"), None));
        }
        let parent = &p.ov.edges[id].parent_id;
        let attached = p.ov.refs_to(id).map_err(|e| reject(e, None))?.iter().any(|r| r.src_selector == "image_ref"
            && p.ov.entities.get(&r.src_entity_id).is_some_and(|note| note.alive() && note.created_seq == p.seq() && note.scope == SCOPE_SHARED
                && note.type_id == TYPE_ANNOTATION && crate::types::annotation_author(note) == Some(&p.env.principal))
            && p.ov.edges.get(&r.src_entity_id).is_some_and(|e| &e.parent_id == parent));
        if !attached { return Err(reject(WsError::denied("comment requires a note with this image in the same folder and Commit"), None)); }
        let object = asset.payload.get("object_id").and_then(Value::as_str).ok_or_else(|| reject(WsError::invalid_schema("missing note image"), None))?;
        comment_images.insert(object.to_string());
    }
    Ok(CommitPlan { overlay: p.ov, ops, comment_images, lock_targets: p.lock_targets, reports: p.reports, warnings: p.warnings, read_denied: p.read_denied })
}

/// Import defers reference checks; every local blocking reference staged by
/// the batch must end up pointing at a live entity.
fn check_deferred_refs(p: &Planner) -> WsResult<()> {
    for ((source_id, _), record) in &p.ov.records {
        for (id, value) in &record.values {
            if let Some(field) = p.ov.field(source_id, id)? {
                if field.def.ref_purpose.is_some() && !value.is_null() {
                    crate::plan_table::check_field_reference(p, &field.def, value)?;
                }
            }
        }
    }
    for r in p.ov.ref_add.iter() {
        if r.blocks_delete() && r.dst_workspace_id.is_empty() && !r.dst_entity_id.is_empty() {
            if !p.ov.entity(&r.dst_entity_id)?.is_some_and(|e| e.alive()) {
                return Err(WsError::new(Code::ReferenceBroken, format!("{} references missing entity {}", r.src_entity_id, r.dst_entity_id)));
            }
        }
    }
    Ok(())
}

fn dispatch(p: &mut Planner, name: &str, op: &Value) -> OpResult {
    if !op.is_object() {
        return Err(WsError::invalid_op("operation must be an object"));
    }
    match name {
        "entity.create" => entity_create(p, op),
        "entity.delete" => entity_delete(p, op),
        "entity.restore" => entity_restore(p, op),
        "entity.rename" => entity_rename(p, op),
        "entity.set_keys" => entity_set_keys(p, op, false),
        "entity.unset_keys" => entity_set_keys(p, op, true),
        "entity.set_props" => entity_set_props(p, op),
        "entity.set_write_policy" => entity_set_write_policy(p, op),
        "entity.set_derived" => entity_set_derived(p, op),
        "tree.move" => tree_move(p, op),
        "tree.place" => tree_place(p, op),
        "tree.clone" => tree_clone(p, op),
        "entity.clone" => entity_clone(p, op),
        "entity.purge" => entity_purge(p, op),
        "data.pin" => data_pin(p, op),
        "data.restore_owns" => data_restore_owns(p, op),
        "dir.set_member" => dir_set_member(p, op),
        "dir.link" => dir_link(p, op),
        "dir.remove_member" => dir_remove_member(p, op),
        "dir.replace" => dir_replace(p, op),
        "system.ensure" => system_ensure(p, op),
        n if n.starts_with("table.") => crate::plan_table::dispatch(p, n, op),
        n if n.starts_with("richtext.") => crate::plan_richtext::dispatch(p, n, op),
        _ => Err(WsError::invalid_op(format!("unknown operation {name:?}"))),
    }
}

// ---------------------------------------------------------------------------
// tree rules
// ---------------------------------------------------------------------------

fn container_kind(e: &EntityRow) -> &str {
    e.payload.get("kind").and_then(Value::as_str).unwrap_or("")
}

/// Which entities may be children of which (phase two §4.5: two trees).
///
/// * `root` holds only the system nodes (created with the Workspace, never by an operation).
/// * `data` / `folder`: folders and data entities (annotations of any scope); the data tree.
/// * the `shows` system folder: presentation paths and Viewports, nothing else (third phase §6.2);
///   they are never placed anywhere else.
/// * `surfaces` and the folders under it (canvas folders, UI 框架 PRD §4.1.1, Q5): Surfaces and canvas folders only;
///   `in_surfaces` says a `folder` parent is one of them.
/// * `surface` / `group`: Cells, UI groups and controls only; the BlockTree holds no data.
/// * a control (`mindmap`, 脑图方案 R2/R3/R24): Cells, groups and other controls; inside a control a Cell may hold
///   Cells and containers too (a node's children). `in_control` says the parent is a Cell laid out by a control.
/// * a TableSource holds the rich text bodies of its records.
pub fn child_allowed(parent: &EntityRow, in_control: bool, in_surfaces: bool, child_type: &str, child_kind: Option<&str>, child_scope: &str) -> bool {
    if parent.entity_id == SHOWS_ID {
        return is_show_type(child_type) && child_scope == SCOPE_SHARED;
    }
    // the `session` folder (第四期规划 §5.3): feeds and session data, in any of the session scopes; the session types
    // live nowhere else
    if parent.entity_id == SESSION_ID {
        let scoped = child_scope == SCOPE_SHARED || child_scope == SCOPE_PRESENTER || child_scope.starts_with(PARTICIPANT_PREFIX);
        return scoped && (is_session_type(child_type) || matches!(child_type, TYPE_TABLE | TYPE_RECORD | TYPE_RICHTEXT | TYPE_ASSET));
    }
    if is_session_type(child_type) {
        return false;
    }
    let block = |child_type: &str| match child_type {
        TYPE_CONTAINER => child_kind.is_some_and(|k| k == "group" || crate::types::is_control_kind(k)),
        TYPE_CELL => child_scope == SCOPE_SHARED,
        _ => false,
    };
    let canvas_entry = child_type == TYPE_CONTAINER && matches!(child_kind, Some("surface" | "folder")) && child_scope == SCOPE_SHARED;
    match parent.type_id.as_str() {
        TYPE_CONTAINER => match container_kind(parent) {
            "folder" if in_surfaces => canvas_entry,
            "data" | "folder" => match child_type {
                TYPE_CONTAINER => child_kind == Some("folder"),
                TYPE_ANNOTATION => true,
                t => is_data_type(t) && child_scope == SCOPE_SHARED,
            },
            "surfaces" => canvas_entry,
            "surface" | "group" => block(child_type),
            // a data control's content is projected from its tables, never stored (控件机制 TODO Q19)
            k if crate::types::is_data_control(k) => false,
            crate::types::NOTE_WALL => child_type == TYPE_CELL && child_scope == SCOPE_SHARED,
            // a PDF Frame holds its two bands, groups (打印 TODO §3.3)
            crate::types::PDF_FRAME => child_type == TYPE_CONTAINER && child_kind == Some("group"),
            k if crate::types::is_control_kind(k) => block(child_type),
            _ => false,
        },
        TYPE_CELL if in_control => block(child_type),
        TYPE_TABLE => child_type == TYPE_RICHTEXT,
        _ => false,
    }
}

/// `child_allowed` for a parent in the current state: whether a Cell parent sits inside a control, and whether a folder
/// parent is a canvas folder, are read from the tree.
fn child_allowed_here(p: &Planner, parent: &EntityRow, child_type: &str, child_kind: Option<&str>, child_scope: &str) -> WsResult<bool> {
    let in_control = parent.type_id == TYPE_CELL && crate::types::in_tree_control(&p.ov, &parent.entity_id)?;
    let in_surfaces = parent.type_id == TYPE_CONTAINER && container_kind(parent) == "folder" && in_surfaces_tree(&p.ov, &parent.entity_id)?;
    Ok(child_allowed(parent, in_control, in_surfaces, child_type, child_kind, child_scope))
}

/// Is `id` under `surfaces` (a canvas folder, a Surface or anything drawn on one)? `surfaces` itself is not.
pub fn in_surfaces_tree(ctx: &dyn ReadCtx, id: &str) -> WsResult<bool> {
    is_under(ctx, id, SURFACES_ID)
}

/// Every live Surface under `surfaces`, through the canvas folders, in tree order (depth first). Folders are walked
/// whoever may read them: what a caller may see is judged on each Surface.
pub fn canvas_surfaces(ctx: &dyn ReadCtx) -> WsResult<Vec<EntityRow>> {
    fn walk(ctx: &dyn ReadCtx, parent: &str, depth: usize, out: &mut Vec<EntityRow>) -> WsResult<()> {
        if depth > 64 {
            return Ok(());
        }
        for edge in ctx.children(parent)? {
            let Some(e) = ctx.entity(&edge.child_id)?.filter(|e| e.alive() && e.type_id == TYPE_CONTAINER) else { continue };
            match container_kind(&e) {
                "surface" => out.push(e),
                "folder" => walk(ctx, &e.entity_id, depth + 1, out)?,
                _ => {}
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(ctx, SURFACES_ID, 0, &mut out)?;
    Ok(out)
}

/// A canvas folder: a `folder` under `surfaces` (UI 框架 PRD §4.1.1, Q5).
pub fn is_canvas_folder(ctx: &dyn ReadCtx, e: &EntityRow) -> WsResult<bool> {
    Ok(e.type_id == TYPE_CONTAINER && container_kind(e) == "folder" && in_surfaces_tree(ctx, &e.entity_id)?)
}

fn check_viewport(value: &Value) -> WsResult<()> {
    let geometry = |v: &JsonMap, partial: bool| {
        v.iter().all(|(k, x)| match k.as_str() {
            "anchor" => matches!(x.as_str(), Some("top-left" | "top-right" | "bottom-left" | "bottom-right")),
            "w" | "h" => x.as_f64().is_some_and(|n| n.is_finite() && n > 0.0),
            "dx" | "dy" => x.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0),
            "device" | "role" | "fill" | "phone" => !partial,
            _ => false,
        }) && (partial || ["anchor", "w", "h"].iter().all(|k| v.contains_key(*k)))
    };
    let valid = value.as_object().is_some_and(|v| {
        geometry(v, false)
            && v.get("role").is_none_or(|r| matches!(r.as_str(), Some("toolbar" | "block")))
            && v.get("device").is_none_or(|d| matches!(d.as_str(), Some("desktop" | "phone")))
            && v.get("fill").is_none_or(|f| value["role"] != "toolbar" && matches!(f.as_str(), Some("primary" | "alternate")))
            && v.get("phone").is_none_or(|p| p.as_object().is_some_and(|phone| geometry(phone, true)))
    });
    if !valid {
        return Err(WsError::invalid_schema("invalid viewport geometry, role, device or fill").at("/placement/viewport"));
    }
    Ok(())
}

pub fn floating(edge: &TreeEdge) -> bool {
    edge.placement.as_ref().is_some_and(|v| v.get("viewport").is_some())
}

fn viewport_write(p: &Planner, op: &Value, edge: Option<&TreeEdge>) -> WsResult<bool> {
    if !edge.is_some_and(floating) && op["placement"].get("viewport").is_none() {
        return Ok(false);
    }
    if op["op"] != "tree.place" || op.get("placement").is_some() {
        if !p.viewport_protocol {
            return Err(WsError::new(Code::UnsupportedVersion, "placement.viewport requires protocol_version 1.3"));
        }
        if op.get("placement").is_none() {
            return Err(WsError::invalid_op("moving a floating Block requires explicit placement"));
        }
        if edge.is_some() && op.get("expect").is_none() && !p.env.internal {
            return Err(WsError::invalid_op("viewport changes require expect.rev").at("/expect"));
        }
    }
    Ok(true)
}

fn require_viewport_edit(p: &mut Planner, e: &EntityRow) -> WsResult<()> {
    p.require(&e.entity_id, Cap::Structure)?;
    p.need_lock(e);
    if e.payload.get("locked").and_then(Value::as_bool) == Some(true) {
        return Err(WsError::invalid_op("unlock the Block before changing viewport placement"));
    }
    Ok(())
}

fn viewport_root(ctx: &dyn ReadCtx, id: &str) -> WsResult<Option<String>> {
    let mut at = id.to_owned();
    while let Some(edge) = ctx.edge(&at)? {
        if floating(&edge) {
            return Ok(Some(at));
        }
        at = edge.parent_id;
    }
    Ok(None)
}

// Check the final candidate, including incoming bindings to descendants of moved subtrees.
// Never identify the other endpoint in an error (it may be hidden by its ACL).
fn check_viewport_edges(p: &Planner) -> WsResult<()> {
    let ctx = &p.ov;
    let mut changed = BTreeSet::new();
    let mut bindings = BTreeSet::new();
    for r in ctx.ref_add.iter().filter(|r| r.kind == "connector_endpoint") {
        bindings.insert((r.src_entity_id.clone(), r.dst_entity_id.clone()));
    }
    for (id, e) in &ctx.entities {
        if !e.alive() {
            continue;
        }
        if !crate::types::viewport_allowed(&e.type_id, &e.payload) && ctx.edge(id)?.as_ref().is_some_and(floating) {
            return Err(WsError::invalid_op("unpin before changing the Block type"));
        }
        if ctx.base.entity(id)?.is_some_and(|old| !old.alive()) {
            changed.insert(id.clone());
        }
    }
    for (id, edge) in ctx.edges.iter() {
        if let Some(old) = ctx.base.edge(id)? {
            if old.parent_id != edge.parent_id || floating(&old) != floating(edge) {
                changed.insert(id.clone());
                let mut children = vec![];
                alive_descendants(p, id, &mut children)?;
                changed.extend(children.into_iter().map(|e| e.entity_id));
            }
        }
    }
    for id in changed {
        for r in ctx.refs_to(&id)?.into_iter().chain(ctx.refs_from(&id)?) {
            if r.kind == "connector_endpoint" {
                bindings.insert((r.src_entity_id, r.dst_entity_id));
            }
        }
    }
    for (src, dst) in bindings {
        if ctx.entity(&src)?.is_some_and(|e| e.alive()) && ctx.entity(&dst)?.is_some_and(|e| e.alive())
            && viewport_root(ctx, &src)? != viewport_root(ctx, &dst)? {
            return Err(WsError::invalid_op("detach connector endpoint bindings before crossing a viewport boundary"));
        }
    }
    Ok(())
}

/// What a placement is judged against besides its own shape (脑图方案 §5.1–§5.2): where it sits and what it is.
#[derive(Clone, Copy, Default)]
pub struct PlaceRules<'a> {
    /// The connector payload, for a line.
    pub viewport: bool,
    pub wall: bool,
    pub connector: Option<&'a JsonMap>,
    pub internal: bool,
    /// The parent's layout is a control's: `x` / `y` may be `"auto"`.
    pub laid_out: bool,
    /// `w` / `h` may be `"auto"`: a text view inside a control (its title gives the size), or a control itself (its
    /// box wraps its children).
    pub auto_size: bool,
}

impl<'a> PlaceRules<'a> {
    /// The rules for `type_id` / `payload` placed under `parent_id`.
    fn new(p: &Planner, parent_id: &str, type_id: &str, payload: &'a JsonMap) -> WsResult<PlaceRules<'a>> {
        let connector = crate::types::is_connector(type_id, payload).then_some(payload);
        // a `fixed` composite keeps its children where they are put: none of them is laid out
        let host = crate::types::enclosing_container(&p.ov, parent_id)?;
        let fixed = match &host {
            Some(c) if container_kind(c) == crate::types::COMPOSITE => crate::types::composite_algorithm(&p.ov, c)?.as_deref() == Some("fixed"),
            _ => false,
        };
        let laid_out = !fixed && host.as_ref().is_some_and(|c| crate::types::is_control_kind(container_kind(c)));
        // a data control and a PDF Frame have the size their user gives them (nothing of theirs to wrap)
        let control = type_id == TYPE_CONTAINER
            && payload.get("kind").and_then(Value::as_str).is_some_and(|k| crate::types::is_control_kind(k) && !crate::types::is_data_control(k) && k != crate::types::PDF_FRAME);
        let text = type_id == TYPE_CELL && payload.get("view").and_then(|v| v.get("type")).and_then(Value::as_str).is_some_and(crate::types::is_text_view);
        let viewport = crate::types::viewport_allowed(type_id, payload)
            && host.as_ref().is_some_and(|c| c.entity_id == parent_id && container_kind(c) == "surface");
        let wall = host.as_ref().is_some_and(crate::types::is_wall);
        Ok(PlaceRules { viewport, wall, connector, internal: p.env.internal, laid_out, auto_size: control || (laid_out && text) })
    }
}

/// Free-layout placement: `{ x, y, w, h }` relative to the parent container (phase two §8.2).
/// Stacking order is the sibling `order_key`; there is no `z`.
/// `rotation` (optional, degrees clockwise about the centre, `[0, 360)`) is layout like x / y: it is
/// relative to the parent, written with the same capability and merged the same way.
///
/// `x`, `y`, `w`, `h` may each be the string `"auto"` (脑图方案 §5.1, R5/R6/R19): the value is not stored but
/// computed when shown by the control laying the Block out. Only a Block under a control may say so (`laid_out`),
/// and only a text view or a control sizes itself (`auto_size`); writing a number pins that component.
///
/// A connector (`connector` = its payload) stores the bounding box of its two stored endpoint positions
/// (连接线方案 §4.2): a horizontal or vertical line has `w` or `h` 0, there is no rotation, and two coordinate
/// ends must not collapse into one point. That last rule depends on the payload at the time, so it is not
/// applied to internal callers: undo may put back a box written while the ends were still bound.
pub fn check_placement(v: &Value, rules: PlaceRules) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| WsError::invalid_schema("placement must be an object"))?;
    let num = |k: &str| o.get(k).and_then(Value::as_f64).filter(|f| f.is_finite());
    if let Some(payload) = rules.connector {
        let ok = o.keys().all(|k| matches!(k.as_str(), "x" | "y" | "w" | "h"))
            && num("x").is_some()
            && num("y").is_some()
            && num("w").is_some_and(|w| w >= 0.0)
            && num("h").is_some_and(|h| h >= 0.0);
        if !ok {
            return Err(WsError::invalid_schema("a connector's placement must be { x, y, w >= 0, h >= 0 } with finite numbers and no rotation"));
        }
        let coordinate = |k: &str| payload.get(k).is_none_or(Value::is_null);
        if !rules.internal && coordinate("start") && coordinate("end") && num("w").unwrap_or(0.0) + num("h").unwrap_or(0.0) <= 0.0 {
            return Err(WsError::invalid_schema("a connector with two coordinate ends cannot be a single point"));
        }
        return Ok(());
    }
    if let Some(viewport) = o.get("viewport") {
        if !rules.viewport {
            return Err(WsError::invalid_schema("viewport requires a supported Block directly under a Surface"));
        }
        check_viewport(viewport)?;
        if o.len() == 1 {
            return Ok(());
        }
    }
    let auto = |k: &str| o.get(k).and_then(Value::as_str) == Some("auto");
    for k in ["x", "y"] {
        if auto(k) && !rules.laid_out {
            return Err(WsError::invalid_schema(format!("placement.{k} can be \"auto\" only on a Block laid out by a control")));
        }
    }
    for k in ["w", "h"] {
        if auto(k) && !rules.auto_size {
            return Err(WsError::invalid_schema(format!(
                "placement.{k} can be \"auto\" only on a control or on a text view inside one; other Blocks need a numeric size"
            )));
        }
    }
    let ok = o.keys().all(|k| matches!(k.as_str(), "x" | "y" | "w" | "h" | "rotation" | "viewport") || rules.wall && k == "slot_hint")
        && (num("x").is_some() || auto("x"))
        && (num("y").is_some() || auto("y"))
        && (num("w").is_some_and(|w| w > 0.0) || auto("w"))
        && (num("h").is_some_and(|h| h > 0.0) || auto("h"))
        && (!o.contains_key("rotation") || num("rotation").is_some_and(|r| (0.0..360.0).contains(&r)));
    if ok {
        Ok(())
    } else {
        Err(WsError::invalid_schema("placement must be { x, y, w > 0, h > 0, rotation? in [0, 360) } with finite numbers or \"auto\" (stacking order is order_key)"))
    }
}

/// The Surface `id` is drawn on: the first `surface` container walking up the tree (the entity itself
/// included). `None` outside the BlockTree.
pub fn surface_of(ctx: &dyn ReadCtx, id: &str) -> WsResult<Option<EntityRow>> {
    for id in ancestors(ctx, id) {
        if let Some(e) = ctx.entity(&id?)?.filter(|e| e.type_id == TYPE_CONTAINER && container_kind(e) == "surface") {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// A connector needs its box everywhere it is placed: the line is drawn from it.
fn connector_placement(op: &Value, rules: PlaceRules) -> WsResult<Option<Value>> {
    match op.get("placement") {
        None | Some(Value::Null) if rules.connector.is_some() => Err(WsError::invalid_schema("a connector needs a placement").at("/placement")),
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            check_placement(v, rules)?;
            Ok(Some(v.clone()))
        }
    }
}

fn entity_create(p: &mut Planner, op: &Value) -> OpResult {
    if p.env.replay {
        only_keys(op, &["entity_id", "type_id", "schema_version", "schema_id", "name", "parent_id", "order_key", "placement", "payload", "scope", "created_by"])?;
    } else {
        only_keys(op, &["entity_id", "type_id", "schema_version", "schema_id", "name", "parent_id", "order_key", "placement", "payload", "scope"])?;
    }
    let id = get_str(op, "entity_id")?;
    check_id("entity_id", id)?;
    let type_id = get_str(op, "type_id")?;
    let schema_version = op.get("schema_version").and_then(Value::as_u64).unwrap_or(1) as u32;
    let schema_id = match op.get("schema_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 128 => Some(s.clone()),
        Some(_) => return Err(WsError::invalid_schema("schema_id must be a short string").at("/schema_id")),
    };
    let parent_id = get_str(op, "parent_id")?;
    let order_key = get_str(op, "order_key")?;
    check_order_key(order_key)?;
    let payload = match op.get("payload") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(_) => return Err(WsError::invalid_schema("payload must be an object").at("/payload")),
    };
    if p.ov.entity(id)?.is_some() {
        return Err(WsError::sub(Code::InvalidOperation, "ID_CONFLICT", format!("entity_id {id} already exists")));
    }
    if is_system_id(id) {
        return Err(WsError::invalid_op(format!("{id} is a system entity")));
    }
    // the session service writes what only presenters or one participant may read (第四期规划 §4, Q07)
    let session_writer = matches!(p.env.origin.as_str(), "session" | "source") || p.env.internal || p.env.import;
    let scope = match op.get("scope").and_then(Value::as_str) {
        None | Some("shared") => SCOPE_SHARED.to_string(),
        Some("personal") if type_id == TYPE_ANNOTATION => format!("user:{}", p.env.principal),
        Some(SCOPE_PRESENTER) if session_writer => SCOPE_PRESENTER.to_string(),
        Some(s) if session_writer && s.strip_prefix(PARTICIPANT_PREFIX).is_some_and(|x| !x.is_empty() && x.len() <= 256) => s.to_string(),
        Some(_) => return Err(WsError::invalid_op("scope must be shared, or personal for annotations")),
    };
    if is_session_type(type_id) && !(p.env.origin == "session" || p.env.internal || p.env.import) {
        return Err(WsError::sub(Code::InvalidOperation, "SESSION_ONLY", format!("{type_id} is written by the session service")));
    }
    let known = supports_schema_version(type_id, schema_version);
    if !known && !p.env.internal {
        let code = if is_known_type(type_id) { Code::UnsupportedVersion } else { Code::MissingExtension };
        return Err(WsError::new(code, format!("cannot create {type_id} v{schema_version}")));
    }
    let parent = p.entity_alive(parent_id)?;
    let floating = viewport_write(p, op, None)?;
    let kind = payload.get("kind").and_then(Value::as_str);
    if !child_allowed_here(p, &parent, type_id, kind, &scope)? && !(p.env.internal && !known) {
        return Err(WsError::sub(Code::InvalidOperation, "CHILD_NOT_ALLOWED", format!("{type_id} cannot be a child of {parent_id}")));
    }
    if crate::types::is_wall(&parent) && parent.payload.get("locked") == Some(&Value::Bool(true))
        && !p.env.replay && !p.env.import && parent.created_seq != p.seq() {
        return Err(WsError::denied("unlock the wall before placing notes"));
    }
    if type_id == TYPE_ANNOTATION {
        p.require(parent_id, Cap::Comment)?;
    } else if type_id == TYPE_ASSET && !p.can(parent_id, Cap::Structure)? {
        p.require(parent_id, Cap::Comment)?;
        p.comment_images.insert(id.to_string());
    } else if !floating && type_id == TYPE_CELL && !p.can(parent_id, Cap::Structure)? && own_note_payload(&p.ov, &p.env.principal, &payload)? {
        // the caller's own note Block: `comment` puts it on the canvas (see `own_note_block`)
        p.require(parent_id, Cap::Comment)?;
    } else {
        p.require(parent_id, Cap::Structure)?;
        p.need_lock(&parent);
    }
    let name = match op.get("name") {
        None | Some(Value::Null) => None,
        Some(Value::String(n)) => {
            check_name(n)?;
            Some(n.clone())
        }
        Some(_) => return Err(WsError::invalid_op("name must be a string")),
    };
    if crate::types::SOURCE_TYPES.contains(&type_id) && payload.get("source").is_some_and(|s| !s.is_null()) {
        crate::types::require_source_owner(p, id)?;
    }
    let placement = connector_placement(op, PlaceRules::new(p, parent_id, type_id, &payload)?)?;
    let seq = p.seq();
    let mut row = EntityRow {
        entity_id: id.to_string(),
        type_id: type_id.to_string(),
        schema_version,
        schema_id,
        scope,
        name,
        write_policy: POLICY_OPEN.to_string(),
        payload: Map::new(),
        key_revs: BTreeMap::new(),
        derived: None,
        created_by: None,
        created_seq: seq,
        meta_rev: seq,
        content_rev: seq,
        life_rev: seq,
        deleted_seq: None,
    };
    // the creator (R6): who the writer was judged as; history carries it when that is not the writer itself
    row.created_by = match (p.env.replay, op.get("created_by").and_then(Value::as_str)) {
        (true, Some(c)) => Some(c.to_string()),
        _ => Some(p.env.creator.clone().unwrap_or_else(|| p.env.principal.clone())),
    };
    // the edge exists before type initialization so adapters can see the tree position
    p.ov.put_edge(TreeEdge { child_id: id.to_string(), parent_id: parent_id.to_string(), order_key: order_key.to_string(), placement, struct_rev: seq });
    let mut norm = op.clone();
    if known {
        let stored_payload = crate::types::init_entity(p, &mut row, payload)?;
        // history and replicas get the payload in its replayable form
        norm["payload"] = stored_payload;
    } else {
        row.payload = payload; // unknown extension: kept verbatim (V20)
    }
    if row.created_by.as_deref() != Some(p.env.principal.as_str()) {
        norm["created_by"] = json!(row.created_by);
    }
    for k in row.payload.keys() {
        row.key_revs.insert(k.clone(), seq);
    }
    // a name nobody gave follows the entity (R19): its title's name, or a counter name; history records it. A given
    // name that is just that (the title's name) moves aside like one (`-2`); another one taken is a conflict. An
    // import keeps the package's entities as they are (its content root is verified); names are given after it.
    if let Some(n) = row.name.clone() {
        if p.name_taken(parent_id, &n, id, &row.scope)? {
            if p.env.import || !crate::naming::entity_follows(&row) {
                return Err(WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", format!("name {n:?} already used under {parent_id}")));
            }
            row.name = None;
        }
    }
    if row.name.is_none() && !p.env.import {
        let n = p.follow_name(parent_id, &row, None)?;
        norm["name"] = json!(n);
        row.name = Some(n);
    }
    let refs = crate::types::entity_refs(&row)?;
    p.ov.set_refs(&BTreeSet::new(), &refs);
    p.put_entity(row)?;
    p.touch(id, None, "created");
    let inverse = json!({ "op": "entity.delete", "entity_id": id, "subtree": "reject_if_children", "expect": { "rev": seq } });
    Ok((norm, Some(vec![inverse])))
}

/// Alive structural descendants of `id` (depth-first, parents before children).
fn alive_descendants(p: &Planner, id: &str, out: &mut Vec<EntityRow>) -> WsResult<()> {
    for edge in p.ov.children(id)? {
        if let Some(e) = p.ov.entity(&edge.child_id)? {
            if e.alive() {
                out.push(e);
                alive_descendants(p, &edge.child_id, out)?;
            }
        }
    }
    Ok(())
}

fn entity_delete(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "subtree", "expect"])?;
    let id = get_str(op, "entity_id")?;
    // deleted earlier in this very Commit (a cascade, or the undo of a cascade): the intent is met
    if p.entity_opt(id)?.is_some_and(|e| e.deleted_seq == Some(p.seq())) {
        return Ok((op.clone(), Some(vec![])));
    }
    let e = p.entity_alive(id)?;
    if is_system_id(id) {
        return Err(WsError::invalid_op(format!("{id} is a system entity and cannot be deleted")));
    }
    require_session_writer(p, &e)?;
    if e.type_id == TYPE_CELL {
        if let Some(parent) = p.ov.edge(id)?.map(|edge| p.ov.entity(&edge.parent_id)).transpose()?.flatten() {
            check_wall_edit(p, &e, &parent, op)?;
        }
    }
    if e.type_id == TYPE_ANNOTATION {
        // own annotations need `comment`; other people's shared ones need `manage`
        let mine = crate::types::annotation_author(&e) == Some(p.env.principal.as_str());
        p.require(id, if mine { Cap::Comment } else { Cap::Manage })?;
    } else if !p.by_comment(&e, id, Cap::Delete, false)? {
        p.require(id, Cap::Delete)?;
        p.need_parent_lock(id)?;
    }
    if !p.check_rev(op.get("expect"), e.life_rev, None, id, None, || None)? {
        return Ok((op.clone(), None));
    }
    let mut descendants = Vec::new();
    alive_descendants(p, id, &mut descendants)?;
    // a canvas folder goes only when empty: its canvases are moved or deleted (with their content folders) first
    if !descendants.is_empty() && !p.env.internal && is_canvas_folder(&p.ov, &e)? {
        let ids: Vec<&str> = descendants.iter().map(|d| d.entity_id.as_str()).collect();
        return Err(WsError::sub(Code::InvalidOperation, "FOLDER_NOT_EMPTY", "only an empty canvas folder can be deleted").with_data(json!({ "children": ids })));
    }
    let listed: BTreeSet<String> = match op.get("subtree") {
        None => BTreeSet::new(),
        Some(Value::String(s)) if s == "reject_if_children" => BTreeSet::new(),
        Some(Value::Object(o)) if o.len() == 1 && o.get("delete").is_some_and(Value::is_array) => {
            o["delete"].as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_string).collect()
        }
        Some(_) => return Err(WsError::invalid_op("subtree must be \"reject_if_children\" or { \"delete\": [...] }")),
    };
    // personal-scope entities of other principals are invisible to the caller and go with their parent
    let unlisted: Vec<&EntityRow> =
        descendants.iter().filter(|d| !listed.contains(&d.entity_id) && p.access.sees_scope(d)).collect();
    if !unlisted.is_empty() {
        let ids: Vec<&str> = unlisted.iter().map(|d| d.entity_id.as_str()).collect();
        if listed.is_empty() && op.get("subtree").map_or(true, Value::is_string) {
            return Err(WsError::invalid_op("entity has children; list the subtree to delete it").with_data(json!({ "children": ids })));
        }
        // someone moved or created something under this container after the caller looked
        p.conflict(Code::RevisionConflict, None, id, None, json!(listed.len()), json!(descendants.len()), None);
        if let Some(c) = p.conflicts.last_mut() {
            c.detail = Some(format!("subtree contains entities not listed for deletion: {}", ids.join(", ")));
        }
        return Ok((op.clone(), None));
    }
    let thread = e.type_id == TYPE_ANNOTATION && e.scope == SCOPE_SHARED
        && e.payload.get("kind").and_then(Value::as_str) == Some("note")
        && p.ov.refs_to(id)?.iter().any(|r| r.kind == "bind" || r.kind == "owns");
    let mut doomed = vec![e];
    doomed.extend(descendants);
    let doomed_ids: BTreeSet<String> = doomed.iter().map(|d| d.entity_id.clone()).collect();
    // the pre-check names only referrers the caller may read; the rest is reported as a fact without
    // ids, names or counts (phase two §4.3)
    let (mut referrers, mut hidden) = (Vec::new(), false);
    for d in &doomed {
        for r in p.ov.refs_to(&d.entity_id)? {
            if r.blocks_delete() && !doomed_ids.contains(&r.src_entity_id) {
                if let Some(src) = p.ov.entity(&r.src_entity_id)?.filter(|s| s.alive()) {
                    if p.access.can_read(&p.ov, &src)? {
                        referrers.push(json!({ "entity_id": r.src_entity_id, "selector": r.src_selector, "kind": r.kind, "target": d.entity_id }));
                    } else {
                        hidden = true;
                    }
                }
            }
        }
    }
    if !referrers.is_empty() || hidden {
        return Err(WsError::new(Code::ReferenceBroken, "entity is still referenced").with_data(json!({ "referrers": referrers, "hidden_referrers": hidden })));
    }
    let seq = p.seq();
    let mut inverse = Vec::new();
    for mut d in doomed {
        if d.entity_id != id {
            p.require(&d.entity_id, Cap::Delete)?;
        }
        d.deleted_seq = Some(seq);
        d.life_rev = seq;
        inverse.push(json!({ "op": "entity.restore", "entity_id": d.entity_id, "expect": { "rev": seq } }));
        p.touch(&d.entity_id, None, "deleted");
        p.put_entity(d)?;
    }
    // own data nobody else shows goes with its Block (D05); the expansion is written into the
    // normalized operation so the log never has to decide it again (D20)
    let mut norm = op.clone();
    let orphans = orphaned_own_data(p, &doomed_ids)?;
    if !orphans.is_empty() || thread {
        let mut cascade = Vec::new();
        for data_id in orphans {
            let Some(data) = p.ov.entity(&data_id)?.filter(|d| d.alive()) else { continue };
            let mut kids = Vec::new();
            alive_descendants(p, &data_id, &mut kids)?;
            let mut sub = json!({ "op": "entity.delete", "entity_id": data_id, "expect": { "rev": data.life_rev } });
            if !kids.is_empty() {
                sub["subtree"] = json!({ "delete": kids.iter().map(|k| k.entity_id.clone()).collect::<Vec<_>>() });
            }
            let (done, inv) = entity_delete(p, &sub)?;
            if let Some(inv) = inv {
                inverse.extend(inv);
                cascade.push(done);
            }
        }
        if thread {
            for edge in p.ov.refs_to(id)?.into_iter().filter(|r| r.kind == "anchor") {
                let Some(mut reply) = p.ov.entity(&edge.src_entity_id)?.filter(|r| r.alive() && r.type_id == TYPE_ANNOTATION && r.scope == SCOPE_SHARED) else { continue };
                cascade.push(json!({"op":"entity.delete", "entity_id":reply.entity_id, "expect":{"rev":reply.life_rev}}));
                inverse.push(json!({"op":"entity.restore", "entity_id":reply.entity_id, "expect":{"rev":seq}}));
                reply.deleted_seq = Some(seq);
                reply.life_rev = seq;
                p.touch(&reply.entity_id, None, "deleted");
                p.put_entity(reply)?;
            }
        }
        if !cascade.is_empty() {
            norm["cascade"] = Value::Array(cascade);
        }
    }
    Ok((norm, Some(inverse)))
}

fn entity_restore(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let mut e = p
        .entity_opt(id)?
        .ok_or_else(|| WsError::not_found(format!("entity {id} not found")))?;
    if e.alive() {
        return Err(WsError::invalid_op(format!("entity {id} is not deleted")));
    }
    require_session_writer(p, &e)?;
    if e.payload.contains_key(PURGED_KEY) {
        return Err(WsError::new(Code::ResourceReclaimed, format!("entity {id} was purged: its content is gone for good")));
    }
    // the author brings back its own annotation or note Block (undoing their deletion) with `comment`
    let thread = e.payload.get("target").and_then(|t| t["entity_id"].as_str());
    let restoring_reply = if let Some(root) = thread.filter(|_| e.type_id == TYPE_ANNOTATION && e.scope == SCOPE_SHARED) {
        p.ov.entities.get(root).is_some_and(|a| a.type_id == TYPE_ANNOTATION && a.alive() && a.life_rev == p.seq()
            && crate::types::annotation_author(a) == Some(p.env.principal.as_str()))
            && p.ov.base.entity(root)?.is_some_and(|a| a.deleted_seq == e.deleted_seq)
    } else { false };
    let by_comment = restoring_reply || p.by_comment(&e, id, Cap::Delete, true)?;
    if !by_comment {
        p.require(id, Cap::Delete)?;
    }
    if !p.check_rev(op.get("expect"), e.life_rev, None, id, None, || None)? {
        return Ok((op.clone(), None));
    }
    let edge = p.ov.edge(id)?.ok_or_else(|| WsError::new(Code::ReferenceBroken, "entity has no parent"))?;
    let parent = p.ov.entity(&edge.parent_id)?.filter(|x| x.alive()).ok_or_else(|| {
        WsError::new(Code::ReferenceBroken, format!("parent {} is deleted", edge.parent_id))
            .with_data(json!({ "entity_id": edge.parent_id }))
    })?;
    if !by_comment {
        p.need_lock(&parent);
    }
    let seq = p.seq();
    // a following name moves aside (`-2`) when its place was taken meanwhile; a chosen one is a conflict
    let taken = match e.name.clone() {
        Some(n) => p.name_taken(&edge.parent_id, &n, id, &e.scope)?,
        None => true,
    };
    if taken {
        if e.name.is_some() && !crate::naming::entity_follows(&e) {
            return Err(WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", format!("name {:?} is taken again", e.name.as_deref().unwrap_or(""))));
        }
        e.name = Some(p.follow_name(&edge.parent_id, &e, None)?);
        e.meta_rev = seq;
    }
    e.deleted_seq = None;
    e.life_rev = seq;
    p.put_entity(e)?;
    p.touch(id, None, "restored");
    let inverse = json!({ "op": "entity.delete", "entity_id": id, "subtree": "reject_if_children", "expect": { "rev": seq } });
    Ok((op.clone(), Some(if restoring_reply { vec![] } else { vec![inverse] })))
}

fn entity_rename(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "name", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let mut e = p.entity_alive(id)?;
    if is_system_id(id) {
        return Err(WsError::invalid_op(format!("{id} is a system entity and cannot be renamed")));
    }
    require_session_writer(p, &e)?;
    p.require(id, Cap::Structure)?;
    p.need_parent_lock(id)?;
    let old = e.name.clone();
    if !p.check_rev(op.get("expect"), e.meta_rev, None, id, None, || Some(json!(old)))? {
        return Ok((op.clone(), None));
    }
    let parent = p.ov.edge(id)?.map(|edge| edge.parent_id);
    let name = match op.get("name") {
        // `null` gives the name back to the rule (R19): it follows the title, or a counter
        Some(Value::Null) => match &parent {
            Some(parent) => Some(p.follow_name(parent, &e, None)?),
            None => None,
        },
        Some(Value::String(n)) => {
            check_name(n)?;
            if let Some(parent) = &parent {
                if p.name_taken(parent, n, id, &e.scope)? {
                    return Err(WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", format!("name {n:?} already used")));
                }
            }
            Some(n.clone())
        }
        _ => return Err(WsError::invalid_op("name must be a string or null").at("/name")),
    };
    let seq = p.seq();
    e.name = name;
    e.meta_rev = seq;
    p.put_entity(e)?;
    p.touch(id, None, "renamed");
    let inverse = json!({ "op": "entity.rename", "entity_id": id, "name": old, "expect": { "rev": seq } });
    Ok((op.clone(), Some(vec![inverse])))
}

fn entity_set_write_policy(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "policy", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let mut e = p.entity_alive(id)?;
    p.require(id, Cap::Manage)?;
    let policy = get_str(op, "policy")?;
    if policy != POLICY_OPEN && policy != POLICY_LOCK {
        return Err(WsError::invalid_op("policy must be open or lock_required"));
    }
    let old = e.write_policy.clone();
    if !p.check_rev(op.get("expect"), e.meta_rev, None, id, None, || Some(json!(old)))? {
        return Ok((op.clone(), None));
    }
    let seq = p.seq();
    e.write_policy = policy.to_string();
    e.meta_rev = seq;
    p.put_entity(e)?;
    p.touch(id, None, "renamed");
    let inverse = json!({ "op": "entity.set_write_policy", "entity_id": id, "policy": old, "expect": { "rev": seq } });
    Ok((op.clone(), Some(vec![inverse])))
}

fn entity_set_keys(p: &mut Planner, op: &Value, unset: bool) -> OpResult {
    only_keys(op, &["entity_id", "keys"])?;
    let id = get_str(op, "entity_id")?;
    let mut e = p.entity_alive(id)?;
    if let Some(d) = e.degraded() {
        let code = if d == "MISSING_EXTENSION" { Code::MissingExtension } else { Code::UnsupportedVersion };
        return Err(WsError::new(code, format!("content of {id} cannot be edited ({d})")));
    }
    require_session_writer(p, &e)?;
    if e.type_id == TYPE_RICHTEXT && get_array(op, "keys")?.iter().any(|k| !matches!(k.get("key").and_then(Value::as_str), Some("source" | "data_version"))) {
        return Err(WsError::invalid_op("rich text content is edited with richtext.* operations"));
    }
    if crate::types::SOURCE_TYPES.contains(&e.type_id.as_str()) && get_array(op, "keys")?.iter().any(|k| k.get("key").and_then(Value::as_str) == Some("source")) {
        crate::types::require_source_owner(p, id)?;
    }
    // a sourced entity keeps its content for its refresh; its Source and presentation keys stay editable
    if crate::types::has_source(&e) && get_array(op, "keys")?.iter().any(|k| k.get("key").and_then(Value::as_str).is_some_and(|k| !crate::types::SOURCE_FREE_KEYS.contains(&k))) {
        crate::types::require_source_writable(p, &e)?;
    }
    let mut by_comment = false;
    if e.type_id == TYPE_ANNOTATION {
        let mine = crate::types::annotation_author(&e) == Some(p.env.principal.as_str());
        let discussion = get_array(op, "keys")?.iter().all(|item| matches!(item["key"].as_str(), Some("resolution" | "poll")));
        if mine && p.can(id, Cap::Comment)? {
            p.require(id, Cap::Comment)?;
        } else if discussion && p.can(id, Cap::Update)? {
            p.require(id, Cap::Update)?;
        } else {
            p.require(id, Cap::Manage)?;
        }
    } else if p.by_comment(&e, id, Cap::Update, false)? {
        by_comment = true;
    } else {
        p.require(id, Cap::Update)?;
        p.need_lock(&e);
    }
    let items = get_array(op, "keys")?;
    if items.is_empty() {
        return Err(WsError::invalid_op("keys must not be empty"));
    }
    let seq = p.seq();
    let old_refs = crate::types::entity_refs(&e)?;
    let before = e.clone();
    let (mut restore_set, mut restore_unset, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    let mut ok = true;
    for (i, item) in items.iter().enumerate() {
        let key = get_str(item, "key")?;
        if key.is_empty() || key.starts_with('#') || key.len() > 128 {
            return Err(WsError::invalid_op(format!("invalid key {key:?}")));
        }
        let old = e.payload.get(key).cloned();
        let selector = json!({ "kind": "doc_key", "key": key });
        if !p.check_rev(item.get("expect"), e.key_rev(key), Some(i), id, sel(selector.clone()), || old.clone())? {
            ok = false;
            continue;
        }
        if unset {
            e.payload.remove(key);
        } else {
            let value = item.get("value").ok_or_else(|| WsError::invalid_op("value required").at(format!("/keys/{i}/value")))?;
            e.payload.insert(key.to_string(), value.clone());
        }
        e.key_revs.insert(key.to_string(), seq);
        match old {
            Some(v) => restore_set.push(json!({ "key": key, "value": v, "expect": { "rev": seq } })),
            None => restore_unset.push(json!({ "key": key, "expect": { "rev": seq } })),
        }
        changed.push(key.to_string());
    }
    if !ok {
        return Ok((op.clone(), None));
    }
    crate::types::validate_update(p, &before, &mut e, &changed)?;
    if by_comment && !own_note_block(&p.ov, &p.env.principal, &e)? {
        return Err(WsError::denied("update capability required: the note Block would no longer show your own note"));
    }
    // keys the type derived or dropped as a consequence are versioned like explicit writes
    let derived: Vec<String> = before.payload.keys().chain(e.payload.keys()).filter(|k| !changed.contains(*k) && before.payload.get(*k) != e.payload.get(*k)).cloned().collect();
    for k in derived {
        e.key_revs.insert(k, seq);
    }
    // a whole object key replaces its properties: their own cells move with it (as `dir.replace` moves `m:`)
    for k in changed.iter().filter(|k| PROP_KEYS.contains(&k.as_str())) {
        for name in prop_names(before.payload.get(k)).into_iter().chain(prop_names(e.payload.get(k))) {
            e.key_revs.insert(prop_cell(k, &name), seq);
        }
    }
    let new_refs = crate::types::entity_refs(&e)?;
    p.ov.set_refs(&old_refs, &new_refs);
    e.content_rev = seq;
    let class = crate::types::change_class(&e.type_id);
    for k in &changed {
        p.touch(id, sel(json!({ "kind": "doc_key", "key": k })), class);
    }
    // a name that follows the title follows it here, in the same Commit (R19); undoing the title brings it back
    let (old_base, new_base) = (crate::naming::base_of(&before.type_id, &before.payload), crate::naming::base_of(&e.type_id, &e.payload));
    if old_base != new_base && !is_system_id(id) && crate::naming::follows(before.name.as_deref(), &old_base) {
        if let Some(parent) = p.ov.edge(id)?.map(|edge| edge.parent_id) {
            let n = p.follow_name(&parent, &e, None)?;
            if e.name.as_deref() != Some(n.as_str()) {
                e.name = Some(n);
                e.meta_rev = seq;
                p.touch(id, None, "renamed");
            }
        }
    }
    // the stored payload may have been normalized: history records what was stored
    let mut norm = op.clone();
    if !unset {
        for item in norm["keys"].as_array_mut().unwrap() {
            if let Some(v) = item["key"].as_str().and_then(|k| e.payload.get(k)) {
                item["value"] = v.clone();
            }
        }
        // a run's page trusted as it was written (权限需求 Q32): history carries the vouch, so a replay need not judge
        // who wrote it
        if e.type_id == TYPE_BLOCK_DEF && p.env.origin == "program" && !changed.iter().any(|k| k == "trusted") {
            if let Some(t) = e.payload.get("trusted").filter(|t| before.payload.get("trusted") != Some(*t)) {
                norm["keys"].as_array_mut().unwrap().push(json!({ "key": "trusted", "value": t, "expect": { "rev": before.key_rev("trusted") } }));
            }
        }
    }
    p.put_entity(e)?;
    let mut inverse = Vec::new();
    if !restore_set.is_empty() {
        inverse.push(json!({ "op": "entity.set_keys", "entity_id": id, "keys": restore_set }));
    }
    if !restore_unset.is_empty() {
        inverse.push(json!({ "op": "entity.unset_keys", "entity_id": id, "keys": restore_unset }));
    }
    Ok((norm, Some(inverse)))
}

/// The object keys whose properties are version cells of their own (扩展控件 P2, Q28).
pub const PROP_KEYS: &[&str] = &["config", "bindings", "on"];
/// Properties one `entity.set_props` writes.
pub const MAX_SET_PROPS: usize = 64;
/// The largest canonical size of one property value.
pub const MAX_PROP_BYTES: usize = 64 * 1024;

/// The version cell of property `name` of the object key `key`.
pub fn prop_cell(key: &str, name: &str) -> String {
    format!("p:{key}.{name}")
}

/// A property name of `entity.set_props`: `^[A-Za-z_][A-Za-z0-9_-]{0,63}$`.
pub fn is_prop_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 64 && (b[0].is_ascii_alphabetic() || b[0] == b'_') && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn prop_names(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_object).map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

/// `entity.set_props { entity_id, key: config | bindings | on, props: { <name>: value | null }, expect?: { <name>: rev } }`
/// (扩展控件 P2, Q28): per-property writes of one object key of a Block or a container. Each property is its own version
/// cell `p:<key>.<name>`: two writers of two properties both keep theirs, the same property conflicts (one conflict per
/// stale `expect`); a property without `expect` merges. `null` removes a property, an emptied object removes the key.
/// The inverse puts back exactly the properties written, each guarded by this Commit's `seq`.
fn entity_set_props(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "key", "props", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let key = get_str(op, "key")?;
    if !PROP_KEYS.contains(&key) {
        return Err(WsError::invalid_op(format!("key must be one of {}", PROP_KEYS.join(", "))).at("/key"));
    }
    let props = op.get("props").and_then(Value::as_object).filter(|o| !o.is_empty()).ok_or_else(|| WsError::invalid_op("props must be a non-empty object").at("/props"))?;
    if props.len() > MAX_SET_PROPS {
        return Err(WsError::limit(format!("at most {MAX_SET_PROPS} properties per entity.set_props")));
    }
    let expect = match op.get("expect") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(_) => return Err(WsError::invalid_op("expect must be { <name>: rev }").at("/expect")),
    };
    for (name, v) in props {
        if !is_prop_name(name) {
            return Err(WsError::invalid_op(format!("property name {name:?} must match ^[A-Za-z_][A-Za-z0-9_-]{{0,63}}$")).at(format!("/props/{name}")));
        }
        if canonical_json(v).map_or(usize::MAX, |t| t.len()) > MAX_PROP_BYTES {
            return Err(WsError::limit(format!("property {name} is limited to {MAX_PROP_BYTES} bytes")));
        }
    }
    if let Some(name) = expect.keys().find(|n| !props.contains_key(*n)) {
        return Err(WsError::invalid_op(format!("expect names {name}, which props does not write")).at("/expect"));
    }
    let mut e = p.entity_alive(id)?;
    if e.type_id != TYPE_CELL && e.type_id != TYPE_CONTAINER {
        return Err(WsError::invalid_op("entity.set_props writes config / bindings / on of a Block or a container"));
    }
    if let Some(d) = e.degraded() {
        let code = if d == "MISSING_EXTENSION" { Code::MissingExtension } else { Code::UnsupportedVersion };
        return Err(WsError::new(code, format!("content of {id} cannot be edited ({d})")));
    }
    let by_comment = p.by_comment(&e, id, Cap::Update, false)?;
    if !by_comment {
        p.require(id, Cap::Update)?;
        p.need_lock(&e);
    }
    let current = match e.payload.get(key) {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(_) => return Err(WsError::invalid_schema(format!("{key} of {id} is not an object"))),
    };
    let mut ok = true;
    for (i, (name, want)) in expect.iter().enumerate() {
        let want = want.as_u64().map(|n| json!({ "rev": n })).ok_or_else(|| WsError::invalid_op(format!("expect.{name} must be a rev")).at("/expect"))?;
        let cell = prop_cell(key, name);
        let old = current.get(name).cloned();
        if !p.check_rev(Some(&want), e.key_rev(&cell), Some(i), id, sel(json!({ "kind": "entity_prop", "key": key, "name": name })), || old)? {
            ok = false;
        }
    }
    if !ok {
        return Ok((op.clone(), None));
    }
    let seq = p.seq();
    let before = e.clone();
    let old_refs = crate::types::entity_refs(&e)?;
    let mut next = current.clone();
    let (mut restore, mut changed_names) = (Map::new(), Vec::new());
    for (name, v) in props {
        let old = current.get(name).cloned().unwrap_or(Value::Null);
        if &old == v || (v.is_null() && !current.contains_key(name)) {
            continue;
        }
        restore.insert(name.clone(), old);
        changed_names.push(name.clone());
        if v.is_null() {
            next.remove(name);
        } else {
            next.insert(name.clone(), v.clone());
        }
    }
    if changed_names.is_empty() {
        return Ok((op.clone(), Some(vec![])));
    }
    if next.is_empty() {
        e.payload.remove(key);
    } else {
        e.payload.insert(key.to_string(), Value::Object(next));
    }
    crate::types::validate_update(p, &before, &mut e, &[key.to_string()])?;
    if by_comment && !own_note_block(&p.ov, &p.env.principal, &e)? {
        return Err(WsError::denied("update capability required: the note Block would no longer show your own note"));
    }
    for name in &changed_names {
        e.key_revs.insert(prop_cell(key, name), seq);
    }
    e.key_revs.insert(key.to_string(), seq);
    e.content_rev = seq;
    let new_refs = crate::types::entity_refs(&e)?;
    p.ov.set_refs(&old_refs, &new_refs);
    let class = crate::types::change_class(&e.type_id);
    p.touch(id, sel(json!({ "kind": "doc_key", "key": key })), class);
    // history records what was stored (bindings are normalized)
    let mut norm = op.clone();
    let stored = e.payload.get(key).and_then(Value::as_object).cloned().unwrap_or_default();
    for name in &changed_names {
        norm["props"][name] = stored.get(name).cloned().unwrap_or(Value::Null);
    }
    p.put_entity(e)?;
    let expect_back: Map<String, Value> = changed_names.iter().map(|n| (n.clone(), json!(seq))).collect();
    let inverse = json!({ "op": "entity.set_props", "entity_id": id, "key": key, "props": restore, "expect": expect_back });
    Ok((norm, Some(vec![inverse])))
}

/// `entity.set_derived`: record (or clear) the generation dependency of a result entity
/// (phase two §7.3). Auto-merge: the wish application guards consistency with its read-set
/// preconditions, and a later record simply replaces the earlier one. `generated_rev` is the
/// entity's content version at this point (the content written in the same commit has `seq`).
fn entity_set_derived(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "derived", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let mut e = p.entity_alive(id)?;
    if e.type_id == TYPE_CONTAINER || e.type_id == TYPE_CELL {
        return Err(WsError::invalid_op("only data entities carry a dependency record"));
    }
    p.require(id, Cap::Update)?;
    p.need_lock(&e);
    if !p.check_rev_opt(op.get("expect"), e.meta_rev, None, id, None, || None)? {
        return Ok((op.clone(), None));
    }
    let derived = match op.get("derived") {
        None | Some(Value::Null) => None,
        Some(v) => Some(crate::types::check_derived(p, v, e.content_rev)?),
    };
    let seq = p.seq();
    let old_refs = crate::types::entity_refs(&e)?;
    let inverse = json!({ "op": "entity.set_derived", "entity_id": id, "derived": e.derived.clone().unwrap_or(Value::Null), "expect": { "rev": seq } });
    e.derived = derived;
    e.meta_rev = seq;
    let new_refs = crate::types::entity_refs(&e)?;
    p.ov.set_refs(&old_refs, &new_refs);
    let mut norm = op.clone();
    norm["derived"] = e.derived.clone().unwrap_or(Value::Null);
    p.put_entity(e)?;
    p.touch(id, None, "derived");
    Ok((norm, Some(vec![inverse])))
}

fn check_wall_edit(p: &Planner, child: &EntityRow, parent: &EntityRow, op: &Value) -> WsResult<()> {
    if !crate::types::is_wall(parent) || p.env.import || p.env.replay { return Ok(()); }
    if child.payload.get("locked") == Some(&Value::Bool(true)) || parent.payload.get("locked") == Some(&Value::Bool(true)) {
        return Err(WsError::denied("unlock the wall and note before changing their layout"));
    }
    if op.get("expect").is_none() && !p.env.internal {
        return Err(WsError::invalid_op("moving a wall note requires expect.rev").at("/expect"));
    }
    p.require(&parent.entity_id, Cap::Read)?;
    p.require(&child.entity_id, Cap::Read)?;
    if op["op"] == "tree.place" && !p.by_comment(child, &child.entity_id, Cap::Structure, false)? {
        p.require(&child.entity_id, Cap::Structure)?;
    }
    if op["op"] != "tree.place" && op["new_parent_id"] != parent.entity_id && !p.by_comment(child, &parent.entity_id, Cap::Structure, false)? {
        p.require(&parent.entity_id, Cap::Structure)?;
    }
    Ok(())
}

/// `tree.move { entity_id, new_parent_id, order_key, placement?, slot?, expect? }`. `slot` (a name, or `null` to drop
/// it) rewrites the Block's role together with its place: into a composite a Block needs one, out of it none.
fn tree_move(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "new_parent_id", "order_key", "placement", "slot", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let new_parent_id = get_str(op, "new_parent_id")?;
    let order_key = get_str(op, "order_key")?;
    check_order_key(order_key)?;
    let e = p.entity_alive(id)?;
    if is_system_id(id) {
        return Err(WsError::invalid_op(format!("{id} is a system entity and cannot be moved")));
    }
    require_session_writer(p, &e)?;
    let new_parent = p.entity_alive(new_parent_id)?;
    let kind = e.payload.get("kind").and_then(Value::as_str);
    if !child_allowed_here(p, &new_parent, &e.type_id, kind, &e.scope)? {
        return Err(WsError::sub(Code::InvalidOperation, "CHILD_NOT_ALLOWED", format!("{} cannot be a child of {new_parent_id}", e.type_id)));
    }
    // a folder keeps to its tree: a canvas folder holds canvases, a data folder data (UI 框架 PRD §4.1.1, Q5)
    if e.type_id == TYPE_CONTAINER && kind == Some("folder") {
        let canvas = |pid: &str| -> WsResult<bool> { Ok(pid == SURFACES_ID || in_surfaces_tree(&p.ov, pid)?) };
        let from = p.ov.edge(id)?.map(|edge| edge.parent_id).unwrap_or_default();
        if canvas(&from)? != canvas(new_parent_id)? {
            return Err(WsError::sub(Code::InvalidOperation, "CHILD_NOT_ALLOWED", format!("folder {id} cannot move between the data tree and the canvases")));
        }
    }
    // a node keeps its children only where a tree control lays Blocks out (R3): elsewhere a Cell is a leaf again
    if e.type_id == TYPE_CELL && !crate::types::in_tree_control(&p.ov, new_parent_id)? {
        let mut kids = Vec::new();
        alive_descendants(p, id, &mut kids)?;
        if !kids.is_empty() {
            return Err(WsError::sub(Code::InvalidOperation, "CHILD_NOT_ALLOWED", format!("{id} holds Blocks: only a Block inside a control can")));
        }
    }
    let mut edge = p.ov.edge(id)?.ok_or_else(|| WsError::invalid_op("entity has no tree edge"))?;
    check_wall_edit(p, &e, &new_parent, op)?;
    if edge.parent_id != new_parent_id {
        if let Some(parent) = p.ov.entity(&edge.parent_id)? { check_wall_edit(p, &e, &parent, op)?; }
    }
    let floating = viewport_write(p, op, Some(&edge))?;
    if floating {
        require_viewport_edit(p, &e)?;
        p.require(&edge.parent_id, Cap::Structure)?;
    }
    let from_by_comment = !floating && p.by_comment(&e, id, Cap::Structure, false)?;
    if !from_by_comment {
        p.require(id, Cap::Structure)?;
    }
    let to_by_comment = !floating && p.by_comment(&e, new_parent_id, Cap::Structure, false)?;
    if !to_by_comment {
        p.require(new_parent_id, Cap::Structure)?;
    }
    // cycle check: the new parent must not be the entity or inside its subtree
    let mut cur = new_parent_id.to_string();
    loop {
        if cur == id {
            return Err(WsError::sub(Code::InvalidOperation, "TREE_CYCLE", "move would create a cycle"));
        }
        match p.ov.edge(&cur)? {
            Some(up) => cur = up.parent_id,
            None => break,
        }
    }
    if !p.check_rev_opt(op.get("expect"), edge.struct_rev, None, id, None, || None)? {
        return Ok((op.clone(), None));
    }
    // a following name moves aside in its new place (`text-3` → `text-7`); a chosen one that is taken there is a conflict
    let mut renamed = None;
    if new_parent_id != edge.parent_id {
        let clash = match e.name.clone() {
            Some(n) => p.name_taken(new_parent_id, &n, id, &e.scope)?,
            None => true,
        };
        if clash {
            if e.name.is_some() && !crate::naming::entity_follows(&e) {
                return Err(WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", format!("name {:?} already used under {new_parent_id}", e.name.as_deref().unwrap_or(""))));
            }
            renamed = Some(p.follow_name(new_parent_id, &e, None)?);
        }
    }
    if !from_by_comment {
        p.need_parent_lock(id)?;
    }
    if !to_by_comment {
        p.need_lock(&new_parent);
    }
    // a connector moved into a flow page keeps its data (not rendered there, §8.3): only the box is judged; a Block
    // moved out of a control cannot keep an "auto" placement (R9: the Desktop never moves one out)
    let placement = connector_placement(op, PlaceRules::new(p, new_parent_id, &e.type_id, &e.payload)?)?;
    let seq = p.seq();
    let mut inverse = json!({ "op": "tree.move", "entity_id": id, "new_parent_id": edge.parent_id, "order_key": edge.order_key,
                              "placement": edge.placement, "expect": { "rev": seq } });
    let from = std::mem::replace(&mut edge.parent_id, new_parent_id.to_string());
    edge.order_key = order_key.to_string();
    edge.placement = placement;
    edge.struct_rev = seq;
    p.put_moved(&from, edge)?;
    let mut e = e;
    if let Some(n) = renamed {
        e.name = Some(n);
        e.meta_rev = seq;
        p.put_entity(e.clone())?;
        p.touch(id, None, "renamed");
    }
    if let Some(slot) = op.get("slot") {
        if !slot.is_null() && !slot.as_str().is_some_and(crate::types::is_slot) {
            return Err(WsError::invalid_schema("slot must match ^[a-z0-9][a-z0-9_-]{0,31}$ or be null").at("/slot"));
        }
        if e.type_id != TYPE_CELL && !crate::types::is_block_container(&e) {
            return Err(WsError::invalid_op("only a Block or a Block container carries a slot"));
        }
        let old = e.payload.get("slot").cloned().unwrap_or(Value::Null);
        if &old != slot {
            inverse["slot"] = old;
            match slot {
                Value::Null => e.payload.remove("slot"),
                s => e.payload.insert("slot".into(), s.clone()),
            };
            e.key_revs.insert("slot".into(), seq);
            p.bump_content(&mut e);
            p.put_entity(e.clone())?;
            p.touch(id, sel(json!({ "kind": "doc_key", "key": "slot" })), crate::types::change_class(&e.type_id));
        }
    }
    crate::types::check_position(p, &e)?;
    p.touch(id, None, "moved");
    Ok((op.clone(), Some(vec![inverse])))
}

fn tree_place(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["entity_id", "order_key", "placement", "expect"])?;
    let id = get_str(op, "entity_id")?;
    let e = p.entity_alive(id)?;
    if is_system_id(id) {
        return Err(WsError::invalid_op(format!("{id} is a system entity and cannot be placed")));
    }
    let mut edge = p.ov.edge(id)?.ok_or_else(|| WsError::invalid_op("the root cannot be placed"))?;
    let rules = PlaceRules::new(p, &edge.parent_id, &e.type_id, &e.payload)?;
    if rules.wall { check_wall_edit(p, &e, &p.entity_alive(&edge.parent_id)?, op)?; }
    let viewport = viewport_write(p, op, Some(&edge))?;
    if viewport {
        require_viewport_edit(p, &e)?;
    }
    if viewport || !p.by_comment(&e, &edge.parent_id, Cap::Structure, false)? {
        p.require(&edge.parent_id, Cap::Structure)?;
        p.need_parent_lock(id)?;
    }
    if !p.check_rev_opt(op.get("expect"), edge.struct_rev, None, id, None, || None)? {
        return Ok((op.clone(), None));
    }
    let seq = p.seq();
    let mut inverse = json!({ "op": "tree.place", "entity_id": id, "expect": { "rev": seq } });
    let mut change = "placed";
    if let Some(k) = op.get("order_key").filter(|v| !v.is_null()) {
        let k = k.as_str().ok_or_else(|| WsError::invalid_op("order_key must be a string"))?;
        check_order_key(k)?;
        inverse["order_key"] = json!(edge.order_key);
        edge.order_key = k.to_string();
        change = "moved";
    }
    if op.get("placement").is_some() {
        inverse["placement"] = edge.placement.clone().unwrap_or(Value::Null);
        edge.placement = connector_placement(op, rules)?;
    }
    if op.get("order_key").map_or(true, Value::is_null) && op.get("placement").is_none() {
        return Err(WsError::invalid_op("tree.place needs order_key or placement"));
    }
    edge.struct_rev = seq;
    p.ov.put_edge(edge);
    p.touch(id, None, change);
    Ok((op.clone(), Some(vec![inverse])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::MemWorkspace;

    /// The siblings a caller sees, read from scratch.
    fn fresh(p: &Planner, parent: &str) -> Vec<(String, Option<String>, bool)> {
        let mut out = Vec::new();
        for edge in p.ov.children(parent).unwrap() {
            let Some(e) = p.ov.entity(&edge.child_id).unwrap() else { continue };
            if p.access.can_read(&p.ov, &e).unwrap() {
                out.push((e.entity_id.clone(), e.name.clone(), e.alive()));
            }
        }
        out.sort();
        out
    }

    /// Whatever a Commit does, the siblings naming keeps are the ones it would read again.
    #[test]
    fn cached_siblings_follow_every_operation() {
        let note = |id: &str, payload: Value| json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_ANNOTATION, "parent_id": "data", "order_key": "n", "payload": payload });
        let mut ws = MemWorkspace::new();
        ws.ok(json!([
            { "op": "entity.create", "entity_id": "f0", "type_id": TYPE_CONTAINER, "parent_id": "data", "order_key": "a", "payload": { "kind": "folder" } },
            { "op": "entity.create", "entity_id": "f1", "type_id": TYPE_CONTAINER, "parent_id": "data", "order_key": "b", "payload": { "kind": "folder" } },
            { "op": "entity.create", "entity_id": "closed", "type_id": TYPE_CONTAINER, "parent_id": "data", "order_key": "c", "payload": { "kind": "folder" } },
            { "op": "entity.create", "entity_id": "old0", "type_id": TYPE_CONTAINER, "parent_id": "f0", "order_key": "a", "payload": { "kind": "folder", "title": "甲" } },
            { "op": "entity.create", "entity_id": "old1", "type_id": TYPE_CONTAINER, "parent_id": "closed", "order_key": "a", "payload": { "kind": "folder", "title": "乙" } },
            { "op": "entity.create", "entity_id": "root-note", "type_id": TYPE_ANNOTATION, "parent_id": "data", "order_key": "d", "payload": { "kind": "note", "body": "x" } },
            note("old-like", json!({ "kind": "note", "body": "", "target": { "entity_id": "root-note" }, "like": true }))
        ]));
        let reader = |deny: &str| {
            let all = crate::access::CapSet::ALL;
            let entry = |allow, deny| vec![crate::access::Applied { subject: "bob".into(), tier: crate::access::Tier::Single, creator: false, allow, deny }];
            Access::from_layers("bob", true, BTreeMap::from([(String::new(), entry(all, crate::access::CapSet::NONE)), (deny.to_string(), entry(crate::access::CapSet::NONE, crate::access::CapSet::of(Cap::Read)))]))
        };
        let mut seed = 0x5eed_1234_u64;
        let mut below = |n: u64| {
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            seed.wrapping_mul(0x2545F4914F6CDD1D) % n
        };
        let mut done = BTreeMap::new();
        for (round, access) in [Access::full("alice"), reader("closed"), reader("f1")].iter().cycle().take(30).enumerate() {
            let env = ws.env(&access.principal, "human", None, true);
            let mut p = Planner::new(&ws.store, &env, access);
            let mut ids: Vec<String> = vec!["old0".into(), "old1".into()];
            for i in 0..80 {
                p.begin_op(i);
                let pick = |ids: &Vec<String>, n: u64| ids[n as usize % ids.len()].clone();
                let parent = ["data", "f0", "f1", "closed"][below(4) as usize];
                let title = ["甲", "乙", "丙"][below(3) as usize];
                let op = match below(9) {
                    0 | 1 => {
                        let id = format!("e{round}-{i}");
                        ids.push(id.clone());
                        json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_CONTAINER, "parent_id": parent, "order_key": "m", "payload": { "kind": "folder", "title": title } })
                    }
                    2 => {
                        let id = format!("like{round}-{i}");
                        ids.push(id.clone());
                        note(&id, json!({ "kind": "note", "body": "", "target": { "entity_id": "root-note" }, "like": true }))
                    }
                    3 => json!({ "op": "entity.delete", "entity_id": if below(3) == 0 { "root-note".to_string() } else { pick(&ids, below(99)) }, "expect": "any" }),
                    4 | 5 => json!({ "op": "entity.restore", "entity_id": if below(3) == 0 { "root-note".to_string() } else { pick(&ids, below(99)) }, "expect": "any" }),
                    6 => json!({ "op": "entity.rename", "entity_id": pick(&ids, below(99)), "name": Value::Null, "expect": "any" }),
                    7 => json!({ "op": "entity.set_keys", "entity_id": pick(&ids, below(99)), "keys": [{ "key": "title", "value": title, "expect": "any" }] }),
                    _ => json!({ "op": "tree.move", "entity_id": pick(&ids, below(99)), "new_parent_id": if below(2) == 0 { parent.to_string() } else { pick(&ids, below(99)) }, "order_key": "k" }),
                };
                // an operation refused midway (a cycle, a deleted target) ends a real Commit: here it wrote nothing
                if dispatch(&mut p, op["op"].as_str().unwrap(), &op).is_ok() {
                    *done.entry(format!("{} {}", op["op"].as_str().unwrap(), op["type_id"].as_str().unwrap_or(""))).or_insert(0) += 1;
                }
                let cached: Vec<String> = p.sibling_cache.keys().cloned().collect();
                for parent in cached {
                    let want = fresh(&p, &parent);
                    // what the caller created here counts, readable or not
                    let own = |id: &str| p.ov.entities[id].created_seq == env.seq;
                    let mut kept: Vec<_> = p.sibling_cache[&parent].list.iter().map(|s| (s.entity_id.clone(), s.name.clone(), s.alive)).filter(|s| want.contains(s) || !own(&s.0)).collect();
                    kept.sort();
                    assert_eq!(kept, want, "under {parent} after {op}");
                }
            }
        }
        assert!(done.len() == 7 && done.values().all(|n| *n > 50), "{done:?}");
    }

    #[test]
    fn an_item_is_touched_once_and_the_order_stays() {
        let ws = MemWorkspace::new();
        let (env, access) = (ws.env("alice", "human", None, false), Access::full("alice"));
        let mut p = Planner::new(&ws.store, &env, &access);
        let cell = |r: &str| sel(json!({ "kind": "table_cell", "record_id": r, "field_id": "f" }));
        for r in ["b", "a", "b", "c", "a"] {
            p.touch("t", cell(r), "value");
        }
        p.touch("t", cell("a"), "schema");
        p.touch("t", None, "value");
        let got: Vec<(Option<String>, &str)> = p.touched.iter().map(|t| (t.selector.as_ref().map(|s| s["record_id"].as_str().unwrap().to_string()), t.change)).collect();
        assert_eq!(got, [(Some("b".into()), "value"), (Some("a".into()), "value"), (Some("c".into()), "value"), (Some("a".into()), "schema"), (None, "value")]);
        p.begin_op(1);
        p.touch("t", cell("b"), "value");
        assert_eq!(p.touched.len(), 1, "the next operation starts over");
    }
}
