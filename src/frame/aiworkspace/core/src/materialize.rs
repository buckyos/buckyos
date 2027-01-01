//! NamedObject materialization and package loading (design doc §2.10, §4.4).
//!
//! What gets hashed is content only: no entity id, name, tree position, `rev`,
//! author or time. So renaming or moving an entity keeps its content ObjectId,
//! equal content gives equal ids, and a Clone (`ws.clone`) has the same ContentRoot as its source.

use crate::canonical::{canonical_json, named_object, parse_strict, ObjId, OBJ_TYPE_JSON};
use crate::error::{WsError, WsResult};
use crate::filter::live_fields;
use crate::model::*;
use crate::richtext;
use crate::types;
use crate::value::{reference_is_local, FieldDef, FieldType};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Rich text ASTs above this canonical size move into a file.
pub const INLINE_AST_LIMIT: usize = 256 * 1024;

pub trait ObjectSink {
    /// Store canonical JSON text of a NamedObject; returns its id.
    fn put_object(&mut self, obj_type: &str, canonical: &str) -> WsResult<ObjId>;
    /// Store file bytes; returns the FileObject id.
    fn put_file(&mut self, bytes: &[u8]) -> WsResult<ObjId>;
}

pub trait ObjectSource {
    fn get_object(&self, id: &str) -> WsResult<String>;
    /// Bytes of the file a FileObject id names.
    fn get_file(&self, file_object_id: &str) -> WsResult<Vec<u8>>;
}

pub fn materialized_assets<'a>(type_id: &str, payload: &'a JsonMap) -> Vec<&'a str> {
    if type_id == TYPE_DIR {
        return payload.get("members").and_then(Value::as_object).into_iter().flatten()
            .filter(|(_, member)| member["kind"] == "file").filter_map(|(_, member)| member["object_id"].as_str()).collect();
    }
    types::asset_object_ids(type_id, payload)
}

fn put_json(sink: &mut dyn ObjectSink, v: &Value) -> WsResult<ObjId> {
    let (id, text) = named_object(OBJ_TYPE_JSON, v)?;
    let stored = sink.put_object(OBJ_TYPE_JSON, &text)?;
    debug_assert_eq!(id, stored);
    Ok(stored)
}

fn jsonl(lines: &[Value]) -> WsResult<Vec<u8>> {
    let mut out = Vec::new();
    for l in lines {
        out.extend_from_slice(canonical_json(l)?.as_bytes());
        out.push(b'\n');
    }
    Ok(out)
}

fn file_ref(sink: &mut dyn ObjectSink, lines: &[Value]) -> WsResult<Value> {
    let mut v = json!({ "encoding": "jsonl+jcs", "count": lines.len() });
    if !lines.is_empty() {
        v["file"] = json!(sink.put_file(&jsonl(lines)?)?);
    }
    Ok(v)
}

/// The DirObject (`cydir`) of a directory entity, child directories materialized first (D25): returns its
/// id and the bytes under it. The object text goes to the sink. A `folder` member is the empty DirObject when
/// nothing is under it, else its members say it.
pub fn dir_object_of(ctx: &dyn ReadCtx, e: &EntityRow, sink: &mut dyn ObjectSink, depth: usize) -> WsResult<(ObjId, u64)> {
    if depth > 64 {
        return Err(WsError::limit("directory nesting exceeds 64"));
    }
    let all = e.payload.get("members").and_then(Value::as_object);
    let holding: BTreeSet<&str> = all.into_iter().flatten().flat_map(|(name, _)| name.match_indices('/').map(|(i, _)| &name[..i])).collect();
    let mut members = Vec::new();
    for (name, m) in all.into_iter().flatten() {
        match m["kind"].as_str() {
            Some("folder") => {
                if holding.contains(name.as_str()) {
                    continue;
                }
                let (id, text) = crate::canonical::dir_object(&[])?;
                sink.put_object(crate::canonical::OBJ_TYPE_DIR, &text)?;
                members.push(crate::canonical::DirMember { name: name.clone(), object_id: id, size: 0, is_file: false });
            }
            Some("file") => members.push(crate::canonical::DirMember { name: name.clone(), object_id: m["object_id"].as_str().unwrap_or("").to_string(), size: m["size"].as_u64().unwrap_or(0), is_file: true }),
            Some("dir") => {
                let child_id = m["entity_id"].as_str().unwrap_or("");
                let Some(child) = ctx.entity(child_id)?.filter(|c| c.alive() && c.type_id == TYPE_DIR) else {
                    return Err(WsError::new(crate::error::Code::ReferenceBroken, format!("child directory {child_id} of {} is missing", e.entity_id)));
                };
                let (id, size) = dir_object_of(ctx, &child, sink, depth + 1)?;
                members.push(crate::canonical::DirMember { name: name.clone(), object_id: id, size, is_file: false });
            }
            _ => {}
        }
    }
    let total: u64 = members.iter().map(|m| m.size).sum();
    let (id, text) = crate::canonical::dir_object(&members)?;
    let stored = sink.put_object(crate::canonical::OBJ_TYPE_DIR, &text)?;
    debug_assert_eq!(id, stored);
    Ok((stored, total))
}

/// The content of a directory entity: its DirObject id (its fixed version, D25) beside the member map.
fn dir_content(ctx: &dyn ReadCtx, e: &EntityRow, sink: &mut dyn ObjectSink) -> WsResult<Value> {
    let (id, _) = dir_object_of(ctx, e, sink, 0)?;
    let mut v = json!({ "dir_object": id, "members": e.payload.get("members").cloned().unwrap_or_else(|| json!({})) });
    if let Some(links) = e.payload.get("links").filter(|_| !e.payload.contains_key("mount")) { v["links"] = links.clone(); }
    if let Some(meta) = e.payload.get("meta") {
        v["meta"] = meta.clone();
    }
    Ok(v)
}

/// Does the entity hold what format 1.2 added: a table's tree or base date (with it, relative dates), a record
/// reference or person field, an option's colour or icon, a table view shown flat?
fn uses_format_1_2(ctx: &dyn ReadCtx, e: &EntityRow) -> WsResult<bool> {
    Ok(match e.type_id.as_str() {
        TYPE_ANNOTATION => ["resolution", "poll", "vote"].iter().any(|key| e.payload.contains_key(*key)),
        TYPE_CELL => e.payload.contains_key(crate::tree::TREE_KEY),
        TYPE_TABLE => {
            e.payload.contains_key(crate::tree::TREE_KEY)
                || e.payload.contains_key(crate::reldate::BASE_DATE_KEY)
                || live_fields(ctx, &e.entity_id)?.iter().any(|f| {
                    f.def.ty == crate::value::FieldType::Person || f.def.ref_table.is_some() || f.def.options.iter().flatten().any(|o| o.color.is_some() || o.icon.is_some())
                })
        }
        _ => false,
    })
}

/// Does the entity use table views, note fields or layout introduced in format 1.4?
fn uses_format_1_4(e: &EntityRow) -> bool {
    match e.type_id.as_str() {
        TYPE_ANNOTATION => ["image_ref", "checklist", "like", "check", "notify_all"].iter().any(|k| e.payload.contains_key(*k)),
        TYPE_CONTAINER => crate::types::is_wall(e) || e.payload.get("config").is_some_and(|c| c.get("default_note_wall").is_some()),
        TYPE_TABLE => e.payload.contains_key(crate::tableview::VIEW_KEY) || e.payload.contains_key("config") || crate::tableview::is_view_table(e),
        _ => false,
    }
}

/// The hashed `content` of one entity (design doc §3.x "物化").
pub fn entity_content(ctx: &dyn ReadCtx, e: &EntityRow, sink: &mut dyn ObjectSink) -> WsResult<Value> {
    entity_content_for(ctx, e, sink, false)
}

fn entity_content_for(ctx: &dyn ReadCtx, e: &EntityRow, sink: &mut dyn ObjectSink, template: bool) -> WsResult<Value> {
    if e.degraded().is_some() {
        return Ok(Value::Object(e.payload.clone())); // unknown content is carried verbatim
    }
    Ok(match e.type_id.as_str() {
        TYPE_RECORD => types::record_nested(&e.payload),
        TYPE_TABLE => {
            let fields = live_fields(ctx, &e.entity_id)?;
            let live: BTreeSet<&str> = fields.iter().map(|f| f.field_id.as_str()).collect();
            let mut content = e.payload.clone();
            // array order is the default column order; order keys are working state
            content.insert("fields".into(), Value::Array(fields.iter().map(|f| f.def.to_value()).collect()));
            let footprints = e.schema_id.as_deref() == Some(crate::standard::FOOTPRINT_SCHEMA);
            let mut lines = Vec::new();
            if template && (footprints || crate::access::direct_grants_only(e)) {
                content.insert("records".into(), file_ref(sink, &lines)?);
                return Ok(Value::Object(content));
            }
            ctx.scan_records(&e.entity_id, &mut |r| {
                if r.alive() {
                    let keep = |m: &JsonMap| -> JsonMap {
                        m.iter().filter(|(k, _)| live.contains(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
                    };
                    let mut line = json!({ "record_id": r.record_id, "values": keep(&r.values) });
                    let mut meta = keep(&r.meta);
                    if footprints {
                        meta.remove("footprint_id");
                        if let Some(values) = line["values"].as_object_mut() {
                            values.remove("added_by");
                            values.remove("attribution");
                        }
                    }
                    if !meta.is_empty() {
                        line["meta"] = Value::Object(meta);
                    }
                    if let Some(b) = &r.body_entity_id {
                        line["body_ref"] = json!({ "entity_id": b, "version": { "mode": "live_head" } });
                    }
                    lines.push(line);
                }
                Ok(true)
            })?;
            content.insert("records".into(), file_ref(sink, &lines)?);
            Value::Object(content)
        }
        TYPE_RICHTEXT => {
            let rt = ctx.richtext(&e.entity_id)?.ok_or_else(|| WsError::io("rich text state missing"))?;
            richtext_content(&rt.meta.ast, sink)?
        }
        TYPE_DIR => dir_content(ctx, e, sink)?,
        TYPE_BLOCK_DEF => {
            // who vouched for the code is this Workspace's decision (权限需求 R37), never content: a package, a template
            // or a version carries the code, and whoever brings it in decides again
            let mut payload = e.payload.clone();
            payload.remove("trusted");
            Value::Object(payload)
        }
        _ => Value::Object(e.payload.clone()),
    })
}

/// A dependency record without deployment-local revisions (what a package carries).
pub fn portable_derived(ctx: &dyn ReadCtx, e: &EntityRow, d: &Value) -> WsResult<Value> {
    let mut out = d.clone();
    if let Some(o) = out.as_object_mut() {
        o.remove("generated_rev");
        o.remove("stale_at_import");
        if let Some(inputs) = o.get_mut("inputs").and_then(Value::as_array_mut) {
            for input in inputs {
                if let Some(v) = input.get_mut("version").and_then(Value::as_object_mut) {
                    v.remove("rev");
                    v.remove("hash");
                }
            }
        }
        let status = crate::freshness::entity_freshness(ctx, &crate::access::Access::full("system"), &e.entity_id)
            .map(|f| f["status"].as_str().unwrap_or("none").to_string())
            .unwrap_or_default();
        if matches!(status.as_str(), "stale" | "upstream_stale" | "unavailable") {
            o.insert("stale".into(), json!(true));
        } else {
            o.remove("stale");
        }
    }
    Ok(out)
}

pub fn content_object(ctx: &dyn ReadCtx, e: &EntityRow, sink: &mut dyn ObjectSink) -> WsResult<ObjId> {
    content_for(ctx,e,sink,false)
}

fn content_for(ctx: &dyn ReadCtx, e: &EntityRow, sink: &mut dyn ObjectSink, template: bool) -> WsResult<ObjId> {
    let content = entity_content_for(ctx, e, sink, template)?;
    let mut obj = json!({ "ws_type": e.type_id, "schema_version": e.schema_version, "content": content });
    if let Some(s) = &e.schema_id {
        obj["schema_id"] = json!(s);
    }
    put_json(sink, &obj)
}

fn richtext_content(ast: &Value, sink: &mut dyn ObjectSink) -> WsResult<Value> {
    let text = canonical_json(ast)?;
    let doc = if text.len() > INLINE_AST_LIMIT {
        json!({ "encoding": "json+jcs", "file": sink.put_file(text.as_bytes())? })
    } else {
        ast.clone()
    };
    Ok(json!({ "editor_schema": richtext::EDITOR_SCHEMA, "doc": doc }))
}

#[derive(Debug, Clone)]
pub struct Materialized {
    pub format_version: &'static str,
    pub content_root: ObjId,
    /// `entity_id → content ObjectId` of everything included.
    pub objects: BTreeMap<String, ObjId>,
    /// Entities left out because the caller may not read them.
    pub excluded: usize,
    /// URL query sources and cross-Workspace live references: not fixed by this snapshot.
    pub unresolved: Vec<Value>,
}

/// All alive shared entities in parent-before-child order.
pub fn shared_entities(ctx: &dyn ReadCtx) -> WsResult<Vec<(EntityRow, Option<TreeEdge>)>> {
    fn rec(ctx: &dyn ReadCtx, id: &str, out: &mut Vec<(EntityRow, Option<TreeEdge>)>) -> WsResult<()> {
        for edge in ctx.children(id)? {
            if let Some(e) = ctx.entity(&edge.child_id)? {
                if e.alive() && e.scope == SCOPE_SHARED {
                    let cid = edge.child_id.clone();
                    out.push((e, Some(edge)));
                    rec(ctx, &cid, out)?;
                }
            }
        }
        Ok(())
    }
    let root = ctx.entity(ROOT_ID)?.ok_or_else(|| WsError::io("workspace has no root"))?;
    let mut out = vec![(root, None)];
    rec(ctx, ROOT_ID, &mut out)?;
    Ok(out)
}

/// The entity without its speaker notes (a Frame's `presentation.notes`, a Viewport's `notes`), or `None` when it
/// has none: what an export for other people carries (third phase §6.4).
pub fn without_notes(e: &EntityRow) -> Option<EntityRow> {
    let mut out = e.clone();
    let removed = match e.type_id.as_str() {
        TYPE_CELL => out.payload.get_mut("presentation").and_then(Value::as_object_mut).and_then(|p| p.remove("notes")).is_some(),
        TYPE_VIEWPORT => out.payload.remove("notes").is_some(),
        _ => false,
    };
    removed.then_some(out)
}

/// Materialize the current shared content. `visible` filters by read permission
/// (a filtered entity takes its subtree with it); `cached` short-circuits
/// entities whose `(entity_id, content_rev)` was materialized before.
pub fn materialize(
    ctx: &dyn ReadCtx,
    sink: &mut dyn ObjectSink,
    visible: &dyn Fn(&EntityRow) -> WsResult<bool>,
    cached: &mut dyn FnMut(&EntityRow, Option<&ObjId>) -> Option<ObjId>,
) -> WsResult<Materialized> {
    materialize_with(ctx, sink, visible, cached, false)
}

/// [`materialize`], leaving out speaker notes when `strip_notes` (such content is not a version of the entity
/// and never goes through `cached`).
pub fn materialize_with(
    ctx: &dyn ReadCtx,
    sink: &mut dyn ObjectSink,
    visible: &dyn Fn(&EntityRow) -> WsResult<bool>,
    cached: &mut dyn FnMut(&EntityRow, Option<&ObjId>) -> Option<ObjId>,
    strip_notes: bool,
) -> WsResult<Materialized> {
    materialize_stripped(ctx, sink, visible, cached, &|e| strip_notes.then(|| without_notes(e)).flatten(), true, false)
}

pub fn imported_content_root(ctx: &dyn ReadCtx, sink: &mut dyn ObjectSink) -> WsResult<ObjId> {
    Ok(materialize_stripped(ctx, sink, &|_| Ok(true), &mut |_, _| None, &|_| None, false, false)?.content_root)
}

/// A template's content (README "Workspace templates"): without speaker notes, and without the run records of its
/// wishes (许愿格交互升级 D8) — a new Workspace starts their history anew.
pub fn materialize_template(ctx: &dyn ReadCtx, sink: &mut dyn ObjectSink, visible: &dyn Fn(&EntityRow) -> WsResult<bool>) -> WsResult<Materialized> {
    materialize_template_with_stamps(ctx, sink, visible, &|_| Ok(false))
}

pub fn materialize_template_with_stamps(
    ctx: &dyn ReadCtx,
    sink: &mut dyn ObjectSink,
    visible: &dyn Fn(&EntityRow) -> WsResult<bool>,
    may_export_stamps: &dyn Fn(&EntityRow) -> WsResult<bool>,
) -> WsResult<Materialized> {
    let mut albums = BTreeSet::new();
    let mut stamp_dirs = BTreeSet::new();
    let mut approved = BTreeSet::new();
    for (e, _) in shared_entities(ctx)? {
        if !matches!(e.type_id.as_str(), TYPE_CELL | TYPE_DIR) || !visible(&e)? { continue; }
        if e.type_id == TYPE_DIR {
            if e.payload.get("meta").is_some_and(|m| m["footprint_stamps"] == true) {
                stamp_dirs.insert(e.entity_id.clone());
                if e.created_by.is_some() && may_export_stamps(&e)? { approved.insert(e.entity_id.clone()); }
            }
            continue;
        }
        let source = e.payload.get("source_ref").and_then(|v| v["entity_id"].as_str());
        let binding = e.payload.get("bindings");
        let footprints = binding.and_then(|v| v["footprints"]["entity_id"].as_str());
        if let Some(sid) = footprints.or(source) {
            if ctx.entity(sid)?.and_then(|s| s.schema_id).as_deref() != Some(crate::standard::FOOTPRINT_SCHEMA) { continue; }
            let album = if footprints.is_some() { source } else { binding.and_then(|v| v["photos"]["entity_id"].as_str()) };
            if let Some(dir) = album { albums.insert(dir.to_string()); }
            if let Some(dir) = binding.and_then(|v| v["stamps"]["entity_id"].as_str()) { stamp_dirs.insert(dir.to_string()); }
        }
    }
    materialize_stripped(ctx, sink, visible, &mut |_, _| None, &|e| {
        let mut out = without_notes(e);
        if e.type_id == TYPE_WISH && e.payload.contains_key("history") {
            out.get_or_insert_with(|| e.clone()).payload.remove("history");
        }
        // a template carries no people: who added a directory's files stays behind (目录控件 C1)
        if e.type_id == TYPE_DIR {
            let row = out.get_or_insert_with(|| e.clone());
            row.payload.remove("links");
            row.payload.remove("mount_uploads");
            if crate::access::direct_grants_only(row) || albums.contains(&row.entity_id) {
                row.payload.insert("members".into(), json!({}));
            } else if stamp_dirs.contains(&row.entity_id) {
                let allow = approved.contains(&row.entity_id);
                if let Some(members) = row.payload.get_mut("members").and_then(Value::as_object_mut) {
                    members.retain(|_, m| allow && m["kind"] == "file"
                        && m["media_type"].as_str().is_some_and(|ty| ty.starts_with("image/"))
                        && (m.get("added_by").is_none() || m["added_by"].as_str() == e.created_by.as_deref()));
                }
            }
            for m in row.payload.get_mut("members").and_then(Value::as_object_mut).into_iter().flat_map(|m| m.values_mut()) {
                if let Some(o) = m.as_object_mut() {
                    o.remove("added_by");
                    o.remove("added_at");
                }
            }
        }
        out
    }, true, true)
}

/// `strip` gives the entity as it is materialized when that differs from what it is (never through `cached`).
fn materialize_stripped(
    ctx: &dyn ReadCtx,
    sink: &mut dyn ObjectSink,
    visible: &dyn Fn(&EntityRow) -> WsResult<bool>,
    cached: &mut dyn FnMut(&EntityRow, Option<&ObjId>) -> Option<ObjId>,
    strip: &dyn Fn(&EntityRow) -> Option<EntityRow>,
    redact_context: bool,
    template: bool,
) -> WsResult<Materialized> {
    let mut included: BTreeSet<String> = BTreeSet::new();
    let (mut lines, mut objects, mut unresolved, mut excluded) = (Vec::new(), BTreeMap::new(), Vec::new(), 0);
    let mut newest = false;
    let mut parameters = false;
    let mut views = false;
    let mut pictures = false;
    let entities = shared_entities(ctx)?;
    let mut walls = BTreeSet::new();
    for (e, edge) in &entities {
        let parent_ok = edge.as_ref().map_or(true, |x| included.contains(&x.parent_id));
        if !parent_ok || !visible(e)? {
            excluded += 1;
            continue;
        }
        included.insert(e.entity_id.clone());
        if types::is_wall(e) { walls.insert(e.entity_id.clone()); }
    }
    for (e, edge) in entities.into_iter().filter(|(e, _)| included.contains(&e.entity_id)) {
        if redact_context && edge.as_ref().is_some_and(|edge| walls.contains(&edge.parent_id))
            && e.payload.get("source_ref").filter(|r| reference_is_local(r)).and_then(crate::value::reference_entity_id)
                .is_some_and(|id| !included.contains(id)) {
            excluded += 1;
            continue;
        }
        parameters |= crate::params::requires_format(&e);
        views |= uses_format_1_4(&e);
        newest = newest || uses_format_1_2(ctx, &e)? || edge.as_ref().and_then(|x| x.placement.as_ref())
            .and_then(|p| p.get("viewport")).is_some_and(|v| {
                ["device", "phone", "fill"].iter().any(|k| v.get(*k).is_some())
                    || matches!(e.payload.get("view").and_then(|x| x["type"].as_str()), Some("table" | "directory" | "richtext"))
            });
        let mut stripped = strip(&e);
        if redact_context && crate::theme::theme(&e).is_some_and(|t| crate::theme::art_ids(t).any(|target| !included.contains(target))) {
            let row = stripped.get_or_insert_with(|| e.clone());
            crate::theme::retain_art(&mut row.payload["config"]["theme"], |target| included.contains(target));
        }
        if redact_context && e.type_id == TYPE_TABLE && e.payload.get("config").is_some_and(|c| c["checkin"].is_object()) {
            let defaults = &mut stripped.get_or_insert_with(|| e.clone()).payload["config"]["checkin"];
            let retain = |style: &mut Value| {
                if let Some(style) = style.as_object_mut() {
                    for key in ["cover", "motif", "media", "timezone_source"] {
                        if style.get(key).filter(|r| r.get("workspace_id").is_none())
                            .and_then(|r| r["entity_id"].as_str()).is_some_and(|id| !included.contains(id)) {
                            style.remove(key);
                        }
                    }
                }
            };
            retain(defaults);
            if let Some(stations) = defaults.get_mut("by_title").and_then(Value::as_object_mut) {
                stations.values_mut().for_each(retain);
            }
        }
        if redact_context && e.type_id == TYPE_ANNOTATION && e.payload.contains_key("context")
            && !crate::anchor::target_visible(ctx, e.payload.get("target"), visible)? {
            stripped.get_or_insert_with(|| e.clone()).payload.remove("context");
        }
        let mut left_out = false;
        if e.type_id == TYPE_RICHTEXT {
            for r in ctx.refs_from(&e.entity_id)?.iter().filter(|r| r.kind == "embed" && r.dst_workspace_id.is_empty()) {
                if !included.contains(&r.dst_entity_id) {
                    left_out |= redact_context;
                } else if ctx.entity(&r.dst_entity_id)?.is_some_and(|t| t.type_id == TYPE_ASSET) {
                    pictures = true;
                }
            }
            // the marks 1.5 added name nothing: the text itself says whether it has them
            pictures = pictures || ctx.richtext(&e.entity_id)?.is_some_and(|rt| richtext::has_new_marks(&rt.meta.ast));
        }
        let object_id = if left_out {
            let rt = ctx.richtext(&e.entity_id)?.ok_or_else(|| WsError::io("rich text state missing"))?;
            let content = richtext_content(&richtext::detached(&rt.meta.ast, &|id| included.contains(id)), sink)?;
            let mut obj = json!({ "ws_type": e.type_id, "schema_version": e.schema_version, "content": content });
            if let Some(s) = &e.schema_id {
                obj["schema_id"] = json!(s);
            }
            put_json(sink, &obj)?
        } else if template && matches!(e.schema_id.as_deref(), Some(crate::standard::FOOTPRINT_SCHEMA | crate::standard::ORDER_SCHEMA)) {
            content_for(ctx, &e, sink, true)?
        } else if let Some(stripped) = stripped {
            content_object(ctx, &stripped, sink)?
        } else if let Some(id) = cached(&e, None) {
            id
        } else {
            let id = content_object(ctx, &e, sink)?;
            cached(&e, Some(&id));
            id
        };
        let mut line = Map::new();
        line.insert("entity_id".into(), json!(e.entity_id));
        line.insert("type_id".into(), json!(e.type_id));
        line.insert("schema_version".into(), json!(e.schema_version));
        if let Some(s) = &e.schema_id {
            line.insert("schema_id".into(), json!(s));
        }
        if let Some(n) = &e.name {
            line.insert("name".into(), json!(n));
        }
        if let Some(edge) = &edge {
            line.insert("parent_id".into(), json!(edge.parent_id));
            line.insert("order_key".into(), json!(edge.order_key));
            if let Some(p) = &edge.placement {
                line.insert("placement".into(), p.clone());
            }
        }
        if e.write_policy != POLICY_OPEN {
            line.insert("write_policy".into(), json!(e.write_policy));
        }
        if let Some(d) = e.derived.as_ref().filter(|d| !(template && e.type_id == TYPE_BLOCK_DEF && d.get("build").is_some())) {
            // the dependency record travels with the entity entry, not inside the hashed content. Its
            // revisions are this deployment's and are dropped; the importer rebases the record onto the
            // package's own versions, so only "was it stale" has to be said explicitly.
            line.insert("derived".into(), portable_derived(ctx, &e, d)?);
        }
        line.insert("object_id".into(), json!(object_id));
        lines.push(Value::Object(line));
        objects.insert(e.entity_id.clone(), object_id);
        for r in ctx.refs_from(&e.entity_id)? {
            if !r.dst_query_json.is_empty() {
                unresolved.push(json!({ "from": e.entity_id, "source_ref": parse_strict(&r.dst_query_json)? }));
            } else if !r.dst_workspace_id.is_empty() && r.dst_object_id.is_empty() {
                unresolved.push(json!({ "from": e.entity_id, "to": { "workspace_id": r.dst_workspace_id, "entity_id": r.dst_entity_id } }));
            }
        }
    }
    lines.sort_by(|a, b| a["entity_id"].as_str().cmp(&b["entity_id"].as_str()));
    unresolved.sort_by_key(|v| v.to_string());
    unresolved.dedup();
    // the lowest format that reads this content: what it uses decides, not the release that wrote it
    let format_version = if pictures {
        FORMAT_VERSION
    } else if views {
        FORMAT_VIEWS
    } else if parameters {
        FORMAT_PARAMS
    } else if newest {
        FORMAT_RECORDS
    } else if lines.iter().any(|e| e["placement"].get("viewport").is_some()) {
        FORMAT_VIEWPORT
    } else {
        BASE_FORMAT
    };
    let root = json!({
        "ws_type": "buckyos.workspace-content",
        "format_version": format_version,
        "root_entity_id": ROOT_ID,
        "entities": file_ref(sink, &lines)?,
        "resolved_refs": [],
        "unresolved_refs": unresolved,
    });
    Ok(Materialized { format_version, content_root: put_json(sink, &root)?, objects, excluded, unresolved })
}

pub fn snapshot_root(format_version: &str, workspace_id: &str, seq: u64, commit_id: &str, content_root: &str, cloned_from: Option<&Value>) -> Value {
    let mut v = json!({ "ws_type": "buckyos.workspace-snapshot", "format_version": format_version,
                        "workspace_id": workspace_id, "seq": seq, "commit_id": commit_id, "content": content_root });
    if let Some(f) = cloned_from {
        v["lineage"] = json!({ "cloned_from": f });
    }
    v
}

fn parse_lines(bytes: &[u8]) -> WsResult<Vec<Value>> {
    let text = std::str::from_utf8(bytes).map_err(|_| WsError::invalid_schema("file is not UTF-8"))?;
    text.lines().filter(|l| !l.is_empty()).map(parse_strict).collect()
}

fn read_file_ref(src: &dyn ObjectSource, v: &Value) -> WsResult<Vec<Value>> {
    if v["encoding"] != json!("jsonl+jcs") {
        return Err(WsError::invalid_schema("unsupported file encoding"));
    }
    let lines = match v.get("file").and_then(Value::as_str) {
        Some(f) => parse_lines(&src.get_file(f)?)?,
        None => vec![],
    };
    if v["count"].as_u64() != Some(lines.len() as u64) {
        return Err(WsError::invalid_schema("file line count does not match"));
    }
    Ok(lines)
}

pub struct LoadPlan {
    /// Operations that rebuild the content as one `origin: "import"` commit.
    pub ops: Vec<Value>,
    pub entity_count: usize,
    /// `type_id → schema_version` seen in the package.
    pub types: BTreeMap<String, u32>,
    pub asset_objects: Vec<ObjId>,
}

/// Turn a ContentRoot into the operation batch that recreates it. The batch
/// runs through the ordinary planner (import mode), so every content object
/// passes the same schema validation as any other write. `collab` supplies
/// original CRDT snapshots for a personal-backup restore.
pub fn load_ops(src: &dyn ObjectSource, content_root: &str, collab: &dyn Fn(&str) -> Option<(String, Vec<u8>)>) -> WsResult<LoadPlan> {
    use base64::Engine;
    let root = parse_strict(&src.get_object(content_root)?)?;
    if root["ws_type"] != json!("buckyos.workspace-content") {
        return Err(WsError::invalid_schema("not a workspace content root"));
    }
    if !root["format_version"].as_str().is_some_and(format_supported) {
        return Err(WsError::new(crate::Code::UnsupportedVersion, format!("format_version {} not supported", root["format_version"])));
    }
    let entries = read_file_ref(src, &root["entities"])?;
    let mut by_id: BTreeMap<String, Value> = BTreeMap::new();
    for e in &entries {
        let id = e["entity_id"].as_str().ok_or_else(|| WsError::invalid_schema("entity entry without id"))?;
        if by_id.insert(id.to_string(), e.clone()).is_some() {
            return Err(WsError::invalid_schema(format!("duplicate entity {id}")));
        }
    }
    if !by_id.contains_key(ROOT_ID) {
        return Err(WsError::invalid_schema("package has no root entity"));
    }
    // structural checks: every parent exists, no cycles
    let mut depth: BTreeMap<String, usize> = BTreeMap::new();
    for id in by_id.keys() {
        let (mut cur, mut d) = (id.clone(), 0usize);
        while cur != ROOT_ID {
            let parent = by_id[&cur]["parent_id"].as_str().ok_or_else(|| WsError::invalid_schema(format!("entity {cur} has no parent")))?;
            if !by_id.contains_key(parent) {
                return Err(WsError::invalid_schema(format!("entity {cur} has a dangling parent {parent}")));
            }
            cur = parent.to_string();
            d += 1;
            if d > by_id.len() {
                return Err(WsError::invalid_schema("cycle in the structural tree"));
            }
        }
        depth.insert(id.clone(), d);
    }
    // creation order: containers by depth, then data, then things that reference data
    let rank = |t: &str| match t {
        TYPE_CONTAINER => 0,
        TYPE_TABLE | TYPE_BLOCK_DEF => 1,
        TYPE_RICHTEXT => 2,
        TYPE_RECORD | TYPE_ASSET => 3,
        TYPE_WISH => 4,
        TYPE_CELL => 5,
        TYPE_ANNOTATION => 6,
        _ => 4,
    };
    // the system nodes exist in every Workspace already; a package only carries them as parents
    let mut order: Vec<&String> = by_id.keys().filter(|id| !is_system_id(id)).collect();
    order.sort_by_key(|id| (rank(by_id[*id]["type_id"].as_str().unwrap_or("")), depth[*id], (*id).clone()));
    let (mut ops, mut inserts, mut later, mut types, mut assets) = (Vec::new(), Vec::new(), Vec::new(), BTreeMap::new(), Vec::new());
    // all but one: the session folder is made the first time a session needs it, so a new Workspace has none yet
    if by_id.contains_key(SESSION_ID) {
        ops.push(json!({ "op": "system.ensure", "id": SESSION_ID }));
    }
    for id in order {
        let entry = &by_id[id];
        let type_id = entry["type_id"].as_str().unwrap_or("");
        let object = parse_strict(&src.get_object(entry["object_id"].as_str().unwrap_or(""))?)?;
        if object["ws_type"] != entry["type_id"] || object["schema_version"] != entry["schema_version"] {
            return Err(WsError::invalid_schema(format!("content object of {id} does not match its entry")));
        }
        let schema_version = entry["schema_version"].as_u64().unwrap_or(0) as u32;
        types.insert(type_id.to_string(), schema_version);
        let known = crate::model::supports_schema_version(type_id, schema_version);
        let mut content = object["content"].as_object().cloned().unwrap_or_default();
        let mut payload = content.clone();
        if known {
            assets.extend(materialized_assets(type_id, &content).into_iter().map(str::to_string));
            match type_id {
                TYPE_TABLE => {
                    let records = content.remove("records").unwrap_or(Value::Null);
                    payload.remove("records");
                    let lines = if records.is_null() { vec![] } else { read_file_ref(src, &records)? };
                    if entry["schema_id"] == crate::standard::ORDER_SCHEMA {
                        for row in &lines {
                            let text = row["values"]["object"].as_str().ok_or_else(|| WsError::invalid_schema("order object required"))?;
                            assets.extend(crate::plan_table::order_files(text)?);
                        }
                    }
                    if entry["schema_id"] == crate::standard::FOOTPRINT_SCHEMA {
                        for row in lines {
                            let mut extra = row["values"].as_object().cloned().ok_or_else(||WsError::invalid_schema("footprint values required"))?;
                            let oid = row["values"]["footprint_id"].as_str().ok_or_else(|| WsError::invalid_schema("missing footprint_id"))?;
                            let body = crate::canonical::verify_named_object(oid,&src.get_object(oid)?)?;
                            assets.extend(body["stamp"].as_str().map(str::to_string));
                            assets.extend(body["attachments"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::to_string)));
                            let mut op = json!({"op":"table.import_footprint","source_id":id,"object":body,"footprint_id":oid});
                            if let Some(file) = row["meta"]["stamp"]["postcard"].as_str() {
                                if row["meta"]["stamp"]["footprint_id"] != oid {
                                    return Err(WsError::invalid_schema("stale footprint postcard"));
                                }
                                assets.push(file.to_string());
                                op["postcard"] = json!(file);
                            }
                            if let Some(jwt) = row["meta"]["attribution"].get("jwt") { op["jwt"] = jwt.clone(); }
                            for k in ["place","item"] {
                                if let Some(v) = extra.remove(k) { op[k] = v; }
                            }
                            extra.retain(|k,_| !crate::standard::footprint_column(k));
                            if !extra.is_empty() { op["extra"] = Value::Object(extra); }
                            inserts.push(op);
                        }
                    } else { for chunk in lines.chunks(5000) {
                        inserts.push(json!({ "op": "table.insert_records", "source_id": id, "records": chunk }));
                    }}
                }
                TYPE_RICHTEXT => {
                    payload = Map::new();
                    match collab(id) {
                        Some((lineage, bytes)) => {
                            payload.insert("lineage_id".into(), json!(lineage));
                            payload.insert("snapshot".into(), json!(base64::engine::general_purpose::STANDARD.encode(bytes)));
                        }
                        None => {
                            let doc = &content["doc"];
                            let ast = match doc.get("file").and_then(Value::as_str) {
                                Some(f) if doc.get("encoding").is_some() => {
                                    parse_strict(std::str::from_utf8(&src.get_file(f)?).map_err(|_| WsError::invalid_schema("ast file is not UTF-8"))?)?
                                }
                                _ => doc.clone(),
                            };
                            // a plain import builds a new lineage: no CRDT history travels with a share package
                            payload.insert("content".into(), ast);
                        }
                    }
                }
                // a directory's DirObject is its fixed version, computed from the members again
                TYPE_DIR => {
                    payload.remove("dir_object");
                }
                _ => {}
            }
        }
        let mut op = json!({ "op": "entity.create", "entity_id": id, "type_id": type_id, "schema_version": schema_version,
                             "parent_id": entry["parent_id"], "order_key": entry["order_key"], "payload": payload });
        for k in ["name", "placement", "schema_id"] {
            if let Some(v) = entry.get(k) {
                op[k] = v.clone();
            }
        }
        ops.push(op);
        if let Some(policy) = entry.get("write_policy") {
            later.push(json!({ "op": "entity.set_write_policy", "entity_id": id, "policy": policy, "expect": "any" }));
        }
        if let Some(d) = entry.get("derived") {
            later.push(json!({ "op": "entity.set_derived", "entity_id": id, "derived": d }));
        }
    }
    for id in by_id.keys().filter(|id| is_system_id(id) && id.as_str() != ROOT_ID) {
        if !matches!(by_id[id]["type_id"].as_str(), Some(TYPE_CONTAINER)) {
            return Err(WsError::invalid_schema(format!("system entity {id} has the wrong type")));
        }
    }
    // the root's own keys (layout/title) and policy
    let root_entry = &by_id[ROOT_ID];
    let root_obj = parse_strict(&src.get_object(root_entry["object_id"].as_str().unwrap_or(""))?)?;
    // the Workspace's cover (its settings, UI 框架 PRD Q37)
    if let Some(content) = root_obj["content"].as_object() {
        assets.extend(types::asset_object_ids(TYPE_CONTAINER, content).into_iter().map(str::to_string));
    }
    let keys: Vec<Value> = root_obj["content"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "kind")
        .map(|(k, v)| json!({ "key": k, "value": v, "expect": "any" }))
        .collect();
    if !keys.is_empty() {
        later.push(json!({ "op": "entity.set_keys", "entity_id": ROOT_ID, "keys": keys }));
    }
    let entity_count = by_id.len();
    ops.extend(inserts);
    ops.extend(later);
    Ok(LoadPlan { ops, entity_count, types, asset_objects: assets })
}

/// Rebuild the derived references. Ownership is historical (the original Commit and later data.pin),
/// so retain its local edges while both endpoints exist, including deleted Blocks.
pub fn rebuild_refs(ctx: &dyn ReadCtx, entity_ids: &[String]) -> WsResult<BTreeSet<RefEdge>> {
    let mut out = BTreeSet::new();
    for id in entity_ids {
        let Some(e) = ctx.entity(id)? else { continue };
        out.extend(types::entity_refs(&e)?);
        if matches!(e.type_id.as_str(), TYPE_CELL | TYPE_CONTAINER | TYPE_RICHTEXT) {
            for edge in ctx.refs_from(id)?.into_iter().filter(|r| r.kind == "owns") {
                if ctx.entity(&edge.dst_entity_id)?.is_some() {
                    out.insert(RefEdge::local(id, "", "owns", &edge.dst_entity_id));
                }
            }
        }
        match e.type_id.as_str() {
            TYPE_TABLE => {
                let refs: Vec<FieldDef> =
                    live_fields(ctx, id)?.into_iter().map(|f| f.def).filter(|d| d.ty == FieldType::ObjectRef).collect();
                ctx.scan_records(id, &mut |r| {
                    if r.alive() {
                        if e.schema_id.as_deref() == Some(crate::standard::FOOTPRINT_SCHEMA) {
                            out.extend(crate::plan_table::footprint_refs(r));
                        } else if e.schema_id.as_deref() == Some(crate::standard::ORDER_SCHEMA) {
                            out.extend(crate::plan_table::order_refs(r)?);
                        }
                        for d in &refs {
                            if let Some(v) = r.values.get(&d.field_id).filter(|v| v.is_object()) {
                                out.insert(types::value_ref_edge(id, &r.record_id, d, v));
                            }
                        }
                        if let Some(b) = &r.body_entity_id {
                            out.insert(types::body_ref_edge(id, &r.record_id, b));
                        }
                    }
                    Ok(true)
                })?;
            }
            TYPE_RICHTEXT => {
                if let Some(rt) = ctx.richtext(id)? {
                    let v = richtext::validate_ast(&rt.meta.ast, &richtext::Limits::default())?;
                    for r in v.refs {
                        out.insert(types::richtext_ref_edge(id, &r.block_id, r.kind, &r.reference));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}
