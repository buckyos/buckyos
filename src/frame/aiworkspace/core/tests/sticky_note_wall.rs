use aiworkspace_core::access::Access;
use aiworkspace_core::model::*;
use aiworkspace_core::plan::plan_commit;
use aiworkspace_core::replica::{changes_to_rows, state_digest, Replica};
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};

fn pages() -> Value {
    json!([
        {"op":"entity.create","entity_id":"content","type_id":TYPE_CONTAINER,"parent_id":CANVAS_CONTENT_ID,"order_key":"a","payload":{"kind":"folder"}},
        {"op":"entity.create","entity_id":"page","type_id":TYPE_CONTAINER,"parent_id":SURFACES_ID,"order_key":"a",
            "payload":{"kind":"surface","content_folder_id":"content","layout":{"mode":"flow"},"config":{"default_note_wall":{"entity_id":"wall"}}}},
        {"op":"entity.create","entity_id":"wall","type_id":TYPE_CONTAINER,"parent_id":"page","order_key":"a",
            "payload":{"kind":"sticky-note-wall"},"placement":{"x":0,"y":0,"w":800,"h":600,"viewport":{"device":"phone","anchor":"top-left","fill":"primary","w":800,"h":600}}},
        {"op":"entity.create","entity_id":"second","type_id":TYPE_CONTAINER,"parent_id":"page","order_key":"b","payload":{"kind":"sticky-note-wall"}}
    ])
}

fn annotation(id: &str, mut payload: Value) -> Value {
    payload["kind"] = json!("note");
    json!({"op":"entity.create","entity_id":id,"type_id":TYPE_ANNOTATION,"parent_id":"content","order_key":"n","payload":payload})
}

fn card(id: &str, note: &str, wall: &str, slot: &str) -> Value {
    json!({"op":"entity.create","entity_id":id,"type_id":TYPE_CELL,"parent_id":wall,"order_key":"n",
        "payload":{"view":{"type":"note","version":2},"source_ref":{"entity_id":note},"slot":slot},
        "placement":{"x":"auto","y":"auto","w":176,"h":192}})
}

fn pin(id: &str, rev: u64) -> Value {
    json!({"op":"tree.move","entity_id":id,"new_parent_id":"wall","order_key":"z","slot":null,
        "placement":{"x":0.42,"y":0.98,"w":176,"h":192,"slot_hint":"s0"},"expect":{"rev":rev}})
}

fn set(id: &str, key: &str, value: Value, rev: u64) -> Value {
    json!({"op":"entity.set_keys","entity_id":id,"keys":[{"key":key,"value":value,"expect":{"rev":rev}}]})
}

fn canvas_note(source: &str) -> Value {
    json!({"op":"entity.create","entity_id":"paper","type_id":TYPE_CELL,"parent_id":"page","order_key":"z",
        "payload":{"view":{"type":"note","version":2},"source_ref":{"entity_id":source}}})
}

#[test]
fn canvas_notes_can_be_placed_before_typing_and_cleared_again() {
    let mut ws = MemWorkspace::new();
    ws.ok(pages());
    let blank = annotation("draft", json!({"body":"","style":{"look":"sticky"}}));
    let inserted = ws.ok(json!([blank,canvas_note("draft")]));
    let typed = ws.ok(json!([set("draft","body",json!("First line"),inserted)]));
    let cleared = ws.ok(json!([set("draft","body",json!(""),typed)]));
    assert_eq!(ws.store.entities["draft"].payload["body"], "");
    assert!(ws.undo(cleared).is_ok());
    assert_eq!(ws.store.entities["draft"].payload["body"], "First line");
    assert!(ws.store.entities["paper"].alive());
}

#[test]
fn offline_edits_can_depend_on_a_pending_blank_note() {
    let mut ws = MemWorkspace::new();
    ws.ok(pages());
    let mut replica = Replica::new("alice", "ws_test", "ep_test", ws.store, ws.head_seq, 1);
    let request = |key: &str, ops: Value| json!({"workspace_id":"ws_test","epoch":"ep_test",
        "protocol_version":PROTOCOL_VERSION,"idempotency_key":key,"operations":ops});
    let inserted = replica.submit_local(&request("place", json!([annotation("n",json!({"body":""})),canvas_note("n")])));
    assert_eq!(inserted["status"], "saved_locally");
    let rev = inserted["provisional_seq"].as_u64().unwrap();
    let edited = replica.submit_local(&request("type", json!([set("n","body",json!("Offline"),rev)])));
    assert_eq!(edited["status"], "saved_locally");
    replica.rebuild();
    assert_eq!(replica.working.entities["n"].payload["body"], "Offline");
    assert!(!replica.confirmed.entities.contains_key("n"));
}

#[test]
fn a_blank_canvas_display_cannot_bypass_wall_or_notification_validation() {
    let mut ws = MemWorkspace::new();
    ws.ok(pages());
    let display = canvas_note("n");
    let wall = card("post","n","wall","s0");
    let blank = annotation("n",json!({"body":"  "}));
    ws.fail(json!([blank,wall]));
    ws.fail(json!([blank,display,wall]));
    ws.fail(json!([annotation("n",json!({"body":"","notify_all":true})),display]));
    let posted = ws.ok(json!([annotation("n",json!({"body":"Visible"})),display,wall]));
    ws.fail(json!([set("n","body",json!(""),posted)]));
}

#[test]
fn walls_only_hold_explicit_discussion_roots() {
    let mut ws = MemWorkspace::new();
    let mut missing = pages();
    missing[1]["payload"]["config"]["default_note_wall"]["entity_id"] = json!("not-a-wall");
    ws.fail(missing);
    ws.ok(pages());
    ws.fail(json!([set("page", "config", json!({"default_note_wall":{"entity_id":"content"}}), 1)]));
    ws.ok(json!([
        annotation("n", json!({"body":"Root"})),
        annotation("reply", json!({"target":{"entity_id":"n"},"body":"Reply"})),
        annotation("like", json!({"target":{"entity_id":"n"},"like":true})),
        card("a", "n", "wall", "s0"), card("b", "n", "second", "s0")
    ]));
    assert_eq!(ws.store.entities["wall"].payload["layout"], json!({"mode":"free"}));
    assert_eq!(ws.fail(json!([card("dupe", "n", "wall", "s1")]))["sub_code"], "DUPLICATE_NOTE");
    for source in ["reply", "like", "content"] {
        ws.fail(json!([card("bad", source, "wall", "s1")]));
    }
    ws.fail(json!([card("bad", "n", "a", "s1")]));
    ws.fail(json!([set("a","view",json!({"type":"shape"}), 2)]));
    ws.fail(json!([set("a","source_ref",json!({"entity_id":"reply"}), 2)]));
    ws.fail(json!([set("a","slot",json!("s2"), 2)]));
    ws.fail(json!([set("n","target",json!({"entity_id":"reply"}), 0)]));
    ws.fail(json!([{"op":"entity.create","type_id":TYPE_CONTAINER,"entity_id":"group","parent_id":"wall","order_key":"b","payload":{"kind":"group"}}]));
    ws.fail(json!([{"op":"entity.create","type_id":TYPE_CELL,"entity_id":"label","parent_id":"wall","order_key":"b","payload":{"view":{"type":"label"}}}]));
    ws.ok(json!([{"op":"entity.delete","entity_id":"a","expect":{"rev":2}}]));
    assert!(ws.store.entities["n"].alive());
    assert!(ws.store.entities["reply"].alive());
    let deleted = ws.ok(json!([{"op":"entity.delete","entity_id":"b","expect":{"rev":2}}]));
    for id in ["n","reply","like"] { assert!(!ws.store.entities[id].alive()); }
    assert!(ws.undo(deleted).is_ok());
    for id in ["n","reply","like","b"] { assert!(ws.store.entities[id].alive()); }
}

#[test]
fn removing_an_unowned_v1_display_and_deleting_the_thread_are_separate() {
    let mut ws = MemWorkspace::new();
    ws.ok(pages());
    let created = ws.ok(json!([
        annotation("n",json!({"body":"Root"})),
        annotation("message",json!({"body":"Reply","target":{"entity_id":"n"}}))
    ]));
    let mut legacy = card("a","n","wall","s0");
    legacy["payload"]["view"]["version"] = json!(1);
    let displayed = ws.ok(json!([legacy]));
    ws.ok(json!([{"op":"entity.delete","entity_id":"a","expect":{"rev":displayed}}]));
    for id in ["n","message"] { assert!(ws.store.entities[id].alive()); }
    let removed = ws.ok(json!([{"op":"entity.delete","entity_id":"n","expect":{"rev":created}}]));
    for id in ["n","message"] { assert!(!ws.store.entities[id].alive()); }
    assert!(ws.undo(removed).is_ok());
    for id in ["n","message"] { assert!(ws.store.entities[id].alive()); }
}

#[test]
fn slot_and_revision_conflicts_preserve_both_posts() {
    let mut ws = MemWorkspace::new();
    ws.ok(pages());
    let a = ws.ok(json!([annotation("first",json!({"body":"first"})), card("a","first","wall","s0")]));
    let mut unversioned = pin("a", a);
    unversioned.as_object_mut().unwrap().remove("expect");
    ws.fail(json!([unversioned]));
    ws.fail(json!([{"op":"tree.place","entity_id":"a","order_key":"z"}]));
    for slot in ["s00","s100000","sx","0","s1-2"] {
        ws.fail(json!([annotation("invalid",json!({"body":"!"})),card("invalid-cell","invalid","wall",slot)]));
    }
    for (key, value) in [("x",json!("auto")), ("x",json!(1.01)), ("y",json!(-0.1)), ("slot_hint",json!("s01"))] {
        let mut invalid = pin("a", a);
        invalid["placement"][key] = value;
        ws.fail(json!([invalid]));
    }
    let other = json!([annotation("other",json!({"body":"other"})), card("b","other","wall","s0")]);
    assert_eq!(ws.fail(other.clone())["sub_code"], "SLOT_CONFLICT");
    assert!(!ws.store.entities.contains_key("other"));
    let fixed = ws.ok(json!([pin("a", a)]));
    let before = ws.store.edges["a"].clone();
    ws.ok(other);
    assert_eq!(ws.undo(fixed).err().unwrap().to_json()["sub_code"], "SLOT_CONFLICT");
    assert_eq!(before, ws.store.edges["a"]);
    assert_eq!(ws.fail(json!([pin("a", a)]))["status"], "conflict");
    let moved = ws.ok(json!([{"op":"tree.place","entity_id":"a","placement":{"x":0.8,"y":2,"w":176,"h":192,"slot_hint":"s0"},"expect":{"rev":fixed}}]));
    let b = ws.store.edges["b"].clone();
    ws.ok(json!([{"op":"tree.move","entity_id":"a","new_parent_id":"wall","slot":"s1","order_key":"z",
        "placement":{"x":"auto","y":"auto","w":176,"h":192},"expect":{"rev":moved}}]));
    assert_eq!(ws.store.edges["b"], b);
    assert_eq!(ws.store.entities["b"].payload["slot"], "s0");
    assert_eq!(ws.store.entities["a"].payload["slot"], "s1");
    assert_eq!(ws.store.entities["first"].content_rev, a);
}

#[test]
fn immutable_reactions_require_a_valid_note_and_item_and_survive_replay() {
    let mut ws = MemWorkspace::new();
    ws.ok(pages());
    for payload in [json!({}), json!({"body":"  "}), json!({"body":"a","checklist":[]}), json!({"body":"a","checklist":[{"id":"a","text":"a"},{"id":"a","text":"b"}]}),
        json!({"body":"文".repeat(4001)}), json!({"notify_all":1}), json!({"like":true}), json!({"reaction_order":42}),
        json!({"image_ref":{"entity_id":"page"}}), json!({"image_ref":{"entity_id":"secret","workspace_id":"other"}})] {
        ws.fail(json!([annotation("bad",payload)]));
    }
    ws.ok(json!([annotation("note",json!({"body":"文".repeat(4000),"checklist":[{"id":"a","text":"book"}]})), card("a","note","wall","s0")]));
    for mut payload in [json!({"check":{"id":"a","checked":"false"}}), json!({"check":{"id":"b","checked":true}}),
        json!({"like":1}), json!({"like":true,"check":{"id":"a","checked":true}}), json!({"like":false,"body":"text"})] {
        payload["target"] = json!({"entity_id":"note"});
        ws.fail(json!([annotation("bad",payload)]));
    }
    let env = ws.env("bob", "human", None, false);
    let access = Access::full("bob");
    let commit = MemWorkspace::request(json!([annotation("like", json!({"target":{"entity_id":"note"},"like":true})),
        annotation("checked",json!({"target":{"entity_id":"note"},"check":{"id":"a","checked":true}})), pin("a", 2)]));
    let mut replica = Replica::new("bob", &commit.workspace_id, &commit.epoch, ws.store.clone(), ws.head_seq, 2);
    let queued = replica.submit_local(&json!({"workspace_id":commit.workspace_id,"epoch":commit.epoch,"protocol_version":commit.protocol_version,
        "idempotency_key":commit.idempotency_key,"operations":commit.operations}));
    assert_eq!(queued["status"],"saved_locally","{queued}");
    assert!(replica.working.entities["like"].payload["like"].as_bool().unwrap());
    assert!(!replica.confirmed.entities.contains_key("like"));
    let changes = plan_commit(&ws.store, &commit, &env, &access).map_err(|e| e.to_json()).unwrap().overlay.into_changes();
    let rows = changes_to_rows(&changes).unwrap();
    let response = replica.apply_remote(&[json!({"seq":env.seq,"idempotency_key":commit.idempotency_key,"rows":rows})]).unwrap();
    assert_eq!(response["pending"], json!([]));
    ws.store.apply(changes);
    ws.head_seq = env.seq;
    assert_eq!(state_digest(&replica.confirmed).unwrap(), state_digest(&ws.store).unwrap());
    assert_eq!(state_digest(&replica.working).unwrap(), state_digest(&ws.store).unwrap());
    assert_eq!(replica.confirmed.entities["like"].payload["author"],"bob");
    ws.fail(json!([set("like","like",json!(false),env.seq)]));
    ws.fail(json!([set("checked","target",json!({"entity_id":"like"}),env.seq)]));
    ws.fail(json!([set("checked","reaction_order",json!(4),env.seq)]));
}
