//! Scene templates over the real service (notepads/aiws-scene-template-schema-todo.md §5 item 2): a team-trip-like
//! template with its data declaration installs into the library, tells what its data is (`ext.template_schema`), and a
//! creation with complete data puts the people into the group, the places and the tips into their tables and the
//! summary into its placeholders — without a wish or a model. Data that does not fit creates nothing and names every
//! problem; parameters are checked by their declared types; a manifest 6 package still installs and creates.

#[path = "common/wishkit.rs"]
mod wishkit;
use serde_json::{json, Value};
use wishkit::*;

const TEAM_TRIP: &str = "https://ndn.buckyos.org/schemas/team-trip/v0.json";

async fn workspace(srv: &mut Srv, title: &str) -> String {
    srv.ws = String::new();
    let ws = srv.rpc("ws.create", json!({ "title": title })).await["workspace_id"].as_str().unwrap().to_string();
    srv.ws = ws.clone();
    ws
}

fn table(id: &str, order: &str, fields: &[&str]) -> Value {
    let fields: Vec<Value> = fields.iter().map(|f| json!({ "field_id": f, "name": f, "type": if matches!(*f, "lat" | "lon") { "number" } else { "text" } })).collect();
    json!({ "op": "entity.create", "entity_id": id, "type_id": "buckyos.table-source", "parent_id": "data", "order_key": order, "payload": { "fields": fields } })
}

/// The source of the template: a Surface with a table view of the summary, the places, the tips, and the
/// companions group of the permission design.
async fn trip_source(srv: &mut Srv) -> String {
    let ws = workspace(srv, "Trip source").await;
    srv.commit(json!([
        { "op": "entity.create", "entity_id": "sf-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "a", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "sf", "title": "s" } },
        { "op": "entity.create", "entity_id": "sf", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a", "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "Trip to {{data:/destination/name}}", "content_folder_id": "sf-content" } },
        table("summary", "a", &["text", "team"]),
        table("places", "b", &["title", "address", "lat", "lon", "category"]),
        table("tips", "c", &["who", "kind", "text"]),
        { "op": "table.insert_records", "source_id": "summary", "records": [{ "record_id": "s1", "values": { "text": "{{data:/destination/name}}, {{data:/dates/start_date}} – {{data:/dates/end_date}}", "team": "{{params.team_name}}" } }] },
        { "op": "table.insert_records", "source_id": "places", "records": [{ "record_id": "old", "values": { "title": "an example place" } }] },
        { "op": "entity.create", "entity_id": "summary-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "a", "placement": { "x": 0, "y": 0, "w": 240, "h": 120 },
          "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "summary" }, "title": "{{data:/destination/name}} trip" } },
        { "op": "entity.create", "entity_id": "places-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "b", "placement": { "x": 0, "y": 200, "w": 240, "h": 120 },
          "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "places" } } },
        { "op": "entity.create", "entity_id": "tips-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "c", "placement": { "x": 0, "y": 400, "w": 240, "h": 120 },
          "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "tips" } } },
    ])).await;
    srv.rpc("acl.set_group", json!({ "group_id": "companions", "title": "Companions" })).await;
    ws
}

fn schemas() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../publish/schemas/team-trip/v0.json");
    json!([serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap()])
}

fn spec() -> Value {
    json!({ "id": "team-trip", "title": "Team trip", "category": "workspace", "schemas": schemas(), "reset": { "tables": ["places"] },
            "params": { "team_name": { "type": "string", "title": "Team", "default": "Our team" }, "budget": { "type": "number" } },
            "data": { "schema": TEAM_TRIP,
                      "wizard": { "steps": [{ "title": "Where and when", "fields": ["/destination", "/dates"] }, { "title": "Who goes", "fields": ["/members", "/notes"] }, { "title": "Where we stay", "fields": ["/lodging"] }] },
                      "bindings": [
                          { "from": "/members", "to": "group", "group": "companions" },
                          { "from": "/lodging", "to": "table", "table": "places", "fields": { "title": "/name", "address": "/address", "lat": "/geo/lat", "lon": "/geo/lon", "category": { "const": "lodging" } } },
                          { "from": "/notes", "to": "table", "table": "tips", "fields": { "who": "/member", "kind": "/kind", "text": "/text" } }
                      ] } })
}

fn trip() -> Value {
    json!({
        "destination": { "name": "Kyoto", "country": "JP", "geo": { "lat": 34.9858, "lon": 135.7588 } },
        "dates": { "start_date": "2027-04-03", "end_date": "2027-04-07" },
        "members": [{ "name": "Maya", "user_id": "maya" }, { "name": "Tom", "did": "did:bns:tom" }, { "name": "Grandma Sato" }],
        "notes": [{ "member": "Tom", "kind": "diet", "text": "No shellfish" }, { "member": "Grandma Sato", "kind": "mobility", "text": "Avoid long stairs" }],
        "lodging": [{ "name": "Hotel Granvia", "address": "Karasuma-dori", "geo": { "lat": 34.9853, "lon": 135.7588 } }, { "name": "Ryokan Yoshida-sanso" }]
    })
}

fn count(v: &Value) -> usize {
    v["workspaces"].as_array().map_or(0, Vec::len)
}

#[test]
fn a_scene_template_from_install_to_a_bound_workspace() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let source = trip_source(&mut srv).await;

        // export: the schema documents come along (the system's too), the item carries data
        let ex = srv.rpc("ext.export_template", json!({ "surfaces": ["sf"], "template": spec() })).await;
        let paths: Vec<&str> = ex["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
        for doc in ["team-trip", "party", "place", "date-range"] {
            let file = format!("templates/team-trip/schemas/ndn.buckyos.org_schemas_{doc}_v0.json");
            assert!(paths.contains(&file.as_str()), "{file} in {paths:?}");
        }
        assert_eq!(ex["template"]["data"]["schema"], TEAM_TRIP, "{ex}");
        assert!(paths.contains(&"templates/team-trip/permissions.json"));
        let bad = srv.rpc("ext.export_template", json!({ "workspace_id": source, "surfaces": ["sf"], "template": { "id": "x", "title": "X", "category": "workspace", "schemas": schemas(), "data": { "schema": TEAM_TRIP, "bindings": [{ "from": "/lodging", "to": "table", "table": "nothing", "fields": { "title": "/name" } }] } } })).await;
        assert_eq!(bad["error"]["code"], "INVALID_OPERATION", "{bad}");
        let bad = srv.rpc("ext.export_template", json!({ "workspace_id": source, "surfaces": ["sf"], "template": { "id": "x", "title": "X", "category": "canvas", "data": { "schema": TEAM_TRIP } } })).await;
        assert_eq!(bad["error"]["code"], "INVALID_OPERATION", "only a workspace template takes data: {bad}");

        // install: manifest 7, the list names the schema by URL and title
        let inst = srv.rpc("ext.install", json!({ "from": { "workspace_id": source, "templates": [{ "surfaces": ["sf"], "template": spec() }] }, "package": { "name": "trip-kit", "version": "1.0.0" } })).await;
        assert_eq!(inst["templates"], json!(["team-trip"]), "{inst}");
        let info = srv.rpc("ws.get_info", json!({"workspace_id":source})).await;
        let no_theme = srv.rpc("ext.add_from_template", json!({"workspace_id":source,"pkg_id":"trip-kit","template_id":"team-trip",
            "parent_id":"data","theme_only":true,"expect_theme_rev":0})).await;
        assert_eq!(no_theme["error"]["code"],"INVALID_OPERATION","{no_theme}");
        assert_eq!(info["head_seq"],srv.rpc("ws.get_info", json!({"workspace_id":source})).await["head_seq"]);
        let lib = srv.rpc("ext.list_library", json!({})).await;
        let pkg = lib["packages"].as_array().unwrap().iter().find(|p| p["pkg_id"] == "trip-kit").unwrap().clone();
        assert_eq!(pkg["manifest_version"], 7, "{pkg}");
        assert_eq!(pkg["templates"][0]["data"], json!({ "schema": TEAM_TRIP, "schema_obj_id": null, "title": "Team trip" }), "{pkg}");

        // what the data is: one schema to read, the documents to validate with, the wizard, the bindings
        let ts = srv.rpc("ext.template_schema", json!({ "pkg_id": "trip-kit", "template_id": "team-trip" })).await;
        assert_eq!((ts["schema"]["url"].as_str(), ts["schema"]["obj_type"].as_str(), ts["schema"]["final"].as_bool()), (Some(TEAM_TRIP), Some("team-trip"), Some(false)), "{ts}");
        assert!(ts["schema"]["obj_id"].as_str().unwrap().starts_with("cyschema:"));
        assert_eq!(ts["schema"]["documents"].as_object().unwrap().len(), 4);
        assert!(!ts["schema"]["dereferenced"].to_string().contains("$ref"), "{}", ts["schema"]["dereferenced"]);
        assert_eq!(ts["schema"]["dereferenced"]["properties"]["members"]["items"]["properties"]["user_id"]["type"], "string");
        assert_eq!(ts["data"]["wizard"]["steps"].as_array().unwrap().len(), 3);
        assert_eq!(ts["params"]["team_name"]["default"], "Our team");

        // data that does not fit: nothing is created, every problem by its pointer
        let before = count(&srv.rpc("ws.list", json!({})).await);
        let mut missing = trip();
        missing.as_object_mut().unwrap().remove("members");
        missing["dates"]["end_date"] = json!("April 7");
        let r = srv.rpc("ext.create_from_template", json!({ "pkg_id": "trip-kit", "template_id": "team-trip", "data": missing })).await;
        assert_eq!((r["error"]["code"].as_str(), r["error"]["sub_code"].as_str()), (Some("INVALID_SCHEMA"), Some("TEMPLATE_DATA_INVALID")), "{r}");
        let problems: Vec<(String, String)> = r["error"]["data"]["problems"].as_array().unwrap().iter().map(|p| (p["pointer"].as_str().unwrap().into(), p["keyword"].as_str().unwrap().into())).collect();
        assert_eq!(problems, vec![("".into(), "anyOf".into()), ("/dates/end_date".into(), "format".into())], "{r}");
        let r = srv.rpc("ext.create_from_template", json!({ "pkg_id": "trip-kit", "template_id": "team-trip" })).await;
        assert_eq!(r["error"]["sub_code"], "TEMPLATE_DATA_INVALID", "no data is empty data: {r}");
        // S9: parameters by their declared types, no unknown names
        let r = srv.rpc("ext.create_from_template", json!({ "pkg_id": "trip-kit", "template_id": "team-trip", "data": trip(), "params": { "team_name": 3, "colour": "red" } })).await;
        assert_eq!((r["error"]["code"].as_str(), r["error"]["sub_code"].as_str()), (Some("INVALID_SCHEMA"), Some("TEMPLATE_PARAMS_INVALID")), "{r}");
        assert_eq!(r["error"]["data"]["problems"].as_array().unwrap().iter().map(|p| p["pointer"].clone()).collect::<Vec<_>>(), vec![json!("/colour"), json!("/team_name")], "{r}");
        assert_eq!(count(&srv.rpc("ws.list", json!({})).await), before, "nothing was created");

        // complete data: bound mechanically, no wish and no model
        let made = srv.rpc("ext.create_from_template", json!({ "pkg_id": "trip-kit", "template_id": "team-trip", "title": "Kyoto in April", "data": trip(), "params": { "team_name": "Sato family", "budget": 3000 } })).await;
        let ws = made["workspace_id"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
        assert_eq!(made["bindings"][0], json!({ "to": "group", "group": "companions", "members": ["maya", "did:bns:tom"], "skipped": [{ "pointer": "/members/2", "name": "Grandma Sato" }] }), "{made}");
        assert_eq!((made["bindings"][1]["records"].as_u64(), made["bindings"][2]["records"].as_u64()), (Some(2), Some(2)), "{made}");
        srv.ws = ws.clone();
        let info = srv.rpc("ws.get_info", json!({})).await;
        assert_eq!(info["title"], "Kyoto in April");
        let obj_id = info["template_data"]["obj_id"].as_str().unwrap_or_else(|| panic!("{info}")).to_string();
        assert_eq!((info["template_data"]["schema"].as_str(), made["template_data"]["obj_id"].as_str()), (Some(TEAM_TRIP), Some(obj_id.as_str())), "{info}");
        assert!(obj_id.starts_with("team-trip:"), "the instance has the schema's type: {obj_id}");
        // the instance is kept by a retention set of the Workspace, and is { schema, data }
        let kept = srv.nfs.bound("alice", "objects", &format!("{ws}/template-data")).await.unwrap_or_default();
        assert!(kept.starts_with("cydir:"), "{kept}");
        use aiworkspace_core::materialize::ObjectSource;
        let objects = srv.nfs.objects().await;
        assert!(objects.get_object(&kept).unwrap().contains(&obj_id), "the retention set names the instance");
        let text = objects.get_object(&obj_id).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({ "schema": TEAM_TRIP, "data": trip() }));

        let groups = srv.rpc("acl.groups", json!({})).await;
        let companions = groups["groups"].as_array().unwrap().iter().find(|g| g["group_id"] == "companions").unwrap_or_else(|| panic!("{groups}")).clone();
        let mut members: Vec<&str> = companions["members"].as_array().unwrap().iter().map(|m| m["member"].as_str().unwrap()).collect();
        members.sort();
        assert_eq!(members, vec!["did:bns:tom", "maya"], "{companions}");

        let places = srv.records("places").await;
        let rows: Vec<Value> = places.iter().map(|r| r["values"].clone()).collect();
        assert_eq!(rows, vec![
            json!({ "title": "Hotel Granvia", "address": "Karasuma-dori", "lat": 34.9853, "lon": 135.7588, "category": "lodging" }),
            json!({ "title": "Ryokan Yoshida-sanso", "category": "lodging" }),
        ], "the example row reset, one row per place");
        let tips: Vec<Value> = srv.records("tips").await.iter().map(|r| r["values"].clone()).collect();
        assert_eq!(tips[1], json!({ "who": "Grandma Sato", "kind": "mobility", "text": "Avoid long stairs" }), "{tips:?}");
        let summary = srv.records("summary").await;
        assert_eq!(summary[0]["values"], json!({ "text": "Kyoto, 2027-04-03 – 2027-04-07", "team": "Sato family" }));
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": "summary-1" })).await["content"]["payload"]["title"], "Kyoto trip");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": "sf" })).await["content"]["payload"]["title"], "Trip to Kyoto");
        use std::sync::atomic::Ordering::SeqCst;
        assert_eq!((srv.model.calls.load(SeqCst), srv.model.complete_calls.load(SeqCst), srv.model.map_calls.load(SeqCst)), (0, 0, 0), "no model was asked");
        let runs = srv.rpc("proc.list", json!({})).await;
        assert!(runs["runs"].as_array().is_none_or(Vec::is_empty), "no wish ran: {runs}");

        // a template without data takes none
        srv.ws = source.clone();
        let plain = json!({ "id": "plain", "title": "Plain", "category": "workspace" });
        srv.rpc("ext.install", json!({ "from": { "workspace_id": source, "templates": [{ "surfaces": ["sf"], "template": plain }] }, "package": { "name": "plain-kit", "version": "1.0.0" } })).await;
        let r = srv.rpc("ext.create_from_template", json!({ "pkg_id": "plain-kit", "template_id": "plain", "data": trip() })).await;
        assert_eq!(r["error"]["code"], "INVALID_OPERATION", "{r}");
        let ts = srv.rpc("ext.template_schema", json!({ "pkg_id": "plain-kit", "template_id": "plain" })).await;
        assert_eq!(ts["data"], Value::Null);
        let plain_ws = srv.rpc("ext.create_from_template", json!({ "pkg_id": "plain-kit", "template_id": "plain" })).await;
        srv.ws = plain_ws["workspace_id"].as_str().unwrap().to_string();
        assert_eq!(srv.rpc("ws.get_info", json!({})).await["template_data"], Value::Null);
    })
}

#[test]
fn scene_setup_applies_only_to_new_workspaces_matching_the_input() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let source = trip_source(&mut srv).await;
        let form = json!({"id":"entry", "fields":["title", "address", {"group":"Location", "fields":["lat", "lon"]}], "create":["title", "address"]});
        srv.commit(json!([{"op":"entity.set_keys", "entity_id":"places", "keys":[
            {"key":"title_field_id", "value":"title", "expect":{"rev":0}},
            {"key":"config", "value":{"form":"entry", "forms":[form]}, "expect":{"rev":0}}
        ]}])).await;
        let mut template = spec();
        template["meta"] = json!({"setup":[
            {"when":"/destination/country", "equals":"FR", "omit_cells":["tips-1"], "omit_fields":{"places":["address", "lat", "lon"]}},
            {"when":"/destination/country", "equals":"JP", "defaults":{"places":{"address":"/destination/name"}}},
            {"when":"/destination/country", "equals":"US", "omit_cells":["places"]},
            {"when":"/destination/country", "equals":"DE", "omit_fields":{"places":["title"]}}
        ]});
        let installed = srv.rpc("ext.install", json!({"from":{"workspace_id":source, "templates":[{"surfaces":["sf"], "template":template}]},
            "package":{"name":"setup-kit", "version":"1.0.0"}})).await;
        assert_eq!(installed["templates"], json!(["team-trip"]), "{installed}");
        for country in ["US", "DE", "FR", "JP", ""] {
            srv.ws.clear();
            let mut data = json!({"destination":{"name":"Town"}, "members":[{"name":"Guest"}]});
            if !country.is_empty() {
                data["destination"]["country"] = json!(country);
            }
            let before = count(&srv.rpc("ws.list", json!({})).await);
            let made = srv.rpc("ext.create_from_template", json!({"pkg_id":"setup-kit", "template_id":"team-trip", "data":data})).await;
            if matches!(country, "US" | "DE") {
                assert_eq!(made["error"]["code"], "LIBRARY_PACKAGE_INVALID", "{made}");
                assert_eq!(count(&srv.rpc("ws.list", json!({})).await), before);
                continue;
            }
            srv.ws = made["workspace_id"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
            let outline = srv.rpc("doc.outline", json!({})).await;
            let contains = |id: &str| outline["entities"].as_array().unwrap().iter().any(|e| e["entity_id"] == id);
            assert_eq!(contains("tips-1"), country != "FR");
            assert!(contains("places-1"));
            assert_eq!(srv.records("tips").await.len(), 0);
            let table = srv.rpc("doc.read", json!({"entity_id":"places"})).await;
            let fields = table["content"]["fields"].as_array().unwrap();
            let edited = &table["content"]["payload"]["config"]["forms"][0];
            if country == "FR" {
                assert_eq!(fields.len(), 2);
                assert_eq!(*edited, json!({"id":"entry", "fields":["title"], "create":["title"]}));
            } else {
                assert_eq!(fields.len(), 5);
                assert_eq!(*edited, form);
            }
            srv.commit(json!([{"op":"table.insert_records", "source_id":"places", "records":[{"record_id":"new", "values":{"title":"Park"}}]}])).await;
            assert_eq!(srv.records("places").await[0]["values"]["address"].as_str(), (country == "JP").then_some("Town"));
        }
    })
}

/// S6: a package of manifest_version 6 (ver0) still installs and makes Workspaces; `data` needs 7.
#[test]
fn a_manifest_6_package_still_installs_and_data_needs_7() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let source = trip_source(&mut srv).await;
        // an `aiws` PIKG of the exported template's files under a manifest of `version`
        let package = |ex: &Value, version: u64, name: &str, tamper: Option<&str>| {
            let mut bundle: std::collections::BTreeMap<String, Vec<u8>> = std::collections::BTreeMap::new();
            for f in ex["files"].as_array().unwrap() {
                use base64::Engine;
                bundle.insert(f["path"].as_str().unwrap().to_string(), base64::engine::general_purpose::STANDARD.decode(f["base64"].as_str().unwrap()).unwrap());
            }
            if let Some(path) = tamper {
                bundle.insert(path.to_string(), br#"{"$schema":"https://json-schema.org/draft/2020-12/schema","$id":"https://ndn.buckyos.org/schemas/team-trip/v0.json","x-buckyos:obj-type":"team-trip"}"#.to_vec());
            }
            let manifest = json!({ "manifest_version": version, "purpose": "aiws", "host_api": {}, "controls": [], "workspace_templates": [ex["template"]] });
            bundle.insert("aiws-manifest.json".into(), serde_json::to_vec_pretty(&manifest).unwrap());
            let spec = aiworkspace_store::pack::PackSpec { name: name.into(), version: "1.0.0".into(), show_name: name.into(), owner: "did:bns:alice".into(), timestamp: 1_700_000_000 };
            aiworkspace_store::pack::pack(&spec, &bundle).unwrap().bytes
        };
        async fn install(srv: &Srv, bytes: Vec<u8>, key: &str) -> Value {
            let put = srv.nfs.put("alice", "exports", key, bytes).await;
            srv.cli("ext.install", json!({ "pikg": { "obj_id": put["obj_id"] } })).await
        }
        let plain = json!({ "id": "plain", "title": "Plain", "category": "workspace", "params": { "team_name": { "type": "string" } } });
        let ex = srv.rpc("ext.export_template", json!({ "surfaces": ["sf"], "template": plain })).await;
        assert!(ex["template"].get("data").is_none(), "{ex}");
        let r = install(&srv, package(&ex, 6, "old-kit", None), "old.pikg").await;
        assert_eq!(r["templates"], json!(["plain"]), "{r}");
        let made = srv.rpc("ext.create_from_template", json!({ "pkg_id": "old-kit.alice.bns.did", "template_id": "plain", "params": { "team_name": "Red" } })).await;
        assert!(made["workspace_id"].is_string(), "{made}");
        let lib = srv.rpc("ext.list_library", json!({})).await;
        assert_eq!(lib["packages"].as_array().unwrap().iter().find(|p| p["pkg_id"] == "old-kit.alice.bns.did").unwrap()["manifest_version"], 6, "{lib}");

        // the same item with data at manifest 6 is refused; at 7 it installs; a changed schema document breaks the digest
        srv.ws = source;
        let ex = srv.rpc("ext.export_template", json!({ "surfaces": ["sf"], "template": spec() })).await;
        let r = install(&srv, package(&ex, 6, "new-kit", None), "new6.pikg").await;
        assert!(r["error"]["detail"].as_str().unwrap_or("").contains("manifest_version 7"), "{r}");
        let r = install(&srv, package(&ex, 7, "new-kit", None), "new7.pikg").await;
        assert_eq!(r["templates"], json!(["team-trip"]), "{r}");
        let r = install(&srv, package(&ex, 7, "bad-kit", Some("templates/team-trip/schemas/ndn.buckyos.org_schemas_team-trip_v0.json")), "bad.pikg").await;
        assert!(r["error"]["detail"].as_str().unwrap_or("").contains("digest"), "{r}");
    })
}

async fn add_theme_to_existing_workspace(srv: &mut Srv, pkg: &str) -> std::collections::BTreeSet<String> {
    let legacy = trip_source(srv).await;
    srv.commit(json!([
        {"op":"entity.create","entity_id":"art-kyoto-hero","parent_id":"data","order_key":"x","type_id":"buckyos.container",
            "payload":{"kind":"folder","title":"User folder"}}
    ])).await;
    let acl = srv.rpc("acl.set",json!({"changes":[
        {"subject":"viewer","resource":"/","allow":["read"]},
        {"subject":"viewer","resource":"data","deny":["export"]}
    ]})).await;
    assert_eq!(acl["ok"], true, "{acl}");
    let original = srv.rpc("doc.outline", json!({})).await;
    let manual = srv.records("places").await;
    let before = srv.rpc("ws.get_info", json!({})).await;
    assert!(before["settings"]["theme"].is_null());
    let mut apply = json!({"pkg_id":pkg,"template_id":"team-trip","theme_only":true,"parent_id":"data","expect_theme_rev":0,"dry_run":true});
    let preview = srv.rpc("ext.add_from_template", apply.clone()).await;
    assert_eq!(preview["created"], false, "{}", preview["error"]);
    assert_eq!(preview["count"], 23);
    assert_eq!(preview["theme"]["variant"], "plain");
    assert_eq!(preview["previews"].as_object().unwrap().len(), 2);
    assert!(preview["previews"]["kyoto"].as_str().unwrap().starts_with("data:image/webp;base64,"));
    assert!(preview["previews"].to_string().len() <= 1024 * 1024);
    assert_eq!(before["head_seq"], srv.rpc("ws.get_info", json!({})).await["head_seq"]);
    apply["dry_run"] = json!(false);
    apply["variant"] = json!("kyoto");
    apply["expect_digest"] = json!("stale");
    assert_eq!(srv.rpc("ext.add_from_template", apply.clone()).await["error"]["code"], "REVISION_CONFLICT");
    apply["expect_digest"] = preview["digest"].clone();
    let imported = srv.rpc("ext.add_from_template", apply.clone()).await;
    assert_eq!(imported["created"], true, "{}", imported["error"]);
    assert_eq!(imported["count"], 23);
    assert_eq!(imported["ids"]["art-guide"], imported["theme"]["styles"]["placeGuide"]["background_image"]["asset"]);
    assert_eq!(imported["theme"]["variant"], "kyoto");
    assert_eq!(preview["theme"]["art"], imported["theme"]["art"]);
    assert_ne!(imported["theme"]["art"]["kyoto"]["hero"]["entity_id"], "art-kyoto-hero");
    assert_eq!(imported["theme"], srv.rpc("ws.get_info", json!({})).await["settings"]["theme"]);
    assert_eq!(manual, srv.records("places").await);
    let updated = srv.rpc("doc.outline", json!({})).await;
    assert_eq!(updated["entities"].as_array().unwrap().len(), original["entities"].as_array().unwrap().len() + 24);
    assert_eq!(srv.rpc("doc.read",json!({"entity_id":"art-kyoto-hero"})).await["content"]["payload"]["title"], "User folder");
    let acl = srv.rpc("acl.query",json!({"by":"explain","principal":"viewer","resource":imported["theme"]["art"]["kyoto"]["hero"]["entity_id"]})).await;
    let granted = acl["effective"].as_array().unwrap();
    assert!(granted.contains(&json!("read")) && !granted.contains(&json!("export")));
    let mut assets = std::collections::BTreeSet::new();
    for v in ["mexico","kyoto"] {
        for slot in imported["theme"]["art"][v].as_object().unwrap().values() {
            let image = srv.rpc("doc.read", slot.clone()).await;
            let oid = image["content"]["payload"]["object_id"].as_str().unwrap();
            assert!(assets.insert(oid.to_string()));
            assert_eq!(srv.http.get(format!("{}/asset/{legacy}/{oid}", srv.base)).bearer_auth("tok-alice").send().await.unwrap().status(), 200);
        }
    }
    assert_eq!(srv.rpc("ext.add_from_template", apply.clone()).await["error"]["code"], "REVISION_CONFLICT");
    apply["expect_theme_rev"] = imported["theme_rev"].clone();
    let repeated = srv.rpc("ext.add_from_template", apply.clone()).await;
    assert_eq!(repeated["created"], false, "{repeated}");
    assert_eq!(repeated["count"], 0);
    assert_eq!(repeated["head_seq"], imported["head_seq"]);
    let custom = json!({"tokens":{"ink":"#474747"},"art":{"kyoto":{"hero":null}},"variant":"plain"});
    srv.commit(json!([{"op":"entity.set_props","entity_id":"root","key":"config","props":{"theme":custom}}])).await;
    let root = srv.rpc("doc.read",json!({"entity_id":"root"})).await;
    apply["expect_theme_rev"] = root["content"]["key_revs"]["p:config.theme"].clone();
    apply.as_object_mut().unwrap().remove("variant");
    let kept = srv.rpc("ext.add_from_template", apply).await;
    assert_eq!(kept["count"], 22, "{kept}");
    assert_eq!(kept["theme"]["tokens"], custom["tokens"]);
    assert_eq!(kept["theme"]["art"]["kyoto"]["hero"], Value::Null);
    assert_eq!(kept["theme"]["variant"], "plain");
    srv.ws.clear();
    assets
}

/// S15 and directory control C16: the preinstalled `team-trip` package as `make.ts` wrote it
/// (src/tools/buckyos-agent/aiws-packages/team-trip/) installs, and complete data makes a workspace that is usable without
/// a wish or a model: five pages, the companions group over the whole workspace, the place table with the lodging, the
/// team tips, the trip summary, and the photo page's "Other" directory on which the companions add but neither change
/// nor delete. Preparing the trip starts no Agent job.
#[test]
#[ignore = "requires the generated team-trip package"]
fn the_team_trip_package_makes_a_usable_workspace() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tools/buckyos-agent/aiws-packages/team-trip");
        let mut bundle: std::collections::BTreeMap<String, Vec<u8>> = std::collections::BTreeMap::new();
        bundle.insert("aiws-manifest.json".into(), std::fs::read(dir.join("aiws-manifest.json")).expect("run make.ts first"));
        fn walk(root: &std::path::Path, at: &std::path::Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
            for e in std::fs::read_dir(at).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else {
                    out.insert(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap());
                }
            }
        }
        let manifest: Value = serde_json::from_slice(&bundle["aiws-manifest.json"]).unwrap();
        let controls = manifest["controls"].as_array().unwrap();
        assert!(!controls.is_empty(), "build the package with its controls first");
        for control in controls {
            let folder = control["dir"].as_str().unwrap();
            assert!(folder.starts_with("controls/") && !folder.contains(".."));
            walk(&dir, &dir.join(folder), &mut bundle);
        }
        for template in manifest["workspace_templates"].as_array().unwrap() {
            let id = template["id"].as_str().unwrap();
            assert!(aiworkspace_store::template::is_template_id(id));
            walk(&dir, &dir.join("templates").join(id), &mut bundle);
        }
        for (key, value) in [("/host_api/html", json!(7)), ("/workspace_templates/0/requires/controls", json!([])), ("/workspace_templates/0/requires/host_api/html", json!(7))] {
            let mut altered = manifest.clone();
            *altered.pointer_mut(key).unwrap() = value;
            assert!(aiworkspace_store::library::verify_bundle(&altered, &bundle).is_err(), "{key}");
        }
        let mut missing = bundle.clone();
        missing.retain(|name, _| !name.starts_with("controls/"));
        assert!(aiworkspace_store::library::verify_bundle(&manifest, &missing).is_err());
        let mut changed = bundle.clone();
        changed.iter_mut().find(|(path, _)| path.starts_with("controls/")).unwrap().1.push(0);
        assert!(aiworkspace_store::library::verify_bundle(&manifest, &changed).is_err());
        let app: Value = serde_json::from_slice(&std::fs::read(dir.join("app.json")).unwrap()).unwrap();
        let spec = aiworkspace_store::pack::PackSpec { name: "team-trip".into(), version: app["version"].as_str().unwrap().into(), show_name: "Team trip".into(), owner: "did:bns:alice".into(), timestamp: 1_700_000_000 };
        let mut changed = bundle.clone();
        let image = changed.values_mut().find(|b| b.starts_with(b"RIFF")).unwrap();
        image[12] ^= 1;
        let bad = srv.nfs.put("alice", "exports", "trip-tampered.pikg", aiworkspace_store::pack::pack(&spec, &changed).unwrap().bytes).await;
        let denied = srv.cli("ext.install", json!({ "pikg": { "obj_id": bad["obj_id"] } })).await;
        assert_eq!(denied["error"]["code"], "LIBRARY_PACKAGE_INVALID", "{denied}");
        let put = srv.nfs.put("alice", "exports", "team-trip.pikg", aiworkspace_store::pack::pack(&spec, &bundle).unwrap().bytes).await;
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": put["obj_id"] } })).await;
        assert_eq!(r["templates"], json!(["team-trip"]), "{r}");
        let pkg = r["pkg_id"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
        let ts = srv.rpc("ext.template_schema", json!({ "pkg_id": pkg, "template_id": "team-trip" })).await;
        assert_eq!(ts["schema"]["obj_type"], "team-trip", "{ts}");

        let added = add_theme_to_existing_workspace(&mut srv, &pkg).await;

        let mut short = trip();
        short.as_object_mut().unwrap().remove("members");
        let r = srv.rpc("ext.create_from_template", json!({ "pkg_id": pkg, "template_id": "team-trip", "data": short })).await;
        let missing = &r["error"]["data"]["problems"][0];
        assert_eq!((missing["pointer"].as_str(), missing["keyword"].as_str()), (Some(""), Some("anyOf")), "{r}");

        for accounting in ["on", "off"] {
            let mut data = json!({"destination":{"name":"Kyoto"}, "month":"2027-04", "days":"5", "team_size":"Four adults and a baby",
                "team_type":"Family", "note":"Avoid stairs", "accounting":accounting});
            if accounting == "on" {
                data["currency"] = json!("JPY");
            }
            let made = srv.rpc("ext.create_from_template", json!({"pkg_id":pkg, "template_id":"team-trip", "data":data})).await;
            srv.ws = made["workspace_id"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
            let summary = &srv.records("trip").await[0]["values"];
            for key in ["month", "days", "team_size", "team_type", "note", "accounting"] {
                assert_eq!(summary[key], data[key]);
            }
            assert_eq!(summary["start_date"], "");
            assert!(srv.records("roster").await.is_empty());
            let outline = srv.rpc("doc.outline", json!({})).await;
            assert_eq!(outline["entities"].as_array().unwrap().iter().any(|e| e["entity_id"] == "expenses-1"), accounting == "on");
            let table = srv.rpc("doc.read", json!({"entity_id":"bookings"})).await;
            for field in ["currency", "quote", "paid"] {
                assert_eq!(table["content"]["fields"].as_array().unwrap().iter().any(|f| f["field_id"] == field), accounting == "on");
                assert_eq!(table["content"]["payload"]["config"]["forms"][0]["fields"].as_array().unwrap().contains(&json!(field)), accounting == "on");
            }
            for source in ["bookings", "expenses"] {
                srv.commit(json!([{"op":"table.insert_records", "source_id":source, "records":[{"record_id":"new", "values":{"title":"Hotel"}}]}])).await;
                assert_eq!(srv.records(source).await[0]["values"]["currency"], data["currency"]);
            }
            srv.ws.clear();
        }

        let blank = srv.rpc("ext.create_from_template", json!({ "pkg_id": pkg, "template_id": "team-trip",
            "data": { "destination": { "name": "Kyoto" }, "members": [{ "name": "Friend" }] } })).await;
        let second = blank["workspace_id"].as_str().unwrap_or_else(|| panic!("{blank}")).to_string();
        srv.ws = second.clone();
        assert_eq!(srv.records("trip").await[0]["values"]["start_date"], "");
        assert_eq!(srv.records("roster").await[0]["values"]["title"], "Friend");
        srv.commit(json!([{ "op": "table.insert_records", "source_id": "plan", "records": [
            { "record_id": "lunch", "values": { "title": "Lunch", "date": "D1", "period": "noon" } },
            { "record_id": "unscheduled", "values": { "title": "Dinner" } }
        ] }])).await;
        assert_eq!(srv.records("plan").await.len(), 2);
        srv.ws.clear();
        let made = srv.rpc("ext.create_from_template", json!({ "pkg_id": pkg, "template_id": "team-trip", "title": "Kyoto in April", "data": trip() })).await;
        let ws = made["workspace_id"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
        srv.ws = ws.clone();
        let outline = srv.rpc("doc.outline", json!({})).await;
        let surfaces: Vec<&str> = outline["entities"].as_array().unwrap().iter().filter(|e| e["kind"] == "surface").map(|e| e["entity_id"].as_str().unwrap()).collect();
        assert_eq!(surfaces, vec!["page-prep", "page-itinerary", "page-bookings", "page-tips", "page-photos"], "{outline}");
        assert_ne!(ws, second);
        let info = srv.rpc("ws.get_info", json!({})).await;
        assert_eq!(info["settings"]["default_surface"], "page-prep", "{info}");
        assert_eq!(info["settings"]["tags"], json!(["旅游"]));
        let theme = &info["settings"]["theme"];
        assert_eq!(theme["variant"], "plain");
        assert!(info["settings"]["cover"].is_null());
        let overview = srv.rpc("doc.read", json!({ "entity_id": "page-itinerary" })).await;
        let config = &overview["content"]["payload"]["config"];
        assert!(config["params"].is_object());
        let bar = srv.rpc("doc.read", json!({"entity_id":"trip-bar"})).await;
        let definition = &bar["content"]["payload"]["def_ref"]["entity_id"];
        assert!(definition.is_string(), "{bar}");
        let definition = srv.rpc("doc.read", json!({"entity_id":definition})).await;
        assert_eq!(definition["type_id"], "buckyos.block-def");
        assert_eq!(definition["content"]["payload"]["kind"], "html");
        for id in surfaces {
            let page = srv.rpc("doc.read", json!({"entity_id":id})).await;
            assert!(page["content"]["payload"]["config"].get("reading").is_none(), "{id}");
        }
        let viewport = |id: &str| {
            let entity = outline["entities"].as_array().unwrap().iter().find(|e| e["entity_id"] == id).unwrap();
            &entity["placement"]["viewport"]
        };
        assert_eq!(viewport("trip-bar")["role"], "toolbar");
        assert_eq!(viewport("trip-bar")["phone"]["anchor"], "bottom-left");
        for (id, fill) in [("overview-table", "primary"), ("places-map", "alternate"), ("organizer", "primary"), ("photos", "primary")] {
            assert_eq!(viewport(id)["device"], "phone", "{id}");
            assert_eq!(viewport(id)["fill"], fill);
        }
        let bookings = srv.rpc("doc.read", json!({"entity_id":"page-bookings"})).await;
        assert_eq!(bookings["content"]["payload"]["layout"]["mode"], "flow");
        let mut migration = json!({"pkg_id":pkg, "template_id":"team-trip", "parent_id":"data", "migration":true, "dry_run":true});
        let plan = srv.rpc("ext.add_from_template", migration.clone()).await;
        assert_eq!(plan["changes"], json!([]), "{plan}");
        assert_eq!(plan["head_seq"], info["head_seq"]);
        migration["dry_run"] = json!(false);
        let stale = srv.rpc("ext.add_from_template", migration.clone()).await;
        assert_eq!(stale["error"]["code"], "REVISION_CONFLICT", "{stale}");
        for key in ["head_seq", "epoch", "digest"] {
            migration[format!("expect_{key}")] = plan[key].clone();
        }
        let unchanged = srv.rpc("ext.add_from_template", migration).await;
        assert_eq!(unchanged["created"], false, "{unchanged}");
        assert_eq!(unchanged["head_seq"], info["head_seq"]);
        let mut assets = std::collections::BTreeSet::new();
        for variant in ["kyoto", "mexico"] {
            let art = theme["art"][variant].as_object().unwrap();
            assert_eq!(art.len(), 11);
            for (slot, image) in art {
                let id = image["entity_id"].as_str().unwrap();
                let data = srv.rpc("doc.read", image.clone()).await;
                let asset = &data["content"]["payload"];
                assert_eq!(data["type_id"], "buckyos.asset-ref");
                assert_eq!(asset["media_type"], "image/webp");
                assert!(asset["size"].as_u64().unwrap() <= 512 * 1024);
                let object = asset["object_id"].as_str().unwrap();
                assert!(assets.insert(object.to_string()), "{id} repeated");
                let reply = srv.http.get(format!("{}/asset/{ws}/{object}", srv.base)).bearer_auth("tok-alice").send().await.unwrap();
                assert_eq!(reply.status(), 200, "{id}");
                let bytes = reply.bytes().await.unwrap();
                assert_eq!(bytes.len() as u64, asset["size"]);
                let picture = image::load_from_memory(&bytes).unwrap();
                assert_eq!(asset["image"], json!({"width":picture.width(), "height":picture.height()}));
                if slot == "hero" {
                    assert_eq!(picture.width(), 3 * picture.height());
                }
            }
        }
        assert_eq!(added, assets);
        let stamps = srv.rpc("doc.read", json!({ "entity_id": "stamps-d" })).await;
        assert_eq!(stamps["content"]["payload"]["meta"]["footprint_stamps"], true);
        assert_eq!(stamps["content"]["payload"]["members"], json!({}));
        assert_eq!(srv.records("roster").await.len(), 3);
        assert_eq!(srv.records("todos").await.len(), 15);
        for source in ["plan", "itinerary-events", "footprints", "bookings", "expenses", "choices", "booking-links"] {
            assert!(srv.records(source).await.is_empty(), "{source}");
        }
        for cell in ["plan-1", "overview-table"] {
            assert_eq!(srv.rpc("doc.read", json!({ "entity_id": cell })).await["content"]["payload"]["source_ref"]["entity_id"], "plan");
        }
        let controller = srv.rpc("doc.read", json!({"entity_id": "overview-table"})).await;
        let payload = &controller["content"]["payload"];
        assert_eq!(payload["view"]["type"], "html");
        assert_eq!(payload["config"]["mode"], "plan");
        assert_eq!(payload["bindings"]["stops"]["entity_id"], "plan");
        let map = srv.rpc("doc.read", json!({"entity_id": "places-map"})).await;
        let payload = &map["content"]["payload"];
        assert_eq!(payload["config"]["list"]["entity_id"], "overview-table");
        assert_eq!(payload["bindings"]["stops"]["selector"]["kind"], "table_query");
        assert_eq!(payload["bindings"]["stops"]["selector"]["tree"], true);
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": "photos" })).await["content"]["payload"]["bindings"]["items"]["entity_id"], "plan");
        let groups = srv.rpc("acl.groups", json!({})).await;
        let companions = groups["groups"].as_array().unwrap().iter().find(|g| g["group_id"] == "companions").unwrap_or_else(|| panic!("{groups}")).clone();
        assert_eq!(companions["members"].as_array().map(Vec::len), Some(2), "{companions}");
        let places: Vec<Value> = srv.records("places").await.iter().map(|r| r["values"].clone()).collect();
        assert_eq!(places.len(), 2, "{places:?}");
        assert_eq!((places[0]["category"].as_str(), places[0]["lat"].as_f64()), (Some("lodging"), Some(34.9853)), "{places:?}");
        assert_eq!(srv.records("tips").await.len(), 2);
        let summary = srv.records("trip").await;
        assert_eq!(summary[0]["values"], json!({ "title": "Trip to Kyoto", "destination": "Kyoto", "start_date": "2027-04-03", "end_date": "2027-04-07", "timezone": "Asia/Tokyo",
            "status":"preparing", "month":"", "days":"", "team_size":"", "team_type":"", "accounting":"", "currency":"", "note":"" }));
        let organizer = srv.rpc("doc.read", json!({ "entity_id": "organizer" })).await;
        assert_eq!(organizer["content"]["payload"]["config"]["agent_tasks"], true);
        for source in ["prep_jobs", "outlines", "drafts", "draft_plan", "budgets", "quotes", "plan"] {
            assert!(srv.records(source).await.is_empty(), "{source}");
        }
        assert!(made["template_data"]["obj_id"].as_str().is_some_and(|o| o.starts_with("team-trip:")), "{made}");
        let album = srv.rpc("doc.read",json!({"entity_id":"photos"})).await;
        assert_eq!(album["content"]["payload"]["config"]["target"], 3);
        assert_eq!(album["content"]["payload"]["bindings"]["places"]["entity_id"],"places");
        let other = srv.rpc("doc.read", json!({ "entity_id": "photos-d" })).await;
        assert_eq!(other["content"]["payload"]["members"], json!({}), "{other}");
        assert!(other["content"]["payload"].get("mount").is_none());
        // the companions: everything on the workspace, on the photo directory only add, comment, read, export
        let explain = |id: &str| srv.rpc("acl.query", json!({ "by": "explain", "resource": id, "principal": "maya" }));
        let photos = explain("photos-d").await;
        let tips = explain("tips").await;
        let allowed = |v: &Value| -> Vec<String> { v["effective"].as_array().unwrap_or_else(|| panic!("{v}")).iter().map(|c| c.as_str().unwrap().to_string()).collect() };
        let art = allowed(&explain("art-kyoto-hero").await);
        assert!(art.iter().any(|c| c == "read") && !art.iter().any(|c| matches!(c.as_str(), "update" | "delete")), "{art:?}");
        let (on_photos, on_tips) = (allowed(&photos), allowed(&tips));
        assert!(on_photos.contains(&"append".to_string()) && !on_photos.contains(&"update".to_string()) && !on_photos.contains(&"delete".to_string()) && !on_photos.contains(&"structure".to_string()), "{photos}");
        assert!(on_tips.contains(&"update".to_string()) && on_tips.contains(&"delete".to_string()), "{tips}");
        let wishes = outline["entities"].as_array().unwrap().iter().filter(|e| e["type_id"] == "buckyos.wish").count();
        assert_eq!(wishes, 0);
        let runs = srv.rpc("proc.list", json!({})).await;
        assert!(runs["runs"].as_array().is_none_or(Vec::is_empty), "no wish ran: {runs}");
        use std::sync::atomic::Ordering::SeqCst;
        assert_eq!(srv.model.calls.load(SeqCst), 0);

    });
}
