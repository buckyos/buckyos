//! A text with a picture leaves the workspace: a package and a template carry both and stand on their own; who may not
//! read or take the picture gets the text with its caption, never the bytes (notepads/aiws-document-block-todo.md I8).

mod common;

use aiworkspace_store::print::PrintRequest;
use aiworkspace_store::workspace::Workspace;
use common::*;
use serde_json::{json, Value};

const PHOTO: &[u8] = b"\x89PNG\r\n\x1a\nthe-east-exit";

fn para(id: &str, text: &str) -> Value {
    json!({ "type": "paragraph", "attrs": { "block_id": id }, "content": [{ "type": "text", "text": text }] })
}

/// A flow page showing one text: a paragraph, a picture with a caption, a paragraph.
fn init(ws: &mut Workspace) -> String {
    let object = ws.stage_asset(&alice(), PHOTO).unwrap()["object_id"].as_str().unwrap().to_string();
    ok(ws, &alice(), json!([
        { "op": "entity.create", "entity_id": "content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "a",
          "payload": { "kind": "folder", "system": "surface_content", "surface_id": "page", "title": "攻略" } },
        { "op": "entity.create", "entity_id": "page", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a",
          "payload": { "kind": "surface", "layout": { "mode": "flow" }, "title": "攻略", "content_folder_id": "content" } },
        { "op": "entity.create", "entity_id": "pic", "type_id": "buckyos.asset-ref", "parent_id": "content", "order_key": "a", "payload": { "object_id": object, "file_name": "exit.png" } },
        { "op": "entity.create", "entity_id": "doc", "type_id": "buckyos.richtext", "parent_id": "content", "order_key": "b",
          "payload": { "content": { "type": "doc", "content": [para("a", "从东口出站。"),
              { "type": "image", "attrs": { "block_id": "i", "ref": { "entity_id": "pic" }, "width": 60, "alt": "蓝底白字", "caption": "东口的指示牌" } }, para("b", "再走五分钟。")] } } },
        { "op": "entity.create", "entity_id": "cell", "type_id": "buckyos.cell", "parent_id": "page", "order_key": "a",
          "payload": { "view": { "type": "richtext" }, "source_ref": { "entity_id": "doc" } } },
    ]));
    object
}

fn blocks(ws: &Workspace, doc: &str) -> Vec<Value> {
    ws.read(&alice(), doc, None).unwrap()["content"]["content"]["content"].as_array().unwrap().clone()
}

fn assert_whole(ws: &Workspace, doc: &str, object: &str) {
    let content = blocks(ws, doc);
    assert_eq!(content.iter().map(|n| n["type"].as_str().unwrap()).collect::<Vec<_>>(), ["paragraph", "image", "paragraph"]);
    assert_eq!((content[1]["attrs"]["width"].clone(), content[1]["attrs"]["caption"].clone()), (json!(60), json!("东口的指示牌")));
    let picture = ws.read(&alice(), content[1]["attrs"]["ref"]["entity_id"].as_str().unwrap(), None).unwrap();
    assert_eq!(picture["content"]["payload"]["object_id"], object);
    assert_eq!(picture["content"]["availability"], "available", "{picture}");
    assert!(ws.can_read_asset(&alice(), object).unwrap());
    let refs = ws.verify_refs().unwrap();
    assert_eq!(refs["ok"], true, "{refs}");
}

#[test]
fn a_package_and_a_template_carry_the_picture_of_a_text() {
    let env = env();
    let id = project(&env);
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    let object = init(&mut ws);
    let result = ws.export(&alice(), "share", true, None).unwrap();
    assert_eq!(result["manifest"]["format_version"], aiworkspace_core::model::FORMAT_VERSION);
    let elsewhere = common::env();
    let id = elsewhere.svc.import(&alice(), &fetched(&ws.objects, &result), "new", false).unwrap()["workspace_id"].as_str().unwrap().to_string();
    assert_whole(&elsewhere.svc.workspace(&id).unwrap().lock().unwrap(), "doc", &object);

    let (item, _, files, _) = ws.ext_export_template(&alice(), &["page".into()], &[], &json!({ "id": "guide", "title": "攻略", "category": "canvas" })).unwrap();
    assert!(files.values().any(|bytes| bytes == PHOTO));
    let files = files.into_iter().filter_map(|(k, v)| k.strip_prefix("templates/guide/").map(|path| (path.to_string(), v))).collect();
    let template = aiworkspace_store::template::parse_template(&item, files).unwrap();
    let source = aiworkspace_store::template::TemplateSource { pkg_id: "kit", version: "1.0.0", vouch_html: true };
    let added = ws.template_add(&alice(), &template, &source, "surfaces", Some("second"), None, &Default::default()).unwrap();
    let copy = added["ids"]["doc"].as_str().unwrap();
    assert_ne!(copy, "doc");
    assert_whole(&ws, copy, &object);
    assert_eq!(blocks(&ws, copy)[1]["attrs"]["ref"]["entity_id"], added["ids"]["pic"]);
}

#[test]
fn the_picture_stays_behind_for_who_may_not_read_or_take_it() {
    let env = env();
    let id = project(&env);
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    let object = init(&mut ws);
    let request = PrintRequest::parse(&json!({ "surface_id": "page", "paper": { "name": "A4", "width_mm": 210, "height_mm": 297 }, "date": "2026-12-29", "locale": "zh-CN" })).unwrap();
    assert!(ws.print_contents(&alice(), &request).unwrap().assets.iter().any(|(o, _)| *o == object));
    ws.grant(&alice(), "bob", None, &caps(&["read", "export"])).unwrap();
    assert!(ws.print_contents(&bob(), &request).unwrap().assets.iter().any(|(o, _)| *o == object));
    for denied in ["export", "read"] {
        ws.acl_set(&alice(), &json!([{ "subject": "bob", "resource": "pic", "deny": [denied] }])).unwrap();
        let printed = ws.print_contents(&bob(), &request).unwrap();
        assert!(!printed.assets.iter().any(|(o, _)| *o == object), "{denied}");
        assert!(!printed.package["rows"]["entities"].as_array().unwrap().iter().any(|row| row["entity_id"] == "pic"), "{denied}");
        assert_eq!(printed.package["issues"][0]["code"], "content_unreadable", "{denied}");
        let (item, _, files, _) = ws.ext_export_template(&bob(), &["page".into()], &["pic".into()][..usize::from(denied == "export")], &json!({ "id": "guide", "title": "攻略", "category": "canvas" })).unwrap();
        assert!(!files.values().any(|bytes| bytes == PHOTO || String::from_utf8_lossy(bytes).contains(&object)), "{denied}");
        let files = files.into_iter().filter_map(|(k, v)| k.strip_prefix("templates/guide/").map(|path| (path.to_string(), v))).collect();
        let template = aiworkspace_store::template::parse_template(&item, files).unwrap();
        let source = aiworkspace_store::template::TemplateSource { pkg_id: "kit", version: "1.0.0", vouch_html: true };
        let added = ws.template_add(&alice(), &template, &source, "surfaces", Some(denied), None, &Default::default()).unwrap();
        let content = blocks(&ws, added["ids"]["doc"].as_str().unwrap());
        assert_eq!(content.iter().map(|n| n["type"].as_str().unwrap()).collect::<Vec<_>>(), ["paragraph", "paragraph", "paragraph"], "{denied}");
        assert!(content[1].to_string().contains("东口的指示牌"), "{denied}");
    }
}
