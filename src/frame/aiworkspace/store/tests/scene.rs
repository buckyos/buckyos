//! Scene template data (notepads/aiws-scene-template-schema-todo.md S2, S3, S5, S7): the system's schema documents,
//! the lock of final versions, RFC 8785 agreement between cyfs-ndn and the core, validation against the shared
//! vectors (the websdk answers the same ones), the template's `data` declaration and the mechanical bindings.

use aiworkspace_core::canonical::named_object;
use aiworkspace_store::scene::{self, Schemas};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;

const TEAM_TRIP: &str = "https://ndn.buckyos.org/schemas/team-trip/v0.json";

fn published() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../publish/schemas")
}

fn read(path: &PathBuf) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap()
}

/// `publish/schemas/<name>/v<N>.json`, each with its URL.
fn published_documents() -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for dir in std::fs::read_dir(published()).unwrap() {
        let dir = dir.unwrap().path();
        if !dir.is_dir() || dir.file_name().unwrap() == "tests" {
            continue;
        }
        for f in std::fs::read_dir(&dir).unwrap() {
            let f = f.unwrap().path();
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            if name.starts_with('v') && name.ends_with(".json") {
                let url = format!("{}{}/{name}", scene::OFFICIAL_BASE, dir.file_name().unwrap().to_string_lossy());
                out.push((url, read(&f)));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn with_business_schema() -> Schemas {
    Schemas::system().with([read(&published().join("team-trip/v0.json"))]).unwrap()
}

#[test]
fn only_shared_schemas_are_built_in() {
    let schemas = Schemas::system();
    assert_eq!(scene::system_documents().len(), 3);
    for name in ["party", "place", "date-range"] {
        let url = format!("{}{name}/v0.json", scene::OFFICIAL_BASE);
        let doc = read(&published().join(format!("{name}/v0.json")));
        assert_eq!(doc["$id"], url);
        assert_eq!(schemas.get(&url), Some(&doc));
        schemas.check(&url).unwrap();
        assert!(schemas.obj_type(&url).is_err());
    }
    assert!(schemas.get(TEAM_TRIP).is_none());
    assert!(schemas.check(TEAM_TRIP).is_err());
}

#[test]
fn the_caller_supplies_the_business_schema() {
    let schemas = with_business_schema();
    assert_eq!(schemas.obj_type(TEAM_TRIP).unwrap(), "team-trip");
    let used = schemas.closure(TEAM_TRIP).unwrap();
    assert_eq!(used.len(), 4);
    for (url, doc) in published_documents() {
        assert_eq!(doc["$id"], url);
        assert_eq!(doc["$schema"], scene::SCHEMA_DIALECT);
        if let Some(carried) = used.get(&url) {
            assert_eq!(carried, &doc);
        }
    }
}

/// S2: a final version never changes — the lock holds its ObjId, recomputed here; every final file is in the lock.
#[test]
fn the_lock_names_every_final_version_by_its_object_id() {
    let lock = read(&published().join("schemas.lock.json"));
    let files = published_documents();
    let locked: Vec<(String, String)> = lock["items"].as_array().unwrap().iter().map(|i| (i["url"].as_str().unwrap().to_string(), i["obj_id"].as_str().unwrap().to_string())).collect();
    for (url, obj_id) in &locked {
        assert!(scene::is_final(url), "{url}: only final versions (v1 on) are locked");
        let doc = files.iter().find(|(u, _)| u == url).unwrap_or_else(|| panic!("{url} is locked but not under publish/schemas")).1.clone();
        assert_eq!(&scene::schema_obj_id(&doc).unwrap(), obj_id, "{url} changed after it was final");
    }
    for (url, _) in files.iter().filter(|(u, _)| scene::is_final(u)) {
        assert!(locked.iter().any(|(u, _)| u == url), "{url} is final: record it in schemas.lock.json (publish.py lock)");
    }
    assert!(scene::is_final("https://ndn.buckyos.org/schemas/x/v1.json") && scene::is_final("https://a.example/s/v12.json"));
    assert!(!scene::is_final(TEAM_TRIP) && !scene::is_final("https://a.example/s/v01.json") && !scene::is_final("https://a.example/s/latest.json"));
}

/// S2, §6: three JCS implementations, one ObjId — cyfs-ndn (serde_jcs), the core (canonical.rs) and, in the Desktop's
/// datamodel tests, the websdk (`canonicalize`), all against `publish/schemas/tests/jcs-vectors.json`.
#[test]
fn jcs_vectors_agree_between_cyfs_ndn_and_the_core() {
    let path = published().join("tests/jcs-vectors.json");
    let mut file = read(&path);
    let regen = std::env::var("AIWS_REGEN").is_ok();
    for v in file["vectors"].as_array_mut().unwrap() {
        let obj_type = v["obj_type"].as_str().unwrap().to_string();
        let (id, text) = named_object(&obj_type, &v["value"]).unwrap_or_else(|e| panic!("{}: {e:?}", v["name"]));
        let (nid, ntext) = ndn_lib::build_named_object_by_json(&obj_type, &v["value"]);
        assert_eq!(text, ntext, "{}", v["name"]);
        assert_eq!(id, nid.to_string(), "{}", v["name"]);
        if regen {
            v["canonical"] = json!(text);
            v["obj_id"] = json!(id);
        } else {
            assert_eq!((v["canonical"].as_str(), v["obj_id"].as_str()), (Some(text.as_str()), Some(id.as_str())), "{}: rerun with AIWS_REGEN=1", v["name"]);
        }
    }
    if regen {
        std::fs::write(&path, serde_json::to_string_pretty(&file).unwrap() + "\n").unwrap();
    }
    // and the schema documents themselves
    for (url, doc) in published_documents() {
        let (nid, _) = ndn_lib::build_named_object_by_json(scene::OBJ_TYPE_SCHEMA, &doc);
        assert_eq!(scene::schema_obj_id(&doc).unwrap(), nid.to_string(), "{url}");
    }
}

/// §5 item 1: the problems of each vector, exactly — the websdk helper answers the same file.
#[test]
fn validation_vectors() {
    let file = read(&published().join("tests/validation-vectors.json"));
    let url = file["schema"].as_str().unwrap();
    let schemas = with_business_schema();
    for case in file["cases"].as_array().unwrap() {
        let got: Vec<Value> = schemas.validate(url, &case["data"]).unwrap().into_iter().map(|p| json!({ "pointer": p["pointer"], "keyword": p["keyword"] })).collect();
        assert_eq!(json!(got), case["problems"], "{}", case["name"]);
    }
    // a third party's documents: relative $ref, escaped pointers, anyOf, the common keywords
    let group = &file["documents"];
    let schemas = Schemas::system().with(group["documents"].as_array().unwrap().clone()).unwrap();
    let url = group["schema"].as_str().unwrap();
    for case in group["cases"].as_array().unwrap() {
        let got: Vec<Value> = schemas.validate(url, &case["data"]).unwrap().into_iter().map(|p| json!({ "pointer": p["pointer"], "keyword": p["keyword"] })).collect();
        assert_eq!(json!(got), case["problems"], "{}", case["name"]);
    }
}

/// Validation never fetches: a `$ref` to a document neither carried nor the system's is refused.
#[test]
fn unknown_references_are_refused_offline() {
    let doc = json!({ "$schema": scene::SCHEMA_DIALECT, "$id": "https://example.com/schemas/club/v0.json", "x-buckyos:obj-type": "club", "type": "object",
                      "properties": { "venue": { "$ref": "https://example.com/schemas/venue/v0.json" }, "host": { "$ref": "https://ndn.buckyos.org/schemas/party/v0.json" } } });
    let schemas = Schemas::system().with([doc]).unwrap();
    let e = schemas.check("https://example.com/schemas/club/v0.json").unwrap_err();
    assert!(e.contains("venue/v0.json") && e.contains("neither"), "{e}");
    // relative references resolve against the $id
    let venue = json!({ "$schema": scene::SCHEMA_DIALECT, "$id": "https://example.com/schemas/venue/v0.json", "type": "object", "required": ["name"], "properties": { "name": { "type": "string" } } });
    let club = json!({ "$schema": scene::SCHEMA_DIALECT, "$id": "https://example.com/schemas/club/v0.json", "x-buckyos:obj-type": "club", "type": "object",
                       "properties": { "venue": { "$ref": "../venue/v0.json" } } });
    let schemas = Schemas::system().with([venue, club]).unwrap();
    let p = schemas.validate("https://example.com/schemas/club/v0.json", &json!({ "venue": {} })).unwrap();
    assert_eq!(p[0]["pointer"], "/venue/name", "{p:?}");
    // not a schema document
    assert!(Schemas::system().with([json!({ "$id": "https://example.com/x.json" })]).is_err());
    assert!(Schemas::system().with([json!({ "$schema": scene::SCHEMA_DIALECT, "$id": "http://example.com/x.json" })]).is_err());
}

#[test]
fn a_templates_data_declaration() {
    let schemas = with_business_schema();
    let groups: BTreeSet<String> = ["companions".to_string()].into();
    let ok = json!({ "schema": TEAM_TRIP,
        "wizard": { "steps": [{ "title": "Where and when", "fields": ["/destination", "/dates"] }, { "title": "Who", "fields": [{ "field": "/members", "title": "Who goes" }] }] },
        "bindings": [{ "from": "/members", "to": "group", "group": "companions" },
                     { "from": "/lodging", "to": "table", "table": "places", "fields": { "title": "/name", "address": "/address", "lat": "/geo/lat", "lon": "/geo/lon", "category": { "const": "lodging" } } }] });
    scene::check_declaration(&ok, &schemas, &groups).unwrap();
    let bad = |patch: Value| {
        let mut d = ok.clone();
        for (k, v) in patch.as_object().unwrap() {
            d[k] = v.clone();
        }
        scene::check_declaration(&d, &schemas, &groups).unwrap_err()
    };
    assert!(bad(json!({ "run": ["wish-1"] })).contains("unknown key run"), "no wish runs from a creation (Q3)");
    assert!(bad(json!({ "schema": "https://ndn.buckyos.org/schemas/nothing/v0.json" })).contains("neither"));
    assert!(bad(json!({ "schema": "https://ndn.buckyos.org/schemas/place/v0.json" })).contains("x-buckyos:obj-type"));
    assert!(bad(json!({ "schema_obj_id": "cyschema:00" })).contains("draft"));
    assert!(bad(json!({ "bindings": [{ "from": "/members", "to": "group", "group": "friends" }] })).contains("friends"));
    assert!(bad(json!({ "bindings": [{ "from": "members", "to": "group", "group": "companions" }] })).contains("JSON Pointer"));
    assert!(bad(json!({ "bindings": [{ "from": "/lodging", "to": "table", "table": "places", "fields": { "title": { "const": [1] } } }] })).contains("const"));
    assert!(bad(json!({ "bindings": [{ "from": "/lodging", "to": "wish" }] })).contains("group or table"));
    assert!(bad(json!({ "wizard": { "steps": [] } })).contains("steps"));
    assert!(bad(json!({ "wizard": { "steps": [{ "title": "x", "fields": ["destination"] }] } })).contains("Pointer"));

    // a final version is named by its ObjId too, and only that one
    let v1 = json!({ "$schema": scene::SCHEMA_DIALECT, "$id": "https://example.com/schemas/club/v1.json", "x-buckyos:obj-type": "club", "type": "object" });
    let id = scene::schema_obj_id(&v1).unwrap();
    assert!(id.starts_with("cyschema:") && id.len() == "cyschema:".len() + 64, "{id}");
    let with = Schemas::system().with([v1]).unwrap();
    let decl = json!({ "schema": "https://example.com/schemas/club/v1.json" });
    assert!(scene::check_declaration(&decl, &with, &groups).unwrap_err().contains("required"));
    assert!(scene::check_declaration(&json!({ "schema": "https://example.com/schemas/club/v1.json", "schema_obj_id": format!("cyschema:{}", "0".repeat(64)) }), &with, &groups).is_err());
    scene::check_declaration(&json!({ "schema": "https://example.com/schemas/club/v1.json", "schema_obj_id": id }), &with, &groups).unwrap();
}

#[test]
fn bindings_are_mechanical() {
    let bindings = vec![
        json!({ "from": "/members", "to": "group", "group": "companions" }),
        json!({ "from": "/lodging", "to": "table", "table": "places", "fields": { "title": "/name", "address": "/address", "lat": "/geo/lat", "lon": "/geo/lon", "category": { "const": "lodging" } } }),
        json!({ "from": "/destination", "to": "table", "table": "places", "fields": { "title": "/name", "category": { "const": "sight" } } }),
        json!({ "from": "/notes", "to": "table", "table": "tips", "fields": { "who": "/member", "text": "/text" } }),
    ];
    let data = json!({
        "destination": { "name": "Kyoto" },
        "members": [{ "name": "Maya", "user_id": "maya", "did": "did:bns:maya" }, { "name": "Tom", "did": "did:bns:tom" }, { "name": "Grandma" }, { "name": "Maya again", "user_id": "maya" }],
        "lodging": [{ "name": "Hotel", "address": "Karasuma", "geo": { "lat": 34.98, "lon": 135.75 } }, { "name": "Ryokan" }]
    });
    let b = scene::bind(&bindings, &data);
    assert_eq!(b.groups.len(), 1);
    assert_eq!(b.groups[0].1, vec!["maya".to_string(), "did:bns:tom".to_string()], "user_id first, else did, once each");
    assert_eq!(b.groups[0].2, vec![json!({ "pointer": "/members/2", "name": "Grandma" })], "neither: reported, not added");
    assert_eq!(b.inserts.len(), 2, "no notes: no rows for tips");
    assert_eq!(b.inserts[0]["records"], json!([
        { "record_id": "b1-0", "values": { "title": "Hotel", "address": "Karasuma", "lat": 34.98, "lon": 135.75, "category": "lodging" } },
        { "record_id": "b1-1", "values": { "title": "Ryokan", "category": "lodging" } }
    ]));
    assert_eq!(b.inserts[1]["records"], json!([{ "record_id": "b2-0", "values": { "title": "Kyoto", "category": "sight" } }]), "one object, one row");
    assert_eq!(b.summary[3], json!({ "to": "table", "table": "tips", "records": 0 }));

    // the instance is a NamedObject of the schema's type over { schema, data }
    let (id, text) = scene::instance("team-trip", TEAM_TRIP, &data).unwrap();
    assert!(id.starts_with("team-trip:"), "{id}");
    let (nid, ntext) = ndn_lib::build_named_object_by_json("team-trip", &json!({ "schema": TEAM_TRIP, "data": data }));
    assert_eq!((id, text), (nid.to_string(), ntext));
}

/// `ext.template_schema`'s `dereferenced`: one document without `$ref`, the referenced documents inlined with their `$id`
/// (what the Desktop's wizard recognizes a person, a date range or a place by).
#[test]
fn the_dereferenced_schema_is_one_document() {
    let d = with_business_schema().dereferenced(TEAM_TRIP).unwrap();
    assert!(!d.to_string().contains("\"$ref\""), "{d}");
    assert_eq!(d["properties"]["members"]["items"]["$id"], "https://ndn.buckyos.org/schemas/party/v0.json", "{}", d["properties"]["members"]);
    assert_eq!(d["properties"]["dates"]["$id"], "https://ndn.buckyos.org/schemas/date-range/v0.json");
    assert_eq!(d["properties"]["destination"]["properties"]["geo"]["required"], json!(["lat", "lon"]), "{}", d["properties"]["destination"]);
    assert_eq!(d["properties"]["destination"]["title"], "Destination", "the referring schema's own keywords stay");
}
