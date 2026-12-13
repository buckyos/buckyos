mod common;
use aiworkspace_store::Caller;
use common::*;
use serde_json::{json, Value};

#[test]
fn location_is_one_per_reader_and_map_for_24_hours() {
    let env = env();
    let id = project(&env);
    {
        let handle = env.svc.workspace(&id).unwrap();
        let mut ws = handle.lock().unwrap();
        for name in ["one", "two"] {
            ok(&mut ws, &alice(), json!([{
                "op": "entity.create", "entity_id": name, "type_id": "buckyos.container", "parent_id": "surface-main", "order_key": name,
                "payload": {"kind":"map","layout":{"mode":"data"}}
            }]));
        }
        let head = ws.head_seq;
        assert!(ws.map_locations(&bob(), "one", None).is_err());
        assert!(ws.map_locations(&alice(), "surface-main", None).is_err());
        ws.grant(&alice(), "bob", None, &caps(&["read"])).unwrap();
        let share = json!({"principal":"alice","lat":10,"lon":15,"shared_ms":1,"avatar":"https://example.org/track"});
        let first = ws.map_locations(&bob(), "one", Some(&share)).unwrap();
        assert_eq!(first["locations"][0]["principal"], "bob");
        assert_eq!(first["locations"][0]["shared_ms"], T0);
        assert!(first["locations"][0]["avatar"].is_null());
        assert!(ws.map_locations(&bob(), "one", Some(&json!({"lat":90.1,"lon":0}))).is_err());
        assert!(ws.map_locations(&bob(), "one", Some(&json!({"lat":0,"lon":181}))).is_err());
        assert!(ws.map_locations(&bob(), "one", Some(&json!({"lat":0}))).is_err());
        assert!(ws.map_locations(&Caller::service("bob"), "one", Some(&Value::Null)).is_err());
        assert_eq!(ws.map_locations(&alice(), "two", None).unwrap()["locations"], json!([]));
        env.advance(1000);
        ws.map_locations(&bob(), "one", Some(&json!({"lat":0,"lon":-18}))).unwrap();
        ws.map_locations(&alice(), "one", Some(&share)).unwrap();
        assert_eq!(ws.map_locations(&bob(), "one", None).unwrap()["locations"].as_array().unwrap().len(), 2);
        ws.map_locations(&alice(), "one", Some(&Value::Null)).unwrap();
        assert_eq!(ws.head_seq, head);
        assert_eq!(ws.get_user_state(&bob()).unwrap()["entries"], json!({}));
        ws.revoke(&alice(), "bob", None).unwrap();
        assert!(ws.map_locations(&bob(), "one", None).is_err());
        ws.grant(&alice(), "public", None, &caps(&["read"])).unwrap();
        assert!(ws.map_locations(&Caller::anonymous(), "one", Some(&share)).is_err());
        assert!(ws.map_locations(&Caller::anonymous(), "one", Some(&Value::Null)).is_err());
        ws.acl_set(&alice(), &json!([{ "subject": "@guest", "resource": "two", "deny": ["read"] }])).unwrap();
        assert!(ws.map_locations(&Caller::anonymous(), "two", None).is_err());
    }
    let env = env.reopen();
    let handle = env.svc.workspace(&id).unwrap();
    let mut ws = handle.lock().unwrap();
    env.advance(86_399_999);
    let public = ws.map_locations(&Caller::anonymous(), "one", None).unwrap();
    assert_eq!(public["can_share"], false);
    assert_eq!(public["locations"].as_array().unwrap().len(), 1);
    assert_eq!(public["locations"][0]["lon"], -18.0);
    env.advance(1);
    assert_eq!(ws.map_locations(&alice(), "one", None).unwrap()["locations"], json!([]));
    ws.release_expired().unwrap();
    env.advance(-1000);
    assert_eq!(ws.map_locations(&alice(), "one", None).unwrap()["locations"], json!([]));
}
