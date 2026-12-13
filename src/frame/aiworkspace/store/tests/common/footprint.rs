use aiworkspace_store::{Caller, CallerClass};
use super::common::alice;
use serde_json::{json, Value};

pub fn author() -> Caller {
    let mut who = alice();
    who.class = CallerClass::Account {
        restricted: false,
        did: Some("did:bns:alice".into()),
        groups: vec![],
    };
    who
}

pub fn create() -> Value {
    let mut fields = aiworkspace_core::standard::FOOTPRINT_FIELDS
        .iter()
        .map(|(id, ty)| {
            let mut d = json!({"field_id":id,"name":id,"type":ty.as_str()});
            if *id == "added_by" {
                d["submitter"] = json!(true);
                d["once"] = json!(false);
            }
            if *id == "kind" || *id == "attribution" {
                let ids = if *id == "kind" {
                    ["arrive", "leave", "checkin"]
                } else {
                    ["self", "signed", "unverified"]
                };
                d["options"] = json!(ids.map(|k| json!({"option_id":k,"label":k})));
            }
            d
        })
        .collect::<Vec<_>>();
    fields.push(json!({"field_id":"custom","name":"Custom","type":"text"}));
    json!({"op":"entity.create","type_id":"buckyos.table-source","entity_id":"foot","parent_id":"data","order_key":"x","name":"Footprints","schema_id":"buckyos.footprint@1","payload":{"title_field_id":"title","fields":fields}})
}

pub fn put(kind: &str, t: i64) -> Value {
    json!({"op":"table.put_footprint","source_id":"foot","object":{"v":1,"kind":kind,"actor":"did:bns:alice","visit_id":"0".repeat(32),"place":{"name":"A"},"occurred_at_ms":t},"expect":"absent"})
}
