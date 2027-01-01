//! Pictures in a rich text (`image` blocks): who may put them in, what holds them, when they go, and what an older
//! editor, an export and a copy make of them; the marks of the same format with them.

use aiworkspace_core::access::{Access, Cap, CapSet};
use aiworkspace_core::canonical::{chunk_id, file_object, named_object};
use aiworkspace_core::error::WsResult;
use aiworkspace_core::materialize::{materialize, rebuild_refs, ObjectSink};
use aiworkspace_core::model::*;
use aiworkspace_core::richtext::{self, BlockOp, Position};
use aiworkspace_core::testkit::MemWorkspace;
use base64::Engine;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

#[derive(Default)]
struct Sink(BTreeMap<String, String>);
impl ObjectSink for Sink {
    fn put_object(&mut self, kind: &str, canonical: &str) -> WsResult<String> {
        let id = named_object(kind, &serde_json::from_str(canonical).unwrap())?.0;
        self.0.insert(id.clone(), canonical.to_string());
        Ok(id)
    }
    fn put_file(&mut self, bytes: &[u8]) -> WsResult<String> {
        Ok(file_object(bytes.len() as u64, &chunk_id(bytes))?.0)
    }
}

fn para(id: &str, text: &str) -> Value {
    json!({ "type": "paragraph", "attrs": { "block_id": id }, "content": [{ "type": "text", "text": text }] })
}

fn image(id: &str, asset: &str) -> Value {
    json!({ "type": "image", "attrs": { "block_id": id, "ref": { "entity_id": asset }, "width": 60, "alt": "桥", "caption": "清晨的桥" } })
}

fn upload(ws: &mut MemWorkspace, name: &str, mime: &str) -> Value {
    let (object, _) = file_object(name.len() as u64, &chunk_id(name.as_bytes())).unwrap();
    ws.store.assets.insert(object.clone(), AssetInfo { object_id: object.clone(), media_type: mime.into(), size: name.len() as u64 });
    json!({ "op": "entity.create", "entity_id": name, "type_id": TYPE_ASSET, "parent_id": "content", "order_key": format!("m{}", name.len()),
            "payload": { "object_id": object, "file_name": format!("{name}.png") } })
}

/// Two paragraphs on a canvas, shown by one Block that owns the text.
fn world() -> MemWorkspace {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "content", "type_id": TYPE_CONTAINER, "parent_id": CANVAS_CONTENT_ID, "order_key": "a",
          "payload": { "kind": "folder", "system": "surface_content", "surface_id": "page", "title": "页" } },
        { "op": "entity.create", "entity_id": "page", "type_id": TYPE_CONTAINER, "parent_id": "surfaces", "order_key": "a",
          "payload": { "kind": "surface", "layout": { "mode": "flow" }, "title": "页", "content_folder_id": "content" } }
    ]));
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "doc", "type_id": TYPE_RICHTEXT, "parent_id": "content", "order_key": "a",
          "payload": { "content": { "type": "doc", "content": [para("a", "甲"), para("b", "乙")] } } },
        { "op": "entity.create", "entity_id": "cell", "type_id": TYPE_CELL, "parent_id": "page", "order_key": "a",
          "payload": { "view": { "type": "richtext" }, "source_ref": { "entity_id": "doc" } } }
    ]));
    ws
}

/// What an editor sends: its change as an update.
fn typed(ws: &MemWorkspace, ops: &[BlockOp]) -> Value {
    let st = &ws.store.richtexts["doc"];
    let editor = richtext::fork(&st.doc);
    editor.set_peer_id(77).unwrap();
    let before = editor.oplog_vv();
    richtext::apply_block_ops(&editor, ops).unwrap();
    json!({ "op": "richtext.apply_update", "entity_id": "doc", "lineage_id": st.meta.lineage_id, "update": B64.encode(richtext::export_updates(&editor, &before).unwrap()) })
}

fn insert(ws: &MemWorkspace, node: Value) -> Value {
    typed(ws, &[BlockOp::Insert { position: Position::After("a".into()), blocks: vec![richtext::canonicalize(&node).unwrap()] }])
}

fn ids(ws: &MemWorkspace) -> Vec<String> {
    ws.store.richtexts["doc"].meta.ast["content"].as_array().unwrap().iter().map(|n| richtext::block_id_of(n).unwrap().to_string()).collect()
}

fn code(e: &Value) -> &str {
    e["errors"][0]["code"].as_str().unwrap_or("")
}

fn kinds(ws: &MemWorkspace, target: &str) -> Vec<(String, String)> {
    ws.store.refs.iter().filter(|r| r.dst_entity_id == target).map(|r| (r.src_entity_id.clone(), r.kind.clone())).collect()
}

fn delete(ws: &MemWorkspace, id: &str) -> Value {
    json!([{ "op": "entity.delete", "entity_id": id, "expect": { "rev": ws.store.entities[id].life_rev } }])
}

#[test]
fn a_picture_comes_with_its_text_and_goes_with_it() {
    let mut ws = world();
    let ops = json!([upload(&mut ws, "pic", "image/png"), insert(&ws, image("i", "pic"))]);
    ws.ok(ops);
    assert_eq!(ids(&ws), ["a", "i", "b"]);
    assert_eq!(kinds(&ws, "pic"), [("doc".to_string(), "owns".to_string()), ("doc".to_string(), "embed".to_string())]);
    assert_eq!(rebuild_refs(&ws.store, &["doc".into(), "cell".into()]).unwrap(), ws.store.refs.iter().filter(|r| r.src_entity_id == "doc" || r.src_entity_id == "cell").cloned().collect());

    // the picture is held while a text shows it
    assert_eq!(code(&ws.fail(delete(&ws, "pic"))), "REFERENCE_BROKEN");
    // taken out of the text it stays for an undo, and is free to delete
    let out = typed(&ws, &[BlockOp::Delete { block_ids: vec!["i".into()] }]);
    ws.ok(json!([out]));
    assert!(ws.store.entities["pic"].alive());
    let back = insert(&ws, image("i", "pic"));
    ws.ok(json!([back]));

    // another text that shows it keeps it; the last one takes it along
    ws.ok(json!([
        { "op": "entity.create", "entity_id": "doc2", "type_id": TYPE_RICHTEXT, "parent_id": "content", "order_key": "b", "payload": { "content": { "type": "doc", "content": [image("x", "pic")] } } },
        { "op": "entity.create", "entity_id": "cell2", "type_id": TYPE_CELL, "parent_id": "page", "order_key": "b",
          "payload": { "view": { "type": "richtext" }, "source_ref": { "entity_id": "doc2" } } }
    ]));
    ws.ok(delete(&ws, "cell"));
    assert!(!ws.store.entities["doc"].alive() && ws.store.entities["pic"].alive());
    let gone = ws.ok(delete(&ws, "cell2"));
    assert!(!ws.store.entities["doc2"].alive() && !ws.store.entities["pic"].alive());
    ws.undo(gone).unwrap_or_else(|f| panic!("{}", f.to_json()));
    assert!(ws.store.entities["doc2"].alive() && ws.store.entities["pic"].alive());
}

#[test]
fn a_text_no_longer_shown_takes_the_pictures_taken_out_of_it() {
    let mut ws = world();
    let ops = json!([upload(&mut ws, "pic", "image/png"), insert(&ws, image("i", "pic"))]);
    ws.ok(ops);
    let out = typed(&ws, &[BlockOp::Delete { block_ids: vec!["i".into()] }]);
    ws.ok(json!([out]));
    ws.ok(delete(&ws, "cell"));
    assert!(!ws.store.entities["pic"].alive());
}

#[test]
fn a_picture_block_and_a_text_share_one_picture() {
    let mut ws = world();
    let ops = json!([upload(&mut ws, "pic", "image/png"),
        { "op": "entity.create", "entity_id": "photo", "type_id": TYPE_CELL, "parent_id": "page", "order_key": "b",
          "payload": { "view": { "type": "asset" }, "source_ref": { "entity_id": "pic" } } }]);
    ws.ok(ops);
    let op = insert(&ws, image("i", "pic"));
    ws.ok(json!([op]));
    ws.ok(delete(&ws, "photo"));
    assert!(ws.store.entities["pic"].alive(), "the text still shows it");
    ws.ok(delete(&ws, "cell"));
    assert!(!ws.store.entities["pic"].alive());
}

#[test]
fn only_a_readable_picture_of_this_workspace_goes_in() {
    let mut ws = world();
    let note = upload(&mut ws, "note", "text/plain");
    ws.ok(json!([note]));
    for node in [image("i", "note"), image("i", "doc"),
        json!({ "type": "image", "attrs": { "block_id": "i", "ref": { "workspace_id": "elsewhere", "entity_id": "pic" } } })] {
        let op = insert(&ws, node);
        assert_eq!(code(&ws.fail(json!([op]))), "INVALID_SCHEMA");
    }
    let op = insert(&ws, image("i", "nowhere"));
    assert_eq!(code(&ws.fail(json!([op]))), "REFERENCE_BROKEN");
    for attrs in [json!({ "width": 4 }), json!({ "width": 101 }), json!({ "height": 10 })] {
        let mut node = image("i", "note");
        node["attrs"].as_object_mut().unwrap().extend(attrs.as_object().unwrap().clone());
        assert!(richtext::canonicalize(&node).is_err());
    }

    let picture = upload(&mut ws, "pic", "image/png");
    ws.ok(json!([picture]));
    // a picture bob cannot see is a picture that is not there; what bob types without it goes in
    let read = CapSet(Cap::Read as u16);
    let edit = CapSet(Cap::Read as u16 | Cap::Update as u16);
    let bob = |grants: Vec<(String, CapSet)>| Access::granted("bob", CapSet::NONE, grants);
    let blind = bob(vec![("doc".into(), edit)]);
    let hidden = MemWorkspace::request(json!([insert(&ws, image("i", "pic"))]));
    assert_eq!(code(&ws.commit_with(&blind, &ws.env("bob", "human", None, false), &hidden).unwrap_err().to_json()), "REFERENCE_BROKEN");
    let words = MemWorkspace::request(json!([insert(&ws, para("w", "只有字"))]));
    ws.commit_with(&blind, &ws.env("bob", "human", None, false), &words).unwrap_or_else(|f| panic!("{}", f.to_json()));

    // editing the text does not let bob put a new file in its folder; one bob may read is fine
    let seeing = bob(vec![("doc".into(), edit), ("pic".into(), read)]);
    let own = upload(&mut ws, "bobs", "image/png");
    let new = MemWorkspace::request(json!([own, insert(&ws, image("j", "bobs"))]));
    assert_eq!(code(&ws.commit_with(&seeing, &ws.env("bob", "human", None, false), &new).unwrap_err().to_json()), "PERMISSION_DENIED");
    assert_eq!(ids(&ws), ["a", "w", "b"]);
    let known = MemWorkspace::request(json!([insert(&ws, image("i", "pic"))]));
    ws.commit_with(&seeing, &ws.env("bob", "human", None, false), &known).unwrap_or_else(|f| panic!("{}", f.to_json()));
    assert_eq!(ids(&ws), ["a", "i", "w", "b"]);
}

#[test]
fn an_older_editor_cannot_write_back_a_text_with_pictures() {
    let mut ws = world();
    let old = |ops: Value| {
        let mut req = MemWorkspace::request(ops);
        req.protocol_version = "1.4".into();
        req
    };
    let alice = Access::full("alice");
    let words = old(json!([insert(&ws, para("w", "旧端写的字"))]));
    ws.commit_with(&alice, &ws.env("alice", "human", None, false), &words).unwrap_or_else(|f| panic!("{}", f.to_json()));
    let ops = json!([upload(&mut ws, "pic", "image/png"), insert(&ws, image("i", "pic"))]);
    ws.ok(ops);
    let dropped = old(json!([typed(&ws, &[BlockOp::Delete { block_ids: vec!["i".into()] }])]));
    let refused = ws.commit_with(&alice, &ws.env("alice", "human", None, false), &dropped).unwrap_err().to_json();
    assert_eq!(code(&refused), "UNSUPPORTED_VERSION", "{refused}");
    assert_eq!(ids(&ws), ["a", "i", "w", "b"]);
    // an operation on one named block leaves the picture alone
    let hash = ws.store.richtexts["doc"].meta.block_index["a"].hash.clone();
    let named = old(json!([{ "op": "richtext.replace_block", "entity_id": "doc", "block_id": "a", "expect": { "hash": hash }, "node": para("a", "Agent 改的字") }]));
    ws.commit_with(&alice, &ws.env("alice", "human", None, false), &named).unwrap_or_else(|f| panic!("{}", f.to_json()));
    assert_eq!(ids(&ws), ["a", "i", "w", "b"]);
}

#[test]
fn the_format_says_a_text_has_pictures_and_an_export_leaves_no_dangling_one() {
    let mut ws = world();
    let of = |ws: &MemWorkspace, hidden: &str| {
        let mut sink = Sink::default();
        let m = materialize(&ws.store, &mut sink, &|e| Ok(e.entity_id != hidden), &mut |_, _| None).unwrap();
        let text: Value = serde_json::from_str(&sink.0[&m.objects["doc"]]).unwrap();
        (m.format_version, text["content"]["doc"]["content"].clone())
    };
    assert_eq!(of(&ws, "").0, BASE_FORMAT);
    let ops = json!([upload(&mut ws, "pic", "image/png"), insert(&ws, image("i", "pic"))]);
    ws.ok(ops);
    let (version, nodes) = of(&ws, "");
    assert_eq!((version, nodes[1]["type"].as_str()), (FORMAT_VERSION, Some("image")));
    let (version, nodes) = of(&ws, "pic");
    assert_eq!(version, BASE_FORMAT);
    assert_eq!(nodes[1], para("i", "清晨的桥"));
}

#[test]
fn words_underlined_or_coloured_are_of_the_same_format_as_pictures() {
    let mut ws = world();
    let format = |ws: &MemWorkspace| materialize(&ws.store, &mut Sink::default(), &|_| Ok(true), &mut |_, _| None).unwrap().format_version;
    assert_eq!(format(&ws), BASE_FORMAT);
    let marked = |id: &str, mark: Value| json!({ "type": "paragraph", "attrs": { "block_id": id }, "content": [{ "type": "text", "text": "有格式的字", "marks": [mark] }] });
    ws.ok(json!([insert(&ws, marked("u", json!({ "type": "underline" })))]));
    assert_eq!(format(&ws), FORMAT_VERSION);
    // an editor of an older minor does not know the marks: what it writes back would be without them
    let alice = Access::full("alice");
    let old = |ops: Value| {
        let mut req = MemWorkspace::request(ops);
        req.protocol_version = "1.4".into();
        req
    };
    let typing = old(json!([insert(&ws, para("w", "旧端写的字"))]));
    let refused = ws.commit_with(&alice, &ws.env("alice", "human", None, false), &typing).unwrap_err().to_json();
    assert_eq!(code(&refused), "UNSUPPORTED_VERSION", "{refused}");
    // nor does it bring them in
    ws.ok(json!([typed(&ws, &[BlockOp::Delete { block_ids: vec!["u".into()] }])]));
    assert_eq!(format(&ws), BASE_FORMAT);
    for mark in [json!({ "type": "text_color", "attrs": { "color": "red" } }), json!({ "type": "highlight", "attrs": { "color": "yellow" } })] {
        let coloured = old(json!([insert(&ws, marked("c", mark))]));
        let refused = ws.commit_with(&alice, &ws.env("alice", "human", None, false), &coloured).unwrap_err().to_json();
        assert_eq!(code(&refused), "UNSUPPORTED_VERSION", "{refused}");
    }
    assert_eq!(ids(&ws), ["a", "b"]);
}

#[test]
fn a_copied_block_has_its_own_text_and_the_same_picture() {
    let mut ws = world();
    let ops = json!([upload(&mut ws, "pic", "image/png"), insert(&ws, image("i", "pic"))]);
    ws.ok(ops);
    ws.ok(json!([{ "op": "tree.clone", "source_id": "cell", "parent_id": "page", "id_seed": "copy" }]));
    let (copy, _) = ws.store.richtexts.iter().find(|(id, _)| id.as_str() != "doc").expect("a text of its own");
    let copy = copy.clone();
    assert_eq!(kinds(&ws, "pic").into_iter().filter(|(_, k)| k == "embed").count(), 2);
    ws.ok(delete(&ws, "cell"));
    assert!(ws.store.entities["pic"].alive() && ws.store.entities[&copy].alive());
}
