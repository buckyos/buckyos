mod common;

use aiworkspace_store::print::PrintRequest;
use aiworkspace_store::workspace::{Caller, Workspace};
use common::*;
use serde_json::{json, Value};

const GUEST: &str = "gt_YWl3cy1ndWVzdC10b2tlbi1maXh0dXJlLTMyYnl0ZXM";
const PHOTO: &[u8] = b"\x89PNG\r\n\x1a\nmy-picture";

fn init(ws: &mut Workspace) {
    ok(ws, &alice(), json!([
        {"op":"entity.create","entity_id":"data-folder","type_id":"buckyos.container","parent_id":"canvas-content","order_key":"a","payload":{"kind":"folder"}},
        {"op":"entity.create","entity_id":"page","type_id":"buckyos.container","parent_id":"surfaces","order_key":"a",
            "payload":{"kind":"surface","content_folder_id":"data-folder","layout":{"mode":"flow"},"config":{"default_note_wall":{"entity_id":"wall"}}}},
        {"op":"entity.create","entity_id":"wall","type_id":"buckyos.container","parent_id":"page","order_key":"a",
            "payload":{"kind":"sticky-note-wall"},"placement":{"x":0,"y":0,"w":640,"h":520}}
    ]));
}

fn post(object: &Value) -> Value {
    json!([
        {"op":"entity.create","entity_id":"pic","type_id":"buckyos.asset-ref","parent_id":"data-folder","order_key":"a",
            "payload":{"object_id":object,"file_name":"pic.png"}},
        {"op":"entity.create","entity_id":"note","type_id":"buckyos.annotation","parent_id":"data-folder","order_key":"b",
            "payload":{"kind":"note","image_ref":{"entity_id":"pic"},"body":"","notify_all":true,"checklist":[{"id":"book","text":"Tickets"},{"id":"stay","text":"Hotel"}]}},
        {"op":"entity.create","entity_id":"card","type_id":"buckyos.cell","parent_id":"wall","order_key":"a",
            "payload":{"view":{"type":"note","version":2},"slot":"s0","source_ref":{"entity_id":"note"}},
            "placement":{"x":"auto","y":"auto","w":176,"h":192}}
    ])
}

fn react(id: &str, mut payload: Value) -> Value {
    payload["kind"] = json!("note");
    payload["target"] = json!({"entity_id":"note"});
    json!({"op":"entity.create","entity_id":id,"type_id":"buckyos.annotation","parent_id":"data-folder","order_key":"c","payload":payload})
}

fn pin(seq: &Value) -> Value {
    json!([{"op":"tree.move","entity_id":"card","new_parent_id":"wall","slot":null,"order_key":"z","expect":{"rev":seq},
        "placement":{"x":0.6,"y":2,"w":176,"h":192,"slot_hint":"s0"}}])
}

#[test]
fn comment_only_access_is_limited_to_ones_own_image_post_and_placement() {
    let env = env();
    let id = env.svc.create_workspace(&alice(), "Wall", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    init(&mut ws);
    let guest = Caller::guest(GUEST).unwrap();
    ws.grant(&alice(), "public", None, &caps(&["read","comment"])).unwrap();
    ws.untold_comments().unwrap();
    let private = ws.stage_asset(&alice(), PHOTO).unwrap();
    assert_eq!(code(&commit(&mut ws,&guest,post(&private["object_id"]))), "PERMISSION_DENIED");
    assert!(ws.stage_asset(&guest,b"not-a-picture").is_err());
    let staged = ws.stage_asset(&guest, PHOTO).unwrap();
    let bundle = post(&staged["object_id"]);
    assert_eq!(code(&commit(&mut ws,&guest,json!([bundle[0]]))), "PERMISSION_DENIED");
    let added = ok(&mut ws, &guest, bundle);
    let (notices, _) = ws.untold_comments().unwrap();
    assert_eq!(notices.len(),1);
    assert!(notices[0].mentions.contains("@all"));
    assert_eq!(ws.read(&guest,"note",None).unwrap()["content"]["payload"]["author"],guest.principal);
    assert_eq!(code(&commit(&mut ws,&bob(),pin(&added["seq"]))), "PERMISSION_DENIED");
    let pinned = ok(&mut ws,&guest,pin(&added["seq"]));
    let drag = json!([{"op":"tree.place","entity_id":"card","expect":{"rev":pinned["seq"]},"placement":{"x":0.8,"y":1,"w":176,"h":192,"slot_hint":"s0"}}]);
    assert_eq!(code(&commit(&mut ws,&bob(),drag.clone())), "PERMISSION_DENIED");
    let lock = |value: bool, rev: Value| json!([{"op":"entity.set_keys","entity_id":"wall","keys":[{"key":"locked","value":value,"expect":{"rev":rev}}]}]);
    let locked = ok(&mut ws,&alice(),lock(true,json!(0)));
    assert_eq!(code(&commit(&mut ws,&guest,drag.clone())), "PERMISSION_DENIED");
    assert_eq!(code(&commit(&mut ws,&guest,json!([{"op":"entity.delete","entity_id":"card","expect":{"rev":added["seq"]}}]))), "PERMISSION_DENIED");
    ok(&mut ws,&alice(),lock(false,locked["seq"].clone()));
    ok(&mut ws,&guest,drag);
    let like = react("like",json!({"like":true}));
    ok(&mut ws,&bob(),json!([like]));
    ws.acl_set(&alice(),&json!([
        {"subject":"bob","resource":"note","deny":["read","comment"]},
        {"subject":"bob","resource":"pic","deny":["read"]}
    ])).unwrap();
    assert!(ws.read(&bob(),"note",None).is_err());
    assert!(ws.read(&bob(),"like",None).is_err());
    assert!(!ws.can_read_asset(&bob(), staged["object_id"].as_str().unwrap()).unwrap());
    assert!(ws.list_annotations(&bob(),&["note".into()],None).unwrap()["annotations"].as_array().unwrap().is_empty());
    assert_ne!(commit(&mut ws,&bob(),json!([react("undo-like",json!({"like":false}))]))["status"],"accepted");
    ws.grant(&alice(),"public",None,&caps(&["read"])).unwrap();
    assert_eq!(code(&commit(&mut ws,&guest,pin(&pinned["seq"]))), "PERMISSION_DENIED");
    assert!(ws.stage_asset(&guest,PHOTO).is_err());
}

#[test]
fn reactions_round_trip_with_the_picture_and_print_only_the_final_state() {
    let env = env();
    let id = env.svc.create_workspace(&alice(), "Wall", None).unwrap()["workspace_id"].as_str().unwrap().to_string();
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    init(&mut ws);
    ws.grant(&alice(), "bob", None, &caps(&["read","comment"])).unwrap();
    let staged = ws.stage_asset(&bob(),PHOTO).unwrap();
    ok(&mut ws,&alice(),json!([
        {"op":"entity.create","entity_id":"items","type_id":"buckyos.table-source","parent_id":"data","order_key":"a",
            "payload":{"fields":[{"field_id":"title","type":"text","name":"Title"}]}},
        {"op":"table.insert_records","source_id":"items","records":[{"record_id":"r1","values":{"title":"Reserve"}}]}
    ]));
    let mut linked = post(&staged["object_id"]);
    linked[1]["payload"]["target"] = json!({"entity_id":"items","selector":{"kind":"table_record","record_id":"r1"}});
    let added = ok(&mut ws,&bob(),linked);
    ok(&mut ws,&bob(),pin(&added["seq"]));
    let checked = |id: &str, key:&str, done:bool| react(id,json!({"check":{"id":key,"checked":done}}));
    ok(&mut ws,&bob(),json!([checked("z","book",true),react("zlike",json!({"like":true}))]));
    ok(&mut ws,&alice(),json!([checked("y","stay",true),checked("updated","book",true),react("alice",json!({"like":true})),react("text",json!({"body":"reply"}))]));
    ok(&mut ws,&bob(),json!([checked("a","book",false),react("alike",json!({"like":false}))]));
    let request = PrintRequest::parse(&json!({"surface_id":"page","paper":{"name":"A4","width_mm":210,"height_mm":297},"date":"2026-12-15","locale":"zh-CN"})).unwrap();
    let print = |ws: &Workspace| {
        let result = ws.print_contents(&alice(),&request).unwrap();
        let rows = result.package["rows"]["entities"].as_array().unwrap();
        assert!(!rows.iter().any(|row| row["entity_id"]=="text"));
        assert!(result.assets.iter().any(|(object,_)| object == &staged["object_id"]));
        let row = rows.iter().find(|r| r["entity_id"]=="note").unwrap();
        let payload: Value = serde_json::from_str(row["payload_json"].as_str().unwrap()).unwrap();
        assert_eq!(payload["print_checked"],json!(["stay"]));
        assert_eq!(payload["print_likes"],1);
        assert_eq!(payload["print_messages"],1);
    };
    print(&ws);
    ws.grant(&alice(),"bob",None,&caps(&["read","comment","export"])).unwrap();
    ws.acl_set(&alice(),&json!([{"subject":"bob","resource":"pic","deny":["export"]}])).unwrap();
    let limited = ws.print_contents(&bob(),&request).unwrap();
    assert!(!limited.assets.iter().any(|(object,_)| object == &staged["object_id"]));
    let result = ws.export(&alice(),"share",true,None).unwrap();
    assert_eq!(result["manifest"]["format_version"],aiworkspace_core::model::FORMAT_VIEWS);
    let pkg = fetched(&ws.objects,&result);
    let other = common::env();
    let loaded = other.svc.import(&alice(),&pkg,"new",false).unwrap();
    let other_ws = other.svc.workspace(loaded["workspace_id"].as_str().unwrap()).unwrap();
    let mut copied = other_ws.lock().unwrap();
    assert_eq!(copied.read(&alice(),"card",None).unwrap()["placement"]["slot_hint"],"s0");
    assert_eq!(copied.read(&alice(),"note",None).unwrap()["content"]["payload"]["author"],"bob");
    assert_eq!(copied.read(&alice(),"note",None).unwrap()["content"]["payload"]["target"]["selector"]["record_id"],"r1");
    let refs = copied.verify_refs().unwrap();
    assert_eq!(refs["ok"],true,"{refs}");
    print(&copied);
    let rev = copied.read(&alice(),"pic",None).unwrap()["life_rev"].clone();
    ok(&mut copied,&alice(),json!([{"op":"entity.delete","entity_id":"pic","expect":{"rev":rev}}]));
    assert!(!copied.can_read_asset(&alice(),staged["object_id"].as_str().unwrap()).unwrap());
    assert_eq!(copied.read(&alice(),"note",None).unwrap()["content"]["payload"]["image_ref"]["entity_id"],"pic");
}
