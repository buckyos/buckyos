use super::*;
use crate::canonical::{canonical_json, named_object, sha256_hex};
use crate::standard::{footprint_column, FOOTPRINT_FIELDS, FOOTPRINT_SCHEMA};

fn bad(s: &str) -> WsError {
    WsError::invalid_schema(s)
}

fn key(object: &Value, kind: &str) -> WsResult<String> {
    Ok(sha256_hex(
        canonical_json(&json!([
            "cyfoot",
            object["actor"],
            object["visit_id"],
            kind
        ]))?
        .as_bytes(),
    ))
}

fn project(object: &Value, by: &str, attribution: &str) -> WsResult<JsonMap> {
    let (id, text) = named_object("cyfoot", object)?;
    if object["v"] != 1 || text.len() > 65536 {
        return Err(bad("unsupported footprint version or size"));
    }
    let place = &object["place"];
    let name = place["name"]
        .as_str()
        .or_else(|| place["address"].as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("place required"))?;
    let title = object["title"].as_str().unwrap_or(name);
    let ms = object["occurred_at_ms"]
        .as_i64()
        .filter(|ms| (0..=253402300799999).contains(ms))
        .ok_or_else(|| bad("invalid occurred_at_ms"))?;
    let mut values = json!({"footprint_id":id,"added_by":by,"attribution":attribution,
        "occurred_at":value::format_utc_ms(ms),"title":title,"place_name":name});
    for k in ["actor", "visit_id", "kind"] {
        values[k] = json!(get_str(object, k)?);
    }
    for k in ["tz", "note", "stamp", "attachments"] {
        if let Some(v) = object.get(k) {
            values[k] = v.clone();
        }
    }
    if let Some(list) = object.get("companions") {
        values["with_names"] = json!(list
            .as_array()
            .ok_or_else(|| bad("companions must be an array"))?
            .iter()
            .map(|c| get_str(c, "name"))
            .collect::<WsResult<Vec<_>>>()?
            .join("、")); // i18n-exempt: stored data, the separator is part of the schema (schemas/standard-tables.md)
    }
    Ok(values.as_object().cloned().unwrap_or_default())
}

pub fn postcard(rec: &RecordRow) -> Option<&str> {
    let stamp = rec.meta.get("stamp")?;
    if stamp.get("footprint_id")? != rec.values.get("footprint_id")? {
        return None;
    }
    stamp["postcard"].as_str()
}

/// Shared by the offline planner and the store before looking up any files.
pub fn postcard_file(op: &Value) -> WsResult<Option<&str>> {
    let Some(raw) = op.get("postcard") else {
        return Ok(None);
    };
    let file = raw.as_str().ok_or_else(|| bad("invalid postcard cyfile"))?;
    let object = &op["object"];
    if !file.starts_with("cyfile:")
        || file.len() != 71
        || !crate::canonical::is_obj_id(file)
        || !object["stamp"].is_string()
        || object["stamp"] == file
        || object["attachments"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == file))
    {
        return Err(bad("a postcard requires a stamp and a separate cyfile"));
    }
    Ok(Some(file))
}

pub fn footprint_refs(rec: &RecordRow) -> BTreeSet<RefEdge> {
    let mut ids = BTreeSet::new();
    for k in ["footprint_id", "stamp"] {
        ids.extend(rec.values.get(k).and_then(Value::as_str));
    }
    ids.extend(
        rec.values
            .get("attachments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    );
    let mut refs: BTreeSet<_> = ids
        .into_iter()
        .map(|id| {
            let mut edge = RefEdge::local(
                &rec.source_id,
                &format!("footprint/{}", rec.record_id),
                "asset",
                "",
            );
            edge.dst_object_id = id.to_string();
            edge
        })
        .collect();
    if let Some(file) = postcard(rec) {
        // The postcard is a local asset with stricter export rules, outside cyfoot.
        let mut edge = RefEdge::local(
            &rec.source_id,
            &format!("postcard/{}", rec.record_id),
            "asset",
            "",
        );
        edge.dst_object_id = file.to_string();
        refs.insert(edge);
    }
    refs
}

pub fn check_footprint(p: &Planner, r: &RecordRow) -> WsResult<()> {
    let obj = r
        .meta
        .get("footprint_id")
        .ok_or_else(|| bad("missing footprint object"))?;
    let kind = get_str(obj, "kind")?;
    let by = r
        .values
        .get("added_by")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("missing added_by"))?;
    let attr = r
        .values
        .get("attribution")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("missing attribution"))?;
    let projected = project(obj, by, attr)?;
    if r.record_id != key(obj, kind)?
        || FOOTPRINT_FIELDS
            .iter()
            .any(|(k, _)| projected.get(*k) != r.values.get(*k))
    {
        return Err(bad("invalid footprint projection"));
    }
    if attr == "unverified" {
        return Ok(());
    }
    for other in ["arrive", "leave", "checkin"] {
        if kind == other {
            continue;
        }
        let Some(peer) =
            p.ov.record(&r.source_id, &key(obj, other)?)?
                .filter(|v| v.alive())
        else {
            continue;
        };
        if peer.values.get("attribution") == Some(&json!("unverified")) {
            if kind == "leave" && other == "arrive" && postcard(r).is_some() {
                return Err(bad("cannot pair a postcard with an unverified arrival"));
            }
            continue;
        }
        if kind == "checkin" || other == "checkin" {
            return Err(bad("a checkin cannot be paired"));
        }
        let body = peer
            .meta
            .get("footprint_id")
            .ok_or_else(|| bad("missing paired footprint"))?;
        if canonical_json(&obj["place"])? != canonical_json(&body["place"])?
            || matches!((r.values.get("place"),peer.values.get("place")), (Some(a),Some(b)) if !a.is_null() && !b.is_null() && a!=b)
        {
            return Err(bad("visit places differ"));
        }
        // Quick check-ins can match only the exact same stop. Older visits
        // without a postcard retain their optional local links.
        if (postcard(r).is_some() || postcard(&peer).is_some())
            && ["place", "item"]
                .iter()
                .any(|k| r.values.get(*k) != peer.values.get(*k))
        {
            return Err(bad("postcard visit links differ"));
        }
        let (a, b) = if kind == "arrive" {
            (obj, body)
        } else {
            (body, obj)
        };
        if a["occurred_at_ms"].as_u64() > b["occurred_at_ms"].as_u64() {
            return Err(bad("departure before arrival"));
        }
    }
    Ok(())
}

pub(super) fn put(p: &mut Planner, op: &Value, import: bool) -> OpResult {
    let mut allowed = vec!["source_id", "object", "place", "item", "postcard"];
    if import {
        allowed.extend(["footprint_id", "jwt"]);
    } else {
        allowed.push("expect");
    }
    if p.env.import || p.env.replay {
        allowed.push("extra");
    }
    only_keys(op, &allowed)?;
    let src = source(p, op, true)?;
    if src.schema_id.as_deref() != Some(FOOTPRINT_SCHEMA) {
        return Err(bad("expected buckyos.footprint@1"));
    }
    let sid = &src.entity_id;
    p.require(sid, Cap::Read)?;
    if !p.can(sid, Cap::Update)? {
        p.require(sid, Cap::Append)?;
    }
    let object = &op["object"];
    let rid = key(object, get_str(object, "kind")?)?;
    let prev = p.ov.record(sid, &rid)?;
    let by = &p.env.principal;
    let attribution = if !import {
        "self"
    } else if let Some(jwt) = op.get("jwt") {
        let jwt = jwt
            .as_str()
            .filter(|s| s.len() <= 96 * 1024)
            .ok_or_else(|| bad("invalid footprint JWT"))?;
        if p.ov.base.verify_footprint_jwt(
            get_str(object, "actor")?,
            get_str(op, "footprint_id")?,
            jwt,
        )? {
            "signed"
        } else {
            "unverified"
        }
    } else {
        "unverified"
    };
    let projection = project(object, by, attribution)?;
    let id = &projection["footprint_id"];
    let card = postcard_file(op)?;
    if import && op["footprint_id"] != *id {
        return Err(bad("Footprint ObjId mismatch"));
    }
    let seq = p.seq();
    let mut record = if let Some(old) = &prev {
        if !old.alive() {
            return Err(WsError::deleted("footprint has been withdrawn"));
        }
        if old.values["added_by"] != *by || import || old.values["attribution"] != "self" {
            return Err(WsError::denied(
                "only the original author can correct a footprint",
            ));
        }
        if id == &old.values["footprint_id"] && card.is_some() && card != postcard(old) {
            return Err(bad("a footprint version's postcard is immutable"));
        }
        if op["expect"] == "absent"
            && id == &old.values["footprint_id"]
            && ["place", "item"].iter().all(|k| {
                op.get(*k)
                    .is_none_or(|v| &old.values.get(*k).cloned().unwrap_or(Value::Null) == v)
            })
        {
            return Ok((op.clone(), Some(vec![])));
        }
        if op["expect"] != old.values["footprint_id"] {
            p.conflict(
                Code::RevisionConflict,
                None,
                sid,
                sel(record_sel(&rid)),
                op["expect"].clone(),
                old.values["footprint_id"].clone(),
                None,
            );
            return Ok((op.clone(), None));
        }
        old.clone()
    } else {
        if !import && op["expect"] != "absent" {
            return Err(WsError::new(Code::RevisionConflict, "footprint not found"));
        }
        RecordRow {
            source_id: sid.clone(),
            record_id: rid.clone(),
            values: Map::new(),
            revs: BTreeMap::new(),
            meta: Map::new(),
            body_entity_id: None,
            created_seq: seq,
            rev: seq,
            deleted_seq: None,
        }
    };
    let mut changed = BTreeSet::new();
    let fields = p.ov.fields(sid)?;
    for k in ["place", "item"] {
        if op.get(k).is_some_and(|v| !v.is_null())
            && !fields.iter().any(|f| f.alive() && f.field_id == k)
        {
            return Err(bad("undeclared footprint link"));
        }
    }
    for f in fields.iter().filter(|f| f.alive()) {
        let k = f.field_id.as_str();
        let value = if footprint_column(k) {
            projection.get(k)
        } else if matches!(k, "place" | "item") {
            if op.get(k).is_none() {
                continue;
            }
            op.get(k).filter(|v| !v.is_null())
        } else if prev.is_none() {
            op["extra"].get(k).or(f.def.default.as_ref())
        } else {
            continue;
        };
        if value.is_none() && f.def.required {
            return Err(bad(&format!("missing field {k}")));
        }
        let old = record.values.remove(k);
        if f.def.ty == FieldType::ObjectRef {
            if let Some(v) = old.as_ref().filter(|v| v.is_object()) {
                p.ov.del_ref(value_ref_edge(sid, &rid, &f.def, v));
            }
        }
        if let Some(raw) = value {
            let v = norm_value(p, sid, &f.def, raw, false)?;
            if f.def.ty == FieldType::ObjectRef && v.is_object() {
                p.ov.add_ref(value_ref_edge(sid, &rid, &f.def, &v));
                note_record_ref(p, sid, &rid, &f.def, &v, true);
            }
            record.values.insert(k.into(), v);
        }
        if old.as_ref() != record.values.get(k) {
            record.revs.insert(k.into(), seq);
            changed.insert(k.to_string());
        }
    }
    if let Some(jwt) = op.get("jwt") {
        record.meta.insert("attribution".into(), json!({"jwt":jwt}));
    }
    // Updating local links alone preserves the image. A different cyfoot
    // must never inherit the old version's rendered time, stamp or message.
    if prev
        .as_ref()
        .is_none_or(|old| id != &old.values["footprint_id"])
    {
        if let Some(file) = card {
            record
                .meta
                .insert("stamp".into(), json!({"footprint_id":id,"postcard":file}));
        } else {
            record.meta.remove("stamp");
        }
        if card.is_some() || prev.as_ref().and_then(postcard).is_some() {
            record.revs.insert("stamp".into(), seq);
            changed.insert("stamp".into());
        }
    }
    record.meta.insert("footprint_id".into(), object.clone());
    record.rev = seq;
    let new_refs = footprint_refs(&record);
    for edge in &new_refs {
        let oid = &edge.dst_object_id;
        if oid == id.as_str().unwrap_or_default() {
            p.ov.assets.insert(
                oid.clone(),
                AssetInfo {
                    object_id: oid.clone(),
                    media_type: "application/vnd.cyfs.footprint+json".into(),
                    size: canonical_json(object)?.len() as u64,
                },
            );
        } else if let Some(info) = p.ov.asset(oid)? {
            p.ov.assets.insert(oid.clone(), info);
        } else if !p.env.import && !p.env.replay {
            return Err(WsError::new(
                Code::DependencyUnavailable,
                "footprint media unavailable",
            ));
        }
    }
    p.ov.set_refs(
        &prev.as_ref().map(footprint_refs).unwrap_or_default(),
        &new_refs,
    );
    p.ov.put_record(record);
    crate::standard::touch_record(p, &src, &rid);
    for f in fields
        .iter()
        .filter(|f| f.alive() && changed.contains(&f.field_id))
    {
        check_unique(p, sid, &f.def)?;
    }
    bump_fields(p, sid, &changed)?;
    p.touch(sid, sel(record_sel(&rid)), "value");
    let inv = if let Some(old) = &prev {
        let mut inv = json!({"op":"table.put_footprint","source_id":sid,"object":old.meta["footprint_id"],"expect":id,
            "place":old.values.get("place"),"item":old.values.get("item")});
        if let Some(file) = postcard(old) {
            inv["postcard"] = json!(file);
        }
        inv
    } else {
        json!({"op":"table.delete_records","source_id":sid,"records":[{"record_id":rid,"expect":{"rev":seq}}],"owned_bodies":"detach"})
    };
    finish_source(p, src, prev.is_none());
    Ok((op.clone(), Some(vec![inv])))
}
