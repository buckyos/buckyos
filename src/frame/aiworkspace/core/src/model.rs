//! Working-state rows, the read view (`ReadCtx`) and the candidate overlay
//! (design doc §2.1, §2.5.2). Type adapters only *return* writes into the
//! overlay; nothing in this crate touches storage.

use crate::error::WsResult;
use crate::value::FieldDef;
use loro::LoroDoc;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Deref;

pub type JsonMap = Map<String, Value>;

pub const TYPE_CONTAINER: &str = "buckyos.container";
pub const TYPE_RECORD: &str = "buckyos.record";
pub const TYPE_RICHTEXT: &str = "buckyos.richtext";
pub const TYPE_TABLE: &str = "buckyos.table-source";
pub const TYPE_CELL: &str = "buckyos.cell";
pub const TYPE_ASSET: &str = "buckyos.asset-ref";
pub const TYPE_ANNOTATION: &str = "buckyos.annotation";
/// A wish cell: what one AI inference run needs (phase two §7).
pub const TYPE_WISH: &str = "buckyos.wish";
/// A Block definition saved as a document entity (declarative or HTML; phase two §10.3).
pub const TYPE_BLOCK_DEF: &str = "buckyos.block-def";
/// A navigation point on a free Surface: visual centre and scale (third phase §5).
pub const TYPE_VIEWPORT: &str = "buckyos.viewport";
/// A presentation path: Frames and Viewports in order, with a stage size (third phase §6).
pub const TYPE_SHOW_PATH: &str = "buckyos.show-path";
/// A resource directory (内核架构改进 D01, D25): members by name — uploaded files (AssetRefs) or child
/// directories — isomorphic with the cyfs-ndn DirObject it materializes to. A value-type container: a
/// member name is a version cell, renaming is remove + add. Not the data tree's `container(kind=folder)`.
pub const TYPE_DIR: &str = "buckyos.dir";
/// A task of a presentation session (第四期规划 §5.2, Q07): what participants are asked to answer, by whom, how many.
pub const TYPE_TASK: &str = "buckyos.task";
/// One participant's answer to a task (participant scope, Q07).
pub const TYPE_RESPONSE: &str = "buckyos.response";
/// A result the presenter published for a task (§4: a version made public on purpose, not the raw answers).
pub const TYPE_RESULT: &str = "buckyos.result";
pub const ROOT_ID: &str = "root";
/// System nodes of the two trees (phase two §4): the data tree root, the Surface collection and the
/// canvas content area (a system folder under `data` holding one folder per Surface).
pub const DATA_ID: &str = "data";
pub const SURFACES_ID: &str = "surfaces";
pub const CANVAS_CONTENT_ID: &str = "canvas-content";
/// System folder under `data` holding the presentation paths and Viewports (third phase §6.2).
pub const SHOWS_ID: &str = "shows";
/// System folder under `data` holding a session's feeds, tasks, responses and results (第四期规划 §5.3, Q20). It is
/// not one of the seq-0 nodes: the internal operation `system.ensure` creates it the first time it is needed.
pub const SESSION_ID: &str = "session";
pub const SCOPE_SHARED: &str = "shared";
/// Readable by the presenters and managers of a session Workspace only (第四期规划 §4: notes, all responses).
pub const SCOPE_PRESENTER: &str = "presenter";
/// `participant:<principal>`: that participant's own data, also readable by presenters (Q07).
pub const PARTICIPANT_PREFIX: &str = "participant:";
pub const POLICY_OPEN: &str = "open";
pub const POLICY_LOCK: &str = "lock_required";
/// Reserved key of `key_revs` holding `source.members_rev`.
pub const MEMBERS_KEY: &str = "#members";
/// The document format this release writes. 1.1: viewport placements. 1.2 (基础控件 TODO §5, 树形表格 TODO §5, 待办与日历
/// TODO §5): record reference fields (`ref_table`), `person` fields, option `color` / `icon`, a table's `tree` and
/// `base_date`, a table view's `tree`, relative dates and times (`D<n>`, `D<n>T<HH:MM>`). 1.3: canvas parameters. 1.4
/// (Table 内核与扩展 TODO E7): a table's view part (`view`, `data_mode: "view"`) and its own display defaults
/// (`config`); a cell no longer holds a formula (`{ "$formula" }` of the older formats reads as an empty cell). 1.5: a
/// rich text holds pictures (`image` blocks) and the marks `underline`, `text_color`, `highlight`. A content root says the lowest format that can read it
/// ([`FORMAT_VIEWS`], [`FORMAT_PARAMS`], [`FORMAT_RECORDS`], [`FORMAT_VIEWPORT`], [`BASE_FORMAT`]): content that uses
/// none of the additions still loads on an older release.
pub const FORMAT_VERSION: &str = "1.5";
pub const FORMAT_VIEWS: &str = "1.4";
pub const FORMAT_PARAMS: &str = "1.3";
/// Content with what 1.2 added and nothing newer.
pub const FORMAT_RECORDS: &str = "1.2";
/// Content with a viewport placement and nothing of 1.2.
pub const FORMAT_VIEWPORT: &str = "1.1";
pub const BASE_FORMAT: &str = "1.0";

/// A content root or a package of `version` is read by this release.
pub fn format_supported(version: &str) -> bool {
    matches!(version, FORMAT_VERSION | FORMAT_VIEWS | FORMAT_PARAMS | FORMAT_RECORDS | FORMAT_VIEWPORT | BASE_FORMAT)
}
/// 1.1: Block-controls (`mindmap` containers, `"auto"` placement components, Blocks under Blocks inside a control,
/// `slot`; 脑图方案 R12). 1.2: finding, reading and querying (核心 API 调整): `doc.list`, `doc.find`, `doc.read { as,
/// path }`, `doc.query` takes `text` or `sql` only (the table query moved to SQL, URL tables to `doc.source_query`),
/// every entity has a name. 1.3: `placement.viewport`. 1.4: a rich text change in `doc.get_changes` carries its update
/// bytes and the position versions it gave, no longer the whole ast and block index (内核性能 H2). 1.5: a rich text
/// holds `image` blocks and the marks `underline`, `text_color`, `highlight`; an editor of an older minor drops what
/// it does not know, so its `richtext.apply_update` is refused on a text with any of them. Commit requests of an
/// older minor are still accepted.
pub const PROTOCOL_VERSION: &str = "1.5";

/// Requests speaking `version` are understood: the same major version, a minor not newer than ours.
pub fn supports_protocol(version: &str) -> bool {
    let split = |v: &str| v.split_once('.').and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)));
    match (split(version), split(PROTOCOL_VERSION)) {
        (Some((major, minor)), Some((our_major, our_minor))) => major == our_major && minor <= our_minor,
        _ => false,
    }
}

pub fn is_known_type(t: &str) -> bool {
    matches!(t, TYPE_CONTAINER | TYPE_RECORD | TYPE_RICHTEXT | TYPE_TABLE | TYPE_CELL | TYPE_ASSET | TYPE_ANNOTATION | TYPE_WISH | TYPE_BLOCK_DEF | TYPE_VIEWPORT | TYPE_SHOW_PATH | TYPE_DIR | TYPE_TASK | TYPE_RESPONSE | TYPE_RESULT)
}

/// The session entity types: they live only in the `session` system folder and are written only by the session
/// service (origin `session`).
pub fn is_session_type(t: &str) -> bool {
    matches!(t, TYPE_TASK | TYPE_RESPONSE | TYPE_RESULT)
}

/// The business Schema versions this build understands of a built-in type (内核架构改进 D01). An entity of
/// a known type with another version, or of an unknown type, is an *opaque object*: stored, read and
/// replayed verbatim, never judged by a business validator, and closed to content operations.
pub fn supports_schema_version(t: &str, v: u32) -> bool {
    is_known_type(t) && v == 1
}

/// Presentation entities: they live only in the `shows` system folder.
pub fn is_show_type(t: &str) -> bool {
    matches!(t, TYPE_VIEWPORT | TYPE_SHOW_PATH)
}

/// Types that live in the data tree (everything that is neither a container nor a Block).
pub fn is_data_type(t: &str) -> bool {
    matches!(t, TYPE_RECORD | TYPE_RICHTEXT | TYPE_TABLE | TYPE_ASSET | TYPE_ANNOTATION | TYPE_WISH | TYPE_BLOCK_DEF | TYPE_DIR)
}

/// Fixed entities every Workspace has; they cannot be created, deleted, moved or renamed by operations.
pub fn is_system_id(id: &str) -> bool {
    matches!(id, ROOT_ID | DATA_ID | SURFACES_ID | CANVAS_CONTENT_ID | SHOWS_ID | SESSION_ID)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityRow {
    pub entity_id: String,
    pub type_id: String,
    pub schema_version: u32,
    /// The business Schema this entity follows when it is not the built-in one of `type_id`
    /// (D01: a declared Schema's identifier, `<name>@<version>`); `None` for built-in types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_id: Option<String>,
    pub scope: String,
    pub name: Option<String>,
    pub write_policy: String,
    pub payload: JsonMap,
    pub key_revs: BTreeMap<String, u64>,
    /// Generation dependency record (phase two §7.3): which wish run produced this content and
    /// which input versions it read. Entity-level metadata, not part of the type's payload.
    #[serde(default)]
    pub derived: Option<Value>,
    /// Who created it (权限需求 R6): the principal the creating Commit was judged as; `@creator` entries apply to them.
    /// Kept by this deployment only (never part of the content); `None` for the system nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    pub created_seq: u64,
    pub meta_rev: u64,
    pub content_rev: u64,
    pub life_rev: u64,
    pub deleted_seq: Option<u64>,
}

impl EntityRow {
    pub fn alive(&self) -> bool {
        self.deleted_seq.is_none()
    }
    pub fn key_rev(&self, key: &str) -> u64 {
        self.key_revs.get(key).copied().unwrap_or(0)
    }
    /// An opaque object (D01): unknown type or a Schema version this build does not know. Its payload is
    /// kept and read verbatim; content operations are refused with the returned code (V20).
    pub fn degraded(&self) -> Option<&'static str> {
        if !is_known_type(&self.type_id) {
            Some("MISSING_EXTENSION")
        } else if !supports_schema_version(&self.type_id, self.schema_version) {
            Some("UNSUPPORTED_VERSION")
        } else {
            None
        }
    }
    pub fn opaque(&self) -> bool {
        self.degraded().is_some()
    }
    pub fn owner(&self) -> Option<&str> {
        self.scope.strip_prefix("user:")
    }
    /// The participant a `participant:` scoped entity belongs to.
    pub fn participant(&self) -> Option<&str> {
        self.scope.strip_prefix(PARTICIPANT_PREFIX)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeEdge {
    pub child_id: String,
    pub parent_id: String,
    pub order_key: String,
    pub placement: Option<Value>,
    pub struct_rev: u64,
}

/// Tree edges by child, with the children of every parent at hand. Read as the map; written through its methods only.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Edges {
    by_child: BTreeMap<String, TreeEdge>,
    children: HashMap<String, BTreeSet<String>>,
}

impl Deref for Edges {
    type Target = BTreeMap<String, TreeEdge>;
    fn deref(&self) -> &Self::Target {
        &self.by_child
    }
}

impl Edges {
    pub fn put(&mut self, e: TreeEdge) {
        if self.by_child.get(&e.child_id).map(|old| &old.parent_id) != Some(&e.parent_id) {
            self.remove(&e.child_id);
            self.children.entry(e.parent_id.clone()).or_default().insert(e.child_id.clone());
        }
        self.by_child.insert(e.child_id.clone(), e);
    }
    pub fn remove(&mut self, child: &str) {
        if let Some(old) = self.by_child.remove(child) {
            unindex(&mut self.children, &old.parent_id, child);
        }
    }
    /// The edges under `parent`, by child id.
    pub fn children(&self, parent: &str) -> impl Iterator<Item = &TreeEdge> {
        self.children.get(parent).into_iter().flatten().map(|c| &self.by_child[c])
    }
    pub fn into_map(self) -> BTreeMap<String, TreeEdge> {
        self.by_child
    }
}

/// Reference edges, with those that name each local entity at hand. Read as the set (it is ordered by source); written
/// through its methods only.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Refs {
    all: BTreeSet<RefEdge>,
    to: HashMap<String, BTreeSet<RefEdge>>,
}

impl Deref for Refs {
    type Target = BTreeSet<RefEdge>;
    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

impl Refs {
    pub fn put(&mut self, r: RefEdge) {
        if r.dst_workspace_id.is_empty() && !self.all.contains(&r) {
            self.to.entry(r.dst_entity_id.clone()).or_default().insert(r.clone());
        }
        self.all.insert(r);
    }
    pub fn remove(&mut self, r: &RefEdge) {
        if self.all.remove(r) && r.dst_workspace_id.is_empty() {
            unindex(&mut self.to, &r.dst_entity_id, r);
        }
    }
    /// The references that name the local entity `dst`.
    pub fn to(&self, dst: &str) -> impl Iterator<Item = &RefEdge> {
        self.to.get(dst).into_iter().flatten()
    }
    pub fn from<'a>(&'a self, src: &'a str) -> impl Iterator<Item = &'a RefEdge> {
        self.all.range(RefEdge::local(src, "", "", "")..).take_while(move |r| r.src_entity_id == src)
    }
    pub fn into_set(self) -> BTreeSet<RefEdge> {
        self.all
    }
}

fn unindex<T: Ord, Q: Ord + ?Sized>(index: &mut HashMap<String, BTreeSet<T>>, key: &str, item: &Q)
where
    T: std::borrow::Borrow<Q>,
{
    if let Some(set) = index.get_mut(key) {
        set.remove(item);
        if set.is_empty() {
            index.remove(key);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldRow {
    pub source_id: String,
    pub field_id: String,
    pub def: FieldDef,
    pub order_key: String,
    pub def_rev: u64,
    pub type_rev: u64,
    pub values_rev: u64,
    pub deleted_seq: Option<u64>,
}

impl FieldRow {
    pub fn alive(&self) -> bool {
        self.deleted_seq.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordRow {
    pub source_id: String,
    pub record_id: String,
    pub values: JsonMap,
    pub revs: BTreeMap<String, u64>,
    pub meta: JsonMap,
    pub body_entity_id: Option<String>,
    pub created_seq: u64,
    pub rev: u64,
    pub deleted_seq: Option<u64>,
}

impl RecordRow {
    pub fn alive(&self) -> bool {
        self.deleted_seq.is_none()
    }
    pub fn value_rev(&self, field: &str) -> u64 {
        self.revs.get(field).copied().unwrap_or(0)
    }
}

/// One edge of the reference index. Empty string means "none" (never NULL, so
/// the primary key can deduplicate).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RefEdge {
    pub src_entity_id: String,
    pub src_selector: String,
    pub kind: String,
    pub dst_workspace_id: String,
    pub dst_entity_id: String,
    pub dst_object_id: String,
    pub dst_query_json: String,
}

impl RefEdge {
    pub fn local(src: &str, selector: &str, kind: &str, dst: &str) -> RefEdge {
        RefEdge {
            src_entity_id: src.into(),
            src_selector: selector.into(),
            kind: kind.into(),
            dst_workspace_id: String::new(),
            dst_entity_id: dst.into(),
            dst_object_id: String::new(),
            dst_query_json: String::new(),
        }
    }
    /// The frozen reference catalogue (内核架构改进 D05, §5.2): every kind names its version selection
    /// (`live` follows the target, `fixed` names a content) and its integrity (`strong` keeps the target
    /// alive, `weak` may dangle). `REF_KINDS` is what the README (“References”) mirrors.
    pub const KINDS: &'static [(&'static str, &'static str, &'static str, &'static str)] = REF_KINDS;

    pub fn mode(&self) -> &'static str {
        REF_KINDS.iter().find(|(k, ..)| *k == self.kind).map(|(_, m, ..)| *m).unwrap_or("live")
    }

    pub fn integrity(&self) -> &'static str {
        REF_KINDS.iter().find(|(k, ..)| *k == self.kind).map(|(_, _, i, _)| *i).unwrap_or("weak")
    }

    /// Only a strong reference keeps its target alive. The target of a weak one may go: a wish input then
    /// reads "引用不可用", a line keeps its stored end position, a step becomes a dangling item, a link is dead.
    pub fn blocks_delete(&self) -> bool {
        self.integrity() == "strong"
    }
}

/// `(kind, mode, integrity, meaning)` of every reference kind. New kinds are protocol changes.
pub const REF_KINDS: &[(&str, &str, &str, &str)] = &[
    ("bind", "live", "strong", "a Block shows this data (source_ref, bindings)"),
    ("owns", "live", "strong", "the data was created with this Block on a canvas, or the picture with this rich text: it goes when nothing shows it any more (D05)"),
    ("embed", "live", "strong", "a rich text block embeds this entity (object_embed) or shows this picture (image)"),
    ("value", "live", "strong", "a table cell or record property holds an object_ref to this entity"),
    ("value_link", "live", "weak", "an image or canvas field links to its target"),
    ("body", "live", "strong", "a table record's body rich text"),
    ("def", "live", "strong", "a Block uses this Block definition"),
    ("asset", "fixed", "strong", "an AssetRef or a directory member names this content object"),
    ("log", "fixed", "strong", "a wish's run record keeps this macro output log (read with update on the wish)"),
    ("member", "live", "strong", "a resource directory holds this child directory"),
    ("def_source", "live", "strong", "a Block definition's build source snapshot (a resource directory; extension controls P0)"),
    ("def_dep", "live", "strong", "a control definition builds on this definition (deps; extension controls P1)"),
    ("object_link", "live", "weak", "an inline link in a rich text (dead when the target goes)"),
    ("input", "live", "weak", "a wish reads this entity"),
    ("derived", "fixed", "weak", "a result was generated from this version of the entity"),
    ("produced", "live", "weak", "a wish produced this result"),
    ("anchor", "live", "weak", "an annotation is anchored on this entity"),
    ("connector_endpoint", "live", "weak", "a connector's bound end"),
    ("show_target", "live", "weak", "a step of a presentation path"),
    ("show_surface", "live", "weak", "a Viewport's Surface"),
    ("source", "live", "weak", "a data entity is materialized from this Source (D12)"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetInfo {
    pub object_id: String,
    pub media_type: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockInfo {
    /// Parent block id; empty for top-level blocks.
    pub parent: String,
    pub node_type: String,
    pub hash: String,
    pub struct_rev: u64,
}

pub type BlockIndex = BTreeMap<String, BlockInfo>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RichTextMeta {
    pub entity_id: String,
    pub lineage_id: String,
    pub engine: String,
    pub engine_version: String,
    pub encoding: String,
    /// Canonical AST matching `entities.content_rev`; always decoded by the backend.
    pub ast: Value,
    pub block_index: BlockIndex,
}

/// A rich text with its live CRDT document. The persisted authority is
/// snapshot + updates; this document is a cache of it.
#[derive(Debug, Clone)]
pub struct RichTextState {
    pub meta: RichTextMeta,
    pub doc: LoroDoc,
}

/// How a page of a table's rows is cut (`doc.read` with a table selector).
#[derive(Debug, Clone, Default)]
pub struct TablePage {
    pub limit: usize,
    pub offset: usize,
    /// The reader's IANA zone: relative times without a zone of their own are its wall clock.
    pub tz: Option<String>,
}

/// Read-only view used while planning. One instance sees one consistent state.
pub trait ReadCtx {
    fn record_creator(&self, seq: u64) -> WsResult<Option<String>> { Ok(self.commit_info(seq)?.map(|(principal, _)| principal)) }
    fn commit_info(&self, _seq: u64) -> WsResult<Option<(String, i64)>> { Ok(None) }
    /// The rows a view of `table` selects, read through its logical table: `{ rows, total, as_tree, groups?,
    /// diagnostics }`, `groups` (`[{ key, count }]`) in key order. Only a context over SQLite answers (Table 内核与扩展
    /// TODO P0.5: every table query runs SQL); a replica runs the compiled SQL on its own SQLite.
    fn table_page(&self, _access: &crate::access::Access, _table: &EntityRow, _view: &crate::sqlview::ViewDef, _page: &TablePage) -> WsResult<Value> {
        Err(crate::WsError::new(crate::Code::DependencyUnavailable, "table queries run on SQLite"))
    }
    fn entity(&self, id: &str) -> WsResult<Option<EntityRow>>;
    fn edge(&self, child: &str) -> WsResult<Option<TreeEdge>>;
    /// All edges under `parent`, ordered by `(order_key, child_id)`; includes deleted entities.
    fn children(&self, parent: &str) -> WsResult<Vec<TreeEdge>>;
    fn field(&self, source: &str, field: &str) -> WsResult<Option<FieldRow>>;
    /// All fields (including tombstones), ordered by `(order_key, field_id)`.
    fn fields(&self, source: &str) -> WsResult<Vec<FieldRow>>;
    fn record(&self, source: &str, record: &str) -> WsResult<Option<RecordRow>>;
    /// Visit every record row (including tombstones) in `record_id` order; return `false` to stop.
    fn scan_records(&self, source: &str, visit: &mut dyn FnMut(&RecordRow) -> WsResult<bool>) -> WsResult<()>;
    /// Like `scan_records`, from the first record whose id is `>= from` (`""`: all of them).
    fn scan_records_from(&self, source: &str, from: &str, visit: &mut dyn FnMut(&RecordRow) -> WsResult<bool>) -> WsResult<()> {
        self.scan_records(source, &mut |r| if r.record_id.as_str() < from { Ok(true) } else { visit(r) })
    }
    /// The live records of a table whose `field` holds one of `values`, with the value held; equal is what
    /// [`value_key`] says (a store answers without decoding every record).
    fn holders(&self, source: &str, field: &str, values: &[Value]) -> WsResult<Vec<(String, Value)>> {
        let keys: BTreeSet<String> = values.iter().map(value_key).collect();
        let mut out = vec![];
        self.scan_records(source, &mut |r| {
            if let Some(v) = r.values.get(field).filter(|v| r.alive() && keys.contains(&value_key(v))) {
                out.push((r.record_id.clone(), v.clone()));
            }
            Ok(true)
        })?;
        Ok(out)
    }
    /// The live records of a table (a store counts them without decoding each: `doc.read` of a 100 000-record table).
    fn record_count(&self, source: &str) -> WsResult<u64> {
        let mut n = 0u64;
        self.scan_records(source, &mut |r| {
            n += r.alive() as u64;
            Ok(true)
        })?;
        Ok(n)
    }
    fn richtext(&self, id: &str) -> WsResult<Option<RichTextState>>;
    fn refs_to(&self, dst_entity: &str) -> WsResult<Vec<RefEdge>>;
    fn refs_from(&self, src_entity: &str) -> WsResult<Vec<RefEdge>>;
    /// A verified, available asset (already referenced or staged by an upload).
    fn asset(&self, object_id: &str) -> WsResult<Option<AssetInfo>>;
    fn verify_footprint_jwt(&self, _actor: &str, _id: &str, _jwt: &str) -> WsResult<bool> {
        Ok(false)
    }
}

/// `id` and what it is under, nearest first, read as it goes. It ends at the root, or after 4096 steps in a damaged
/// tree that runs in a circle.
pub fn ancestors<'a>(ctx: &'a dyn ReadCtx, id: &str) -> impl Iterator<Item = WsResult<String>> + 'a {
    let (mut start, mut at) = (Some(id.to_string()), None::<String>);
    (0..4096).map_while(move |_| {
        at = match &at {
            None => start.take(),
            Some(child) => match ctx.edge(child) {
                Ok(edge) => edge.map(|e| e.parent_id),
                Err(e) => return Some(Err(e)),
            },
        };
        at.clone().map(Ok)
    })
}

/// Is `id` somewhere below `ancestor`?
pub fn is_under(ctx: &dyn ReadCtx, id: &str, ancestor: &str) -> WsResult<bool> {
    for up in ancestors(ctx, id).skip(1) {
        if up? == ancestor {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What values of a unique field are compared by: a number as the float it is, the rest by their JSON text.
pub fn value_key(v: &Value) -> String {
    v.as_f64().map_or_else(|| v.to_string(), |f| f.to_string())
}

/// Candidate state of one Commit: writes produced so far, layered over the base.
/// Dropping it discards the candidate; nothing was touched underneath.
pub struct Overlay<'a> {
    pub base: &'a dyn ReadCtx,
    pub entities: BTreeMap<String, EntityRow>,
    pub edges: Edges,
    pub fields: BTreeMap<(String, String), FieldRow>,
    pub records: BTreeMap<(String, String), RecordRow>,
    pub richtexts: BTreeMap<String, RichTextState>,
    /// CRDT update bytes in application order: `(entity_id, bytes)`.
    pub rt_updates: Vec<(String, Vec<u8>)>,
    /// Rich texts created in this batch (their full snapshot must be stored).
    pub rt_created: BTreeSet<String>,
    pub ref_add: Refs,
    pub ref_del: BTreeSet<RefEdge>,
    pub assets: BTreeMap<String, AssetInfo>,
}

impl<'a> Overlay<'a> {
    pub fn new(base: &'a dyn ReadCtx) -> Self {
        Overlay {
            base,
            entities: BTreeMap::new(),
            edges: Edges::default(),
            fields: BTreeMap::new(),
            records: BTreeMap::new(),
            richtexts: BTreeMap::new(),
            rt_updates: Vec::new(),
            rt_created: BTreeSet::new(),
            ref_add: Refs::default(),
            ref_del: BTreeSet::new(),
            assets: BTreeMap::new(),
        }
    }
    pub fn put_entity(&mut self, e: EntityRow) {
        self.entities.insert(e.entity_id.clone(), e);
    }
    pub fn put_edge(&mut self, e: TreeEdge) {
        self.edges.put(e);
    }
    pub fn put_field(&mut self, f: FieldRow) {
        self.fields.insert((f.source_id.clone(), f.field_id.clone()), f);
    }
    pub fn put_record(&mut self, r: RecordRow) {
        self.records.insert((r.source_id.clone(), r.record_id.clone()), r);
    }
    pub fn add_ref(&mut self, r: RefEdge) {
        self.ref_del.remove(&r);
        self.ref_add.put(r);
    }
    pub fn del_ref(&mut self, r: RefEdge) {
        self.ref_add.remove(&r);
        self.ref_del.insert(r);
    }
    /// Replace the reference set of one source position: `old` → `new`.
    pub fn set_refs(&mut self, old: &BTreeSet<RefEdge>, new: &BTreeSet<RefEdge>) {
        for r in old.difference(new) {
            self.del_ref(r.clone());
        }
        for r in new.difference(old) {
            self.add_ref(r.clone());
        }
    }
}

/// The owned content of an overlay: what a store has to persist atomically.
#[derive(Clone)]
pub struct Changes {
    pub entities: BTreeMap<String, EntityRow>,
    pub edges: BTreeMap<String, TreeEdge>,
    pub fields: BTreeMap<(String, String), FieldRow>,
    pub records: BTreeMap<(String, String), RecordRow>,
    pub richtexts: BTreeMap<String, RichTextState>,
    pub rt_updates: Vec<(String, Vec<u8>)>,
    pub rt_created: BTreeSet<String>,
    pub ref_add: BTreeSet<RefEdge>,
    pub ref_del: BTreeSet<RefEdge>,
    pub assets: BTreeMap<String, AssetInfo>,
}

impl<'a> Overlay<'a> {
    pub fn into_changes(self) -> Changes {
        Changes {
            entities: self.entities,
            edges: self.edges.into_map(),
            fields: self.fields,
            records: self.records,
            richtexts: self.richtexts,
            rt_updates: self.rt_updates,
            rt_created: self.rt_created,
            ref_add: self.ref_add.into_set(),
            ref_del: self.ref_del,
            assets: self.assets,
        }
    }
}

fn with_added<'a>(mut out: Vec<RefEdge>, added: impl Iterator<Item = &'a RefEdge>) -> Vec<RefEdge> {
    let mut added = added.peekable();
    if added.peek().is_some() {
        let known: BTreeSet<&RefEdge> = out.iter().collect();
        let new: Vec<RefEdge> = added.filter(|r| !known.contains(r)).cloned().collect();
        out.extend(new);
    }
    out
}

impl ReadCtx for Overlay<'_> {
    fn entity(&self, id: &str) -> WsResult<Option<EntityRow>> {
        match self.entities.get(id) {
            Some(e) => Ok(Some(e.clone())),
            None => self.base.entity(id),
        }
    }
    fn edge(&self, child: &str) -> WsResult<Option<TreeEdge>> {
        match self.edges.get(child) {
            Some(e) => Ok(Some(e.clone())),
            None => self.base.edge(child),
        }
    }
    fn children(&self, parent: &str) -> WsResult<Vec<TreeEdge>> {
        let mut out: Vec<TreeEdge> =
            self.base.children(parent)?.into_iter().filter(|e| !self.edges.contains_key(&e.child_id)).collect();
        out.extend(self.edges.children(parent).cloned());
        out.sort_by(|a, b| (&a.order_key, &a.child_id).cmp(&(&b.order_key, &b.child_id)));
        Ok(out)
    }
    fn field(&self, source: &str, field: &str) -> WsResult<Option<FieldRow>> {
        match self.fields.get(&(source.to_string(), field.to_string())) {
            Some(f) => Ok(Some(f.clone())),
            None => self.base.field(source, field),
        }
    }
    fn fields(&self, source: &str) -> WsResult<Vec<FieldRow>> {
        let mut out: Vec<FieldRow> = self
            .base
            .fields(source)?
            .into_iter()
            .filter(|f| !self.fields.contains_key(&(source.to_string(), f.field_id.clone())))
            .collect();
        out.extend(fields_of(&self.fields, source).cloned());
        out.sort_by(|a, b| (&a.order_key, &a.field_id).cmp(&(&b.order_key, &b.field_id)));
        Ok(out)
    }
    fn record(&self, source: &str, record: &str) -> WsResult<Option<RecordRow>> {
        match self.records.get(&(source.to_string(), record.to_string())) {
            Some(r) => Ok(Some(r.clone())),
            None => self.base.record(source, record),
        }
    }
    fn scan_records(&self, source: &str, visit: &mut dyn FnMut(&RecordRow) -> WsResult<bool>) -> WsResult<()> {
        let lo = (source.to_string(), String::new());
        let mut local = self.records.range(lo..).take_while(|((s, _), _)| s == source).map(|(_, r)| r).peekable();
        let mut stopped = false;
        self.base.scan_records(source, &mut |r| {
            while let Some(l) = local.peek() {
                if l.record_id < r.record_id {
                    let l = local.next().unwrap();
                    if !visit(l)? {
                        stopped = true;
                        return Ok(false);
                    }
                } else {
                    break;
                }
            }
            let row = match local.peek() {
                Some(l) if l.record_id == r.record_id => local.next().unwrap(),
                _ => r,
            };
            if !visit(row)? {
                stopped = true;
                return Ok(false);
            }
            Ok(true)
        })?;
        if !stopped {
            for l in local {
                if !visit(l)? {
                    break;
                }
            }
        }
        Ok(())
    }
    fn holders(&self, source: &str, field: &str, values: &[Value]) -> WsResult<Vec<(String, Value)>> {
        let keys: BTreeSet<String> = values.iter().map(value_key).collect();
        let mut out = self.base.holders(source, field, values)?;
        let mut key = (source.to_string(), String::new());
        out.retain(|(rid, _)| {
            key.1.clone_from(rid);
            !self.records.contains_key(&key)
        });
        for ((_, rid), r) in self.records.range((source.to_string(), String::new())..).take_while(|((s, _), _)| s == source) {
            if let Some(v) = r.values.get(field).filter(|v| r.alive() && keys.contains(&value_key(v))) {
                out.push((rid.clone(), v.clone()));
            }
        }
        Ok(out)
    }
    fn richtext(&self, id: &str) -> WsResult<Option<RichTextState>> {
        match self.richtexts.get(id) {
            Some(r) => Ok(Some(r.clone())),
            None => self.base.richtext(id),
        }
    }
    fn refs_to(&self, dst_entity: &str) -> WsResult<Vec<RefEdge>> {
        let out = self.base.refs_to(dst_entity)?.into_iter().filter(|r| !self.ref_del.contains(r)).collect();
        Ok(with_added(out, self.ref_add.to(dst_entity)))
    }
    fn refs_from(&self, src_entity: &str) -> WsResult<Vec<RefEdge>> {
        let out = self.base.refs_from(src_entity)?.into_iter().filter(|r| !self.ref_del.contains(r)).collect();
        Ok(with_added(out, self.ref_add.from(src_entity)))
    }
    fn asset(&self, object_id: &str) -> WsResult<Option<AssetInfo>> {
        self.base.asset(object_id)
    }
}

fn fields_of<'a>(fields: &'a BTreeMap<(String, String), FieldRow>, source: &'a str) -> impl Iterator<Item = &'a FieldRow> {
    fields.range((source.to_string(), String::new())..).take_while(move |((s, _), _)| s == source).map(|(_, f)| f)
}

/// In-memory `ReadCtx`, used by tests and as the replica's simplest backing.
#[derive(Default, Clone)]
pub struct MemStore {
    pub entities: BTreeMap<String, EntityRow>,
    pub edges: Edges,
    pub fields: BTreeMap<(String, String), FieldRow>,
    pub records: BTreeMap<(String, String), RecordRow>,
    pub richtexts: BTreeMap<String, RichTextState>,
    pub refs: Refs,
    pub assets: BTreeMap<String, AssetInfo>,
}

impl MemStore {
    /// A store holding the root and the system nodes, as a freshly created Workspace.
    pub fn with_root() -> MemStore {
        let mut m = MemStore::default();
        for (e, edge) in system_entities(None) {
            m.entities.insert(e.entity_id.clone(), e);
            if let Some(edge) = edge {
                m.edges.put(edge);
            }
        }
        m
    }

    pub fn apply(&mut self, c: Changes) {
        self.entities.extend(c.entities);
        for e in c.edges.into_values() {
            self.edges.put(e);
        }
        self.fields.extend(c.fields);
        self.records.extend(c.records);
        self.richtexts.extend(c.richtexts);
        for r in c.ref_del {
            self.refs.remove(&r);
        }
        for r in c.ref_add {
            self.refs.put(r);
        }
        self.assets.extend(c.assets);
    }
}

pub fn system_container(id: &str, kind: &str, name: Option<&str>, title: Option<&str>) -> EntityRow {
    let mut payload = Map::new();
    payload.insert("kind".into(), Value::String(kind.into()));
    if let Some(t) = title {
        payload.insert("title".into(), Value::String(t.into()));
    }
    if id == CANVAS_CONTENT_ID {
        payload.insert("system".into(), Value::String("canvas_content".into()));
    }
    if id == SHOWS_ID {
        payload.insert("system".into(), Value::String("shows".into()));
    }
    if id == SESSION_ID {
        payload.insert("system".into(), Value::String("session".into()));
    }
    let mut key_revs = BTreeMap::new();
    for k in payload.keys() {
        key_revs.insert(k.clone(), 0);
    }
    EntityRow {
        entity_id: id.into(),
        type_id: TYPE_CONTAINER.into(),
        schema_version: 1,
        schema_id: None,
        scope: SCOPE_SHARED.into(),
        name: name.map(str::to_string),
        write_policy: POLICY_OPEN.into(),
        payload,
        key_revs,
        derived: None,
        created_by: None,
        created_seq: 0,
        meta_rev: 0,
        content_rev: 0,
        life_rev: 0,
        deleted_seq: None,
    }
}

/// The root container every Workspace starts with (`seq` 0).
pub fn root_entity() -> EntityRow {
    let mut root = system_container(ROOT_ID, "root", None, None);
    root.payload.insert("layout".into(), serde_json::json!({ "mode": "flow" }));
    root.key_revs.insert("layout".into(), 0);
    root
}

/// Root plus the system nodes of the two trees (phase two §4.5), with their edges, in
/// parent-before-child order. `title` becomes the root's title.
pub fn system_entities(title: Option<&str>) -> Vec<(EntityRow, Option<TreeEdge>)> {
    let edge = |child: &str, parent: &str, key: &str| TreeEdge { child_id: child.into(), parent_id: parent.into(), order_key: key.into(), placement: None, struct_rev: 0 };
    let mut root = root_entity();
    if let Some(t) = title.filter(|t| !t.is_empty()) {
        root.payload.insert("title".into(), Value::String(t.into()));
        root.key_revs.insert("title".into(), 0);
    }
    vec![
        (root, None),
        (system_container(DATA_ID, "data", Some("data"), Some("Data")), Some(edge(DATA_ID, ROOT_ID, "a"))),
        (system_container(SURFACES_ID, "surfaces", Some("surfaces"), Some("Canvases")), Some(edge(SURFACES_ID, ROOT_ID, "b"))),
        (system_container(SHOWS_ID, "folder", Some("shows"), Some("Presentation paths")), Some(edge(SHOWS_ID, DATA_ID, "zy"))),
        (system_container(CANVAS_CONTENT_ID, "folder", Some("canvas-content"), Some("Canvas content")), Some(edge(CANVAS_CONTENT_ID, DATA_ID, "zz"))),
    ]
}

impl ReadCtx for MemStore {
    fn entity(&self, id: &str) -> WsResult<Option<EntityRow>> {
        Ok(self.entities.get(id).cloned())
    }
    fn edge(&self, child: &str) -> WsResult<Option<TreeEdge>> {
        Ok(self.edges.get(child).cloned())
    }
    fn children(&self, parent: &str) -> WsResult<Vec<TreeEdge>> {
        let mut out: Vec<TreeEdge> = self.edges.children(parent).cloned().collect();
        out.sort_by(|a, b| (&a.order_key, &a.child_id).cmp(&(&b.order_key, &b.child_id)));
        Ok(out)
    }
    fn field(&self, source: &str, field: &str) -> WsResult<Option<FieldRow>> {
        Ok(self.fields.get(&(source.to_string(), field.to_string())).cloned())
    }
    fn fields(&self, source: &str) -> WsResult<Vec<FieldRow>> {
        let mut out: Vec<FieldRow> = fields_of(&self.fields, source).cloned().collect();
        out.sort_by(|a, b| (&a.order_key, &a.field_id).cmp(&(&b.order_key, &b.field_id)));
        Ok(out)
    }
    fn record(&self, source: &str, record: &str) -> WsResult<Option<RecordRow>> {
        Ok(self.records.get(&(source.to_string(), record.to_string())).cloned())
    }
    fn scan_records(&self, source: &str, visit: &mut dyn FnMut(&RecordRow) -> WsResult<bool>) -> WsResult<()> {
        self.scan_records_from(source, "", visit)
    }
    fn scan_records_from(&self, source: &str, from: &str, visit: &mut dyn FnMut(&RecordRow) -> WsResult<bool>) -> WsResult<()> {
        let lo = (source.to_string(), from.to_string());
        for (_, r) in self.records.range(lo..).take_while(|((s, _), _)| s == source) {
            if !visit(r)? {
                break;
            }
        }
        Ok(())
    }
    fn richtext(&self, id: &str) -> WsResult<Option<RichTextState>> {
        Ok(self.richtexts.get(id).cloned())
    }
    fn refs_to(&self, dst_entity: &str) -> WsResult<Vec<RefEdge>> {
        Ok(self.refs.to(dst_entity).cloned().collect())
    }
    fn refs_from(&self, src_entity: &str) -> WsResult<Vec<RefEdge>> {
        Ok(self.refs.from(src_entity).cloned().collect())
    }
    fn asset(&self, object_id: &str) -> WsResult<Option<AssetInfo>> {
        Ok(self.assets.get(object_id).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever is written, the indexed reads are what a scan of everything finds — under an overlay too.
    #[test]
    fn indexed_reads_are_what_a_scan_finds() {
        let mut seed = 0x51ed_270b_u64;
        let mut below = |n: u64| {
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            seed.wrapping_mul(0x2545F4914F6CDD1D) % n
        };
        let mut m = MemStore::default();
        for round in 0..60 {
            let mut o = Overlay::new(&m);
            let (mut edges, mut refs) = (m.edges.clone().into_map(), m.refs.clone().into_set());
            for _ in 0..30 {
                let (a, b) = (format!("e{}", below(12)), format!("e{}", below(12)));
                match below(5) {
                    0 | 1 => {
                        let e = TreeEdge { child_id: a.clone(), parent_id: b, order_key: format!("k{}", below(4)), placement: None, struct_rev: round };
                        edges.insert(a, e.clone());
                        o.put_edge(e);
                    }
                    n => {
                        let mut r = RefEdge::local(&a, &format!("s{}", below(2)), "bind", &b);
                        if below(4) == 0 {
                            r.dst_workspace_id = "ws_other".into();
                        }
                        if n == 2 {
                            refs.remove(&r);
                            o.del_ref(r);
                        } else {
                            refs.insert(r.clone());
                            o.add_ref(r);
                        }
                    }
                }
            }
            let check = |ctx: &dyn ReadCtx| {
                for i in 0..12 {
                    let id = format!("e{i}");
                    let mut children: Vec<TreeEdge> = edges.values().filter(|e| e.parent_id == id).cloned().collect();
                    children.sort_by(|a, b| (&a.order_key, &a.child_id).cmp(&(&b.order_key, &b.child_id)));
                    assert_eq!(ctx.children(&id).unwrap(), children);
                    let sorted = |mut v: Vec<RefEdge>| {
                        v.sort();
                        v
                    };
                    let to: Vec<RefEdge> = refs.iter().filter(|r| r.dst_entity_id == id && r.dst_workspace_id.is_empty()).cloned().collect();
                    assert_eq!(sorted(ctx.refs_to(&id).unwrap()), to);
                    let from: Vec<RefEdge> = refs.iter().filter(|r| r.src_entity_id == id).cloned().collect();
                    assert_eq!(sorted(ctx.refs_from(&id).unwrap()), from);
                }
            };
            check(&o);
            let changes = o.into_changes();
            m.apply(changes);
            check(&m);
            if round % 7 == 0 {
                let gone = format!("e{}", below(12));
                m.edges.remove(&gone);
                assert!(m.edges.iter().all(|(id, _)| *id != gone) && (0..12).all(|p| m.edges.children(&format!("e{p}")).all(|e| e.child_id != gone)));
            }
        }
    }
}
