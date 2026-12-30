//! TableSource operations (design doc §3.4): records, cells, fields, options,
//! type migration. Cells are not entities; they are addressed by stable
//! `(record_id, field_id)` and guarded by per-cell version cells.

use crate::access::Cap;
use crate::error::{Code, WsError, WsResult};
use crate::id::check_id;
use crate::model::*;
use crate::order_key::{check_order_key, order_key_between};
use crate::plan::{get_array, get_str, only_keys, sel, OpResult, Planner};
use crate::types::{body_ref_edge, is_url_table, value_ref_edge};
use crate::value::{self, FieldDef, FieldType, OptionDef};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

#[path = "footprint.rs"]
mod footprint;
pub use footprint::{check_footprint, footprint_refs, postcard, postcard_file};

pub fn dispatch(p: &mut Planner, name: &str, op: &Value) -> OpResult {
    if let Some(sid) = op["source_id"].as_str() {
        if p.ov.entity(sid)?.is_some_and(|e| e.schema_id.as_deref() == Some(crate::standard::ORDER_SCHEMA)) {
            p.require(sid, Cap::Read)?;
            if name != "table.insert_records" && !(p.env.internal && matches!(name, "table.delete_records" | "table.restore_records")) {
                return Err(WsError::invalid_op("order sources are immutable versions"));
            }
        }
    }
    if let (Some(sid), Some(fid)) = (op["source_id"].as_str(), op["field_id"].as_str()) {
        if crate::standard::footprint_column(fid) && p.ov.entity(sid)?.and_then(|s| s.schema_id).as_deref() == Some(crate::standard::FOOTPRINT_SCHEMA) {
            return Err(WsError::invalid_schema("footprint projection fields are fixed"));
        }
    }
    if let Some(src) = op["source_id"].as_str().map(|sid| p.ov.entity(sid)).transpose()?.flatten().filter(crate::tableview::is_view_table) {
        // its rows are a query's result: only the declaration of the result columns is the table's own
        if !matches!(name, "table.add_field" | "table.update_field" | "table.delete_field" | "table.restore_field" | "table.add_option" | "table.update_option" | "table.delete_option") || op.get("backfill").is_some_and(|b| !b.is_null()) {
            return Err(WsError::sub(Code::InvalidOperation, "SOURCE_READ_ONLY", format!("table {} has no records of its own (data_mode view): its rows are read-only", src.entity_id))
                .with_data(json!({ "entity_id": src.entity_id })));
        }
    }
    match name {
        "table.put_footprint" | "table.import_footprint" => footprint::put(p, op, name == "table.import_footprint"),
        "table.insert_records" => insert_records(p, op),
        "table.delete_records" => delete_records(p, op),
        "table.restore_records" => restore_records(p, op),
        "table.set_values" => set_values(p, op, false),
        "table.unset_values" => set_values(p, op, true),
        "table.set_body" => set_body(p, op),
        "table.add_field" => add_field(p, op),
        "table.update_field" => update_field(p, op),
        "table.delete_field" => delete_field(p, op),
        "table.restore_field" => restore_field(p, op),
        "table.add_option" => add_option(p, op),
        "table.update_option" => update_option(p, op),
        "table.delete_option" => delete_option(p, op),
        "table.migrate_field" => migrate_field(p, op),
        "table.restore_migration" => restore_migration(p, op),
        _ => Err(WsError::invalid_op(format!("unknown operation {name:?}"))),
    }
}

fn cell_sel(record_id: &str, field_id: &str) -> Value {
    json!({ "kind": "table_cell", "record_id": record_id, "field_id": field_id })
}
fn record_sel(record_id: &str) -> Value {
    json!({ "kind": "table_record", "record_id": record_id })
}
fn field_sel(field_id: &str) -> Value {
    json!({ "kind": "table_field", "field_id": field_id })
}

/// The table entity for a data-modifying operation.
fn source(p: &mut Planner, op: &Value, data_write: bool) -> WsResult<EntityRow> {
    let id = get_str(op, "source_id")?;
    let e = p.entity_alive(id)?;
    if e.type_id != TYPE_TABLE {
        return Err(WsError::invalid_op(format!("{id} is not a table source")));
    }
    if let Some(d) = e.degraded() {
        return Err(WsError::new(Code::UnsupportedVersion, format!("table {id} cannot be edited ({d})")));
    }
    if data_write && is_url_table(&e) {
        return Err(WsError::sub(Code::InvalidOperation, "SOURCE_READ_ONLY", "URL query sources are read-only in this phase"));
    }
    if data_write {
        crate::types::require_source_writable(p, &e)?;
    }
    p.need_lock(&e);
    Ok(e)
}

/// A derived column (`view.columns`) is computed where the table is read: no write names it.
fn derived_read_only(sid: &str, fid: &str) -> WsError {
    WsError::sub(Code::InvalidOperation, "FIELD_READ_ONLY", format!("field {fid} is a derived column of table {sid}: its value comes from the table's view part")).with_data(json!({ "entity_id": sid, "field_id": fid }))
}

/// What was written under an older format is being read: a package, a Commit replayed, an undo of one.
fn reads_older(p: &Planner) -> bool {
    p.env.import || p.env.replay || p.env.internal
}

fn live_field(p: &Planner, source_id: &str, field_id: &str) -> WsResult<FieldRow> {
    match p.ov.field(source_id, field_id)? {
        Some(f) if f.alive() => Ok(f),
        Some(_) => Err(WsError::deleted(format!("field {field_id} is deleted"))
            .with_data(json!({ "entity_id": source_id, "selector": field_sel(field_id) }))),
        None => Err(WsError::not_found(format!("field {field_id} not found"))),
    }
}

/// Writes based on a stale field *type* are schema conflicts (collected, not fatal).
fn check_type_revs(p: &mut Planner, source_id: &str, op: &Value) -> WsResult<bool> {
    let Some(revs) = op.get("field_type_revs") else { return Ok(true) };
    let revs = revs.as_object().ok_or_else(|| WsError::invalid_op("field_type_revs must be an object"))?;
    let mut ok = true;
    for (fid, want) in revs {
        let current = p.ov.field(source_id, fid)?.filter(|f| f.alive()).map(|f| f.type_rev);
        let want = want.as_u64().ok_or_else(|| WsError::invalid_op("field_type_revs values must be integers"))?;
        if current != Some(want) && current != Some(p.seq()) {
            p.conflict(Code::SchemaConflict, None, source_id, sel(field_sel(fid)), json!(want), json!(current), None);
            ok = false;
        }
    }
    Ok(ok)
}

fn target_types(def: &FieldDef) -> Option<Vec<&str>> {
    def.target_types.as_ref().map(|t| t.iter().map(String::as_str).collect())
}

pub(crate) fn check_field_reference(p: &Planner, def: &FieldDef, value: &Value) -> WsResult<()> {
    if def.ref_purpose == Some(crate::value::ReferencePurpose::Record) {
        return check_record_reference(p, None, def, value);
    }
    let target = p.check_ref_target(value, target_types(def).as_deref())?;
    let Some(purpose) = def.ref_purpose else { return Ok(()) };
    if !crate::value::reference_is_local(value) || value["version"]["mode"] != "live_head" || value["selector"]["kind"].as_str().is_some_and(|s| s != "entity") {
        return Err(WsError::invalid_schema("ref_purpose requires a live workspace entity"));
    }
    let Some(target) = target else {
        if p.env.import { return Ok(()) }
        return Err(WsError::invalid_schema("reference target unavailable"));
    };
    let valid = target.type_id == purpose.target_type() && match purpose {
        crate::value::ReferencePurpose::Image => target.payload.get("media_type").and_then(Value::as_str).is_some_and(|mime| mime.starts_with("image/")),
        crate::value::ReferencePurpose::Canvas => target.payload.get("kind").and_then(Value::as_str) == Some("surface"),
        crate::value::ReferencePurpose::Record => true,
    };
    if !valid {
        return Err(WsError::invalid_schema("reference target does not match the field purpose").with_data(json!({"field_id":def.field_id})));
    }
    Ok(())
}

/// A record reference (基础控件 TODO B5): the value is in the stored form and names the field's `ref_table`, a table
/// the writer may read (`own`: the table being written needs no look-up — a submitter adds to a table it cannot read).
/// That the record is there is judged once the Commit is planned (`tree::check_records`): one operation may insert a
/// record and what refers to it.
fn check_record_reference(p: &Planner, own: Option<&str>, def: &FieldDef, value: &Value) -> WsResult<()> {
    let table = def.ref_table.as_deref().unwrap_or_default();
    if value::reference_entity_id(value) != Some(table) || value::reference_record_id(value).is_none() || !value::reference_is_local(value) {
        return Err(WsError::invalid_schema(format!("field {} takes a record of table {table}", def.field_id)).with_data(json!({ "field_id": def.field_id })));
    }
    if own == Some(table) {
        return Ok(());
    }
    p.check_ref_target(value, Some(&[TYPE_TABLE])).map(|_| ())
}

/// Normalize one cell value of table `sid`; object references must point at something the caller may read. With
/// `relative` (the table has a base date) date and datetime fields also take `D<n>` / `D<n>T<HH:MM>`.
fn norm_value(p: &Planner, sid: &str, def: &FieldDef, v: &Value, relative: bool) -> WsResult<Value> {
    let n = def.normalize_in(v, relative)?;
    if def.ty == FieldType::ObjectRef && !n.is_null() {
        if def.ref_purpose == Some(value::ReferencePurpose::Record) {
            check_record_reference(p, Some(sid), def, &n)?;
        } else {
            check_field_reference(p, def, &n)?;
        }
    }
    Ok(n)
}

/// Note a record reference an operation wrote, for the checks at the end of the Commit.
fn note_record_ref(p: &mut Planner, sid: &str, rid: &str, def: &FieldDef, v: &Value, exists: bool) {
    if def.ref_purpose == Some(value::ReferencePurpose::Record) && v.is_object() {
        crate::tree::touch_record(p, sid, rid, &def.field_id, exists);
    }
}

fn is_unique(def: &FieldDef) -> bool {
    def.unique || (def.submitter && def.once != Some(false))
}

/// `unique` is enforced at the authoritative commit boundary, over live records: here over all of the table's, for a
/// field that is new, back, changed or now unique.
fn check_unique(p: &Planner, source_id: &str, def: &FieldDef) -> WsResult<()> {
    if !is_unique(def) {
        return Ok(());
    }
    let mut held = vec![];
    p.ov.scan_records(source_id, &mut |r| {
        if let Some(v) = r.values.get(&def.field_id).filter(|v| r.alive() && !v.is_null()) {
            held.push((r.record_id.clone(), value_key(v)));
        }
        Ok(true)
    })?;
    no_duplicates(def, held)
}

/// [`check_unique`] for the values an operation wrote to `written` (record ids): only who else holds those is looked up.
fn check_unique_values<'a>(p: &Planner, source_id: &str, def: &FieldDef, written: impl Iterator<Item = &'a str>) -> WsResult<()> {
    if !is_unique(def) {
        return Ok(());
    }
    let mut values = vec![];
    for rid in written {
        values.extend(p.ov.record(source_id, rid)?.filter(RecordRow::alive).and_then(|mut r| r.values.remove(&def.field_id)).filter(|v| !v.is_null()));
    }
    no_duplicates(def, p.ov.holders(source_id, &def.field_id, &values)?.into_iter().map(|(rid, v)| (rid, value_key(&v))))
}

fn no_duplicates(def: &FieldDef, held: impl IntoIterator<Item = (String, String)>) -> WsResult<()> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut dup: Vec<String> = Vec::new();
    for (rid, key) in held {
        if let Some(first) = seen.insert(key, rid.clone()) {
            dup.push(first);
            dup.push(rid);
        }
        if dup.len() >= 100 {
            break;
        }
    }
    if dup.is_empty() {
        return Ok(());
    }
    dup.sort();
    dup.dedup();
    Err(WsError::sub(Code::InvalidOperation, "UNIQUE_VIOLATION", format!("duplicate value in unique field {}", def.field_id))
        .with_data(json!({ "field_id": def.field_id, "record_ids": dup })))
}

/// The table's submitter field (控件机制 TODO G20).
fn submitter_field(p: &Planner, sid: &str) -> WsResult<Option<String>> {
    Ok(p.ov.fields(sid)?.into_iter().find(|f| f.alive() && f.def.submitter).map(|f| f.field_id))
}

/// The service fills and guards the submitter; undo, import and replay keep what was recorded.
fn service_fills(p: &Planner) -> bool {
    !(p.env.internal || p.env.import || p.env.replay)
}

const SUBMITTER_FILLED: &str = "the submitter is filled by the service";

/// Whether the caller writes only the records it submitted: it lacks `cap` on a table with a submitter field but
/// holds `append` there. Without `cap` and without that, the usual `PERMISSION_DENIED`.
fn own_records_only(p: &Planner, sid: &str, cap: Cap, sub: Option<&str>) -> WsResult<bool> {
    if p.can(sid, cap)? {
        return Ok(false);
    }
    if sub.is_none() || !p.can(sid, Cap::Append)? {
        p.require(sid, cap)?;
    }
    Ok(true)
}

fn check_own(p: &Planner, sid: &str, sub: &str, rid: &str) -> WsResult<()> {
    match p.ov.record(sid, rid)? {
        Some(r) if r.values.get(sub).and_then(Value::as_str) != Some(p.env.principal.as_str()) => {
            Err(WsError::denied(format!("record {rid} belongs to another submitter")))
        }
        _ => Ok(()),
    }
}

/// The live record `principal` submitted, if any.
fn submitted_by(p: &Planner, sid: &str, sub: &str, principal: &str) -> WsResult<Option<String>> {
    Ok(p.ov.holders(sid, sub, &[json!(principal)])?.into_iter().map(|(rid, _)| rid).min())
}

fn has_live_records(p: &Planner, sid: &str) -> WsResult<bool> {
    let mut any = false;
    p.ov.scan_records(sid, &mut |r| {
        any |= r.alive();
        Ok(!any)
    })?;
    Ok(any)
}

/// Turning a field into the submitter (or back) re-owns no record: only on an empty table, one per table.
fn check_submitter_change(p: &Planner, sid: &str, fid: &str) -> WsResult<()> {
    if p.ov.fields(sid)?.iter().any(|f| f.alive() && f.def.submitter && f.field_id != fid) {
        return Err(WsError::invalid_schema("a table has at most one submitter field"));
    }
    if has_live_records(p, sid)? {
        return Err(WsError::new(Code::SchemaConflict, "the submitter field can only be set or cleared while the table has no records")
            .with_data(json!({ "entity_id": sid, "selector": field_sel(fid) })));
    }
    Ok(())
}

/// Provenance rule (§3.4.7), decided by the backend from the trusted origin:
/// program/agent writes with a run become `derived`; a human write over a
/// derived cell keeps the provenance and flags a manual override.
fn apply_meta(p: &Planner, rec: &mut RecordRow, field_id: &str, derived: Option<&Value>) {
    let by_program = matches!(p.env.origin.as_str(), "program" | "agent") && p.env.run_id.is_some();
    if by_program {
        let mut d = derived.and_then(Value::as_object).cloned().unwrap_or_default();
        d.insert("run_id".into(), json!(p.env.run_id));
        rec.meta.insert(field_id.to_string(), json!({ "derived": d }));
    } else if let Some(m) = rec.meta.get_mut(field_id) {
        if m.get("derived").is_some() && p.env.origin == "human" {
            m["manual_override"] = json!(true);
        }
    }
}

fn bump_fields(p: &mut Planner, source_id: &str, fields: &BTreeSet<String>) -> WsResult<()> {
    for fid in fields {
        if let Some(mut f) = p.ov.field(source_id, fid)? {
            f.values_rev = p.seq();
            p.ov.put_field(f);
        }
    }
    Ok(())
}

fn finish_source(p: &mut Planner, mut e: EntityRow, members: bool) {
    e.content_rev = p.seq();
    if members {
        e.key_revs.insert(MEMBERS_KEY.to_string(), p.seq());
    }
    p.ov.put_entity(e);
}

/// A body must be a live rich text owned by this table and not used by another record.
fn check_body(p: &Planner, source_id: &str, record_id: &str, body: &Value) -> WsResult<String> {
    let r = value::normalize_reference(body)?;
    let target = p
        .check_ref_target(&r, Some(&[TYPE_RICHTEXT]))?
        .ok_or_else(|| WsError::invalid_schema("body_ref must be a local reference"))?;
    if p.ov.edge(&target.entity_id)?.map(|e| e.parent_id) != Some(source_id.to_string()) {
        return Err(WsError::invalid_schema("a record body must be a rich text whose parent is this table"));
    }
    for other in p.ov.refs_to(&target.entity_id)? {
        if other.kind == "body" && other != body_ref_edge(source_id, record_id, &target.entity_id) {
            return Err(WsError::invalid_op("rich text is already the body of another record"));
        }
    }
    Ok(target.entity_id)
}

fn insert_records(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field_type_revs", "records", "derived"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    if src.schema_id.as_deref() == Some(crate::standard::FOOTPRINT_SCHEMA) {
        return Err(WsError::invalid_op("use table.put_footprint"));
    }
    let append_only = !p.can(&sid, Cap::Update)?;
    if append_only {
        p.require(&sid, Cap::Append)?;
    }
    let records = get_array(op, "records")?;
    if records.len() > p.env.limits.max_set_values {
        return Err(WsError::limit("too many records in one operation"));
    }
    let types_ok = check_type_revs(p, &sid, op)?;
    let fields: BTreeMap<String, FieldRow> =
        p.ov.fields(&sid)?.into_iter().filter(|f| f.alive()).map(|f| (f.field_id.clone(), f)).collect();
    let sub = fields.values().find(|f| f.def.submitter).map(|f| f.field_id.clone()).filter(|_| service_fills(p));
    let seq = p.seq();
    let relative = crate::reldate::has_base(&src);
    let derived = crate::tableview::derived_ids(&src);
    let (mut touched_fields, mut inverse, mut norm_records) = (BTreeSet::new(), Vec::new(), Vec::new());
    for (i, r) in records.iter().enumerate() {
        let rid = get_str(r, "record_id")?;
        check_id("record_id", rid)?;
        if p.ov.record(&sid, rid)?.is_some() {
            return Err(WsError::sub(Code::InvalidOperation, "ID_CONFLICT", format!("record_id {rid} already exists")).at(format!("/records/{i}")));
        }
        let mut rec = RecordRow {
            source_id: sid.clone(),
            record_id: rid.to_string(),
            values: Map::new(),
            revs: BTreeMap::new(),
            meta: Map::new(),
            body_entity_id: None,
            created_seq: seq,
            rev: seq,
            deleted_seq: None,
        };
        let empty = Map::new();
        let values = match r.get("values") {
            None => &empty,
            Some(Value::Object(o)) => o,
            Some(_) => return Err(WsError::invalid_schema("values must be an object").at(format!("/records/{i}/values"))),
        };
        for (fid, v) in values {
            let f = fields
                .get(fid)
                .ok_or_else(|| WsError::invalid_schema(format!("unknown field {fid}")).at(format!("/records/{i}/values/{fid}")))?;
            if sub.as_deref() == Some(fid.as_str()) {
                return Err(WsError::invalid_op(SUBMITTER_FILLED).at(format!("/records/{i}/values/{fid}")));
            }
            if derived.contains(fid) && !p.env.replay {
                return Err(derived_read_only(&sid, fid).at(format!("/records/{i}/values/{fid}")));
            }
            if reads_older(p) && value::legacy_formula(v) {
                continue;
            }
            let n = norm_value(p, &sid, &f.def, v, relative).map_err(|e| e.at(format!("/records/{i}/values/{fid}")))?;
            if f.def.ty == FieldType::ObjectRef && !n.is_null() {
                p.ov.add_ref(value_ref_edge(&sid, rid, &f.def, &n));
                note_record_ref(p, &sid, rid, &f.def, &n, true);
            }
            rec.values.insert(fid.clone(), n);
            rec.revs.insert(fid.clone(), seq);
            apply_meta(p, &mut rec, fid, op.get("derived"));
            touched_fields.insert(fid.clone());
        }
        if let Some(sf) = &sub {
            // one record per submitter (G20): the caller edits the one it has
            if let Some(existing) = (fields[sf].def.once != Some(false)).then(|| submitted_by(p, &sid, sf, &p.env.principal)).transpose()?.flatten() {
                return Err(WsError::sub(Code::InvalidOperation, "SUBMITTER_EXISTS", format!("{} already submitted record {existing}", p.env.principal))
                    .with_data(json!({ "record_id": existing }))
                    .at(format!("/records/{i}")));
            }
            rec.values.insert(sf.clone(), json!(p.env.principal));
            rec.revs.insert(sf.clone(), seq);
            touched_fields.insert(sf.clone());
        }
        if service_fills(p) {
            // a field the insert does not give takes its default (UI 框架 PRD §7.3), whoever inserts; undo, import and
            // replay keep what was recorded
            for f in fields.values() {
                if let Some(d) = f.def.default.as_ref().filter(|_| !rec.values.contains_key(&f.field_id)) {
                    rec.values.insert(f.field_id.clone(), d.clone());
                    rec.revs.insert(f.field_id.clone(), seq);
                    touched_fields.insert(f.field_id.clone());
                }
            }
        }
        for f in fields.values() {
            if f.def.required && !rec.values.contains_key(&f.field_id) {
                return Err(WsError::invalid_schema(format!("field {} is required", f.field_id))
                    .with_data(json!({ "field_id": f.field_id })).at(format!("/records/{i}/values")));
            }
        }
        if let Some(meta) = r.get("meta").filter(|m| !m.is_null()) {
            // provenance travels with content; only import may supply it
            if !p.env.internal {
                return Err(WsError::invalid_op("meta is set by the backend"));
            }
            rec.meta = meta.as_object().cloned().ok_or_else(|| WsError::invalid_schema("meta must be an object"))?;
        }
        if let Some(body) = r.get("body_ref").filter(|b| !b.is_null()) {
            let body_id = check_body(p, &sid, rid, body)?;
            p.ov.add_ref(body_ref_edge(&sid, rid, &body_id));
            rec.body_entity_id = Some(body_id);
        }
        if src.schema_id.as_deref() == Some(crate::standard::ORDER_SCHEMA) {
            for edge in order_refs(&rec)? {
                if let Some(info) = p.ov.asset(&edge.dst_object_id)? {
                    p.ov.assets.insert(edge.dst_object_id.clone(), info);
                } else if !p.env.import && !p.env.replay {
                    return Err(WsError::new(Code::DependencyUnavailable, "order file unavailable"));
                }
                p.ov.add_ref(edge);
            }
        }
        let mut n = json!({ "record_id": rid, "values": rec.values });
        if !rec.meta.is_empty() && p.env.internal {
            n["meta"] = Value::Object(rec.meta.clone());
        }
        if let Some(b) = &rec.body_entity_id {
            n["body_ref"] = json!({ "entity_id": b, "version": { "mode": "live_head" } });
        }
        norm_records.push(n);
        p.ov.put_record(rec);
        crate::standard::touch_record(p, &src, rid);
        p.touch(&sid, sel(record_sel(rid)), "value");
        if append_only {
            p.read_denied.insert(rid.to_string());
        }
        inverse.push(json!({ "record_id": rid, "expect": { "rev": seq } }));
    }
    if !types_ok {
        return Ok((op.clone(), None));
    }
    for fid in &touched_fields {
        check_unique_values(p, &sid, &fields[fid].def, norm_records.iter().filter_map(|r| r["record_id"].as_str()))?;
    }
    bump_fields(p, &sid, &touched_fields)?;
    finish_source(p, src, true);
    let mut norm = op.clone();
    norm["records"] = Value::Array(norm_records);
    let inv = json!({ "op": "table.delete_records", "source_id": sid, "records": inverse, "owned_bodies": "detach" });
    Ok((norm, Some(vec![inv])))
}

fn live_record(p: &Planner, sid: &str, rid: &str) -> WsResult<RecordRow> {
    match p.ov.record(sid, rid)? {
        Some(r) if r.alive() => Ok(r),
        Some(_) => Err(WsError::deleted(format!("record {rid} is deleted"))
            .with_data(json!({ "entity_id": sid, "selector": record_sel(rid) }))),
        None => Err(WsError::not_found(format!("record {rid} not found"))),
    }
}

/// `table.set_values` / `table.unset_values`.
fn set_values(p: &mut Planner, op: &Value, unset: bool) -> OpResult {
    only_keys(op, &["source_id", "field_type_revs", "values", "derived"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    let sub = submitter_field(p, &sid)?;
    let own_only = own_records_only(p, &sid, Cap::Update, sub.as_deref())?;
    let items = get_array(op, "values")?;
    if items.is_empty() || items.len() > p.env.limits.max_set_values {
        return Err(WsError::limit(format!("values must contain 1..{} items", p.env.limits.max_set_values)));
    }
    let mut ok = check_type_revs(p, &sid, op)?;
    let seq = p.seq();
    let relative = crate::reldate::has_base(&src);
    let derived = crate::tableview::derived_ids(&src);
    let mut field_cache: BTreeMap<String, FieldRow> = BTreeMap::new();
    let (mut restore_set, mut restore_unset, mut norm_items) = (Vec::new(), Vec::new(), Vec::new());
    let mut touched_fields = BTreeSet::new();
    for (i, item) in items.iter().enumerate() {
        let rid = get_str(item, "record_id")?;
        let fid = get_str(item, "field_id")?;
        if src.schema_id.as_deref() == Some(crate::standard::FOOTPRINT_SCHEMA) {
            if crate::standard::footprint_column(fid) { return Err(WsError::invalid_op("use table.put_footprint")); }
            if !p.env.replay { check_own(p, &sid, "added_by", rid)?; }
            if live_record(p, &sid, rid)?.values.get("attribution") == Some(&json!("unverified")) {
                return Err(WsError::denied("unverified footprints are read-only"));
            }
        }
        if sub.as_deref() == Some(fid) && service_fills(p) {
            return Err(WsError::invalid_op(SUBMITTER_FILLED).at(format!("/values/{i}")));
        }
        if derived.contains(fid) && !unset && !p.env.replay {
            return Err(derived_read_only(&sid, fid).at(format!("/values/{i}")));
        }
        if own_only {
            check_own(p, &sid, sub.as_deref().unwrap_or_default(), rid).map_err(|e| e.at(format!("/values/{i}")))?;
        }
        if !field_cache.contains_key(fid) {
            field_cache.insert(fid.to_string(), live_field(p, &sid, fid)?);
        }
        let f = &field_cache[fid];
        let mut rec = match live_record(p, &sid, rid) {
            Ok(r) => r,
            Err(e) if e.code == Code::TargetDeleted => {
                // a late write never resurrects a deleted record
                p.conflict(Code::TargetDeleted, Some(i), &sid, sel(cell_sel(rid, fid)), item.get("expect").cloned().unwrap_or(Value::Null), Value::Null, None);
                ok = false;
                continue;
            }
            Err(e) => return Err(e.at(format!("/values/{i}"))),
        };
        let old = rec.values.get(fid).cloned();
        let old_meta = rec.meta.get(fid).cloned();
        if !p.check_rev(item.get("expect"), rec.value_rev(fid), Some(i), &sid, sel(cell_sel(rid, fid)), || old.clone())? {
            ok = false;
            continue;
        }
        let formula = !unset && reads_older(p) && item.get("value").is_some_and(value::legacy_formula);
        if unset || formula {
            if f.def.required && !formula {
                return Err(WsError::invalid_schema(format!("field {fid} is required and cannot be unset")).at(format!("/values/{i}")));
            }
            if old.is_none() {
                continue; // already unset: nothing changes, nothing to undo
            }
            if f.def.ty == FieldType::ObjectRef {
                if let Some(o) = old.as_ref().filter(|o| o.is_object()) {
                    p.ov.del_ref(value_ref_edge(&sid, rid, &f.def, o));
                }
            }
            rec.values.remove(fid);
            rec.meta.remove(fid);
            norm_items.push(item.clone());
        } else {
            let raw = item.get("value").ok_or_else(|| WsError::invalid_op("value required").at(format!("/values/{i}/value")))?;
            let n = norm_value(p, &sid, &f.def, raw, relative).map_err(|e| e.at(format!("/values/{i}/value")))?;
            if f.def.ty == FieldType::ObjectRef {
                if let Some(o) = old.as_ref().filter(|o| o.is_object()) {
                    p.ov.del_ref(value_ref_edge(&sid, rid, &f.def, o));
                }
                if n.is_object() {
                    p.ov.add_ref(value_ref_edge(&sid, rid, &f.def, &n));
                    let def = f.def.clone();
                    note_record_ref(p, &sid, rid, &def, &n, true);
                }
            }
            rec.values.insert(fid.to_string(), n.clone());
            match item.get("restore_meta") {
                // undo restores the exact provenance that was there
                Some(m) if p.env.internal => {
                    if m.is_null() {
                        rec.meta.remove(fid);
                    } else {
                        rec.meta.insert(fid.to_string(), m.clone());
                    }
                }
                Some(_) => return Err(WsError::invalid_op("restore_meta is internal")),
                None => apply_meta(p, &mut rec, fid, op.get("derived")),
            }
            let mut ni = item.clone();
            ni["value"] = n;
            norm_items.push(ni);
        }
        rec.revs.insert(fid.to_string(), seq);
        rec.rev = seq;
        p.ov.put_record(rec);
        crate::standard::touch_record(p, &src, rid);
        touched_fields.insert(fid.to_string());
        p.touch(&sid, sel(cell_sel(rid, fid)), "value");
        match old {
            Some(v) => restore_set.push(json!({ "record_id": rid, "field_id": fid, "value": v,
                                                "restore_meta": old_meta, "expect": { "rev": seq } })),
            None => restore_unset.push(json!({ "record_id": rid, "field_id": fid, "expect": { "rev": seq } })),
        }
    }
    if !ok {
        return Ok((op.clone(), None));
    }
    for fid in &touched_fields {
        check_unique_values(p, &sid, &field_cache[fid].def, norm_items.iter().filter(|i| i["field_id"] == fid.as_str()).filter_map(|i| i["record_id"].as_str()))?;
    }
    bump_fields(p, &sid, &touched_fields)?;
    finish_source(p, src, false);
    let mut norm = op.clone();
    norm["values"] = Value::Array(norm_items);
    let mut inverse = Vec::new();
    if !restore_set.is_empty() {
        inverse.push(json!({ "op": "table.set_values", "source_id": sid, "values": restore_set }));
    }
    if !restore_unset.is_empty() {
        inverse.push(json!({ "op": "table.unset_values", "source_id": sid, "values": restore_unset }));
    }
    Ok((norm, Some(inverse)))
}

pub(crate) fn selection_update(p: &Planner) -> WsResult<Option<Value>> {
    if p.ov.records.is_empty() { return Ok(None); }
    let Some(config) = p.ov.entity(ROOT_ID)?.and_then(|r| r.payload.get("config").cloned()) else { return Ok(None) };
    let decl = &config["record_selection"];
    let (Some(members), Some(groups), Some(group_field), Some(selected_field)) = (
        decl["members"]["entity_id"].as_str(), decl["groups"]["entity_id"].as_str(),
        decl["group_field"].as_str(), decl["selected_field"].as_str(),
    ) else { return Ok(None) };
    if members == groups { return Ok(None); }
    let referenced = |row: &RecordRow, field: &str| row.values.get(field).and_then(value::reference_record_id).map(str::to_owned);
    let mut check = BTreeSet::new();
    for ((table, id), row) in &p.ov.records {
        if table == groups && row.alive() && row.value_rev(selected_field) == p.seq() {
            check.insert(id.clone());
        }
        if table == members && (!row.alive() || row.value_rev(group_field) == p.seq()) {
            let Some(old) = p.ov.base.record(members, id)?.filter(RecordRow::alive) else { continue };
            if let Some(group) = referenced(&old, group_field) {
                if !row.alive() || referenced(row, group_field).as_deref() != Some(&group) {
                    check.insert(group);
                }
            }
        }
    }
    if check.is_empty() { return Ok(None); }
    p.require(members, Cap::Read)?;
    p.require(groups, Cap::Read)?;
    for (table, field, target) in [(members, group_field, groups), (groups, selected_field, members)] {
        let def = live_field(p, table, field)?.def;
        if def.ref_table.as_deref() != Some(target) || def.ref_purpose != Some(value::ReferencePurpose::Record) {
            return Err(WsError::invalid_schema("record_selection requires reciprocal table record fields"));
        }
    }
    let mut clear = vec![];
    for id in check {
        let Some(group) = p.ov.record(groups, &id)?.filter(RecordRow::alive) else { continue };
        let Some(member) = referenced(&group, selected_field) else { continue };
        let belongs = p.ov.record(members, &member)?.filter(RecordRow::alive).and_then(|r| referenced(&r, group_field));
        if belongs.as_deref() == Some(&id) { continue; }
        let rev = group.value_rev(selected_field);
        if rev == p.seq() {
            return Err(WsError::invalid_schema("the selected record does not belong to this group"));
        }
        clear.push(json!({ "record_id": id, "field_id": selected_field, "expect": { "rev": rev } }));
    }
    Ok((!clear.is_empty()).then(|| json!({ "op": "table.unset_values", "source_id": groups, "values": clear })))
}

pub fn order_files(text: &str) -> WsResult<BTreeSet<String>> {
    let raw = crate::canonical::parse_strict(text)?;
    Ok([("items", "image"), ("documents", "object")].into_iter()
        .flat_map(|(list, field)| raw[list].as_array().into_iter().flatten().filter_map(move |v| v[field].as_str().map(str::to_string))).collect())
}

pub fn order_refs(rec: &RecordRow) -> WsResult<Vec<RefEdge>> {
    let text = rec.values.get("object").and_then(Value::as_str).ok_or_else(|| WsError::invalid_schema("order object required"))?;
    Ok(order_files(text)?.into_iter().map(|id| {
        let mut edge = RefEdge::local(&rec.source_id, &format!("order/{}", rec.record_id), "asset", "");
        edge.dst_object_id = id;
        edge
    }).collect())
}

fn record_refs(p: &Planner, rec: &RecordRow) -> WsResult<Vec<RefEdge>> {
    let mut out = Vec::new();
    match p.ov.entity(&rec.source_id)?.and_then(|e| e.schema_id).as_deref() {
        Some(crate::standard::FOOTPRINT_SCHEMA) => out.extend(footprint_refs(rec)),
        Some(crate::standard::ORDER_SCHEMA) => out.extend(order_refs(rec)?),
        _ => {}
    }
    for f in p.ov.fields(&rec.source_id)? {
        if f.alive() && f.def.ty == FieldType::ObjectRef {
            if let Some(v) = rec.values.get(&f.field_id).filter(|v| v.is_object()) {
                out.push(value_ref_edge(&rec.source_id, &rec.record_id, &f.def, v));
            }
        }
    }
    Ok(out)
}

fn delete_records(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "records", "owned_bodies"])?;
    // the table was deleted earlier in this very Commit (the undo of one that made it, its records and the Block that
    // shows it): the intent is met, its records are gone and come back with it
    if p.entity_opt(get_str(op, "source_id")?)?.is_some_and(|e| e.type_id == TYPE_TABLE && e.deleted_seq == Some(p.seq())) {
        return Ok((op.clone(), Some(vec![])));
    }
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    let sub = submitter_field(p, &sid)?;
    let own_only = own_records_only(p, &sid, Cap::Delete, sub.as_deref())?;
    let delete_bodies = match op.get("owned_bodies").and_then(Value::as_str).unwrap_or("delete") {
        "delete" => true,
        "detach" => false,
        _ => return Err(WsError::invalid_op("owned_bodies must be delete or detach")),
    };
    let seq = p.seq();
    let (mut ok, mut inverse_records, mut inverse_bodies, mut touched_fields) = (true, Vec::new(), Vec::new(), BTreeSet::new());
    for (i, item) in get_array(op, "records")?.iter().enumerate() {
        let rid = get_str(item, "record_id")?;
        if own_only {
            check_own(p, &sid, sub.as_deref().unwrap_or_default(), rid).map_err(|e| e.at(format!("/records/{i}")))?;
        }
        let mut rec = match live_record(p, &sid, rid) {
            Ok(r) => r,
            Err(e) if e.code == Code::TargetDeleted => {
                p.conflict(Code::TargetDeleted, Some(i), &sid, sel(record_sel(rid)), Value::Null, Value::Null, None);
                ok = false;
                continue;
            }
            Err(e) => return Err(e),
        };
        // conservative on purpose: do not delete a record someone just changed
        if !p.check_rev(item.get("expect"), rec.rev, Some(i), &sid, sel(record_sel(rid)), || None)? {
            ok = false;
            continue;
        }
        for r in record_refs(p, &rec)? {
            p.ov.del_ref(r);
        }
        if let Some(body) = rec.body_entity_id.clone() {
            p.ov.del_ref(body_ref_edge(&sid, rid, &body));
            if delete_bodies {
                if let Some(mut b) = p.ov.entity(&body)?.filter(|b| b.alive()) {
                    b.deleted_seq = Some(seq);
                    b.life_rev = seq;
                    p.put_entity(b)?;
                    p.touch(&body, None, "deleted");
                    inverse_bodies.push(json!({ "op": "entity.restore", "entity_id": body, "expect": { "rev": seq } }));
                }
            } else {
                rec.body_entity_id = None;
            }
        }
        touched_fields.extend(rec.values.keys().cloned());
        rec.deleted_seq = Some(seq);
        rec.rev = seq;
        p.ov.put_record(rec);
        p.touch(&sid, sel(record_sel(rid)), "value");
        inverse_records.push(json!({ "record_id": rid, "expect": { "rev": seq } }));
    }
    if !ok {
        return Ok((op.clone(), None));
    }
    bump_fields(p, &sid, &touched_fields)?;
    finish_source(p, src, true);
    let mut inverse = inverse_bodies;
    inverse.push(json!({ "op": "table.restore_records", "source_id": sid, "records": inverse_records }));
    Ok((op.clone(), Some(inverse)))
}

/// Internal: undo of `delete_records`.
fn restore_records(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "records"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    let sub = submitter_field(p, &sid)?;
    let own_only = own_records_only(p, &sid, Cap::Delete, sub.as_deref())?;
    let seq = p.seq();
    let fields: Vec<FieldRow> = p.ov.fields(&sid)?.into_iter().filter(|f| f.alive()).collect();
    let (mut ok, mut inverse, mut touched_fields) = (true, Vec::new(), BTreeSet::new());
    for (i, item) in get_array(op, "records")?.iter().enumerate() {
        let rid = get_str(item, "record_id")?;
        if own_only {
            check_own(p, &sid, sub.as_deref().unwrap_or_default(), rid).map_err(|e| e.at(format!("/records/{i}")))?;
        }
        let mut rec = p.ov.record(&sid, rid)?.ok_or_else(|| WsError::not_found(format!("record {rid} not found")))?;
        if rec.alive() {
            return Err(WsError::invalid_op(format!("record {rid} is not deleted")));
        }
        if !p.check_rev(item.get("expect"), rec.rev, Some(i), &sid, sel(record_sel(rid)), || None)? {
            ok = false;
            continue;
        }
        for f in &fields {
            if f.def.required && !rec.values.contains_key(&f.field_id) {
                return Err(WsError::new(Code::SchemaConflict, format!("record {rid} lacks required field {}", f.field_id)));
            }
            if f.def.ty == FieldType::ObjectRef {
                if let Some(v) = rec.values.get(&f.field_id).filter(|v| v.is_object()) {
                    let target = crate::value::reference_entity_id(v).unwrap_or("");
                    if f.def.ref_purpose.is_none() || p.ov.entity(target)?.is_some_and(|e| e.alive()) {
                        check_field_reference(p, &f.def, v)?;
                    }
                }
            }
        }
        if !p.env.import && !p.env.replay && src.schema_id.as_deref() == Some(crate::standard::FOOTPRINT_SCHEMA) {
            for edge in footprint_refs(&rec) {
                if p.ov.asset(&edge.dst_object_id)?.is_none() {
                    return Err(WsError::new(Code::ResourceReclaimed, "footprint object or media unavailable"));
                }
            }
        }
        rec.deleted_seq = None;
        rec.rev = seq;
        if let Some(body) = rec.body_entity_id.clone() {
            // re-attach the body only if it is alive again and still unclaimed
            let free = p.ov.entity(&body)?.is_some_and(|b| b.alive()) && !p.ov.refs_to(&body)?.iter().any(|r| r.kind == "body");
            if free {
                p.ov.add_ref(body_ref_edge(&sid, rid, &body));
            } else {
                rec.body_entity_id = None;
            }
        }
        touched_fields.extend(rec.values.keys().cloned());
        let refs = record_refs(p, &rec)?;
        // a record that comes back keeps a parent that is gone, but never closes a cycle (树形表格 TODO H2)
        for f in &fields {
            if let Some(v) = rec.values.get(&f.field_id) {
                note_record_ref(p, &sid, rid, &f.def, v, false);
            }
        }
        p.ov.put_record(rec);
        crate::standard::touch_record(p, &src, rid);
        for r in refs {
            p.ov.add_ref(r);
        }
        p.touch(&sid, sel(record_sel(rid)), "value");
        inverse.push(json!({ "record_id": rid, "expect": { "rev": seq } }));
    }
    if !ok {
        return Ok((op.clone(), None));
    }
    for f in &fields {
        check_unique_values(p, &sid, &f.def, inverse.iter().filter_map(|r| r["record_id"].as_str()))?;
    }
    bump_fields(p, &sid, &touched_fields)?;
    finish_source(p, src, true);
    let inv = json!({ "op": "table.delete_records", "source_id": sid, "records": inverse, "owned_bodies": "detach" });
    Ok((op.clone(), Some(vec![inv])))
}

fn set_body(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "record_id", "body_ref", "expect"])?;
    if p.ov.entity(get_str(op, "source_id")?)?.and_then(|e| e.schema_id).as_deref() == Some(crate::standard::FOOTPRINT_SCHEMA) {
        return Err(WsError::invalid_op("footprint records use a named object"));
    }
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Update)?;
    let rid = get_str(op, "record_id")?;
    let mut rec = live_record(p, &sid, rid)?;
    if !p.check_rev(op.get("expect"), rec.rev, None, &sid, sel(record_sel(rid)), || None)? {
        return Ok((op.clone(), None));
    }
    let old = rec.body_entity_id.clone();
    if let Some(o) = &old {
        p.ov.del_ref(body_ref_edge(&sid, rid, o));
    }
    rec.body_entity_id = match op.get("body_ref").filter(|b| !b.is_null()) {
        Some(b) => {
            let id = check_body(p, &sid, rid, b)?;
            p.ov.add_ref(body_ref_edge(&sid, rid, &id));
            Some(id)
        }
        None => None,
    };
    let seq = p.seq();
    rec.rev = seq;
    p.ov.put_record(rec);
    p.touch(&sid, sel(record_sel(rid)), "value");
    finish_source(p, src, false);
    let old_ref = old.map(|o| json!({ "entity_id": o })).unwrap_or(Value::Null);
    let inv = json!({ "op": "table.set_body", "source_id": sid, "record_id": rid, "body_ref": old_ref, "expect": { "rev": seq } });
    Ok((op.clone(), Some(vec![inv])))
}

fn name_free(p: &Planner, sid: &str, name: &str, except: &str) -> WsResult<()> {
    if p.ov.fields(sid)?.iter().any(|f| f.alive() && f.field_id != except && f.def.name == name) {
        return Err(WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", format!("field name {name:?} already used")));
    }
    Ok(())
}

fn add_field(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field", "order_key", "backfill"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let def = FieldDef::from_value(op.get("field").ok_or_else(|| WsError::invalid_op("field required"))?)?;
    let previous = p.ov.field(&sid, &def.field_id)?;
    let replace_deleted = previous.as_ref().is_some_and(|f| !f.alive() && p.env.origin == "source");
    if previous.is_some() && !replace_deleted {
        return Err(WsError::sub(Code::InvalidOperation, "ID_CONFLICT", format!("field_id {} already exists", def.field_id)));
    }
    name_free(p, &sid, &def.name, "")?;
    if p.env.schema_checks {
        crate::standard::check_field_add(&src, &def)?;
        if let (Some(value::ReferencePurpose::Record), Some(t)) = (def.ref_purpose, def.ref_table.as_deref()) {
            // the table a record reference points into is this one or a live table the writer may read
            if t != sid && !p.entity_opt(t)?.is_some_and(|e| e.alive() && e.type_id == TYPE_TABLE && p.access.can_read(&p.ov, &e).unwrap_or(false)) {
                return Err(WsError::new(Code::ReferenceBroken, format!("ref_table {t} is not a table of this Workspace")).with_data(json!({ "entity_id": t })));
            }
        }
    }
    let order_key = match op.get("order_key").and_then(Value::as_str) {
        Some(k) => {
            check_order_key(k)?;
            k.to_string()
        }
        None => {
            let last = p.ov.fields(&sid)?.last().map(|f| f.order_key.clone());
            order_key_between(last.as_deref(), None)?
        }
    };
    let seq = p.seq();
    let backfill = match op.get("backfill") {
        Some(v) => Some(norm_value(p, &sid, &def, v, crate::reldate::has_base(&src))?),
        None => None,
    };
    let mut filled = 0usize;
    let mut rows = Vec::new();
    let mut has_live_rows = false;
    p.ov.scan_records(&sid, &mut |r| {
        has_live_rows |= r.alive();
        if (backfill.is_some() && r.alive()) || (replace_deleted && (r.values.contains_key(&def.field_id) || r.meta.contains_key(&def.field_id))) {
            rows.push(r.clone());
        }
        Ok(true)
    })?;
    if def.required && backfill.is_none() && has_live_rows {
        return Err(WsError::invalid_op("a required field needs a backfill value for existing records"));
    }
    if def.submitter {
        check_submitter_change(p, &sid, &def.field_id)?;
    }
    for mut r in rows {
        if replace_deleted {
            r.values.remove(&def.field_id);
            r.meta.remove(&def.field_id);
        }
        if let Some(b) = backfill.as_ref().filter(|_| r.alive()) {
            r.values.insert(def.field_id.clone(), b.clone());
            r.revs.insert(def.field_id.clone(), seq);
            r.rev = seq;
            if def.ty == FieldType::ObjectRef && b.is_object() {
                p.ov.add_ref(value_ref_edge(&sid, &r.record_id, &def, b));
            }
            filled += 1;
        }
        p.ov.put_record(r);
    }
    p.ov.put_field(FieldRow {
        source_id: sid.clone(),
        field_id: def.field_id.clone(),
        def: def.clone(),
        order_key: order_key.clone(),
        def_rev: seq,
        type_rev: seq,
        values_rev: if filled > 0 { seq } else { 0 },
        deleted_seq: None,
    });
    check_unique(p, &sid, &def)?;
    p.touch(&sid, sel(field_sel(&def.field_id)), "schema");
    finish_source(p, src, false);
    let mut norm = op.clone();
    norm["field"] = def.to_value();
    norm["order_key"] = json!(order_key);
    if let Some(b) = backfill {
        norm["backfill"] = b;
    }
    if replace_deleted {
        return Ok((norm, None));
    }
    let inv = json!({ "op": "table.delete_field", "source_id": sid, "field_id": def.field_id, "expect": { "rev": seq } });
    Ok((norm, Some(vec![inv])))
}

/// Records violating a (tightened) constraint: at most 100 ids plus the total.
fn violations(p: &Planner, sid: &str, def: &FieldDef) -> WsResult<(usize, Vec<String>)> {
    let (mut total, mut sample) = (0usize, Vec::new());
    p.ov.scan_records(sid, &mut |r| {
        if r.alive() {
            let v = r.values.get(&def.field_id);
            let too_many = def.max_items.is_some_and(|m| v.and_then(Value::as_array).is_some_and(|a| a.len() > m as usize));
            let bad = (def.required && v.is_none()) || (!def.nullable && v.is_some_and(Value::is_null)) || too_many;
            if bad {
                total += 1;
                if sample.len() < 100 {
                    sample.push(r.record_id.clone());
                }
            }
        }
        Ok(true)
    })?;
    Ok((total, sample))
}

fn update_field(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field_id", "changes", "expect"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let fid = get_str(op, "field_id")?;
    let mut f = live_field(p, &sid, fid)?;
    if !p.check_rev(op.get("expect"), f.def_rev, None, &sid, sel(field_sel(fid)), || Some(f.def.to_value()))? {
        return Ok((op.clone(), None));
    }
    let changes = op.get("changes").and_then(Value::as_object).filter(|c| !c.is_empty()).ok_or_else(|| WsError::invalid_op("changes required"))?;
    let old = f.clone();
    let mut restore = Map::new();
    let mut tightened = false;
    for (k, v) in changes {
        match k.as_str() {
            "name" => {
                let n = v.as_str().ok_or_else(|| WsError::invalid_op("name must be a string"))?;
                name_free(p, &sid, n, fid)?;
                restore.insert(k.clone(), json!(f.def.name));
                f.def.name = n.to_string();
            }
            "description" => {
                restore.insert(k.clone(), json!(f.def.description));
                f.def.description = v.as_str().map(str::to_string);
            }
            "maintained_by" => {
                restore.insert(k.clone(), json!(f.def.maintained_by.clone().unwrap_or_else(|| "human".into())));
                f.def.maintained_by = v.as_str().filter(|s| *s != "human").map(str::to_string);
            }
            "order_key" => {
                let key = v.as_str().ok_or_else(|| WsError::invalid_op("order_key must be a string"))?;
                check_order_key(key)?;
                restore.insert(k.clone(), json!(f.order_key));
                f.order_key = key.to_string();
            }
            // a currency field's default currency: only values written later take it (stored values carry their own)
            "currency" => {
                let c = v.as_str().ok_or_else(|| WsError::invalid_op("currency must be a string"))?;
                restore.insert(k.clone(), json!(f.def.currency));
                f.def.currency = Some(c.to_string());
            }
            "required" | "nullable" | "unique" => {
                let b = v.as_bool().ok_or_else(|| WsError::invalid_op(format!("{k} must be a boolean")))?;
                let slot = match k.as_str() {
                    "required" => &mut f.def.required,
                    "nullable" => &mut f.def.nullable,
                    _ => &mut f.def.unique,
                };
                restore.insert(k.clone(), json!(*slot));
                // required/unique tighten when switched on; nullable tightens when switched off
                tightened |= if k == "nullable" { *slot && !b } else { !*slot && b };
                *slot = b;
            }
            // who submitted a record is never re-assigned: only an empty table changes its submitter field
            "submitter" => {
                let b = v.as_bool().ok_or_else(|| WsError::invalid_op("submitter must be a boolean"))?;
                if b != f.def.submitter {
                    check_submitter_change(p, &sid, fid)?;
                }
                restore.insert(k.clone(), json!(f.def.submitter));
                f.def.submitter = b;
            }
            "once" => {
                let once = match v {
                    Value::Null => None,
                    Value::Bool(value) => Some(*value),
                    _ => return Err(WsError::invalid_op("once must be a boolean or null")),
                };
                restore.insert(k.clone(), json!(f.def.once));
                f.def.once = once;
            }
            "max_items" => {
                let n = match v {
                    Value::Null => None,
                    _ => Some(v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| WsError::invalid_op("max_items must be an integer or null"))?),
                };
                restore.insert(k.clone(), json!(f.def.max_items));
                tightened |= n.is_some_and(|n| f.def.max_items.map_or(true, |old| n < old));
                f.def.max_items = n;
            }
            // what a new record gets when its insert does not give the field; `null` removes it. Stored values are
            // never touched
            "default" => {
                restore.insert(k.clone(), f.def.default.clone().unwrap_or(Value::Null));
                f.def.default = (!v.is_null()).then(|| v.clone());
            }
            _ => return Err(WsError::invalid_op(format!("field property {k} cannot be changed here"))),
        }
    }
    // the default is judged under the definition as changed (options, max_items, submitter, unique)
    f.def.validate()?;
    f.def.normalize_default()?;
    let seq = p.seq();
    if tightened {
        let (total, sample) = violations(p, &sid, &f.def)?;
        if total > 0 {
            return Err(WsError::invalid_op("existing values violate the tightened constraint")
                .with_data(json!({ "field_id": fid, "violating_records": sample, "total": total })));
        }
        f.type_rev = seq;
    }
    f.def_rev = seq;
    let def = f.def.clone();
    p.ov.put_field(f);
    check_unique(p, &sid, &def)?;
    let renamed_only = changes.keys().all(|k| matches!(k.as_str(), "name" | "description" | "order_key" | "maintained_by"));
    p.touch(&sid, sel(field_sel(fid)), if renamed_only { "renamed" } else { "schema" });
    finish_source(p, src, false);
    let _ = old;
    let inv = json!({ "op": "table.update_field", "source_id": sid, "field_id": fid, "changes": restore, "expect": { "rev": seq } });
    Ok((op.clone(), Some(vec![inv])))
}

/// Value references held by live records in one object_ref field.
fn field_refs(p: &Planner, sid: &str, f: &FieldRow) -> WsResult<Vec<RefEdge>> {
    let mut out = Vec::new();
    if f.def.ty == FieldType::ObjectRef {
        p.ov.scan_records(sid, &mut |r| {
            if r.alive() {
                if let Some(v) = r.values.get(&f.field_id).filter(|v| v.is_object()) {
                    out.push(value_ref_edge(sid, &r.record_id, &f.def, v));
                }
            }
            Ok(true)
        })?;
    }
    Ok(out)
}

fn delete_field(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field_id", "expect"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let fid = get_str(op, "field_id")?;
    let mut f = live_field(p, &sid, fid)?;
    if !p.check_rev(op.get("expect"), f.def_rev, None, &sid, sel(field_sel(fid)), || Some(f.def.to_value()))? {
        return Ok((op.clone(), None));
    }
    if src.payload.get("title_field_id").and_then(Value::as_str) == Some(fid) {
        return Err(WsError::invalid_op("the title field cannot be deleted"));
    }
    if p.env.schema_checks {
        crate::standard::check_field_change(p, &src, fid, None)?;
        crate::tree::check_field_change(&src, fid)?;
    }
    for r in field_refs(p, &sid, &f)? {
        p.ov.del_ref(r);
    }
    let seq = p.seq();
    // tombstone: the values stay in storage, unreadable, so undo restores them losslessly
    f.deleted_seq = Some(seq);
    f.def_rev = seq;
    p.ov.put_field(f);
    p.touch(&sid, sel(field_sel(fid)), "schema");
    // views are never rewritten; report the ones whose configuration now dangles
    for r in p.ov.refs_to(&sid)? {
        if r.kind == "bind" {
            if let Some(cell) = p.ov.entity(&r.src_entity_id)?.filter(|c| c.alive()) {
                if Value::Object(cell.payload.clone()).to_string().contains(&format!("\"{fid}\"")) {
                    let t = crate::plan::Touched { entity_id: cell.entity_id.clone(), selector: None, change: "view", rev: cell.content_rev };
                    p.touched.push(t);
                }
            }
        }
    }
    finish_source(p, src, false);
    let inv = json!({ "op": "table.restore_field", "source_id": sid, "field_id": fid, "expect": { "rev": seq } });
    Ok((op.clone(), Some(vec![inv])))
}

/// Internal: undo of `delete_field`. Re-validates in the current state and
/// reports every obstacle as a conflict of the undo; nothing is silently adjusted.
fn restore_field(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field_id", "expect"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let fid = get_str(op, "field_id")?;
    let mut f = p.ov.field(&sid, fid)?.ok_or_else(|| WsError::not_found(format!("field {fid} not found")))?;
    if f.alive() {
        return Err(WsError::invalid_op(format!("field {fid} is not deleted")));
    }
    if !p.check_rev(op.get("expect"), f.def_rev, None, &sid, sel(field_sel(fid)), || None)? {
        return Ok((op.clone(), None));
    }
    name_free(p, &sid, &f.def.name, fid)?;
    if f.def.submitter && submitter_field(p, &sid)?.is_some() {
        return Err(WsError::invalid_schema("a table has at most one submitter field"));
    }
    let seq = p.seq();
    f.deleted_seq = None;
    f.def_rev = seq;
    f.type_rev = seq; // writes queued against the pre-deletion type now get SCHEMA_CONFLICT
    f.values_rev = seq;
    let (missing, _) = violations(p, &sid, &f.def)?;
    if f.def.required && missing > 0 {
        return Err(WsError::new(Code::SchemaConflict, format!("{missing} records created meanwhile lack required field {fid}"))
            .with_data(json!({ "entity_id": sid, "selector": field_sel(fid), "missing": missing })));
    }
    let refs = field_refs(p, &sid, &f)?;
    for r in &refs {
        if p.ov.entity(&r.dst_entity_id)?.map_or(true, |t| !t.alive()) && r.dst_workspace_id.is_empty() {
            return Err(WsError::new(Code::ReferenceBroken, format!("residual reference to deleted entity {}", r.dst_entity_id)));
        }
    }
    let def = f.def.clone();
    p.ov.put_field(f);
    for r in refs {
        p.ov.add_ref(r);
    }
    check_unique(p, &sid, &def)?;
    p.touch(&sid, sel(field_sel(fid)), "schema");
    finish_source(p, src, false);
    let inv = json!({ "op": "table.delete_field", "source_id": sid, "field_id": fid, "expect": { "rev": seq } });
    Ok((op.clone(), Some(vec![inv])))
}

fn select_field(p: &Planner, sid: &str, fid: &str) -> WsResult<FieldRow> {
    let f = live_field(p, sid, fid)?;
    if f.def.options.is_none() {
        return Err(WsError::invalid_op(format!("field {fid} has no options")));
    }
    Ok(f)
}

fn add_option(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field_id", "option", "index", "expect"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let fid = get_str(op, "field_id")?;
    let mut f = select_field(p, &sid, fid)?;
    if !p.check_rev(op.get("expect"), f.def_rev, None, &sid, sel(field_sel(fid)), || None)? {
        return Ok((op.clone(), None));
    }
    let option: OptionDef = serde_json::from_value(op.get("option").cloned().unwrap_or(Value::Null))
        .map_err(|e| WsError::invalid_schema(format!("bad option: {e}")))?;
    check_id("option_id", &option.option_id)?;
    if f.def.has_option(&option.option_id) {
        return Err(WsError::sub(Code::InvalidOperation, "ID_CONFLICT", format!("option_id {} already exists", option.option_id)));
    }
    let opts = f.def.options.as_mut().unwrap();
    let index = op.get("index").and_then(Value::as_u64).map_or(opts.len(), |i| (i as usize).min(opts.len()));
    let oid = option.option_id.clone();
    opts.insert(index, option);
    f.def.validate()?;
    let seq = p.seq();
    f.def_rev = seq; // adding an option never invalidates existing values: type_rev stays
    p.ov.put_field(f);
    p.touch(&sid, sel(field_sel(fid)), "renamed");
    finish_source(p, src, false);
    let inv = json!({ "op": "table.delete_option", "source_id": sid, "field_id": fid, "option_id": oid,
                      "on_values": "reject_if_used", "expect": { "rev": seq } });
    Ok((op.clone(), Some(vec![inv])))
}

fn update_option(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field_id", "option_id", "label", "index", "color", "icon", "expect"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let fid = get_str(op, "field_id")?;
    let mut f = select_field(p, &sid, fid)?;
    if !p.check_rev(op.get("expect"), f.def_rev, None, &sid, sel(field_sel(fid)), || None)? {
        return Ok((op.clone(), None));
    }
    let oid = get_str(op, "option_id")?;
    let pos = f.def.option_index(oid).ok_or_else(|| WsError::not_found(format!("option {oid} not found")))?;
    let seq = p.seq();
    let opts = f.def.options.as_mut().unwrap();
    let mut inv = json!({ "op": "table.update_option", "source_id": sid, "field_id": fid, "option_id": oid, "expect": { "rev": seq } });
    if let Some(l) = op.get("label") {
        let l = l.as_str().filter(|s| !s.is_empty()).ok_or_else(|| WsError::invalid_op("label must be a non-empty string"))?;
        inv["label"] = json!(opts[pos].label);
        opts[pos].label = l.to_string();
    }
    // how the option looks (基础控件 TODO B22): `null` takes it away
    if let Some(c) = op.get("color") {
        let color = match c {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            _ => return Err(WsError::invalid_op("color must be a string or null")),
        };
        value::check_option_color(color.as_deref()).map_err(WsError::invalid_schema)?;
        inv["color"] = json!(opts[pos].color);
        opts[pos].color = color;
    }
    if let Some(i) = op.get("icon") {
        let icon = (!i.is_null()).then(|| i.clone());
        value::check_option_icon(icon.as_ref()).map_err(WsError::invalid_schema)?;
        inv["icon"] = opts[pos].icon.clone().unwrap_or(Value::Null);
        opts[pos].icon = icon;
    }
    if let Some(i) = op.get("index").and_then(Value::as_u64) {
        let o = opts.remove(pos);
        opts.insert((i as usize).min(opts.len()), o);
        inv["index"] = json!(pos);
    }
    f.def_rev = seq; // labels are display only: business values are untouched
    p.ov.put_field(f);
    p.touch(&sid, sel(field_sel(fid)), "renamed");
    finish_source(p, src, false);
    Ok((op.clone(), Some(vec![inv])))
}

fn delete_option(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field_id", "option_id", "on_values", "expect"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let fid = get_str(op, "field_id")?;
    let mut f = select_field(p, &sid, fid)?;
    if !p.check_rev(op.get("expect"), f.def_rev, None, &sid, sel(field_sel(fid)), || None)? {
        return Ok((op.clone(), None));
    }
    let oid = get_str(op, "option_id")?.to_string();
    let pos = f.def.option_index(&oid).ok_or_else(|| WsError::not_found(format!("option {oid} not found")))?;
    let replace = match op.get("on_values") {
        None => None,
        Some(Value::String(s)) if s == "reject_if_used" => None,
        Some(Value::String(s)) if s == "unset" => Some(None),
        Some(Value::Object(o)) if o.len() == 1 && o.get("replace_with").is_some_and(Value::is_string) => {
            let r = o["replace_with"].as_str().unwrap().to_string();
            if r == oid || !f.def.has_option(&r) {
                return Err(WsError::invalid_op("replace_with must name another existing option"));
            }
            Some(Some(r))
        }
        _ => return Err(WsError::invalid_op("on_values must be reject_if_used, unset or { replace_with }")),
    };
    let multi = f.def.ty == FieldType::MultiSelect;
    let uses = |v: &Value| -> bool {
        if multi {
            v.as_array().is_some_and(|a| a.iter().any(|x| x.as_str() == Some(oid.as_str())))
        } else {
            v.as_str() == Some(oid.as_str())
        }
    };
    let mut users = Vec::new();
    p.ov.scan_records(&sid, &mut |r| {
        if r.alive() && r.values.get(fid).is_some_and(&uses) {
            users.push(r.clone());
        }
        Ok(true)
    })?;
    // the field's default is a use too: `reject_if_used` keeps it, `unset` / `replace_with` change it like the values
    let default_uses = f.def.default.as_ref().is_some_and(&uses);
    let Some(replace) = replace.or(if users.is_empty() && !default_uses { Some(None) } else { None }) else {
        let detail = if users.is_empty() { format!("option {oid} is the field's default") } else { format!("option {oid} is used by {} records", users.len()) };
        return Err(WsError::invalid_op(detail).with_data(json!({ "used_by": users.len(), "default": default_uses })));
    };
    if replace.is_none() && f.def.required && !multi && !users.is_empty() {
        return Err(WsError::invalid_op("cannot unset values of a required field"));
    }
    let seq = p.seq();
    let removed = f.def.options.as_mut().unwrap().remove(pos);
    let old_default = f.def.default.clone();
    if default_uses {
        f.def.default = match (&replace, old_default.as_ref().and_then(Value::as_array)) {
            (_, Some(ids)) => {
                let mut set: BTreeSet<String> = ids.iter().filter_map(Value::as_str).filter(|s| *s != oid).map(str::to_string).collect();
                set.extend(replace.clone());
                (!set.is_empty()).then(|| json!(set))
            }
            (Some(rep), None) => Some(json!(rep)),
            (None, None) => None,
        };
    }
    let mut restore = Vec::new();
    for mut r in users {
        let old = r.values[fid].clone();
        restore.push(json!({ "record_id": r.record_id, "field_id": fid, "value": old,
                             "restore_meta": r.meta.get(fid).cloned(), "expect": { "rev": seq } }));
        if multi {
            let mut set: BTreeSet<String> = old.as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_string).collect();
            set.remove(&oid);
            if let Some(rep) = &replace {
                set.insert(rep.clone());
            }
            r.values.insert(fid.to_string(), json!(set));
        } else {
            match &replace {
                Some(rep) => {
                    r.values.insert(fid.to_string(), json!(rep));
                }
                None => {
                    r.values.remove(fid);
                    r.meta.remove(fid);
                }
            }
        }
        r.revs.insert(fid.to_string(), seq);
        r.rev = seq;
        p.touch(&sid, sel(cell_sel(&r.record_id, fid)), "value");
        p.ov.put_record(r);
    }
    f.def_rev = seq;
    f.type_rev = seq; // removing an option changes which values are legal
    if !restore.is_empty() {
        f.values_rev = seq;
    }
    p.ov.put_field(f);
    p.touch(&sid, sel(field_sel(fid)), "schema");
    finish_source(p, src, false);
    let mut inverse = vec![json!({ "op": "table.add_option", "source_id": sid, "field_id": fid,
                                   "option": { "option_id": removed.option_id, "label": removed.label }, "index": pos,
                                   "expect": { "rev": seq } })];
    if default_uses {
        inverse.push(json!({ "op": "table.update_field", "source_id": sid, "field_id": fid, "changes": { "default": old_default }, "expect": { "rev": seq } }));
    }
    if !restore.is_empty() {
        inverse.push(json!({ "op": "table.set_values", "source_id": sid, "values": restore }));
    }
    Ok((op.clone(), Some(inverse)))
}

fn migrate_field(p: &mut Planner, op: &Value) -> OpResult {
    only_keys(op, &["source_id", "field_id", "expect", "to", "on_failure"])?;
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let fid = get_str(op, "field_id")?;
    let mut f = live_field(p, &sid, fid)?;
    if !p.check_rev(op.get("expect"), f.def_rev, None, &sid, sel(field_sel(fid)), || Some(f.def.to_value()))? {
        return Ok((op.clone(), None));
    }
    let to = op.get("to").and_then(Value::as_object).ok_or_else(|| WsError::invalid_op("to required"))?;
    let unset_failures = match op.get("on_failure").and_then(Value::as_str).unwrap_or("reject") {
        "reject" => false,
        "unset" => true,
        _ => return Err(WsError::invalid_op("on_failure must be reject or unset")),
    };
    let from = f.def.clone();
    let mut to_json = from.to_value();
    {
        let o = to_json.as_object_mut().unwrap();
        // the default is converted below, like the records' values
        for k in ["scale", "options", "target_types", "ref_purpose", "ref_table", "multiple", "currency", "default"] {
            o.remove(k);
        }
        for (k, v) in to {
            if !matches!(k.as_str(), "type" | "scale" | "currency") {
                return Err(WsError::invalid_op(format!("migration target property {k} is not supported")));
            }
            o.insert(k.clone(), v.clone());
        }
        // currency → currency (another scale) keeps the default currency unless a new one is given
        if o.get("type").and_then(Value::as_str) == Some("currency") && !o.contains_key("currency") {
            if let Some(c) = &from.currency {
                o.insert("currency".into(), json!(c));
            }
        }
    }
    let mut target = FieldDef::from_value(&to_json)?;
    if p.env.schema_checks {
        crate::standard::check_field_change(p, &src, fid, Some(target.ty))?;
        crate::tree::check_field_change(&src, fid)?;
    }
    if !value::migration_supported(from.ty, target.ty) {
        return Err(WsError::sub(Code::InvalidOperation, "MIGRATION_UNSUPPORTED",
            format!("{} → {} is not supported", from.ty.as_str(), target.ty.as_str())));
    }
    if unset_failures && target.required {
        return Err(WsError::invalid_op("on_failure: unset is not allowed on a required field"));
    }
    if src.payload.get("title_field_id").and_then(Value::as_str) == Some(fid) && target.ty != FieldType::Text {
        return Err(WsError::invalid_op("the title field must stay a text field"));
    }
    let seq = p.seq();
    let (mut total, mut unset, mut failing, mut sample) = (0usize, 0usize, 0usize, Vec::new());
    let mut rewritten: Vec<(RecordRow, Option<Value>)> = Vec::new();
    p.ov.scan_records(&sid, &mut |r| {
        if !r.alive() {
            return Ok(true);
        }
        total += 1;
        match r.values.get(fid) {
            None => unset += 1,
            Some(v) => match value::migrate_value(&from, &target, v) {
                Ok(n) => rewritten.push((r.clone(), Some(n))),
                Err(_) => {
                    failing += 1;
                    if sample.len() < 100 {
                        sample.push(json!({ "record_id": r.record_id, "value": v }));
                    }
                    rewritten.push((r.clone(), None));
                }
            },
        }
        Ok(true)
    })?;
    if total > p.env.limits.max_migrate_rows {
        return Err(WsError::limit(format!("migration of more than {} rows is not supported", p.env.limits.max_migrate_rows)));
    }
    // the default converts as a value does (UI 框架 PRD §7.3): one that does not fails the migration, or is removed
    // with `on_failure: unset`
    let new_default = from.default.as_ref().map(|d| value::migrate_value(&from, &target, d).and_then(|n| target.default_value(&n).map_err(|e| e.detail)));
    let mut report = json!({ "total": total, "convertible": total - unset - failing,
                             "failing": { "count": failing, "sample": sample }, "unset": unset });
    if let (Some(d), Some(n)) = (&from.default, &new_default) {
        report["default"] = json!({ "value": d, "converted": n.as_ref().ok(), "convertible": n.is_ok() });
    }
    p.reports.push(json!({ "op_index": p.op_index, "kind": "migration", "field_id": fid, "report": report }));
    if failing > 0 && !unset_failures {
        return Err(WsError::invalid_op(format!("{failing} values cannot be converted")).with_data(json!({ "report": report })));
    }
    if let Some(Err(why)) = &new_default {
        if !unset_failures {
            return Err(WsError::invalid_op(format!("the default cannot be converted: {why}")).with_data(json!({ "report": report })));
        }
    }
    target.default = new_default.and_then(Result::ok);
    let mut cells = Vec::new();
    for (mut r, new) in rewritten {
        let old = r.values.get(fid).cloned();
        cells.push(json!({ "record_id": r.record_id, "value": old, "meta": r.meta.get(fid).cloned() }));
        match new {
            Some(n) => {
                r.values.insert(fid.to_string(), n);
            }
            None => {
                r.values.remove(fid);
                r.meta.remove(fid);
            }
        }
        r.revs.insert(fid.to_string(), seq);
        r.rev = seq;
        p.ov.put_record(r);
    }
    f.def = target.clone();
    f.def_rev = seq;
    f.type_rev = seq;
    f.values_rev = seq;
    p.ov.put_field(f);
    check_unique(p, &sid, &target)?;
    p.touch(&sid, sel(field_sel(fid)), "schema");
    finish_source(p, src, false);
    let inv = json!({ "op": "table.restore_migration", "source_id": sid, "field_id": fid, "expect": { "rev": seq },
                      "def": from.to_value(), "cells": cells,
                      "redo": { "to": op["to"], "on_failure": op.get("on_failure").cloned().unwrap_or(json!("reject")) } });
    let inverse = if inv.to_string().len() > p.env.limits.max_inverse_bytes {
        p.warnings.push(json!({ "op_index": p.op_index, "code": "NOT_COMPENSABLE", "detail": "migration undo data exceeds the limit" }));
        None
    } else {
        Some(vec![inv])
    };
    Ok((op.clone(), inverse))
}

/// Internal: undo of `migrate_field`. Every rewritten cell must be untouched since.
fn restore_migration(p: &mut Planner, op: &Value) -> OpResult {
    let src = source(p, op, true)?;
    let sid = src.entity_id.clone();
    p.require(&sid, Cap::Structure)?;
    let fid = get_str(op, "field_id")?;
    let mut f = live_field(p, &sid, fid)?;
    if !p.check_rev(op.get("expect"), f.def_rev, None, &sid, sel(field_sel(fid)), || None)? {
        return Ok((op.clone(), None));
    }
    let migrated_at = op["expect"]["rev"].as_u64().unwrap_or(0);
    let def = FieldDef::from_value(&op["def"])?;
    let seq = p.seq();
    let mut ok = true;
    for (i, c) in get_array(op, "cells")?.iter().enumerate() {
        let rid = get_str(c, "record_id")?;
        let Some(mut r) = p.ov.record(&sid, rid)?.filter(|r| r.alive()) else {
            p.conflict(Code::TargetDeleted, Some(i), &sid, sel(record_sel(rid)), json!(migrated_at), Value::Null, None);
            ok = false;
            continue;
        };
        if r.value_rev(fid) != migrated_at {
            let cur = r.values.get(fid).cloned();
            p.conflict(Code::RevisionConflict, Some(i), &sid, sel(cell_sel(rid, fid)), json!(migrated_at), json!(r.value_rev(fid)), cur);
            ok = false;
            continue;
        }
        match c.get("value").filter(|v| !v.is_null() || def.nullable) {
            Some(v) => {
                r.values.insert(fid.to_string(), v.clone());
            }
            None => {
                r.values.remove(fid);
            }
        }
        match c.get("meta").filter(|m| !m.is_null()) {
            Some(m) => {
                r.meta.insert(fid.to_string(), m.clone());
            }
            None => {
                r.meta.remove(fid);
            }
        }
        r.revs.insert(fid.to_string(), seq);
        r.rev = seq;
        p.ov.put_record(r);
    }
    if !ok {
        return Ok((op.clone(), None));
    }
    f.def = def;
    f.def_rev = seq;
    f.type_rev = seq;
    f.values_rev = seq;
    p.ov.put_field(f);
    p.touch(&sid, sel(field_sel(fid)), "schema");
    finish_source(p, src, false);
    let inv = json!({ "op": "table.migrate_field", "source_id": sid, "field_id": fid, "expect": { "rev": seq },
                      "to": op["redo"]["to"], "on_failure": op["redo"]["on_failure"] });
    Ok((op.clone(), Some(vec![inv])))
}
