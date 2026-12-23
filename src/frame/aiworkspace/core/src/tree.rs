//! Tree tables (树形表格 TODO H1–H3): a table declares one of its fields — a record reference into the table itself
//! (`ref_purpose: "record"`, `ref_table`: the table) — as the parent of each record, `payload.tree: { parent_field,
//! order_field? }`. The tree is data: every view, control and Agent sees the same one; what is folded is each reader's
//! own state.
//!
//! Admission (schema class, [`check_records`]) keeps a Commit from leaving a cycle or more than [`MAX_LEVELS`] levels.
//! Replay and import do not judge, so every reader also follows the read rules ([`arrange`]):
//!
//! - a record whose parent field is empty, names a deleted record or another table is a root;
//! - of the records of a cycle, the one with the smallest `record_id` is a root (the cycle is cut there);
//! - the record that would be on level 33 is a root (and so every 32 levels below it);
//! - siblings are ordered by the view's sorts, then the declared `order_field`, then the view's manual order
//!   (`row_order`), then creation.
//!
//! The service's SQL (`sqlview`), this evaluator and the websdk's `treeOf` give the same order; they share
//! `fixtures/vectors/tree.json` (the websdk's copy: `tests/fixtures/aiws-tree-vectors.json`).

use crate::error::{Code, WsError, WsResult};
use crate::id::is_valid_id;
use crate::model::{EntityRow, FieldRow, ReadCtx, RecordRow, TYPE_TABLE};
use crate::plan::Planner;
use crate::value::{FieldDef, FieldType, ReferencePurpose};
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// The payload key of the declaration.
pub const TREE_KEY: &str = "tree";
/// The most levels a tree has (a root is level 1).
pub const MAX_LEVELS: usize = 32;

/// `payload.tree`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeDecl {
    pub parent_field: String,
    pub order_field: Option<String>,
}

impl TreeDecl {
    /// From a declaration of the right shape (`None` otherwise: such a table is read flat).
    pub fn from_value(v: &Value) -> Option<TreeDecl> {
        let parent_field = v.get("parent_field")?.as_str().filter(|s| is_valid_id(s))?.to_string();
        let order_field = match v.get("order_field") {
            None | Some(Value::Null) => None,
            Some(o) => Some(o.as_str().filter(|s| is_valid_id(s))?.to_string()),
        };
        Some(TreeDecl { parent_field, order_field })
    }

    pub fn to_value(&self) -> Value {
        let mut v = json!({ "parent_field": self.parent_field });
        if let Some(o) = &self.order_field {
            v["order_field"] = json!(o);
        }
        v
    }
}

/// The declaration of a table, if it has one.
pub fn decl_of(table: &EntityRow) -> Option<TreeDecl> {
    if table.type_id != TYPE_TABLE {
        return None;
    }
    table.payload.get(TREE_KEY).and_then(TreeDecl::from_value)
}

/// Validator class: primitive. The shape of `payload.tree`, normalized.
pub fn normalize_decl(v: &Value) -> WsResult<Value> {
    let bad = |m: &str| WsError::invalid_schema(format!("tree: {m}"));
    let o = v.as_object().ok_or_else(|| bad("must be { parent_field, order_field? }"))?;
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "parent_field" | "order_field")) {
        return Err(bad(&format!("unknown key {k}")));
    }
    let decl = TreeDecl::from_value(v).ok_or_else(|| bad("parent_field (and order_field, when given) must be field ids"))?;
    if decl.order_field.as_deref() == Some(decl.parent_field.as_str()) {
        return Err(bad("order_field is another field than parent_field"));
    }
    Ok(decl.to_value())
}

/// Is `def` a record reference into the table `table_id` itself (what a parent field is)?
pub fn is_parent_field(def: &FieldDef, table_id: &str) -> bool {
    def.ty == FieldType::ObjectRef && def.ref_purpose == Some(ReferencePurpose::Record) && def.ref_table.as_deref() == Some(table_id)
}

/// Validator class: schema. A declaration names live fields of the table: a record reference into the table itself,
/// and (optionally) a text field holding order keys.
pub fn check_decl(table: &EntityRow, fields: &[FieldRow]) -> WsResult<()> {
    let Some(v) = table.payload.get(TREE_KEY) else { return Ok(()) };
    let bad = |m: String| WsError::invalid_schema(format!("tree: {m}"));
    let decl = TreeDecl::from_value(v).ok_or_else(|| bad("must be { parent_field, order_field? }".into()))?;
    let live = |id: &str| fields.iter().find(|f| f.field_id == id && f.alive());
    match live(&decl.parent_field) {
        Some(f) if is_parent_field(&f.def, &table.entity_id) => {}
        Some(_) => return Err(bad(format!("parent_field {} must be a record reference into this table (object_ref, ref_purpose record, ref_table {})", decl.parent_field, table.entity_id))),
        None => return Err(bad(format!("parent_field {} is not a field of the table", decl.parent_field))),
    }
    if let Some(o) = &decl.order_field {
        match live(o) {
            Some(f) if f.def.ty == FieldType::Text => {}
            Some(_) => return Err(bad(format!("order_field {o} must be a text field (it holds order keys)"))),
            None => return Err(bad(format!("order_field {o} is not a field of the table"))),
        }
    }
    Ok(())
}

/// Validator class: schema. While the table declares a tree, its parent and order fields stay as they are: the
/// declaration goes first.
pub fn check_field_change(table: &EntityRow, field_id: &str) -> WsResult<()> {
    match decl_of(table) {
        Some(d) if d.parent_field == field_id || d.order_field.as_deref() == Some(field_id) => Err(WsError::sub(
            Code::InvalidSchema,
            "TREE_FIELD_IN_USE",
            format!("field {field_id} is the {} field of the table's tree; remove the tree declaration first", if d.parent_field == field_id { "parent" } else { "order" }),
        )
        .with_data(json!({ "entity_id": table.entity_id, "field_id": field_id }))),
        _ => Ok(()),
    }
}

/// The record a parent value names: a record reference into `table_id` (anything else names none).
pub fn parent_id<'a>(v: Option<&'a Value>, table_id: &str) -> Option<&'a str> {
    let v = v?;
    if crate::value::reference_entity_id(v) != Some(table_id) || v.get("workspace_id").is_some() {
        return None;
    }
    crate::value::reference_record_id(v)
}

/// One record as [`arrange`] places it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// Index into the input.
    pub index: usize,
    /// 0 for a root.
    pub depth: usize,
    /// It has children among the rows shown.
    pub has_children: bool,
    /// Shown only as the ancestor of a matching record.
    pub context: bool,
    /// The parent as the read rules have it (index into the input).
    pub parent: Option<usize>,
}

/// The read rules (H3) over all live records of a table. `ids[i]` is the record id of row `i`, `parents[i]` what its
/// parent field names (any id: one that is no row counts as none), `matched[i]` whether the view's filter keeps it, and
/// `before(a, b)` the order of two siblings. → the rows shown — every matching row and the ancestors of each — in tree
/// order.
pub fn arrange(ids: &[&str], parents: &[Option<&str>], matched: &[bool], before: &mut dyn FnMut(usize, usize) -> Ordering) -> Vec<Placed> {
    let n = ids.len();
    let index: BTreeMap<&str, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let mut parent: Vec<Option<usize>> = parents.iter().map(|p| p.and_then(|p| index.get(p).copied())).collect();
    // cycles: each row has one parent, so a walk up either ends at a root or enters one cycle; cut it at its smallest id
    let mut state = vec![0u8; n]; // 0 new, 1 on the current walk, 2 settled
    for start in 0..n {
        if state[start] != 0 {
            continue;
        }
        let mut walk = Vec::new();
        let mut cur = Some(start);
        while let Some(c) = cur.filter(|c| state[*c] == 0) {
            state[c] = 1;
            walk.push(c);
            cur = parent[c];
        }
        if let Some(c) = cur.filter(|c| state[*c] == 1) {
            let from = walk.iter().position(|x| *x == c).unwrap_or(0);
            if let Some(cut) = walk[from..].iter().copied().min_by(|a, b| ids[*a].cmp(ids[*b])) {
                parent[cut] = None;
            }
        }
        for w in walk {
            state[w] = 2;
        }
    }
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut roots = Vec::new();
    for i in 0..n {
        match parent[i] {
            Some(p) => children[p].push(i),
            None => roots.push(i),
        }
    }
    // levels: the row that would be on level 33 starts a tree of its own
    let mut depth = vec![0usize; n];
    let mut queue: Vec<usize> = roots.clone();
    let mut at = 0;
    while at < queue.len() {
        let i = queue[at];
        at += 1;
        for c in std::mem::take(&mut children[i]) {
            if depth[i] + 1 >= MAX_LEVELS {
                parent[c] = None;
                roots.push(c);
            } else {
                depth[c] = depth[i] + 1;
                children[i].push(c);
            }
            queue.push(c);
        }
    }
    // what is shown: matches and their ancestors
    let mut shown = matched.to_vec();
    for i in 0..n {
        if matched[i] {
            let mut up = parent[i];
            while let Some(p) = up.filter(|p| !shown[*p]) {
                shown[p] = true;
                up = parent[p];
            }
        }
    }
    roots.sort_by(|a, b| before(*a, *b));
    for c in children.iter_mut() {
        c.sort_by(|a, b| before(*a, *b));
    }
    let mut out = Vec::new();
    let mut stack: Vec<usize> = roots.into_iter().rev().collect();
    while let Some(i) = stack.pop() {
        if !shown[i] {
            continue;
        }
        out.push(Placed { index: i, depth: depth[i], has_children: children[i].iter().any(|c| shown[*c]), context: !matched[i], parent: parent[i] });
        stack.extend(children[i].iter().rev().copied());
    }
    out
}

/// The live records of a tree table in the table's own order (no view): siblings by the declared order field (records
/// without a key last), then in the order they were created. → each record with its level.
pub fn ordered_records(ctx: &dyn ReadCtx, table: &EntityRow, decl: &TreeDecl) -> WsResult<Vec<(RecordRow, usize)>> {
    let mut rows: Vec<RecordRow> = Vec::new();
    ctx.scan_records(&table.entity_id, &mut |r| {
        if r.alive() {
            rows.push(r.clone());
        }
        Ok(true)
    })?;
    let placed = {
        let ids: Vec<&str> = rows.iter().map(|r| r.record_id.as_str()).collect();
        let parents: Vec<Option<&str>> = rows.iter().map(|r| parent_id(r.values.get(&decl.parent_field), &table.entity_id)).collect();
        let orders: Vec<Option<&str>> = rows.iter().map(|r| decl.order_field.as_ref().and_then(|f| r.values.get(f)).and_then(Value::as_str)).collect();
        let matched = vec![true; rows.len()];
        arrange(&ids, &parents, &matched, &mut |a, b| {
            match (orders[a], orders[b]) {
                (Some(x), Some(y)) => x.cmp(y),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
            .then_with(|| rows[a].created_seq.cmp(&rows[b].created_seq))
            .then_with(|| ids[a].cmp(ids[b]))
        })
    };
    let mut slots: Vec<Option<RecordRow>> = rows.into_iter().map(Some).collect();
    Ok(placed.into_iter().filter_map(|p| slots[p.index].take().map(|r| (r, p.depth))).collect())
}

/// Note a record whose parent field an operation wrote (or that came back from deletion): [`check_records`] judges it
/// once the whole Commit is planned. `exists`: the value must name a live record (a write; a restored record keeps a
/// parent that is gone).
pub fn touch_record(p: &mut Planner, table_id: &str, record_id: &str, field_id: &str, exists: bool) {
    if p.env.schema_checks {
        let op = p.op_index;
        let e = p.record_refs.entry((table_id.to_string(), record_id.to_string(), field_id.to_string())).or_insert((op, false));
        *e = (op, e.1 || exists);
    }
}

fn tree_error(sub: &'static str, detail: String, table: &str, record: &str) -> WsError {
    WsError::sub(Code::InvalidOperation, sub, detail).with_data(json!({ "entity_id": table, "record_id": record }))
}

/// Validator class: schema. On the final values of every record reference the Commit wrote: the record it names is a
/// live record of the field's table; and where the field is the parent field of a tree, the record is not its own
/// ancestor (`TREE_CYCLE`) and no record under it is deeper than [`MAX_LEVELS`] levels (`TREE_TOO_DEEP`). One Commit
/// may move a subtree in several steps; only where it ends is judged. A failure names the last operation that touched
/// the record.
pub fn check_records(p: &Planner) -> Result<(), (WsError, usize)> {
    // per table: the live records' parents and children, read once
    let mut parents: BTreeMap<String, BTreeMap<String, Option<String>>> = BTreeMap::new();
    let mut children: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    for ((sid, rid, fid), &(op_index, exists)) in &p.record_refs {
        let at = |e: WsError| (e, op_index);
        let Some(src) = p.ov.entity(sid).map_err(at)?.filter(|e| e.alive()) else { continue };
        let Some(field) = p.ov.field(sid, fid).map_err(at)?.filter(|f| f.alive()) else { continue };
        let Some(rec) = p.ov.record(sid, rid).map_err(at)?.filter(|r| r.alive()) else { continue };
        let Some(target_table) = field.def.ref_table.as_deref().filter(|_| field.def.ref_purpose == Some(ReferencePurpose::Record)) else { continue };
        let value = rec.values.get(fid).filter(|v| !v.is_null());
        if let (Some(v), true) = (value, exists) {
            let target = crate::value::reference_record_id(v).unwrap_or("");
            if !p.ov.record(target_table, target).map_err(at)?.is_some_and(|r| r.alive()) {
                return Err(at(WsError::new(Code::ReferenceBroken, format!("record {rid}: field {fid} names record {target}, which is not a record of table {target_table}"))
                    .with_data(json!({ "entity_id": sid, "record_id": rid, "field_id": fid, "target": { "entity_id": target_table, "record_id": target } }))));
            }
        }
        let Some(decl) = decl_of(&src).filter(|d| d.parent_field == *fid) else { continue };
        if !parents.contains_key(sid) {
            let mut m = BTreeMap::new();
            p.ov.scan_records(sid, &mut |r| {
                if r.alive() {
                    m.insert(r.record_id.clone(), parent_id(r.values.get(&decl.parent_field), sid).map(str::to_string));
                }
                Ok(true)
            })
            .map_err(at)?;
            // a parent that is no live record is none (the read rules)
            let live: BTreeSet<String> = m.keys().cloned().collect();
            for v in m.values_mut() {
                if v.as_ref().is_some_and(|x| !live.contains(x)) {
                    *v = None;
                }
            }
            let mut under: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (id, parent) in &m {
                if let Some(parent) = parent {
                    under.entry(parent.clone()).or_default().push(id.clone());
                }
            }
            children.insert(sid.clone(), under);
            parents.insert(sid.clone(), m);
        }
        let map = &parents[sid];
        // up: the record is not its own ancestor
        let (mut above, mut cur, mut seen) = (0usize, map.get(rid).cloned().flatten(), BTreeSet::new());
        while let Some(c) = cur {
            if c == *rid {
                return Err(at(tree_error("TREE_CYCLE", format!("record {rid} would be its own ancestor"), sid, rid)));
            }
            if !seen.insert(c.clone()) {
                break; // a cycle that was there before and does not pass through this record: the read rules cut it
            }
            above += 1;
            cur = map.get(&c).cloned().flatten();
        }
        // down: the deepest record under it
        let children = &children[sid];
        let (mut below, mut level, mut seen) = (0usize, vec![rid.as_str()], BTreeSet::from([rid.as_str()]));
        loop {
            let next: Vec<&str> = level.iter().flat_map(|x| children.get(*x).into_iter().flatten().map(String::as_str)).filter(|c| seen.insert(c)).collect();
            if next.is_empty() {
                break;
            }
            below += 1;
            level = next;
        }
        if above + 1 + below > MAX_LEVELS {
            return Err(at(tree_error("TREE_TOO_DEEP", format!("record {rid} would be on level {} with {below} level(s) under it; a tree has at most {MAX_LEVELS} levels", above + 1), sid, rid)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(rows: &[(&str, Option<&str>)], matched: Option<&[&str]>) -> Vec<(String, usize, bool, bool)> {
        let ids: Vec<&str> = rows.iter().map(|r| r.0).collect();
        let parents: Vec<Option<&str>> = rows.iter().map(|r| r.1).collect();
        let m: Vec<bool> = ids.iter().map(|id| matched.is_none_or(|m| m.contains(id))).collect();
        arrange(&ids, &parents, &m, &mut |a, b| a.cmp(&b)).into_iter().map(|p| (ids[p.index].to_string(), p.depth, p.has_children, p.context)).collect()
    }

    #[test]
    fn order_and_context() {
        let rows = [("a", None), ("b", Some("a")), ("c", Some("b")), ("d", Some("a")), ("e", None), ("f", Some("gone"))];
        let all = run(&rows, None);
        assert_eq!(all.iter().map(|r| (r.0.as_str(), r.1)).collect::<Vec<_>>(), [("a", 0), ("b", 1), ("c", 2), ("d", 1), ("e", 0), ("f", 0)]);
        assert!(all[0].2 && all[1].2 && !all[2].2);
        let hit = run(&rows, Some(&["c"]));
        assert_eq!(hit, [("a".into(), 0, true, true), ("b".into(), 1, true, true), ("c".into(), 2, false, false)]);
    }

    #[test]
    fn cycles_and_depth() {
        // b → c → d → b, with e under d and a self-parent
        let rows = [("d", Some("c")), ("c", Some("b")), ("b", Some("d")), ("e", Some("d")), ("s", Some("s"))];
        let got = run(&rows, None);
        assert_eq!(got.iter().map(|r| (r.0.as_str(), r.1)).collect::<Vec<_>>(), [("b", 0), ("c", 1), ("d", 2), ("e", 3), ("s", 0)]);
        // a chain of 40: the 33rd starts over
        let names: Vec<String> = (0..40).map(|i| format!("n{i:02}")).collect();
        let rows: Vec<(&str, Option<&str>)> = names.iter().enumerate().map(|(i, n)| (n.as_str(), (i > 0).then(|| names[i - 1].as_str()))).collect();
        let got = run(&rows, None);
        assert_eq!(got.len(), 40);
        assert_eq!(got.iter().find(|r| r.0 == "n31").unwrap().1, 31);
        assert_eq!(got.iter().find(|r| r.0 == "n32").unwrap().1, 0);
        assert_eq!(got.iter().find(|r| r.0 == "n39").unwrap().1, 7);
        assert!(!got.iter().find(|r| r.0 == "n31").unwrap().2, "the cut row is no child");
    }
}
