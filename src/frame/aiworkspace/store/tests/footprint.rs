mod common;
use aiworkspace_store::{Caller, CallerClass, CommitOpts};
use common::*;
use serde_json::{json, Value};

#[path = "common/footprint.rs"]
mod footprints;
use footprints::{author, create, put};

#[test]
fn footprint_versions_pairing_ownership_and_retry() {
    let env = env();
    let id = project(&env);
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    let who = author();
    ok(&mut ws, &who, json!([create()]));
    for c in [alice(), Caller::agent_of("did:bns:alice", "alice")] {
        assert_ne!(
            commit(&mut ws, &c, json!([put("leave", 6300000)]))["status"],
            "accepted"
        );
    }
    let req = request(&ws, json!([put("leave", 6300000)]));
    let first = ws.commit(&req, &who, &CommitOpts::default());
    assert_eq!(first["status"], "accepted", "{first}");
    assert_eq!(
        ws.commit(&req, &who, &CommitOpts::default())["replayed"],
        true
    );
    let old = &first["footprints"][0];
    let rid = old["record_id"].as_str().unwrap();
    let oid = old["footprint_id"].as_str().unwrap();
    assert!(ws.objects.has_object(oid));
    assert!(env
        .bound("alice", "objects", &format!("{id}/footprint/{oid}"))
        .is_some());
    assert_ne!(
        commit(&mut ws, &who, json!([put("arrive", 6300001)]))["status"],
        "accepted"
    );
    let arr = ok(&mut ws, &who, json!([put("arrive", 0)]));
    assert_ne!(
        commit(&mut ws, &who, json!([put("checkin", 0)]))["status"],
        "accepted"
    );
    assert_ne!(
        commit(
            &mut ws,
            &who,
            json!([{"op":"table.insert_records","source_id":"foot","records":[{"record_id":"bad"}]}])
        )["status"],
        "accepted"
    );
    let edit = |k: &str| json!([{"op":"table.set_values","source_id":"foot","values":[{"field_id":k,"record_id":rid,"value":"X","expect":{"rev":0}}]}]);
    assert_ne!(commit(&mut ws, &who, edit("note"))["status"], "accepted");
    ok(&mut ws, &who, edit("custom"));
    let mut left = put("leave", 6400000);
    left["expect"] = json!(oid);
    left["object"]["place"]["name"] = json!("B");
    assert_ne!(commit(&mut ws, &who, json!([left]))["status"], "accepted");
    let mut arrived = put("arrive", 0);
    arrived["expect"] = arr["footprints"][0]["footprint_id"].clone();
    arrived["object"]["place"]["name"] = json!("B");
    ok(&mut ws, &who, json!([left, arrived]));
    assert_ne!(commit(&mut ws, &who, json!([left]))["status"], "accepted");
    let rows = ws.table_rows(&who, "foot", 10).unwrap();
    assert_eq!(rows.len(), 2);
    let row = rows.iter().find(|v| v["record_id"] == rid).unwrap();
    assert_eq!(row["values"]["custom"], "X");
    assert_eq!(row["values"]["added_by"], "alice");
    assert_eq!(row["values"]["place_name"], "B");
    assert!(!ws.can_read_asset(&who, oid).unwrap());
    ws.read_ctx(|ctx| {
        let all = aiworkspace_core::materialize::rebuild_refs(ctx, &["foot".into()]).unwrap();
        assert_eq!(all, ctx.refs_from("foot").unwrap().into_iter().collect());
    });
}

#[test]
fn footprint_package_contains_body_and_files_without_trusting_remote_identity() {
    let e = env();
    let id = project(&e);
    let h = e.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let who = author();
    ok(&mut ws, &who, json!([create()]));
    let mut op = put("checkin", 1000);
    op["object"]["origin"] = json!({"app_id":"aiworkspace","workspace_id":id,"source_id":"foot"});
    let png = ws.stage_asset(&who, b"\x89PNG\r\n\x1a\nabc").unwrap()["object_id"].clone();
    op["object"]["attachments"] = json!([png]);
    footprints::attach_postcard(&mut ws, &mut op);
    let out = ok(&mut ws, &who, json!([op]));
    let oid = out["footprints"][0]["footprint_id"].as_str().unwrap();
    assert_eq!(
        ndn_lib::FootprintObject::from_json_value_checked(op["object"].clone())
            .unwrap()
            .1
            .to_string(),
        oid
    );
    assert!(ws.can_read_asset(&who, png.as_str().unwrap()).unwrap());
    let (_, _, files, _) = ws
        .ext_export_template(
            &who,
            &["surface-main".into()],
            &["foot".into()],
            &json!({"id":"travel","category":"workspace","title":"Travel"}),
        )
        .unwrap();
    assert!(!files.keys().any(|f| f.ends_with(".cyfoot")));
    assert!(!files
        .values()
        .any(|bytes| bytes.windows(oid.len()).any(|w| w == oid.as_bytes())));
    let external = ws.export(&who, "share", false, None).unwrap();
    let external_file = fetched(&ws.objects, &external);
    assert!(e.svc.import(&bob(), &external_file, "new", false).is_err());
    let r = ws.export(&who, "share", true, None).unwrap();
    assert_eq!(r["manifest"]["missing"], json!([]));
    let file = fetched(&ws.objects, &r);
    let other = env();
    other.svc.import(&bob(), &file, "restore", false).unwrap();
    let h = other.svc.workspace(&id).unwrap();
    let restored = h.lock().unwrap();
    let rows = restored.table_rows(&bob(), "foot", 10).unwrap();
    assert_eq!(rows[0]["values"]["attribution"], "unverified");
    assert_eq!(rows[0]["values"]["added_by"], "bob");
    assert_eq!(rows[0]["meta"]["stamp"]["postcard"], op["postcard"]);
    let file = op["postcard"].as_str().unwrap();
    let scope = json!({"source_id":"foot","record_id":rows[0]["record_id"],"footprint_id":oid,"export":true});
    assert!(restored.postcard_access(&bob(), file, &scope).unwrap());
    assert_eq!(
        restored.objects.file_head(file, 1024).unwrap(),
        ws.objects.file_head(file, 1024).unwrap()
    );
    assert!(!restored.can_read_asset(&bob(), file).unwrap());
    assert!(restored.objects.has_object(oid));
    assert!(restored
        .can_read_asset(&bob(), png.as_str().unwrap())
        .unwrap());
}

#[test]
fn postcard_and_object_change_atomically_and_undo_restores_the_version() {
    let e = env();
    let id = project(&e);
    let handle = e.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    let who = author();
    ok(&mut ws, &who, json!([create()]));
    let mut op = put("arrive", 1000);
    footprints::attach_postcard(&mut ws, &mut op);
    let file = op["postcard"].as_str().unwrap();
    let mut bad = op.clone();
    bad["object"]["attachments"] = json!([file]);
    assert_eq!(commit(&mut ws, &who, json!([bad]))["status"], "rejected");
    bad = op.clone();
    bad["postcard"] = ws
        .stage_asset(&who, b"\x89PNG\r\n\x1a\nwrong size")
        .unwrap()["object_id"]
        .clone();
    assert_eq!(commit(&mut ws, &who, json!([bad]))["status"], "rejected");
    assert!(ws.table_rows(&who, "foot", 1).unwrap().is_empty());
    let saved = ok(&mut ws, &who, json!([op]));
    ok(&mut ws, &who, json!([op]));
    let mut scope = saved["footprints"][0].clone();
    scope["source_id"] = json!("foot");
    let row = &ws.table_rows(&who, "foot", 1).unwrap()[0];
    assert_eq!(
        row["meta"]["stamp"],
        json!({"postcard":file,"footprint_id":scope["footprint_id"]})
    );
    assert_eq!(row["meta"]["footprint_id"], op["object"]);
    assert!(row["values"]["attachments"].is_null());
    assert!(ws.postcard_access(&who, file, &scope).unwrap());
    ws.read_ctx(|ctx| {
        let rebuilt = aiworkspace_core::materialize::rebuild_refs(ctx, &["foot".into()]).unwrap();
        assert_eq!(
            rebuilt,
            ctx.refs_from("foot").unwrap().into_iter().collect()
        );
    });
    let mut corrected = put("arrive", 1001);
    corrected["expect"] = scope["footprint_id"].clone();
    let changed = ok(&mut ws, &who, json!([corrected]));
    assert!(ws.postcard_access(&who, file, &scope).is_err());
    assert!(!ws.can_read_asset(&who, file).unwrap());
    assert!(ws.table_rows(&who, "foot", 1).unwrap()[0]["meta"]["stamp"].is_null());
    let undo = json!({"epoch":ws.epoch,"commit_id":changed["commit_id"],"idempotency_key":"undo/postcard"});
    let back = ws.undo(&who, &undo);
    assert_eq!(back["status"], "accepted", "{back}");
    assert!(ws.postcard_access(&who, file, &scope).unwrap());
    assert!(!ws.can_read_asset(&who, file).unwrap());
}

#[test]
fn postcards_cannot_be_rebound_or_exported_through_a_copy() {
    let e = env();
    let id = project(&e);
    let handle = e.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    let who = author();
    let mut op = put("arrive", 1000);
    footprints::attach_postcard(&mut ws, &mut op);
    let file = op["postcard"].as_str().unwrap();
    let result = ok(&mut ws, &who, json!([create(), op]));
    let mut scope = result["footprints"][0].clone();
    scope["source_id"] = json!("foot");
    ws.grant(
        &who,
        "bob",
        None,
        &caps(&["read", "append", "structure", "export"]),
    )
    .unwrap();
    ws.acl_set(
        &who,
        &json!([{"subject":"bob","resource":"foot","deny":["export"]}]),
    )
    .unwrap();
    assert!(!ws.postcard_access(&bob(), file, &scope).unwrap());
    let steal = json!({"op":"entity.create","type_id":"buckyos.asset-ref","entity_id":"copy",
        "parent_id":"data","order_key":"y","payload":{"file_name":"copy.png","object_id":file}});
    assert_eq!(
        code(&commit(&mut ws, &bob(), json!([steal]))),
        "PERMISSION_DENIED"
    );
    drop(ws);
    let copy = e.svc.clone_workspace(&bob(), &id).unwrap();
    let copied = e
        .svc
        .workspace(copy["workspace_id"].as_str().unwrap())
        .unwrap();
    assert!(copied
        .lock()
        .unwrap()
        .postcard_access(&bob(), file, &scope)
        .is_err());
    let show = e.svc.clone_for_show(&id, "sh_card", "").unwrap();
    let presented = e.svc.workspace(&show).unwrap();
    let presented = presented.lock().unwrap();
    assert!(presented.postcard_access(&who, file, &scope).is_err());
    assert!(presented.table_rows(&who, "foot", 1).unwrap()[0]["meta"]["stamp"].is_null());
    assert_eq!(presented.verify_refs().unwrap()["ok"], true);
}

#[test]
fn quick_departure_requires_matching_activity_even_at_the_same_place() {
    let e = env();
    let id = project(&e);
    let handle = e.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    let who = author();
    let mut table = create();
    table["payload"]["fields"].as_array_mut().unwrap().push(json!({
        "field_id":"item","name":"Item","type":"object_ref","ref_purpose":"record","ref_table":"items"
    }));
    let item =
        |rid: &str| json!({"entity_id":"items","selector":{"kind":"table_record","record_id":rid}});
    let mut arrive = put("arrive", 1000);
    arrive["item"] = item("one");
    ok(
        &mut ws,
        &who,
        json!([
            {"op":"entity.create","entity_id":"items","parent_id":"data","order_key":"w","type_id":"buckyos.table-source",
             "payload":{"fields":[{"field_id":"title","type":"text","name":"Title"}]}},
            {"op":"table.insert_records","source_id":"items","records":[
                {"record_id":"one","values":{"title":"A"}},{"record_id":"two","values":{"title":"A"}}]},
            table, arrive
        ]),
    );
    let mut leave = put("leave", 2000);
    footprints::attach_postcard(&mut ws, &mut leave);
    for wrong in [Value::Null, item("two")] {
        leave["item"] = wrong;
        assert_eq!(commit(&mut ws, &who, json!([leave]))["status"], "rejected");
    }
    leave["item"] = item("one");
    ok(&mut ws, &who, json!([leave]));
}

#[test]
fn rollback_withdraw_restore_and_expire() {
    let e = env();
    let id = project(&e);
    let h = e.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let who = author();
    ok(&mut ws, &who, json!([create()]));
    let op = put("checkin", 1000);
    let (oid, _) = aiworkspace_core::canonical::named_object("cyfoot", &op["object"]).unwrap();
    let key = format!("{id}/footprint/{oid}");
    ws.failpoint = aiworkspace_store::FailPoint::parse("in_txn");
    assert_ne!(commit(&mut ws, &who, json!([op]))["status"], "accepted");
    assert!(e.bound("alice", "objects", &key).is_none());
    assert!(ws.table_rows(&who, "foot", 1).unwrap().is_empty());
    let out = ok(&mut ws, &who, json!([op]));
    let rid = &out["footprints"][0]["record_id"];
    let action = |op: &str, seq: &Value| json!([{"op":op,"source_id":"foot","records":[{"record_id":rid,"expect":{"rev":seq}}]}]);
    let deleted = ok(&mut ws, &who, action("table.delete_records", &out["seq"]));
    assert!(!ws.can_read_asset(&who, &oid).unwrap());
    let epoch = ws.epoch.clone();
    let undo = |r: &Value| json!({"epoch":epoch,"commit_id":r["commit_id"],"idempotency_key":format!("undo/{}",r["seq"])});
    let restored = ws.undo(&who, &undo(&deleted));
    assert_eq!(restored["status"], "accepted", "{restored}");
    assert!(ws.can_read_asset(&who, &oid).unwrap());
    let deleted = ok(
        &mut ws,
        &who,
        action("table.delete_records", &restored["seq"]),
    );
    e.advance(366 * 86400000);
    ws.release_expired().unwrap();
    assert!(e.bound("alice", "objects", &key).is_none());
    let expired = ws.undo(&who, &undo(&deleted));
    assert_eq!(code(&expired), "RESOURCE_RECLAIMED", "{expired}");
}

#[test]
fn append_only_authors_can_reuse_approved_stamps_but_not_private_uploads() {
    let e = env();
    let id = project(&e);
    let h = e.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let mut who = bob();
    who.class = CallerClass::Account {
        restricted: false,
        did: Some("did:bns:bob".into()),
        groups: vec![],
    };
    let file = ws.stage_asset(&alice(), b"\x89PNG\r\n\x1a\nabc").unwrap()["object_id"].clone();
    ok(
        &mut ws,
        &alice(),
        json!([create(),{"op":"entity.create","type_id":"buckyos.dir","entity_id":"stamps","parent_id":"data","order_key":"w","payload":{"meta":{"footprint_stamps":true},"members":{"a.png":{"kind":"file","object_id":file,"added_by":"alice"}}}}]),
    );
    ws.grant(&alice(), "bob", Some("foot"), &caps(&["read", "append"]))
        .unwrap();
    let mut op = put("arrive", 1000);
    op["object"]["actor"] = json!("did:bns:bob");
    op["object"]["stamp"] = file.clone();
    assert_ne!(commit(&mut ws, &who, json!([op]))["status"], "accepted");
    ws.grant(&alice(), "bob", Some("stamps"), &caps(&["read", "export"]))
        .unwrap();
    let mut attachment = op.clone();
    attachment["object"]
        .as_object_mut()
        .unwrap()
        .remove("stamp");
    attachment["object"]["attachments"] = json!([file]);
    assert_ne!(
        commit(&mut ws, &who, json!([attachment]))["status"],
        "accepted"
    );
    let out = ok(&mut ws, &who, json!([op]));
    let mut correction = op.clone();
    correction["object"]["note"] = json!("first");
    correction["expect"] = out["footprints"][0]["footprint_id"].clone();
    assert_ne!(
        commit(&mut ws, &author(), json!([correction]))["status"],
        "accepted"
    );
    let changed = ok(&mut ws, &who, json!([correction]));
    op["expect"] = changed["footprints"][0]["footprint_id"].clone();
    ok(&mut ws, &who, json!([op]));
    assert!(ws.table_rows(&who, "foot", 1).unwrap()[0]["values"]["note"].is_null());
    ws.grant(
        &alice(),
        "bob",
        Some("stamps"),
        &caps(&["read", "append", "export"]),
    )
    .unwrap();
    let private = ws.stage_asset(&who, b"\x89PNG\r\n\x1a\nprivate").unwrap()["object_id"].clone();
    ok(
        &mut ws,
        &who,
        json!([{"op":"dir.set_member","entity_id":"stamps","name":"private.png",
        "member":{"kind":"file","object_id":private},"expect":{"rev":0}}]),
    );
    let (_, _, files, _) = ws
        .ext_export_template(
            &alice(),
            &["surface-main".into()],
            &["stamps".into(), "foot".into()],
            &json!({"id":"trip","category":"workspace","title":"Trip"}),
        )
        .unwrap();
    let carries = |id: &Value| {
        let bytes = id.as_str().unwrap().as_bytes();
        files
            .values()
            .any(|v| v.windows(bytes.len()).any(|w| w == bytes))
    };
    assert!(carries(&file));
    assert!(!carries(&private));
    ws.revoke(&alice(), "bob", Some("foot")).unwrap();
    ws.revoke(&alice(), "bob", Some("stamps")).unwrap();
    assert!(!ws
        .can_read_asset(&who, file.as_str().unwrap())
        .unwrap_or(false));
}
