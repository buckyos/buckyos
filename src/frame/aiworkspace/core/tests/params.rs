use aiworkspace_core::model::*;
use aiworkspace_core::testkit::MemWorkspace;
use serde_json::{json, Value};

fn sessions() -> MemWorkspace {
    let mut ws = MemWorkspace::new();
    ws.ok(json!([
        {"op":"entity.create","entity_id":"folder","type_id":TYPE_CONTAINER,"parent_id":CANVAS_CONTENT_ID,"order_key":"a",
          "payload":{"kind":"folder","system":"surface_content","surface_id":"s"}},
        {"op":"entity.create","entity_id":"s","type_id":TYPE_CONTAINER,"parent_id":SURFACES_ID,"order_key":"a",
          "payload":{"kind":"surface","layout":{"mode":"free"},"content_folder_id":"folder","config":{"params":{
            "definitions":[{"id":"session","title":"场次","type":"number","options":[1,2],"default":1}],"defaults":{"session":2}}}}},
        {"op":"entity.create","entity_id":"sessions","type_id":TYPE_TABLE,"parent_id":DATA_ID,"order_key":"b",
          "payload":{"fields":[{"field_id":"session","type":"number","name":"场次"},{"field_id":"owner","type":"person","name":"成员"}]}},
        {"op":"table.insert_records","source_id":"sessions","records":[
          {"record_id":"a1","values":{"session":1,"owner":"alice"}},
          {"record_id":"a2","values":{"session":2,"owner":"alice"}},
          {"record_id":"b2","values":{"session":2,"owner":"bob"}}]},
        {"op":"entity.create","entity_id":"v","type_id":TYPE_CELL,"parent_id":"s","order_key":"a","placement":{"x":0,"y":0,"w":320,"h":200},
          "payload":{"view":{"type":"table"},"source_ref":{"entity_id":"sessions"},"filter":{"op":"and","args":[
            {"op":"cmp","field_id":"session","operator":"eq","value":{"$param":"session"}},
            {"op":"cmp","field_id":"owner","operator":"eq","value":{"$viewer":true}}
          ]}}}
    ]));
    ws
}

#[test]
fn parameters_are_typed_and_bounded() {
    let defs = aiworkspace_core::params::definitions;
    assert!(defs(&json!({"definitions":[{"id":"x","type":"person","default":{"$viewer":true}}]})).is_ok());
    assert!(defs(&json!({"definitions":[{"id":"x","type":"number","default":{"$viewer":true}}]})).is_err());
    assert!(defs(&json!({"definitions":[{"id":"x","type":"text"},{"id":"x","type":"text"}]})).is_err());
    let many: Vec<Value> = (0..9).map(|n| json!({"id":format!("p{n}"),"type":"date"})).collect();
    assert!(defs(&json!({"definitions":many})).is_err());
}

#[test]
fn parameter_control_and_selectors_only_raise_affected_content() {
    use aiworkspace_core::canonical::{chunk_id, file_object, named_object};
    use aiworkspace_core::materialize::{materialize, ObjectSink};
    struct Sink;
    impl ObjectSink for Sink {
        fn put_object(&mut self, t: &str, text: &str) -> aiworkspace_core::WsResult<String> {
            Ok(named_object(t, &serde_json::from_str(text).unwrap())?.0)
        }
        fn put_file(&mut self, bytes: &[u8]) -> aiworkspace_core::WsResult<String> {
            Ok(file_object(bytes.len() as u64, &chunk_id(bytes))?.0)
        }
    }
    let version = |ws: &MemWorkspace| materialize(&ws.store, &mut Sink, &|_| Ok(true), &mut |_, _| None).unwrap().format_version;
    let mut ws = sessions();
    assert_eq!(version(&ws), FORMAT_PARAMS);
    assert!(format_supported("1.3"));
    assert_eq!(version(&MemWorkspace::new()), BASE_FORMAT);
    ws.ok(json!([
        {"op":"entity.create","entity_id":"bar","type_id":TYPE_CONTAINER,"parent_id":"s","order_key":"b",
            "placement":{"x":0,"y":0,"w":560,"h":60},"payload":{"kind":"params","layout":{"mode":"data"}}},
        {"op":"entity.create","entity_id":"map","type_id":TYPE_CONTAINER,"parent_id":"s","order_key":"c",
            "placement":{"x":0,"y":0,"w":520,"h":330},"payload":{"kind":"map","config":{"day":{"$param":"session"}},
                "bindings":{"stops":{"entity_id":"sessions","selector":{"kind":"table_view","cell_id":"v"}}}}}
    ]));
    let bad = ws.fail(json!([{"op":"entity.set_props","entity_id":"map","key":"config","props":{"day":{"$param":"missing"}}}]));
    assert!(bad.to_string().contains("PARAM_UNKNOWN"), "{bad}");
    let bad = ws.fail(json!([{"op":"entity.set_props","entity_id":"map","key":"bindings","props":{"stops":{"entity_id":"sessions","selector":{"kind":"table_view","cell_id":"bar"}}}}]));
    assert!(bad.to_string().contains("not a view"), "{bad}");
}

#[test]
fn existing_directory_and_quick_params_keep_their_old_format() {
    let ws = sessions();
    let mut cell = ws.store.entity("v").unwrap().unwrap();
    cell.payload.remove("filter");
    cell.payload.insert("view".into(), json!({"type":"directory"}));
    cell.payload.insert(
        "config".into(),
        json!({
            "presets":[{"id":"mine","filter":{"op":"cmp","field_id":"added_by","operator":"eq","value":{"$viewer":true}}}],
            "wall_filter":{"op":"cmp","field_id":"day","operator":"eq","value":{"$param":"day"}}
        }),
    );
    assert!(!aiworkspace_core::params::requires_format(&cell));
    let mut s = ws.store.entity("s").unwrap().unwrap();
    s.payload.insert(
        "config".into(),
        json!({"params":{"day":"all","group":"","schedule":{}},"quick":{"items":[{"field":{"$param":"day"}}]}}),
    );
    assert!(!aiworkspace_core::params::requires_format(&s));
    assert!(aiworkspace_core::params::requires_format(&ws.store.entity("v").unwrap().unwrap()));
}

#[test]
fn extensions_only_set_declared_and_exposed_parameters() {
    use aiworkspace_core::params::validate_exposed;
    let defs = json!({"definitions":[{"id":"session","type":"number","options":[1,2],"expose":true},{"id":"owner","type":"person"}]});
    for bad in [json!({"session":"1"}), json!({"session":3}), json!({"session":1,"owner":"bob"}), json!({"ghost":null}), json!({"$viewer":true})] {
        assert!(validate_exposed(&defs, &bad).is_err());
    }
    assert!(validate_exposed(&defs, &json!({"session":2})).is_ok());
    assert!(validate_exposed(&defs, &json!({"session":null})).is_ok());
}
