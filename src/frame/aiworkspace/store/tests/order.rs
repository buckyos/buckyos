mod common;

use aiworkspace_core::{canonical::canonical_json, standard::ORDER_FIELDS};
use aiworkspace_store::{Caller, CommitOpts};
use common::*;
use serde_json::{json, Value};

fn source() -> Value {
    let fields: Vec<_> = ORDER_FIELDS
        .iter()
        .map(|(id, ty)| {
            let mut field =
                json!({"field_id":id,"name":id,"type":ty.as_str(),"required":*id != "previous"});
            if *id == "target" {
                field["ref_table"] = json!("tasks");
                field["ref_purpose"] = json!("record");
            }
            field
        })
        .collect();
    json!({"op":"entity.create","type_id":"buckyos.table-source","entity_id":"orders","parent_id":"data","order_key":"o","name":"Private orders",
        "schema_id":"buckyos.order@1","payload":{"title_field_id":"title","fields":fields}})
}

fn order() -> Value {
    json!({"site":"example.com","order_id":"J-1234","placed_on":"2026-01-01","status":"placed","items":[{"name":"Sample","quantity":1}]})
}

fn insert(id: &str, obj: &Value, previous: Option<&Value>) -> Value {
    let (order, ver) = ndn_lib::OrderObject::from_json_value_checked(obj.clone()).unwrap();
    let mut values = json!({"title":order.items[0].name,"object":canonical_json(obj).unwrap(),"object_id":ver.to_string(),
        "target":"task-40","identity":order.identity_key()});
    if let Some(prev) = previous {
        values["previous"] = prev["records"][0]["values"]["object_id"].clone();
    }
    json!({"op":"table.insert_records","source_id":"orders","records":[{"record_id":id,"values":values}]})
}

#[test]
fn checked_versions_are_immutable_and_atomic() {
    let env = env();
    let id = project(&env);
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    ok(&mut ws, &alice(), json!([source()]));
    let first = insert("a", &order(), None);
    assert_eq!(
        first["records"][0]["values"]["object_id"],
        "cyorder:03206c35f5eadfa313106741bb5c2344a97e55ddb2538a29b3bb3f8fcaf1959b"
    );
    let seq = ws.head_seq;
    for (field, bad) in [
        ("object", "{}"),
        ("object_id", "cyorder:bad"),
        ("identity", "order:fake"),
        ("target", "missing"),
        ("title", "fake"),
    ] {
        let mut wrong = first.clone();
        wrong["records"][0]["values"][field] = json!(bad);
        let rev = cell_rev(&ws, &alice(), "task-40", "title");
        let change = set_cell("task-40", "title", json!("leak"), rev);
        let request = request(&ws, json!([change[0], wrong]));
        assert_ne!(ws.prepare(&request, &alice())["status"], "ok");
        assert_ne!(
            ws.commit(&request, &alice(), &CommitOpts::default())["status"],
            "accepted"
        );
        assert_eq!(ws.head_seq, seq);
    }
    let req = request(&ws, json!([first]));
    assert_eq!(ws.prepare(&req, &alice())["status"], "ok");
    let accepted = ws.commit(&req, &alice(), &CommitOpts::default());
    assert_eq!(accepted["status"], "accepted", "{accepted}");
    assert_eq!(
        ws.commit(&req, &alice(), &CommitOpts::default())["replayed"],
        true
    );
    let mut updated = order();
    updated["status"] = json!("refunded");
    let second = insert("b", &updated, Some(&first));
    ok(&mut ws, &alice(), json!([second]));
    let mut retargeted = insert("c", &order(), Some(&second));
    retargeted["records"][0]["values"]["target"] = json!("task-41");
    updated["notes"] = json!("changed");
    let stale = insert("c", &updated, Some(&first));
    for op in [
        insert("c", &order(), Some(&second)),
        retargeted,
        stale,
        json!({"op":"table.set_values","source_id":"orders","values":[{"record_id":"a","field_id":"object","value":"{}","expect":{"rev":accepted["seq"]}}]}),
    ] {
        assert_ne!(commit(&mut ws, &alice(), json!([op]))["status"], "accepted");
    }
    let rows = ws.table_rows(&alice(), "orders", 100).unwrap();
    assert_eq!(rows.len(), 2);
    let old = &rows[0]["values"];
    assert_eq!(old["object"], canonical_json(&order()).unwrap());
    assert_eq!(old["target"]["selector"]["record_id"], "task-40");
    assert_eq!(
        ws.table_rows(&alice(), "tasks", 100).unwrap()[0]["values"]["title"],
        "盘点系统能力"
    );
}

#[test]
fn private_sources_and_receipts_do_not_inherit_or_grant_access() {
    let env = env();
    let id = project(&env);
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    ok(
        &mut ws,
        &alice(),
        json!([source(),{"op":"entity.create","type_id":"buckyos.dir","entity_id":"receipts","parent_id":"data","name":"Receipts","order_key":"r","payload":{"meta":{"private":true}}}]),
    );
    ws.grant(
        &alice(),
        "bob",
        None,
        &caps(&["read", "update", "append", "delete", "structure", "export"]),
    )
    .unwrap();
    let mut obj = order();
    let pdf = ws.stage_asset(&alice(), b"%PDF-1.7\nprivate").unwrap()["object_id"]
        .as_str()
        .unwrap()
        .to_string();
    obj["documents"] = json!([{"kind":"receipt","object":pdf,"name":"secret.pdf"}]);
    obj["items"] = json!((0..100)
        .map(|i| json!({"name":format!("{i}{}", "a".repeat(256)),"quantity":2}))
        .collect::<Vec<_>>());
    let op = insert("a", &obj, None);
    let link = json!({"op":"dir.set_member","entity_id":"receipts","name":"secret.pdf","member":{"kind":"file","object_id":pdf},"expect":{"rev":0}});
    assert_ne!(commit(&mut ws, &bob(), json!([op]))["status"], "accepted");
    let before = ws.head_seq;
    let rev = cell_rev(&ws, &alice(), "task-40", "title");
    let change = set_cell("task-40", "title", json!("shared-title"), rev);
    ok(&mut ws, &alice(), json!([link, op, change[0]]));
    assert!(ws.can_read_asset(&alice(), &pdf).unwrap());
    assert!(
        ws.table_rows(&alice(), "orders", 1).unwrap()[0]["values"]["object"]
            .as_str()
            .unwrap()
            .len()
            > 16384
    );
    assert_eq!(ws.verify_refs().unwrap()["ok"], true);
    assert!(ws
        .wish_snapshot(&alice())
        .unwrap()
        .readable("orders")
        .is_err());
    for who in [bob(), Caller::agent_of("did:bns:alice", "alice")] {
        assert!(ws.table_rows(&who, "orders", 1).is_err());
        assert!(ws.read(&who, "receipts", None).is_err());
        assert!(ws.dir_view(&who, "receipts").is_err());
        assert!(ws
            .query(
                &who,
                &json!({"sql":"SELECT * FROM t", "tables":{"t":"orders"}})
            )
            .is_err());
        let found = ws.query(&who, &json!({"text":"J-1234"})).unwrap();
        assert!(!found.to_string().contains("orders"));
        assert!(!ws.can_read_asset(&who, &pdf).unwrap());
        assert!(!ws
            .relations(&who, "tasks")
            .unwrap()
            .to_string()
            .contains("orders"));
        assert!(!ws.outline(&who).unwrap().to_string().contains("secret.pdf"));
    }
    let line = ws
        .get_changes(&alice(), &ws.epoch, before, 50, true)
        .unwrap()
        .to_string();
    assert!(line.contains("shared-title"));
    assert!(!line.contains(&pdf) && !line.contains("J-1234"));
    let public: Value = serde_json::from_str(&line).unwrap();
    let notified = ws
        .get_changes_filtered(&alice(), &ws.epoch, before, 50, aiworkspace_store::ChangeDetail::Full, true)
        .unwrap();
    let event = &notified["changes"][0];
    for field in ["ops", "rows"] {
        assert_eq!(event[field], public["changes"][0][field]);
        assert!(event[field].to_string().contains("shared-title"));
    }
    for secret in [&pdf, "J-1234", "secret.pdf"] {
        assert!(!event.to_string().contains(secret));
    }
    for id in ["orders", "receipts"] {
        let touches: Vec<_> = event["touched"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["entity_id"] == id)
            .collect();
        assert_eq!(touches.len(), 1);
        assert_eq!(touches[0].as_object().unwrap().len(), 3);
    }
    let replica = ws.replica_bootstrap(&alice()).unwrap();
    let data = std::fs::read(fetched(&ws.objects, &replica)).unwrap();
    assert!(!data.windows(6).any(|b| b == b"J-1234"));
    assert!(!data.windows(pdf.len()).any(|b| b == pdf.as_bytes()));
    let steal = json!({"op":"entity.create","type_id":"buckyos.asset-ref","entity_id":"copy","parent_id":"data","order_key":"q","payload":{"object_id":pdf,"file_name":"known.pdf"}});
    assert_ne!(
        commit(&mut ws, &bob(), json!([steal]))["status"],
        "accepted"
    );
    ws.grant(&alice(), "bob", Some("orders"), &caps(&["read"]))
        .unwrap();
    assert_eq!(ws.table_rows(&bob(), "orders", 1).unwrap().len(), 1);
    assert!(!ws.can_read_asset(&bob(), &pdf).unwrap());
    ws.grant(&alice(), "bob", Some("receipts"), &caps(&["read"]))
        .unwrap();
    assert!(ws.can_read_asset(&bob(), &pdf).unwrap());
    ws.revoke(&alice(), "bob", Some("orders")).unwrap();
    ws.revoke(&alice(), "bob", Some("receipts")).unwrap();
    assert!(ws.table_rows(&bob(), "orders", 1).is_err());
    assert!(!ws.can_read_asset(&bob(), &pdf).unwrap());
    let revoke = json!({"op":"entity.unset_keys","entity_id":"receipts","keys":[{"key":"meta","expect":{"rev":before}}]});
    assert_ne!(
        commit(&mut ws, &alice(), json!([revoke]))["status"],
        "accepted"
    );
    let share = ws.export(&alice(), "share", true, None).unwrap();
    let temp = fetched(&ws.objects, &share);
    let peer = common::env();
    peer.svc.import(&bob(), &temp, "restore", false).unwrap();
    let bh = peer.svc.workspace(&id).unwrap();
    let copied = bh.lock().unwrap();
    assert!(copied.read(&bob(), "orders", None).is_err());
    assert!(!copied.can_read_asset(&bob(), &pdf).unwrap());
    let backup = ws.export(&alice(), "personal_backup", true, None).unwrap();
    let temp = fetched(&ws.objects, &backup);
    drop(ws);
    let restored = common::env();
    restored
        .svc
        .import(&alice(), &temp, "restore", false)
        .unwrap();
    let rh = restored.svc.workspace(&id).unwrap();
    let original = rh.lock().unwrap();
    let stored = original.table_rows(&alice(), "orders", 10).unwrap();
    assert_eq!(stored[0]["values"]["object"], canonical_json(&obj).unwrap());
    assert!(original.can_read_asset(&alice(), &pdf).unwrap());
}

#[test]
fn missing_child_aborts_the_entire_binding() {
    let env = env();
    let id = project(&env);
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    ok(&mut ws, &alice(), json!([source()]));
    let mut obj = order();
    obj["items"][0]["image"] = json!(format!("cyfile:{}", "f".repeat(64)));
    let op = insert("a", &obj, None);
    assert_ne!(commit(&mut ws, &alice(), json!([op]))["status"], "accepted");
    assert!(ws.table_rows(&alice(), "orders", 10).unwrap().is_empty());
}

#[test]
fn deleted_target_does_not_delete_the_order_or_break_restore() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    ok(
        &mut ws,
        &alice(),
        json!([source(), insert("a", &order(), None)]),
    );
    let record = ws
        .read(
            &alice(),
            "tasks",
            Some(&json!({"kind":"table_record","record_id":"task-40"})),
        )
        .unwrap();
    ok(
        &mut ws,
        &alice(),
        json!([{"op":"table.delete_records","source_id":"tasks","records":[{"record_id":"task-40","expect":{"rev":record["content"]["rev"]}}]}]),
    );
    let content = ws.table_rows(&alice(), "orders", 10).unwrap();
    assert_eq!(content.len(), 1);
    let backup = ws.export(&alice(), "personal_backup", true, None).unwrap();
    let temp = fetched(&ws.objects, &backup);
    let restored = common::env();
    restored
        .svc
        .import(&alice(), &temp, "restore", false)
        .unwrap();
    let rh = restored.svc.workspace(&id).unwrap();
    let original = rh.lock().unwrap();
    let stored = original.table_rows(&alice(), "orders", 10).unwrap();
    assert_eq!(stored[0]["values"], content[0]["values"]);
}

#[test]
fn order_access_does_not_propagate_through_copies_and_views() {
    let env = env();
    let id = project(&env);
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    ok(
        &mut ws,
        &alice(),
        json!([source(),insert("a",&order(),None),
        {"op":"entity.create","entity_id":"derived","type_id":"buckyos.table-source","parent_id":"data","order_key":"w","name":"Report",
          "payload":{"fields":[{"field_id":"name","name":"name","type":"text"},{"field_id":"detail","name":"detail","type":"text","nullable":true}],
          "view":{"tables":{"src":{"entity_id":"orders"}},"columns":{"detail":"(SELECT s.object FROM src AS s LIMIT 1)"}}}},
        {"op":"table.insert_records","source_id":"derived","records":[{"record_id":"r","values":{"name":"public"}}]}]),
    );
    ws.grant(
        &alice(),
        "bob",
        None,
        &caps(&["read", "update", "structure", "export"]),
    )
    .unwrap();
    let query = "SELECT detail FROM derived";
    assert!(sql(&ws, &alice(), query)
        .unwrap()
        .to_string()
        .contains("J-1234"));
    assert!(!sql(&ws, &bob(), query)
        .unwrap()
        .to_string()
        .contains("J-1234"));
    assert!(ws
        .acl_query(&bob(), &json!({"by":"explain","resource":"orders"}), None)
        .is_err());
    ws.grant(&alice(), "bob", Some("orders"), &caps(&["read"]))
        .unwrap();
    assert!(sql(&ws, &bob(), query)
        .unwrap()
        .to_string()
        .contains("J-1234"));
    let effective = ws
        .acl_query(&bob(), &json!({"by":"explain","resource":"orders"}), None)
        .unwrap();
    assert_eq!(effective["effective"], json!(["read"]));
    let copy = json!({"op":"entity.clone","entity_id":"orders","new_entity_id":"shared","parent_id":"data","order_key":"m"});
    for caller in [alice(), bob()] {
        assert_ne!(
            commit(&mut ws, &caller, json!([copy]))["status"],
            "accepted"
        );
    }
    assert!(!ws
        .checkpoint(&bob())
        .unwrap()
        .objects
        .contains_key("orders"));
    ws.revoke(&alice(), "bob", Some("orders")).unwrap();
    assert!(!sql(&ws, &bob(), query)
        .unwrap()
        .to_string()
        .contains("J-1234"));
    drop(ws);
    let (run, _) = env
        .svc
        .clone_for_session(&id, "se_1", "bob", "bob", "show")
        .unwrap();
    let show = env
        .svc
        .clone_for_show(&id, "sh_1", "2099-01-01T00:00:00.000Z")
        .unwrap();
    for (key, caller) in [(run, bob()), (show, alice())] {
        let h = env.svc.workspace(&key).unwrap();
        let copy = h.lock().unwrap();
        assert!(copy.read(&caller, "orders", None).is_err());
        assert!(!aiworkspace_store::session::dump_doc_rows(&copy)
            .unwrap()
            .to_string()
            .contains("J-1234"));
    }
}

#[test]
fn a_merchant_order_is_scoped_to_its_source_and_workspace() {
    let env = env();
    let first = project(&env);
    let second = project(&env);
    assert_ne!(first, second);
    let sample = json!({
        "site":"example.com","order_id":"KIX-DEMO-0426","placed_on":"2026-03-01","status":"placed",
        "items":[{"name":"关西往返机票 · 去程","quantity":1},{"name":"关西往返机票 · 返程","quantity":1}],
        "total":{"currency":"CNY","amount":848000}
    });
    let order = insert("a", &sample, None);
    assert_eq!(
        order["records"][0]["values"]["object_id"],
        "cyorder:9ca00fa3f3045ec621c7da6d5eac11aefdaae650635bf3ddd458647688eb6e97"
    );
    let h = env.svc.workspace(&first).unwrap();
    let mut one = h.lock().unwrap();
    ok(&mut one, &alice(), json!([source(), order]));
    let staged = one
        .stage_asset(&alice(), b"%PDF-1.7\nother workspace")
        .unwrap();
    let mut receipt = sample.clone();
    receipt["documents"] = json!([{"kind":"receipt","object":staged["object_id"]}]);
    let h2 = env.svc.workspace(&second).unwrap();
    let mut two = h2.lock().unwrap();
    ok(&mut two, &alice(), json!([source()]));
    assert_ne!(
        commit(&mut two, &alice(), json!([insert("a", &receipt, None)]))["status"],
        "accepted"
    );
    let mut foreign = order.clone();
    foreign["records"][0]["values"]["target"] = json!({"entity_id":"tasks","workspace_id":first,
        "selector":{"kind":"table_record","record_id":"task-40"}});
    assert_ne!(
        commit(&mut two, &alice(), json!([foreign]))["status"],
        "accepted"
    );
    ok(&mut two, &alice(), json!([order]));
    assert_eq!(two.table_rows(&alice(), "orders", 10).unwrap().len(), 1);
}

#[test]
fn uploads_and_retired_receipts_require_more_than_a_known_id() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    ws.grant(
        &alice(),
        "bob",
        None,
        &caps(&["read", "append", "structure", "update"]),
    )
    .unwrap();
    let pdf = ws
        .stage_asset(&alice(), b"%PDF-1.7\nprivate ticket")
        .unwrap()["object_id"]
        .clone();
    let copy = json!({"op":"entity.create","type_id":"buckyos.asset-ref","entity_id":"copy","parent_id":"data","order_key":"q","payload":{"object_id":pdf,"file_name":"known.pdf"}});
    assert_ne!(commit(&mut ws, &bob(), json!([copy]))["status"], "accepted");
    let made = ok(
        &mut ws,
        &alice(),
        json!([{"op":"entity.create","type_id":"buckyos.dir","entity_id":"files","parent_id":"data","order_key":"r",
        "payload":{"meta":{"private":true},"members":{"ticket.pdf":{"kind":"file","object_id":pdf}}}}]),
    );
    let remove = json!({"op":"dir.remove_member","entity_id":"files","name":"ticket.pdf","expect":{"rev":made["seq"]}});
    let deleted = ok(&mut ws, &alice(), json!([remove]));
    assert_ne!(commit(&mut ws, &bob(), json!([copy]))["status"], "accepted");
    let undo = json!({"epoch":ws.epoch,"commit_id":deleted["commit_id"],"idempotency_key":"restore-ticket"});
    assert_eq!(ws.undo(&alice(), &undo)["status"], "accepted");
    assert!(!ws.can_read_asset(&bob(), pdf.as_str().unwrap()).unwrap());
}

#[test]
fn authorized_live_changes_invalidate_entities_without_names_or_selectors() {
    let env = env();
    let id = project(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    ok(
        &mut ws,
        &alice(),
        json!([source(),{"op":"entity.create","type_id":"buckyos.dir","entity_id":"files","parent_id":"data","order_key":"r","payload":{"meta":{"private":true}}}]),
    );
    ws.grant(&alice(), "bob", None, &caps(&["read"])).unwrap();
    let before = ws.head_seq;
    let pdf = ws.stage_asset(&alice(), b"%PDF-1.7\nticket").unwrap()["object_id"].clone();
    let mut obj = order();
    obj["documents"] = json!([{"kind":"receipt","object":pdf,"name":"secret.pdf"}]);
    ok(
        &mut ws,
        &alice(),
        json!([
            {"op":"dir.set_member","entity_id":"files","name":"secret.pdf","member":{"kind":"file","object_id":pdf},"expect":{"rev":0}},
            {"op":"dir.set_member","entity_id":"files","name":"copy.pdf","member":{"kind":"file","object_id":pdf},"expect":{"rev":0}},
            insert("private-row",&obj,None)
        ]),
    );
    let seq = ws.head_seq;
    let current = ws.checkpoint(&alice()).unwrap();
    let reference = json!({"workspace_id":id,"entity_id":"files","mode":"fixed","version":{"epoch":ws.epoch,"seq":current.seq}});
    assert!(ws.resolve(&bob(), Some(&reference), None).is_err());
    let changes = |ws: &aiworkspace_store::Workspace, caller: &Caller, ops| {
        ws.get_changes(caller, &ws.epoch, before, 10, ops).unwrap()["changes"][0].clone()
    };
    let notify = |ws: &aiworkspace_store::Workspace, caller: &Caller| {
        ws.get_changes_filtered(caller, &ws.epoch, before, 10, aiworkspace_store::ChangeDetail::Full, true)
            .unwrap()["changes"][0]
            .clone()
    };
    assert_eq!(changes(&ws, &bob(), false), json!({"seq":seq}));
    assert_eq!(notify(&ws, &bob()), json!({"seq":seq}));
    for entity in ["files", "orders"] {
        ws.grant(&alice(), "bob", Some(entity), &caps(&["read"]))
            .unwrap();
    }
    let live = changes(&ws, &bob(), false);
    assert_eq!(notify(&ws, &bob()), live);
    assert_eq!(
        notify(&ws, &Caller::agent_of("did:bns:alice", "alice")),
        json!({"seq":seq})
    );
    assert_eq!(live.as_object().unwrap().len(), 2);
    let touched = live["touched"].as_array().unwrap();
    assert_eq!(touched.len(), 2);
    for (entry, entity) in touched.iter().zip(["files", "orders"]) {
        assert_eq!(entry.as_object().unwrap().len(), 3);
        assert_eq!(entry["entity_id"], entity);
        assert!(entry["change"].is_string());
        assert_eq!(entry["rev"], seq);
    }
    assert_eq!(changes(&ws, &bob(), true), json!({"seq":seq}));
    assert_eq!(
        changes(&ws, &Caller::agent_of("did:bns:alice", "alice"), false),
        json!({"seq":seq})
    );
    assert!(ws.resolve(&bob(), Some(&reference), None).is_ok());
    let mut foreign = reference.clone();
    foreign["workspace_id"] = json!("other-workspace");
    assert!(ws.resolve(&bob(), Some(&foreign), None).is_err());
    for entity in ["files", "orders"] {
        ws.revoke(&alice(), "bob", Some(entity)).unwrap();
    }
    assert_eq!(changes(&ws, &bob(), false), json!({"seq":seq}));
    assert_eq!(notify(&ws, &bob()), json!({"seq":seq}));
    assert!(ws.resolve(&bob(), Some(&reference), None).is_err());
}
