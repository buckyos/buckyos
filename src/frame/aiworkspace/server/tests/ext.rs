//! Extension controls over the real service (notepads/done/aiworkspace-extension-p0-todo.md M2): `ext.build` from
//! objects the caller may read (here: bucket uploads to the in-process nfs-server), git-like base revisions,
//! compatibility with instances, exports, the library (install from a Workspace or a `.pikg`, import, bundles).

#[path = "common/wishkit.rs"]
mod wishkit;
use aiworkspace_core::canonical::sha256_hex;
use base64::Engine;
use serde_json::{json, Value};
use std::io::Write;
use wishkit::*;

const ALICE: &str = "did:bns:alice";

fn component(name: &str, extra: Value) -> Value {
    let mut c = json!({ "manifest_version": 1, "ident": { "author_did": ALICE, "name": name }, "kind": "declarative", "title": "KPI card",
                        "accepts": ["buckyos.table-source", "buckyos.record"], "allow_no_source": true, "default_size": { "w": 240, "h": 120 },
                        "config_schema": { "type": "object", "properties": { "label": { "type": "string", "default": "Total" } } },
                        "bindings": { "sales": { "accepts": ["buckyos.table-source"], "title": "Sales" } },
                        "entry": "declarative.json", "catalog": { "group": "metrics", "description": "One number" }, "agent": "AGENT.md" });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

fn decl(label: &str) -> Value {
    json!({ "layout": "stack", "items": [{ "kind": "metric", "label": label, "bind": "sales.sum:amount", "format": "number" }] })
}

/// Upload a source directory as alice's objects and answer `[{ name, obj_id }]`.
async fn upload(srv: &Srv, dir: &str, files: &[(&str, String)]) -> Value {
    let mut out = Vec::new();
    for (name, text) in files {
        let put = srv.nfs.put("alice", "assets", &format!("src/{dir}/{name}"), text.as_bytes().to_vec()).await;
        out.push(json!({ "name": name, "obj_id": put["obj_id"] }));
    }
    json!(out)
}

fn kpi_files(c: &Value, label: &str) -> Vec<(&'static str, String)> {
    vec![("component.json", serde_json::to_string_pretty(c).unwrap()), ("declarative.json", decl(label).to_string()), ("AGENT.md", "# KPI\nBind `sales`.".into())]
}

async fn workspace(srv: &mut Srv, title: &str) -> String {
    srv.ws = String::new();
    let ws = srv.rpc("ws.create", json!({ "title": title })).await["workspace_id"].as_str().unwrap().to_string();
    srv.ws = ws.clone();
    ws
}

#[test]
fn build_rebuild_conflicts_and_instances() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let ws = workspace(&mut srv, "Controls").await;
        // a broken component.json: nothing is committed and the diagnostic points at the line
        let head = srv.rpc("ws.get_info", json!({})).await["head_seq"].clone();
        let broken = upload(&srv, "broken", &[("component.json", "{\n  \"manifest_version\": 1,\n  oops\n}".into())]).await;
        let r = srv.rpc("ext.build", json!({ "files": broken })).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED", "{r}");
        let d = &r["error"]["data"]["diagnostics"][0];
        assert_eq!((d["file"].as_str(), d["line"].as_u64()), (Some("component.json"), Some(3)), "{r}");
        assert_eq!(srv.rpc("ws.get_info", json!({})).await["head_seq"], head);
        // schema problems are listed together
        let bad = component("kpi", json!({ "config_schema": { "type": "object", "pattern": "x" }, "deps": ["x"], "surprise": 1 }));
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "bad", &kpi_files(&bad, "Total")).await })).await;
        let messages: Vec<String> = r["error"]["data"]["diagnostics"].as_array().unwrap().iter().map(|d| d["message"].as_str().unwrap().to_string()).collect();
        assert!(messages.iter().any(|m| m.contains("pattern")) && messages.iter().any(|m| m.contains("deps")) && messages.iter().any(|m| m.contains("surprise")), "{messages:?}");

        // the first build: folder, source snapshot, definition and build record in one Commit
        let c = component("kpi", json!({}));
        let files = upload(&srv, "kpi", &kpi_files(&c, "Total")).await;
        let dry = srv.rpc("ext.build", json!({ "files": files, "dry_run": true })).await;
        assert_eq!(dry["status"], "checked", "{dry}");
        let b = srv.rpc("ext.build", json!({ "files": files })).await;
        assert_eq!((b["status"].as_str(), b["action"].as_str(), b["version"].as_u64()), (Some("accepted"), Some("created"), Some(1)), "{b}");
        let def = b["def_entity_id"].as_str().unwrap().to_string();
        let read = srv.rpc("doc.read", json!({ "entity_id": def })).await;
        let payload = &read["content"]["payload"];
        assert_eq!(payload["def_id"], "kpi");
        assert_eq!(payload["declarative"]["items"][0]["bind"], "sales.sum:amount");
        assert_eq!(payload["agent"], "# KPI\nBind `sales`.");
        assert_eq!(payload["source_dir"]["entity_id"], b["dir_entity_id"]);
        assert_eq!(read["derived"]["build"]["builder_version"], "aiws-ext-build/1", "{read}");
        let outline = srv.rpc("doc.outline", json!({})).await;
        let e = outline["entities"].as_array().unwrap().iter().find(|e| e["entity_id"] == def).unwrap().clone();
        assert_eq!((e["ident"].as_str(), e["name"].as_str()), (Some("did:bns:alice#kpi"), Some("did:bns:alice#kpi")), "{e}");
        let folder = outline["entities"].as_array().unwrap().iter().find(|x| x["name"] == "extensions").unwrap();
        assert_eq!(folder["parent_id"], "data");

        // same files again: nothing to commit
        let base = json!({ "def_rev": b["def_rev"], "dir_rev": b["dir_rev"] });
        let same = srv.rpc("ext.build", json!({ "files": files, "expect": base })).await;
        assert_eq!(same["unchanged"], true, "{same}");
        // a change without a base, then with a stale one: refused, git-like
        let files2 = upload(&srv, "kpi2", &kpi_files(&c, "Revenue")).await;
        let r = srv.rpc("ext.build", json!({ "files": files2 })).await;
        assert_eq!((r["error"]["code"].as_str(), r["error"]["sub_code"].as_str()), (Some("REVISION_CONFLICT"), Some("BUILD_BASE_REQUIRED")), "{r}");
        let r = srv.rpc("ext.build", json!({ "files": files2, "expect": { "def_rev": 99, "dir_rev": 99 } })).await;
        assert_eq!(r["error"]["sub_code"], "BUILD_BASE_STALE", "{r}");
        let b2 = srv.rpc("ext.build", json!({ "files": files2, "expect": base })).await;
        assert_eq!((b2["action"].as_str(), b2["version"].as_u64()), (Some("rebuilt"), Some(2)), "{b2}");
        assert_eq!(b2["def_entity_id"], json!(def));
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": def })).await["content"]["payload"]["declarative"]["items"][0]["label"], "Revenue");

        // an instance holds the contract: narrowing it fails the build and names the instance
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "sf-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "a", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "sf", "title": "s" } },
            { "op": "entity.create", "entity_id": "sf", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a", "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "s", "content_folder_id": "sf-content" } },
            { "op": "entity.create", "entity_id": "cell-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "a", "placement": { "x": 0, "y": 0, "w": 240, "h": 120 },
              "payload": { "view": { "type": "declarative" }, "def_ref": { "entity_id": def } } },
        ])).await;
        let mut narrow = c.clone();
        narrow["bindings"]["sales"]["required"] = json!(true);
        let base2 = json!({ "def_rev": b2["def_rev"], "dir_rev": b2["dir_rev"] });
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi3", &kpi_files(&narrow, "Revenue")).await, "expect": base2 })).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED", "{r}");
        assert_eq!(r["error"]["data"]["diagnostics"][0]["instances"][0]["entity_id"], "cell-1", "{r}");
        // an html control from inline bytes (a client of another Zone), in the same folder
        let html = json!({ "manifest_version": 1, "ident": { "author_did": ALICE, "name": "clock" }, "kind": "html", "title": "Clock", "allow_no_source": true,
                           "entry": { "html": "view.html", "css": "style.css" } });
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        let h = srv.rpc("ext.build", json!({ "files": [{ "name": "component.json", "base64": b64(&html.to_string()) }, { "name": "view.html", "base64": b64("<div id=t></div>") },
                                                         { "name": "style.css", "base64": b64("#t{color:red}") }] })).await;
        assert_eq!(h["status"], "accepted", "{h}");
        let hp = srv.rpc("doc.read", json!({ "entity_id": h["def_entity_id"] })).await["content"]["payload"].clone();
        assert_eq!((hp["html"]["html"].as_str(), hp["html"]["css"].as_str(), hp["html"]["api_version"].as_u64()), (Some("<div id=t></div>"), Some("#t{color:red}"), Some(2)));
        // the source snapshot cannot be deleted under its definition
        let dir = b["dir_entity_id"].as_str().unwrap();
        let life = srv.rpc("doc.read", json!({ "entity_id": dir })).await["life_rev"].clone();
        let del = srv.commit_raw(json!([{ "op": "entity.delete", "entity_id": dir, "expect": { "rev": life } }])).await;
        assert_eq!(del["code"], "REFERENCE_BROKEN", "{del}");
        let _ = ws;
    })
}

#[test]
fn export_bundle_library_and_imports() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let ws1 = workspace(&mut srv, "Dev").await;
        let c = component("kpi", json!({}));
        let b = srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi", &kpi_files(&c, "Total")).await })).await;
        let def = b["def_entity_id"].as_str().unwrap().to_string();
        // a definition never built from source (a template's): pulled as synthesized files
        srv.commit(json!([{ "op": "entity.create", "entity_id": "def-inline", "type_id": "buckyos.block-def", "parent_id": "data", "order_key": "z", "name": "inline",
                            "payload": { "def_id": "sample.kpi-card", "kind": "declarative", "title": "Inline KPI", "declarative": { "items": [] } } }])).await;
        let pull = srv.rpc("ext.export", json!({ "entity_ids": ["def-inline"], "purpose": "pull" })).await;
        let names: Vec<&str> = pull["controls"][0]["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["component.json", "declarative.json"], "{pull}");
        assert!(pull["controls"][0]["files"][0]["text"].as_str().unwrap().contains(&format!("did:aiws:{ws1}")));

        // export: the manifest names each control with the digest of its files
        let ex = srv.rpc("ext.export", json!({ "entity_ids": [def] })).await;
        let control = &ex["manifest"]["controls"][0];
        assert_eq!((control["ident"].as_str(), control["dir"].as_str(), control["version"].as_u64()), (Some("did:bns:alice#kpi"), Some("controls/kpi/"), Some(1)), "{ex}");
        let mut pairs: Vec<(String, String)> = Vec::new();
        for f in ex["controls"][0]["files"].as_array().unwrap() {
            let bytes = srv.asset_bytes(&ws1, f["obj_id"].as_str().unwrap()).await;
            pairs.push((f["name"].as_str().unwrap().to_string(), sha256_hex(&bytes)));
        }
        pairs.sort();
        let digest = format!("sha256:{}", sha256_hex(aiworkspace_core::canonical::canonical_json(&json!(pairs)).unwrap().as_bytes()));
        assert_eq!(control["digest"], json!(digest));
        assert_eq!(ex["manifest"]["workspace_templates"], json!([]));

        // global: straight into alice's library; a second time is satisfied, another content at that version refused
        let inst = srv.rpc("ext.install", json!({ "from": { "workspace_id": ws1, "entity_ids": [def] }, "package": { "name": "acme-kpi", "version": "1.0.0" } })).await;
        assert_eq!((inst["action"].as_str(), inst["pkg_id"].as_str()), (Some("installed"), Some("acme-kpi")), "{inst}");
        assert_eq!(srv.rpc("ext.install", json!({ "from": { "workspace_id": ws1, "entity_ids": [def] }, "package": { "name": "acme-kpi", "version": "1.0.0" } })).await["action"], "satisfied");
        let base = json!({ "def_rev": b["def_rev"], "dir_rev": b["dir_rev"] });
        srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-b", &kpi_files(&c, "Changed")).await, "expect": base })).await;
        let again = srv.rpc("ext.install", json!({ "from": { "workspace_id": ws1, "entity_ids": [def] }, "package": { "name": "acme-kpi", "version": "1.0.0" } })).await;
        assert_eq!(again["error"]["code"], "LIBRARY_PACKAGE_INVALID", "{again}");
        let lib = srv.rpc("ext.list_library", json!({})).await;
        assert_eq!(lib["packages"][0]["controls"][0]["ident"], "did:bns:alice#kpi", "{lib}");

        // import into another Workspace: one Commit, provenance recorded; again: satisfied
        let ws2 = workspace(&mut srv, "Use").await;
        let im = srv.rpc("ext.import", json!({ "items": [{ "pkg_id": "acme-kpi", "ident": "did:bns:alice#kpi" }] })).await;
        assert_eq!((im["status"].as_str(), im["controls"][0]["action"].as_str()), (Some("accepted"), Some("created")), "{im}");
        let def2 = im["controls"][0]["def_entity_id"].as_str().unwrap().to_string();
        let p2 = srv.rpc("doc.read", json!({ "entity_id": def2 })).await["content"]["payload"].clone();
        assert_eq!((p2["provenance"]["pkg_id"].as_str(), p2["provenance"]["version"].as_str()), (Some("acme-kpi"), Some("1.0.0")));
        assert_eq!(p2["declarative"]["items"][0]["label"], "Total");
        let im2 = srv.rpc("ext.import", json!({ "items": [{ "pkg_id": "acme-kpi", "ident": "did:bns:alice#kpi" }] })).await;
        assert_eq!(im2["controls"][0]["action"], "satisfied", "{im2}");

        // across Zones: the bundle's bytes built into a Workspace with provenance (what a client relays)
        let bundle = srv.rpc("ext.library_bundle", json!({ "pkg_id": "acme-kpi" })).await;
        let c0 = &bundle["controls"][0];
        let files: Vec<Value> = c0["files"].as_array().unwrap().iter().map(|f| json!({ "name": f["name"], "base64": f["base64"] })).collect();
        let _ws3 = workspace(&mut srv, "Elsewhere").await;
        let relayed = srv.rpc("ext.build", json!({ "files": files, "provenance": c0["provenance"] })).await;
        assert_eq!(relayed["action"], "created", "{relayed}");
        let relayed2 = srv.rpc("ext.build", json!({ "files": files, "provenance": c0["provenance"] })).await;
        assert_eq!(relayed2["action"], "satisfied", "{relayed2}");

        assert_eq!(srv.rpc("ext.uninstall", json!({ "pkg_id": "acme-kpi" })).await["removed"], "acme-kpi");
        assert_eq!(srv.rpc("ext.list_library", json!({})).await["packages"], json!([]));
        // the Workspaces keep their copies
        srv.ws = ws2;
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": def2 })).await["content"]["payload"]["def_id"], "kpi");
    })
}

/// An `aiws` PIKG of a bundle as the service packs one (`ext.pack`: the CLI's form), `kpi-pack.alice.bns.did` at
/// `version`; `tamper` changes the payload behind PACKAGE_META.json.
fn pikg_v(files: &[(&str, Vec<u8>)], version: &str, tamper: bool) -> Vec<u8> {
    let bundle: std::collections::BTreeMap<String, Vec<u8>> = files.iter().map(|(p, b)| (p.to_string(), b.clone())).collect();
    let spec = aiworkspace_store::pack::PackSpec { name: "kpi-pack".into(), version: version.into(), show_name: "KPI pack".into(), owner: ALICE.into(), timestamp: 1_700_000_000 };
    let bytes = aiworkspace_store::pack::pack(&spec, &bundle).unwrap().bytes;
    if !tamper {
        return bytes;
    }
    let mut zin = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..zin.len() {
        let mut f = zin.by_index(i).unwrap();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut data).unwrap();
        if f.name() == "aiws.tar.gz" {
            data.push(0);
        }
        zip.start_file(f.name().to_string(), opts).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn pikg(files: &[(&str, Vec<u8>)], tamper: bool) -> Vec<u8> {
    pikg_v(files, "2.0.0", tamper)
}

#[test]
fn install_a_pikg_and_refuse_a_tampered_one() {
    run_test(|| async move {
        let tokens = json!({ "tok-alice": { "principal": "alice" }, "tok-cli": cli_identity(),
                             "tok-bob-cli": { "principal": "bob", "app_id": "system:buckycli", "auth_method": "assertion" },
                             "tok-desktop": { "principal": "alice", "app_id": "system:control-panel", "auth_method": "password", "admin": true },
                             "tok-cli-password": { "principal": "alice", "app_id": "system:buckycli", "auth_method": "password", "admin": true },
                             "tok-cli-unknown": { "principal": "alice", "app_id": "system:buckycli", "admin": true },
                             "tok-cli-app": { "principal": "alice", "app_id": "app:buckycli@alice", "auth_method": "assertion", "admin": true },
                             "tok-cli-limited": { "principal": "alice", "app_id": "system:buckycli", "auth_method": "assertion", "restricted": true, "admin": true },
                             "tok-device": { "principal": "ood1", "class": "service", "app_id": "system:buckycli", "auth_method": "assertion" },
                             "tok-cp": { "principal": "control-panel", "class": "service" } });
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens).await;
        workspace(&mut srv, "Pkg").await;
        let c = component("gauge", json!({}));
        let mut files: Vec<(String, Vec<u8>)> = kpi_files(&c, "Gauge").into_iter().map(|(n, t)| (format!("controls/gauge/{n}"), t.into_bytes())).collect();
        let pairs: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.strip_prefix("controls/gauge/").unwrap(), b.as_slice())).collect();
        let digest = aiworkspace_store::ext::content_digest(pairs);
        let manifest = json!({ "manifest_version": 1, "purpose": "aiws", "host_api": { "declarative": 1 }, "workspace_templates": [],
                               "controls": [{ "ident": "did:bns:alice#gauge", "name": "gauge", "kind": "declarative", "version": 1, "digest": digest, "dir": "controls/gauge/", "title": "Gauge" }] });
        files.push(("aiws-manifest.json".into(), manifest.to_string().into_bytes()));
        let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
        let good = srv.nfs.put("alice", "exports", "kpi.pikg", pikg(&refs, false)).await;
        // a package file is an administrator's to install, on the command line or through the App Installer (XW6)
        let r = srv.rpc("ext.install", json!({ "pikg": { "obj_id": good["obj_id"] } })).await;
        assert_eq!(r["error"]["code"], "PERMISSION_DENIED", "not from the command line: {r}");
        let r = srv.call_as("tok-bob-cli", "ext.install", json!({ "pikg": { "obj_id": good["obj_id"] } })).await;
        assert_eq!((r["result"]["error"]["code"].as_str(), r["result"]["error"]["data"]["install"].as_str()), (Some("PERMISSION_DENIED"), Some("admin_required")), "{r}");
        let r = srv.call_as("tok-cli-limited", "ext.install", json!({ "pikg": { "obj_id": good["obj_id"] } })).await;
        assert_eq!(r["result"]["error"]["code"], "PERMISSION_DENIED", "a restricted session: {r}");
        for token in ["tok-desktop", "tok-cli-password", "tok-cli-unknown", "tok-cli-app", "tok-device"] {
            let r = srv.call_as(token, "ext.install", json!({ "pikg": { "obj_id": good["obj_id"] } })).await;
            assert_eq!((r["result"]["error"]["code"].as_str(), r["result"]["error"]["data"]["install"].as_str()), (Some("PERMISSION_DENIED"), Some("session_not_allowed")), "{token}: {r}");
        }
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": good["obj_id"] } })).await;
        assert_eq!((r["action"].as_str(), r["pkg_id"].as_str(), r["version"].as_str(), r["origin"].as_str()), (Some("installed"), Some("kpi-pack.alice.bns.did"), Some("2.0.0"), Some("pikg")), "{r}");
        // what rule 3 records: the AppDoc's object id, the file's digest, the levels, who approved it and from where
        let lib = srv.rpc("ext.list_library", json!({})).await;
        let pkg = &lib["packages"][0];
        assert!(pkg["app_doc_object_id"].as_str().is_some_and(|i| i.starts_with("appdoc:")), "{pkg}");
        assert_eq!((pkg["security_level"].as_str(), pkg["risk_level"].as_str(), pkg["approved_by"].as_str(), pkg["source"]["kind"].as_str(), pkg["signer_did"].as_str()),
                   (Some("unsigned"), Some("low"), Some("alice"), Some("cli"), None), "{pkg}");
        assert!(pkg["pikg_digest"].as_str().is_some_and(|d| d.len() == 64), "{pkg}");
        assert!(pkg.get("mode").is_none(), "{pkg}");
        let im = srv.rpc("ext.import", json!({ "items": [{ "pkg_id": "kpi-pack.alice.bns.did", "ident": "did:bns:alice#gauge" }] })).await;
        assert_eq!(im["controls"][0]["action"], "created", "{im}");
        // a package bound into alice's own exports bucket installs as well, and is consumed
        let bound = srv.nfs.put("alice", "exports", "aiws/kpi.pikg", pikg(&refs, false)).await;
        let again = srv.cli("ext.install", json!({ "pikg": { "bucket_id": bound["bucket_id"], "key": bound["key"] } })).await;
        assert_eq!(again["action"], "satisfied", "{again}");
        assert!(srv.nfs.bound("alice", "exports", "aiws/kpi.pikg").await.is_none());
        let foreign = srv.cli("ext.install", json!({ "pikg": { "bucket_id": "user/aiworkspace/bob/exports", "key": "x" } })).await;
        assert_eq!(foreign["error"]["code"], "PERMISSION_DENIED", "{foreign}");
        // versions are semantic (rule 4): lower refused, the same version with other content refused, higher upgrades
        let older = srv.nfs.put("alice", "exports", "old.pikg", pikg_v(&refs, "1.9.0", false)).await;
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": older["obj_id"] } })).await;
        assert_eq!((r["error"]["code"].as_str(), r["error"]["data"]["version_rejection"]["code"].as_str()), (Some("LIBRARY_PACKAGE_INVALID"), Some("downgrade")), "{r}");
        let mut retitled = refs.clone();
        retitled.retain(|(p, _)| *p != "aiws-manifest.json");
        let mut m2 = manifest.clone();
        m2["controls"][0]["title"] = json!("Gauge 2");
        retitled.push(("aiws-manifest.json", m2.to_string().into_bytes()));
        let other = srv.nfs.put("alice", "exports", "other.pikg", pikg(&retitled, false)).await;
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": other["obj_id"] } })).await;
        assert_eq!(r["error"]["data"]["version_rejection"]["code"], "same_version_different_content", "{r}");
        let newer = srv.nfs.put("alice", "exports", "new.pikg", pikg_v(&retitled, "2.0.10", false)).await;
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": newer["obj_id"] } })).await;
        assert_eq!((r["action"].as_str(), r["previous_version"].as_str()), (Some("upgraded"), Some("2.0.0")), "{r}");
        // tampered payload, or a file changed behind the manifest's digest
        let bad = srv.nfs.put("alice", "exports", "bad.pikg", pikg_v(&refs, "3.0.0", true)).await;
        assert_eq!(srv.cli("ext.install", json!({ "pikg": { "obj_id": bad["obj_id"] } })).await["error"]["code"], "LIBRARY_PACKAGE_INVALID");
        let mut changed = refs.clone();
        changed[1].1 = decl("Hacked").to_string().into_bytes();
        let bad2 = srv.nfs.put("alice", "exports", "bad2.pikg", pikg_v(&changed, "3.0.0", false)).await;
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": bad2["obj_id"] } })).await;
        assert_eq!(r["error"]["code"], "LIBRARY_PACKAGE_INVALID", "{r}");
        assert!(r["error"]["detail"].as_str().unwrap().contains("digest"), "{r}");
        // installer mode is the App Installer's: it installs into bob's library with what it recorded
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": good["obj_id"] }, "mode": "installer", "owner": "bob" })).await;
        assert_eq!(r["error"]["code"], "PERMISSION_DENIED", "{r}");
        let r = srv.call_as("tok-cp", "ext.install", json!({ "pikg": { "obj_id": good["obj_id"] }, "mode": "installer", "owner": "bob", "approved_by": "alice", "source": { "kind": "message", "referrer": "did:bns:carol" } })).await;
        let r = &r["result"];
        assert_eq!((r["action"].as_str(), r["record"]["approved_by"].as_str(), r["record"]["source"]["kind"].as_str(), r["record"]["source"]["referrer"].as_str()),
                   (Some("installed"), Some("alice"), Some("message"), Some("did:bns:carol")), "{r}");
        let entry = srv.call_as("tok-cp", "ext.library_entry", json!({ "pkg_id": "kpi-pack.alice.bns.did", "owner": "bob" })).await;
        assert_eq!(entry["result"]["installed"]["version"], "2.0.0", "{entry}");
        let entry = srv.rpc("ext.library_entry", json!({ "pkg_id": "kpi-pack.alice.bns.did", "owner": "bob" })).await;
        assert_eq!(entry["error"]["code"], "PERMISSION_DENIED", "{entry}");
    })
}

/// A composite board over `card` controls (P1): its component.json and composition.json.
fn board_files(composition: Value, extra: Value) -> Vec<(&'static str, String)> {
    let mut c = json!({ "manifest_version": 2, "ident": { "author_did": ALICE, "name": "board" }, "kind": "composite", "title": "Board",
                        "config_schema": { "type": "object", "properties": { "title": { "type": "string", "default": "Today" }, "gap": { "type": "integer", "default": 8 } } },
                        "entry": "composition.json", "deps": ["did:bns:alice#card"] });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    vec![("component.json", c.to_string()), ("composition.json", composition.to_string())]
}

fn composition() -> Value {
    json!({ "layout": { "algorithm": "stack", "direction": "column", "spacing": "{{config.gap}}", "padding": 12 },
            "slots": { "header": { "max": 1, "accepts": ["richtext"], "placement": "top" }, "cards": { "accepts": ["cell:did:bns:alice#card", "shape"] } },
            "chrome": { "background": "#f6f7fb", "radius": 12, "title": { "text": "{{config.title}}", "slot": "header" }, "empty": "Drop cards here" } })
}

fn diag_text(r: &Value) -> String {
    r["error"]["data"]["diagnostics"].to_string()
}

#[test]
fn composite_controls_with_dependencies() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let ws1 = workspace(&mut srv, "Boards").await;
        // the board needs the card first
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "board0", &board_files(composition(), json!({}))).await })).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED", "{r}");
        assert!(r["error"]["data"]["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "DEP_MISSING"), "{r}");
        let card = srv.rpc("ext.build", json!({ "files": upload(&srv, "card", &kpi_files(&component("card", json!({})), "Card")).await })).await;
        let card_id = card["def_entity_id"].as_str().unwrap_or_else(|| panic!("{card}")).to_string();
        // what composition.json may say
        for (comp, extra, needle) in [
            (json!({ "layout": { "algorithm": "stack" }, "slots": {}, "events": {} }), json!({}), "events"),
            (json!({ "layout": { "algorithm": "grid" }, "slots": {} }), json!({}), "layout.algorithm"),
            (json!({ "layout": { "algorithm": "fixed" }, "slots": { "a": { "placement": "stack" } } }), json!({}), "fixed"),
            (json!({ "layout": { "algorithm": "stack", "spacing": "{{config.nope}}" }, "slots": {} }), json!({}), "config.nope"),
            (json!({ "layout": { "algorithm": "stack" }, "slots": { "Bad": {} } }), json!({}), "slot name"),
            (json!({ "layout": { "algorithm": "stack" }, "slots": { "a": { "accepts": ["cell:did:bns:bob#other"] } } }), json!({}), "cell:did:bns:bob#other"),
            (composition(), json!({ "manifest_version": 1 }), "manifest_version 2"),
            (composition(), json!({ "accepts": ["buckyos.record"] }), "container of Blocks"),
            (composition(), json!({ "deps": ["did:bns:alice#board"] }), "itself"),
        ] {
            let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "board-bad", &board_files(comp.clone(), extra.clone())).await })).await;
            assert_eq!(r["error"]["code"], "BUILD_FAILED", "{comp} {extra}: {r}");
            assert!(diag_text(&r).contains(needle), "{needle}: {r}");
        }
        let b = srv.rpc("ext.build", json!({ "files": upload(&srv, "board", &board_files(composition(), json!({}))).await })).await;
        assert_eq!(b["status"], "accepted", "{b}");
        let board_id = b["def_entity_id"].as_str().unwrap().to_string();
        let payload = srv.rpc("doc.read", json!({ "entity_id": board_id })).await["content"]["payload"].clone();
        assert_eq!((payload["kind"].as_str(), payload["manifest_version"].as_u64()), (Some("composite"), Some(2)));
        assert_eq!(payload["deps"], json!([{ "ident": "did:bns:alice#card", "entity_id": card_id }]));
        assert_eq!(payload["composition"]["slots"]["cards"]["accepts"][0], "cell:did:bns:alice#card");

        // an instance: a composite container with a slotted card
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "sf-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "a", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "sf", "title": "s" } },
            { "op": "entity.create", "entity_id": "sf", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a", "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "s", "content_folder_id": "sf-content" } },
            { "op": "entity.create", "entity_id": "board-1", "type_id": "buckyos.container", "parent_id": "sf", "order_key": "a", "placement": { "x": 0, "y": 0, "w": "auto", "h": "auto" },
              "payload": { "kind": "composite", "def_ref": { "entity_id": board_id }, "config": { "title": "Sprint", "gap": 4 } } },
            { "op": "entity.create", "entity_id": "card-1", "type_id": "buckyos.cell", "parent_id": "board-1", "order_key": "a", "placement": { "x": "auto", "y": "auto", "w": 240, "h": 120 },
              "payload": { "view": { "type": "declarative" }, "def_ref": { "entity_id": card_id }, "slot": "cards" } },
        ])).await;
        // narrowing the card names the board that builds on it, and the card's instance; nothing is committed
        let mut narrow = component("card", json!({}));
        narrow["bindings"]["sales"]["required"] = json!(true);
        let base = json!({ "def_rev": card["def_rev"], "dir_rev": card["dir_rev"] });
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "card-n", &kpi_files(&narrow, "Card")).await, "expect": base })).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED", "{r}");
        let diags = r["error"]["data"]["diagnostics"].as_array().unwrap();
        assert!(diags.iter().any(|d| d["file"] == "did:bns:alice#board" && d["dependents"][0]["def_entity_id"] == json!(board_id)), "{r}");
        assert!(diags.iter().any(|d| d["instances"][0]["entity_id"] == "card-1"), "{r}");
        // the board may change its layout and look freely, but not strand the Blocks of its instances
        let bbase = json!({ "def_rev": b["def_rev"], "dir_rev": b["dir_rev"] });
        let mut tighter = composition();
        tighter["slots"].as_object_mut().unwrap().remove("cards");
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "board-n", &board_files(tighter, json!({}))).await, "expect": bbase })).await;
        assert!(diag_text(&r).contains("slot cards, which the control no longer has") && diag_text(&r).contains("board-1"), "{r}");
        let mut row = composition();
        row["layout"] = json!({ "algorithm": "stack", "direction": "row", "spacing": 24 });
        let b2 = srv.rpc("ext.build", json!({ "files": upload(&srv, "board-row", &board_files(row, json!({}))).await, "expect": bbase })).await;
        assert_eq!((b2["action"].as_str(), b2["version"].as_u64()), (Some("rebuilt"), Some(2)), "{b2}");
        let kids = srv.rpc("doc.read", json!({ "entity_id": "card-1" })).await;
        assert_eq!(kids["content"]["payload"]["slot"], "cards", "the instance's Blocks are untouched");
        // the card cannot be deleted while the board builds on it
        let life = srv.rpc("doc.read", json!({ "entity_id": card_id })).await["life_rev"].clone();
        assert_eq!(srv.commit_raw(json!([{ "op": "entity.delete", "entity_id": card_id, "expect": { "rev": life } }])).await["code"], "REFERENCE_BROKEN");

        // a package export carries the card once; a pull does not
        let ex = srv.rpc("ext.export", json!({ "entity_ids": [board_id, card_id, "board-1"] })).await;
        let idents: Vec<&str> = ex["manifest"]["controls"].as_array().unwrap().iter().map(|c| c["ident"].as_str().unwrap()).collect();
        assert_eq!(idents.len(), 2, "{ex}");
        let board_entry = ex["manifest"]["controls"].as_array().unwrap().iter().find(|c| c["kind"] == "composite").unwrap();
        assert_eq!(board_entry["deps"], json!(["did:bns:alice#card"]));
        assert_eq!(ex["manifest"]["manifest_version"], aiworkspace_core::types::MANIFEST_VERSION);
        let only = srv.rpc("ext.export", json!({ "entity_ids": [board_id] })).await;
        assert_eq!(only["manifest"]["controls"].as_array().unwrap().len(), 2, "the closure follows def_dep");
        let pull = srv.rpc("ext.export", json!({ "entity_ids": [board_id], "purpose": "pull" })).await;
        assert_eq!(pull["controls"].as_array().unwrap().len(), 1);

        // into the library, then into a fresh Workspace: asking for the board brings the card, card first
        let inst = srv.rpc("ext.install", json!({ "from": { "workspace_id": ws1, "entity_ids": [board_id] }, "package": { "name": "boards", "version": "1.0.0" } })).await;
        assert_eq!(inst["action"], "installed", "{inst}");
        let lib = srv.rpc("ext.list_library", json!({})).await;
        let listed = lib["packages"][0]["controls"].as_array().unwrap().iter().find(|c| c["ident"] == "did:bns:alice#board").unwrap().clone();
        assert_eq!(listed["deps"], json!(["did:bns:alice#card"]), "{lib}");
        workspace(&mut srv, "Fresh").await;
        let im = srv.rpc("ext.import", json!({ "items": [{ "pkg_id": "boards", "ident": "did:bns:alice#board" }] })).await;
        assert_eq!(im["status"], "accepted", "{im}");
        let order: Vec<&str> = im["controls"].as_array().unwrap().iter().map(|c| c["ident"].as_str().unwrap()).collect();
        assert_eq!(order, ["did:bns:alice#card", "did:bns:alice#board"]);
        let new_card = im["controls"][0]["def_entity_id"].as_str().unwrap().to_string();
        let nb = srv.rpc("doc.read", json!({ "entity_id": im["controls"][1]["def_entity_id"] })).await["content"]["payload"].clone();
        assert_eq!(nb["deps"][0]["entity_id"], json!(new_card));
        // a Workspace that has its own card keeps it: the board builds on what is there
        workspace(&mut srv, "Own card").await;
        let own = srv.rpc("ext.build", json!({ "files": upload(&srv, "card-own", &kpi_files(&component("card", json!({})), "Mine")).await })).await;
        let im = srv.rpc("ext.import", json!({ "items": [{ "pkg_id": "boards", "ident": "did:bns:alice#board" }] })).await;
        assert_eq!((im["controls"][0]["action"].as_str(), im["controls"][1]["action"].as_str()), (Some("satisfied"), Some("created")), "{im}");
        assert_eq!(im["controls"][0]["def_entity_id"], own["def_entity_id"]);

        // ext.pack: the service writes the .pikg into alice's exports bucket; the same bundle packs the same bytes,
        // and the package installs (read_pikg + verify_bundle) like one the CLI made
        srv.ws = ws1.clone();
        let p1 = srv.rpc("ext.pack", json!({ "entity_ids": [board_id], "package": { "name": "boards", "version": "2.0.0", "title": "Boards" } })).await;
        assert_eq!((p1["key"].as_str(), p1["pkg_id"].as_str(), p1["app_did"].as_str()), (Some("boards-2.0.0.pikg"), Some("boards.alice.bns.did"), Some("did:bns:boards.alice")), "{p1}");
        assert!(p1["app_doc_object_id"].as_str().unwrap().starts_with("appdoc:"), "{p1}");
        let p2 = srv.rpc("ext.pack", json!({ "entity_ids": [board_id, card_id], "package": { "name": "boards", "version": "2.0.0", "title": "Boards" } })).await;
        assert_eq!(p1["digest"], p2["digest"], "deterministic");
        let r = srv.cli("ext.install", json!({ "pikg": { "bucket_id": p2["bucket_id"], "key": p2["key"] }, "mode": "dev" })).await;
        assert_eq!((r["action"].as_str(), r["pkg_id"].as_str(), r["version"].as_str()), (Some("installed"), Some("boards.alice.bns.did"), Some("2.0.0")), "{r}");
        assert_eq!(r["controls"].as_array().unwrap().len(), 2);
        let bad = srv.rpc("ext.pack", json!({ "entity_ids": [card_id], "package": { "name": "Bad Name" } })).await;
        assert_eq!(bad["error"]["code"], "INVALID_OPERATION", "{bad}");
        // a package that leaves out what a control builds on is refused
        let files: Vec<(String, Vec<u8>)> = board_files(composition(), json!({})).into_iter().map(|(n, t)| (format!("controls/board/{n}"), t.into_bytes())).collect();
        let digest = aiworkspace_store::ext::content_digest(files.iter().map(|(p, b)| (p.strip_prefix("controls/board/").unwrap(), b.as_slice())));
        let manifest = json!({ "manifest_version": 2, "purpose": "aiws", "workspace_templates": [],
                               "controls": [{ "ident": "did:bns:alice#board", "name": "board", "kind": "composite", "version": 1, "digest": digest, "dir": "controls/board/", "deps": ["did:bns:alice#card"] }] });
        let mut refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
        let m = manifest.to_string().into_bytes();
        refs.push(("aiws-manifest.json", m));
        let open = srv.nfs.put("alice", "exports", "open.pikg", pikg(&refs, false)).await;
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": open["obj_id"] } })).await;
        assert_eq!(r["error"]["code"], "LIBRARY_PACKAGE_INVALID", "{r}");
        assert!(r["error"]["detail"].as_str().unwrap().contains("does not carry"), "{r}");
    })
}

fn card_v3(events: Value) -> Vec<(&'static str, String)> {
    let c = json!({ "manifest_version": 3, "ident": { "author_did": ALICE, "name": "card" }, "kind": "html", "host_api": 3, "title": "Card", "accepts": ["buckyos.record"],
                    "allow_no_source": true, "events": events, "entry": { "html": "view.html", "js": "behavior.js" } });
    vec![("component.json", c.to_string()), ("view.html", "<button id=d>Done</button>".into()), ("behavior.js", "d.onclick=()=>aiws.emit('completed',{title:'x'});aiws.ready()".into())]
}

fn surface_ops() -> Value {
    json!([
        { "op": "entity.create", "entity_id": "sf-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "a", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "sf", "title": "s" } },
        { "op": "entity.create", "entity_id": "sf", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a", "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "s", "content_folder_id": "sf-content" } },
    ])
}

#[test]
fn events_buttons_bubbling_and_migrations() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        workspace(&mut srv, "Events").await;
        let completed = json!({ "completed": { "title": "Done", "params": { "title": { "type": "string" }, "task": { "type": "entity" } } } });
        // events need manifest_version 3, and so does host API 3
        let mut v2 = card_v3(completed.clone());
        v2[0].1 = v2[0].1.replace("\"manifest_version\":3", "\"manifest_version\":2");
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "card-v2", &v2).await })).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED", "{r}");
        assert!(diag_text(&r).contains("manifest_version 3"), "{r}");
        let card = srv.rpc("ext.build", json!({ "files": upload(&srv, "card", &card_v3(completed.clone())).await })).await;
        assert_eq!(card["action"], "created", "{card}");
        let card_id = card["def_entity_id"].as_str().unwrap().to_string();
        let payload = srv.rpc("doc.read", json!({ "entity_id": card_id })).await["content"]["payload"].clone();
        assert_eq!((payload["html"]["api_version"].as_u64(), payload["events"]["completed"]["title"].as_str()), (Some(3), Some("Done")), "{payload}");
        let outline = srv.rpc("doc.outline", json!({})).await;
        let e = outline["entities"].as_array().unwrap().iter().find(|e| e["entity_id"] == json!(card_id)).unwrap().clone();
        assert_eq!(e["def_events"], json!(["completed"]));

        // a declarative button raises a declared event only
        let mut kpi = component("kpi", json!({ "manifest_version": 3, "events": { "refresh": {} } }));
        let button = |emit: &str| json!({ "items": [{ "kind": "button", "label": "Refresh", "emit": emit }] }).to_string();
        let files = |c: &Value, emit: &str| vec![("component.json", c.to_string()), ("declarative.json", button(emit)), ("AGENT.md", "#".to_string())];
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-b1", &files(&kpi, "reload")).await, "dry_run": true })).await;
        assert!(r["error"]["data"]["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "EVENT_UNDECLARED"), "{r}");
        assert_eq!(srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-b2", &files(&kpi, "refresh")).await, "dry_run": true })).await["status"], "checked");
        kpi["manifest_version"] = json!(2);
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-b3", &files(&kpi, "refresh")).await, "dry_run": true })).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED");

        // a composite re-raises a child's event with its params; a slot whose controls do not raise it is refused
        let mut comp = composition();
        comp["events"] = json!({ "card_done": { "from": { "slot": "cards", "event": "completed" } } });
        let board = srv.rpc("ext.build", json!({ "files": upload(&srv, "board", &board_files(comp.clone(), json!({ "manifest_version": 3 }))).await })).await;
        assert_eq!(board["action"], "created", "{board}");
        let board_id = board["def_entity_id"].as_str().unwrap().to_string();
        let bp = srv.rpc("doc.read", json!({ "entity_id": board_id })).await["content"]["payload"].clone();
        assert_eq!(bp["events"]["card_done"]["from"], json!({ "slot": "cards", "event": "completed" }));
        assert_eq!(bp["events"]["card_done"]["params"]["title"]["type"], "string", "{bp}");
        let mut bad = comp.clone();
        bad["events"] = json!({ "x": { "from": { "slot": "header", "event": "completed" } } });
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "board-x", &board_files(bad, json!({ "manifest_version": 3 }))).await, "force": true })).await;
        assert!(r["error"]["data"]["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "EVENT_UNDECLARED"), "{r}");
        // grid (P3): columns required
        let mut grid = comp.clone();
        grid["layout"] = json!({ "algorithm": "grid", "columns": 3, "gap": "{{config.gap}}" });
        grid["slots"]["header"]["placement"] = json!("stack");
        assert_eq!(srv.rpc("ext.build", json!({ "files": upload(&srv, "board-g", &board_files(grid.clone(), json!({ "manifest_version": 3 }))).await, "dry_run": true, "force": true })).await["status"], "checked");
        grid["layout"] = json!({ "algorithm": "grid" });
        assert_eq!(srv.rpc("ext.build", json!({ "files": upload(&srv, "board-g2", &board_files(grid, json!({ "manifest_version": 3 }))).await, "dry_run": true, "force": true })).await["error"]["code"], "BUILD_FAILED");

        // instances: a board with a card that binds the event, both written per property
        srv.commit(surface_ops()).await;
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "board-1", "type_id": "buckyos.container", "parent_id": "sf", "order_key": "a", "placement": { "x": 0, "y": 0, "w": "auto", "h": "auto" },
              "payload": { "kind": "composite", "def_ref": { "entity_id": board_id }, "config": { "title": "Sprint" } } },
            { "op": "entity.create", "entity_id": "card-1", "type_id": "buckyos.cell", "parent_id": "board-1", "order_key": "a", "placement": { "x": "auto", "y": "auto", "w": 240, "h": 120 },
              "payload": { "view": { "type": "html" }, "def_ref": { "entity_id": card_id }, "slot": "cards" } },
            { "op": "entity.set_props", "entity_id": "card-1", "key": "on", "props": { "completed": { "kind": "notify", "text": "{{event.title}} done" } } },
            { "op": "entity.set_props", "entity_id": "board-1", "key": "on", "props": { "card_done": { "kind": "notify", "text": "a card" } } },
        ])).await;
        let card_on = srv.rpc("doc.read", json!({ "entity_id": "card-1" })).await;
        assert_eq!(card_on["content"]["payload"]["on"]["completed"]["kind"], "notify", "{card_on}");
        // the card stops carrying `title`: the instance reading {{event.title}} is named, and so is the board building on it
        let cbase = |r: &Value| json!({ "def_rev": r["def_rev"], "dir_rev": r["dir_rev"] });
        let narrowed = json!({ "completed": { "title": "Done", "params": { "task": { "type": "entity" } } } });
        let r = srv.rpc("ext.build", json!({ "files": upload(&srv, "card-n", &card_v3(narrowed)).await, "expect": cbase(&card) })).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED", "{r}");
        assert!(r["error"]["data"]["diagnostics"].as_array().unwrap().iter().any(|d| d["instances"][0]["entity_id"] == "card-1"), "{r}");
        // the board moves its cards to a new slot: without a migration its instance strands them; with one they move
        let mut moved = comp.clone();
        moved["slots"] = json!({ "header": { "max": 1, "accepts": ["richtext"], "placement": "top" }, "items": { "accepts": ["cell:did:bns:alice#card"] } });
        moved["events"] = json!({ "card_done": { "from": { "slot": "items", "event": "completed" } } });
        let bfiles = upload(&srv, "board-m", &board_files(moved, json!({ "manifest_version": 3 }))).await;
        let r = srv.rpc("ext.build", json!({ "files": bfiles, "expect": cbase(&board) })).await;
        assert!(diag_text(&r).contains("card-1") && diag_text(&r).contains("slot cards"), "{r}");
        let migration = json!({ "slots": { "rename": { "cards": "items" } }, "config": { "rename": { "title": "heading" }, "fill": { "gap": 4 } } });
        let dry = srv.rpc("ext.build", json!({ "files": bfiles, "expect": cbase(&board), "migration": migration, "dry_run": true })).await;
        let plan = dry["plan"].as_array().unwrap();
        assert_eq!(plan.len(), 1, "{dry}");
        assert_eq!(plan[0]["instance"], "board-1");
        let ok = srv.rpc("ext.build", json!({ "files": bfiles, "expect": cbase(&board), "migration": migration })).await;
        assert_eq!((ok["action"].as_str(), ok["migrated"].clone()), (Some("rebuilt"), json!(["board-1"])), "{ok}");
        let b1 = srv.rpc("doc.read", json!({ "entity_id": "board-1" })).await["content"]["payload"].clone();
        assert_eq!(b1["config"], json!({ "heading": "Sprint", "gap": 4 }), "{b1}");
        assert_eq!(b1["on"]["card_done"]["kind"], "notify", "an instance keeps its own handlers");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": "card-1" })).await["content"]["payload"]["slot"], "items");
        let r = srv.rpc("doc.read", json!({ "entity_id": "board-1" })).await;
        assert!(r["content"]["key_revs"]["p:config.heading"].as_u64().is_some(), "{r}");
    })
}

#[test]
fn upgrades_from_the_library() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let ws1 = workspace(&mut srv, "Dev").await;
        let c = component("kpi", json!({}));
        let b = srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi", &kpi_files(&c, "Total")).await })).await;
        let dev_def = b["def_entity_id"].as_str().unwrap().to_string();
        let install = |v: &str| json!({ "from": { "workspace_id": ws1, "entity_ids": [dev_def] }, "package": { "name": "acme-kpi", "version": v } });
        assert_eq!(srv.rpc("ext.install", install("1.0.0")).await["action"], "installed");

        // in use elsewhere: an instance with its own override and binding
        let _ws2 = workspace(&mut srv, "Use").await;
        let im = srv.rpc("ext.import", json!({ "items": [{ "pkg_id": "acme-kpi", "ident": "did:bns:alice#kpi" }] })).await;
        let def = im["controls"][0]["def_entity_id"].as_str().unwrap().to_string();
        srv.commit(surface_ops()).await;
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "sales", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "s", "payload": { "fields": [{ "field_id": "amount", "name": "amount", "type": "number" }] } },
            { "op": "entity.create", "entity_id": "cell-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "a", "placement": { "x": 0, "y": 0, "w": 240, "h": 120 },
              "payload": { "view": { "type": "declarative" }, "def_ref": { "entity_id": def }, "config": { "label": "Mine" }, "bindings": { "sales": { "entity_id": "sales" } } } },
        ])).await;
        let item = json!([{ "def_entity_id": def }]);
        assert_eq!(srv.rpc("ext.upgrade", json!({ "items": item })).await["controls"][0]["action"], "unchanged");

        // 2.0.0 renames the binding: refused without a migration, planned and applied with one
        srv.ws = ws1.clone();
        let mut c2 = component("kpi", json!({}));
        c2["bindings"] = json!({ "orders": { "accepts": ["buckyos.table-source"] } });
        let base = json!({ "def_rev": b["def_rev"], "dir_rev": b["dir_rev"] });
        assert_eq!(srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi2", &kpi_files(&c2, "Orders")).await, "expect": base })).await["action"], "rebuilt");
        assert_eq!(srv.rpc("ext.install", install("2.0.0")).await["action"], "upgraded");
        srv.ws = _ws2.clone();
        let r = srv.rpc("ext.upgrade", json!({ "items": item })).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED", "{r}");
        assert!(diag_text(&r).contains("binds sales"), "{r}");
        let migration = json!({ "did:bns:alice#kpi": { "bindings": { "rename": { "sales": "orders" } } } });
        let dry = srv.rpc("ext.upgrade", json!({ "items": item, "migration": migration, "dry_run": true })).await;
        assert_eq!(dry["plan"][0]["ops"][0]["props"], json!({ "sales": null, "orders": { "entity_id": "sales" } }), "{dry}");
        let up = srv.rpc("ext.upgrade", json!({ "items": item, "migration": migration })).await;
        let ctl = &up["controls"][0];
        assert_eq!((ctl["action"].as_str(), ctl["from"].as_str(), ctl["to"].as_str()), (Some("upgraded"), Some("1.0.0"), Some("2.0.0")), "{up}");
        let cell = srv.rpc("doc.read", json!({ "entity_id": "cell-1" })).await["content"]["payload"].clone();
        assert_eq!((cell["config"]["label"].as_str(), cell["bindings"]["orders"]["entity_id"].as_str()), (Some("Mine"), Some("sales")), "{cell}");
        let p = srv.rpc("doc.read", json!({ "entity_id": def })).await["content"]["payload"].clone();
        assert_eq!((p["provenance"]["version"].as_str(), p["declarative"]["items"][0]["label"].as_str()), (Some("2.0.0"), Some("Orders")));
        assert_eq!(srv.rpc("ext.upgrade", json!({ "items": item })).await["controls"][0]["action"], "unchanged");

        // a local build after the import: the next upgrade lists what would be replaced, force replaces it
        let pulled = srv.rpc("ext.export", json!({ "entity_ids": [def], "purpose": "pull" })).await;
        let lbase = json!({ "def_rev": pulled["controls"][0]["def_rev"], "dir_rev": pulled["controls"][0]["dir_rev"] });
        let mut local = kpi_files(&c2, "Orders");
        local.push(("notes.md", "mine".into()));
        assert_eq!(srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-local", &local).await, "expect": lbase })).await["action"], "rebuilt");
        srv.ws = ws1.clone();
        srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi3", &kpi_files(&c2, "Orders 3")).await, "force": true })).await;
        assert_eq!(srv.rpc("ext.install", install("3.0.0")).await["action"], "upgraded");
        srv.ws = _ws2.clone();
        let r = srv.rpc("ext.upgrade", json!({ "items": item })).await;
        assert_eq!((r["error"]["code"].as_str(), r["error"]["sub_code"].as_str()), (Some("INVALID_OPERATION"), Some("EXT_LOCAL_CHANGES")), "{r}");
        assert_eq!(r["error"]["data"]["files"]["removed"], json!(["notes.md"]), "{r}");
        assert_eq!(srv.rpc("ext.upgrade", json!({ "items": item, "force": true })).await["controls"][0]["action"], "upgraded");
        // a plain import of an identity held from another version answers the library's version
        let _ws3 = workspace(&mut srv, "Third").await;
        srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-own", &kpi_files(&c2, "Own")).await })).await;
        let r = srv.rpc("ext.import", json!({ "items": [{ "pkg_id": "acme-kpi", "ident": "did:bns:alice#kpi" }] })).await;
        assert_eq!((r["error"]["sub_code"].as_str(), r["error"]["data"]["library_version"].as_str()), (Some("EXT_IDENT_EXISTS"), Some("3.0.0")), "{r}");
    })
}

/// The template source of the tests below in the current Workspace: the Surface `sf` with a `kpi` instance bound to
/// `tasks` and a table view of `notes` (both under `data`), and `other`, which the Surface does not use. Answers the
/// definition of `kpi`.
async fn team_board_source(srv: &Srv) -> String {
    let c = component("kpi", json!({}));
    let kpi = srv.rpc("ext.build", json!({ "files": upload(srv, "kpi", &kpi_files(&c, "Total")).await })).await;
    let def = kpi["def_entity_id"].as_str().unwrap().to_string();
    srv.commit(surface_ops()).await;
    srv.commit(json!([
        { "op": "entity.create", "entity_id": "tasks", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "t",
          "payload": { "fields": [{ "field_id": "title", "name": "title", "type": "text" }] } },
        { "op": "table.insert_records", "source_id": "tasks", "records": [{ "record_id": "r1", "values": { "title": "first" } }] },
        { "op": "entity.create", "entity_id": "notes", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "u",
          "payload": { "fields": [{ "field_id": "text", "name": "text", "type": "text" }] } },
        { "op": "table.insert_records", "source_id": "notes", "records": [{ "record_id": "n1", "values": { "text": "Welcome, {{params.team_name}}" } }] },
        { "op": "entity.create", "entity_id": "kpi-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "a", "placement": { "x": 0, "y": 0, "w": 240, "h": 120 },
          "payload": { "view": { "type": "declarative" }, "def_ref": { "entity_id": def }, "title": "{{params.team_name}} board", "config": { "label": "{{params.team_name}} tasks" }, "bindings": { "sales": { "entity_id": "tasks" } } } },
        { "op": "entity.create", "entity_id": "notes-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "b", "placement": { "x": 0, "y": 200, "w": 240, "h": 120 },
          "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "notes" } } },
        // not part of the template: another Surface's content
        { "op": "entity.create", "entity_id": "other", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "v", "payload": { "fields": [{ "field_id": "x", "name": "x", "type": "text" }] } },
    ])).await;
    def
}

#[test]
fn workspace_templates_from_snapshot_to_new_workspaces() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let ws1 = workspace(&mut srv, "Team Tasks").await;
        let def = team_board_source(&srv).await;
        let spec = json!({ "id": "team-board", "title": "Team board", "params": { "team_name": { "type": "string", "title": "Team", "default": "Team" } }, "reset": { "tables": ["tasks"] } });
        let ex = srv.rpc("ext.export_template", json!({ "surfaces": ["sf"], "template": spec })).await;
        assert_eq!(ex["template"]["requires"]["controls"], json!(["did:bns:alice#kpi"]), "{ex}");
        assert_eq!(ex["controls"], json!([def]));
        let paths: Vec<&str> = ex["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
        assert!(paths.contains(&"templates/team-board/snapshot.json") && paths.iter().any(|p| p.starts_with("templates/team-board/objects/")), "{paths:?}");
        let bad = srv.rpc("ext.export_template", json!({ "surfaces": ["sf"], "template": { "id": "x", "title": "X", "reset": { "tables": ["other"] } } })).await;
        assert_eq!(bad["error"]["code"], "INVALID_OPERATION", "{bad}");

        // into the library: no Workspace is created; the control it needs comes along
        let count = |v: &Value| v["workspaces"].as_array().map_or(0, Vec::len);
        let before = count(&srv.rpc("ws.list", json!({})).await);
        let inst = srv.rpc("ext.install", json!({ "from": { "workspace_id": ws1, "templates": [{ "surfaces": ["sf"], "template": spec }] }, "package": { "name": "team-kit", "version": "1.0.0" } })).await;
        assert_eq!((inst["action"].as_str(), inst["templates"].clone()), (Some("installed"), json!(["team-board"])), "{inst}");
        assert_eq!(count(&srv.rpc("ws.list", json!({})).await), before, "installing creates no Workspace");
        let lib = srv.rpc("ext.list_library", json!({})).await;
        let pkg = lib["packages"].as_array().unwrap().iter().find(|p| p["pkg_id"] == "team-kit").unwrap().clone();
        assert_eq!((pkg["templates"][0]["id"].as_str(), pkg["controls"][0]["ident"].as_str(), pkg["manifest_version"].as_i64()), (Some("team-board"), Some("did:bns:alice#kpi"), Some(aiworkspace_core::types::MANIFEST_VERSION as i64)), "{pkg}");

        // two creations, two independent Workspaces; parameters replaced, the reset table empty, the instance bound
        let a = srv.rpc("ext.create_from_template", json!({ "pkg_id": "team-kit", "template_id": "team-board", "params": { "team_name": "Red" } })).await;
        let info = srv.rpc("ws.get_info", json!({ "workspace_id": a["workspace_id"] })).await;
        assert_eq!(info["from_template"], json!({ "pkg_id": "team-kit", "template_id": "team-board", "version": "1.0.0" }), "M18: {info}");
        let b = srv.rpc("ext.create_from_template", json!({ "pkg_id": "team-kit", "template_id": "team-board", "title": "Blue team" })).await;
        let (wa, wb) = (a["workspace_id"].as_str().unwrap_or_else(|| panic!("{a}")).to_string(), b["workspace_id"].as_str().unwrap_or_else(|| panic!("{b}")).to_string());
        assert_ne!(wa, wb, "{a} {b}");
        assert_eq!(count(&srv.rpc("ws.list", json!({})).await), before + 2);
        srv.ws = wa.clone();
        let cell = srv.rpc("doc.read", json!({ "entity_id": "kpi-1" })).await["content"]["payload"].clone();
        assert_eq!((cell["config"]["label"].as_str(), cell["title"].as_str()), (Some("Red tasks"), Some("Red board")), "{cell}");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": def })).await["content"]["payload"]["ident"]["name"], "kpi", "the definition came with the snapshot");
        assert_eq!(srv.rpc("doc.query", json!({ "sql": "SELECT _id FROM tasks" })).await["rows"], json!([]), "reset");
        let notes = srv.rpc("doc.query", json!({ "sql": "SELECT _record FROM notes" })).await;
        assert_eq!(serde_json::from_str::<Value>(notes["rows"][0][0].as_str().unwrap_or_else(|| panic!("{notes}"))).unwrap()["values"]["text"], "Welcome, Red");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": "other" })).await["error"]["code"], "NOT_FOUND", "only what the Surface needs");
        srv.commit(json!([{ "op": "entity.set_props", "entity_id": "kpi-1", "key": "config", "props": { "label": "changed" } }])).await;
        srv.ws = wb.clone();
        assert_eq!(srv.rpc("ws.get_info", json!({})).await["title"], "Blue team");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": "kpi-1" })).await["content"]["payload"]["config"]["label"], "Team tasks", "defaults, and independent of the first");

        // ext.pack carries the template too; the library checks it like a control
        srv.ws = ws1.clone();
        let packed = srv.rpc("ext.pack", json!({ "entity_ids": [def], "templates": [{ "surfaces": ["sf"], "template": spec }], "package": { "name": "team-kit-pikg", "version": "1.0.0" } })).await;
        assert!(packed["key"].as_str().is_some(), "{packed}");
        let r = srv.cli("ext.install", json!({ "pikg": { "bucket_id": packed["bucket_id"], "key": packed["key"] } })).await;
        assert_eq!(r["templates"], json!(["team-board"]), "{r}");
    })
}

/// `ext.add_from_template` (画报单 AW1): a template's Surface added under a canvas folder of an existing Workspace — every
/// id from the seed, references following them, parameters and the reset table as at creation, the control it needs
/// brought along (or the one held there used), the data it binds loaded under `data`; the same seed again writes
/// nothing, another seed adds another canvas; without `structure` on the folder nothing is written. A template's `meta`
/// travels through the package and the library as it is.
#[test]
fn templates_added_into_existing_workspaces() {
    run_test(|| async move {
        let tokens = json!({ "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-cli": cli_identity() });
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens).await;
        let ws1 = workspace(&mut srv, "Team Tasks").await;
        let def = team_board_source(&srv).await;
        let meta = json!({ "kind": "reading", "mode": "issue", "roles": { "kpi-1": "lead", "notes-1": "item" } });
        let spec = json!({ "id": "team-board", "title": "Team board", "params": { "team_name": { "type": "string", "title": "Team", "default": "Team" } },
                           "reset": { "tables": ["tasks"] }, "meta": meta, "category": "canvas" });
        let bad = srv.rpc_raw("ext.export_template", json!({ "surfaces": ["sf"], "template": { "id": "x", "title": "X", "category": "board" } })).await;
        assert_eq!(bad["result"]["error"]["code"], "INVALID_OPERATION", "{bad}");
        for bad in [json!("issue"), json!({ "pad": "x".repeat(4096) })] {
            let mut t = spec.clone();
            t["meta"] = bad;
            let r = srv.rpc_raw("ext.export_template", json!({ "surfaces": ["sf"], "template": t })).await;
            assert_eq!(r["result"]["error"]["code"], "INVALID_OPERATION", "{r}");
        }
        // through a package: the library checks the item and lists `meta` as it is
        let packed = srv.rpc("ext.pack", json!({ "entity_ids": [def], "templates": [{ "surfaces": ["sf"], "template": spec }], "package": { "name": "team-kit", "version": "1.0.0" } })).await;
        let inst = srv.cli("ext.install", json!({ "pikg": { "bucket_id": packed["bucket_id"], "key": packed["key"] } })).await;
        let pkg_id = inst["pkg_id"].as_str().unwrap_or_else(|| panic!("{inst}")).to_string();
        let lib = srv.rpc("ext.list_library", json!({})).await;
        let pkg = lib["packages"].as_array().unwrap().iter().find(|p| p["pkg_id"] == json!(pkg_id)).unwrap().clone();
        assert_eq!((pkg["templates"][0]["meta"].clone(), pkg["templates"][0]["category"].as_str()), (meta.clone(), Some("canvas")), "{pkg}");
        // a canvas template makes no Workspace (N2)
        let r = srv.rpc("ext.create_from_template", json!({ "pkg_id": pkg_id, "template_id": "team-board" })).await;
        assert_eq!(r["error"]["code"], "INVALID_OPERATION", "{r}");

        // a Workspace without the control; the canvas goes into /surfaces/topic/2026-11
        let ws2 = workspace(&mut srv, "Paper").await;
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "topic", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "a", "name": "topic", "payload": { "kind": "folder", "title": "topic" } },
            { "op": "entity.create", "entity_id": "month", "type_id": "buckyos.container", "parent_id": "topic", "order_key": "a", "name": "2026-11", "payload": { "kind": "folder", "title": "2026-11" } },
        ])).await;
        let add = |ws: &str, parent: &str, seed: &str, extra: Value| {
            let mut p = json!({ "workspace_id": ws, "pkg_id": pkg_id, "template_id": "team-board", "parent_id": parent, "id_seed": seed });
            for (k, v) in extra.as_object().unwrap() {
                p[k] = v.clone();
            }
            srv.rpc_raw("ext.add_from_template", p)
        };
        let seed = "topic-20261130-am";
        let a = add(&ws2, "month", seed, json!({ "title": "Red board", "params": { "team_name": "Red" } })).await["result"].clone();
        let id = |old: &str| aiworkspace_core::plan::clone_id(seed, old);
        assert_eq!((a["created"].as_bool(), a["root_id"].as_str(), a["roots"].clone()), (Some(true), Some(id("sf").as_str()), json!([id("sf")])), "{a}");
        for old in ["sf", "sf-content", "kpi-1", "notes-1", "tasks", "notes", def.as_str()] {
            assert_eq!(a["ids"][old].as_str(), Some(id(old).as_str()), "{old}: {a}");
        }
        assert!(a["ids"].get("other").is_none(), "only what the Surface uses: {a}");
        let root = id("sf");
        let listed = srv.rpc("doc.list", json!({ "at": "/surfaces/topic/2026-11" })).await;
        assert_eq!((listed["items"][0]["entity_id"].as_str(), listed["items"][0]["path"].as_str()), (Some(root.as_str()), Some("/surfaces/topic/2026-11/Red board")), "{listed}");
        // what Desktop opens a canvas with: its content folder, pointing back
        let surface = srv.rpc("doc.read", json!({ "entity_id": root })).await["content"]["payload"].clone();
        assert_eq!((surface["title"].as_str(), surface["content_folder_id"].as_str()), (Some("Red board"), Some(id("sf-content").as_str())), "{surface}");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": id("sf-content") })).await["content"]["payload"]["surface_id"], json!(root));
        let cell = srv.rpc("doc.read", json!({ "entity_id": id("kpi-1") })).await["content"]["payload"].clone();
        assert_eq!((cell["config"]["label"].as_str(), cell["title"].as_str()), (Some("Red tasks"), Some("Red board")), "{cell}");
        assert_eq!((cell["bindings"]["sales"]["entity_id"].as_str(), cell["def_ref"]["entity_id"].as_str()), (Some(id("tasks").as_str()), Some(id(&def).as_str())), "{cell}");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": id("notes-1") })).await["content"]["payload"]["source_ref"]["entity_id"], json!(id("notes")));
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": id(&def) })).await["content"]["payload"]["ident"]["name"], "kpi", "the control came along");
        assert!(srv.records(&id("tasks")).await.is_empty(), "reset");
        assert_eq!(srv.records(&id("notes")).await[0]["values"]["text"], "Welcome, Red");

        // the same seed: nothing written, the same answer
        let head = srv.rpc("ws.get_info", json!({})).await["head_seq"].clone();
        let again = add(&ws2, "month", seed, json!({ "params": { "team_name": "Blue" } })).await["result"].clone();
        assert_eq!((again["created"].as_bool(), again["ids"].clone(), again["head_seq"].clone()), (Some(false), a["ids"].clone(), head.clone()), "{again}");
        // what the canvas was made from is recorded (M18), and its declarative control needed no vouching
        assert_eq!((a["version"].as_str(), again["version"].as_str(), a["trusted_html"].as_bool()), (Some("1.0.0"), Some("1.0.0"), Some(true)), "{a}");
        assert_eq!(srv.rpc("ws.get_info", json!({})).await["head_seq"], head);

        // another seed (the folder by its path): another canvas, the definition now held here used, names moved aside
        let b = add(&ws2, "/surfaces/topic/2026-11", "topic-20261201-am", json!({})).await["result"].clone();
        assert_eq!(b["created"], json!(true), "{b}");
        assert_ne!(b["root_id"], a["root_id"]);
        assert_eq!(b["ids"][def.as_str()], a["ids"][def.as_str()], "{b}");
        let defs = srv.rpc("doc.list", json!({ "at": "/data/extensions", "type": "buckyos.block-def" })).await;
        assert_eq!(defs["items"].as_array().map(Vec::len), Some(1), "{defs}");
        let data = srv.rpc("doc.list", json!({ "at": "/data" })).await;
        let names: Vec<&str> = data["items"].as_array().unwrap().iter().filter_map(|i| i["name"].as_str()).collect();
        assert_eq!(names.iter().filter(|n| n.starts_with("table-")).count(), 4, "each canvas its own copy of the data it binds: {names:?}");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": b["ids"]["kpi-1"] })).await["content"]["payload"]["config"]["label"], "Team tasks", "defaults");

        // into the Workspace the template came from: its own definition is used
        let c = add(&ws1, "surfaces", "again", json!({})).await["result"].clone();
        assert_eq!((c["created"].as_bool(), c["ids"][def.as_str()].as_str()), (Some(true), Some(def.as_str())), "{c}");

        // a reader of the Workspace adds nothing (its own copy of the template in its library)
        srv.rpc("acl.set", json!({ "workspace_id": ws1, "changes": [{ "subject": "bob", "resource": "/", "allow": ["read", "export"] }] })).await;
        srv.rpc("acl.set", json!({ "changes": [{ "subject": "bob", "resource": "/", "allow": ["read"] }] })).await;
        let mine = srv.call_as("tok-bob", "ext.install", json!({ "from": { "workspace_id": ws1, "templates": [{ "surfaces": ["sf"], "template": spec }] }, "package": { "name": "bob-kit" } })).await;
        assert_eq!(mine["result"]["action"], "installed", "{mine}");
        let head = srv.rpc("ws.get_info", json!({})).await["head_seq"].clone();
        let denied = srv.call_as("tok-bob", "ext.add_from_template", json!({ "pkg_id": "bob-kit", "template_id": "team-board", "parent_id": "month", "id_seed": "bob" })).await;
        assert_eq!(denied["result"]["error"]["code"], "PERMISSION_DENIED", "{denied}");
        assert_eq!(srv.rpc("ws.get_info", json!({})).await["head_seq"], head);
        let long = add(&ws2, "month", &"s".repeat(65), json!({})).await;
        assert_eq!(long["result"]["error"]["code"], "INVALID_OPERATION", "{long}");

        // two flow Surfaces in a canvas folder: added side by side in tree order, the folder stays behind; a rich text
        // Block keeps its own text in the new content folder
        srv.ws = ws1.clone();
        let para = |id: &str, text: &str| json!({ "type": "paragraph", "attrs": { "block_id": id }, "content": [{ "type": "text", "text": text }] });
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "sec", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "z", "payload": { "kind": "folder", "title": "sec" } },
            { "op": "entity.create", "entity_id": "s2-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "y", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "s2" } },
            { "op": "entity.create", "entity_id": "s2", "type_id": "buckyos.container", "parent_id": "sec", "order_key": "a", "payload": { "kind": "surface", "layout": { "mode": "flow" }, "title": "{{params.topic}} daily", "content_folder_id": "s2-content" } },
            { "op": "entity.create", "entity_id": "s3-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "z", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "s3" } },
            { "op": "entity.create", "entity_id": "s3", "type_id": "buckyos.container", "parent_id": "sec", "order_key": "b", "payload": { "kind": "surface", "layout": { "mode": "flow" }, "title": "notes", "content_folder_id": "s3-content" } },
            { "op": "entity.create", "entity_id": "hd-doc", "type_id": "buckyos.richtext", "parent_id": "s2-content", "order_key": "a", "payload": { "content": { "type": "doc", "content": [para("p1", "Headline")] } } },
        ])).await;
        let png = srv.nfs.put("alice", "assets", "upload/pic.png", b"\x89PNG\r\n\x1a\nnot really".to_vec()).await;
        let pic = srv.rpc("asset.import_object", json!({ "bucket_id": png["bucket_id"], "key": png["key"] })).await["object_id"].as_str().unwrap().to_string();
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "hd", "type_id": "buckyos.cell", "parent_id": "s2", "order_key": "a", "payload": { "view": { "type": "richtext" }, "source_ref": { "entity_id": "hd-doc" } } },
            { "op": "entity.create", "entity_id": "pic", "type_id": "buckyos.asset-ref", "parent_id": "s2-content", "order_key": "b", "payload": { "object_id": pic, "media_type": "image/png", "size": 1 } },
            { "op": "entity.create", "entity_id": "s1-i1", "type_id": "buckyos.cell", "parent_id": "s2", "order_key": "b", "payload": { "view": { "type": "asset" }, "source_ref": { "entity_id": "pic" } } },
        ])).await;
        let paper = json!({ "id": "daily", "title": "Daily", "params": { "topic": { "type": "string" } }, "category": "paper" });
        let r = srv.rpc("ext.install", json!({ "from": { "workspace_id": ws1, "templates": [{ "surfaces": ["s3", "s2"], "template": paper }] }, "package": { "name": "paper-kit" } })).await;
        let p = srv.rpc("ext.add_from_template", json!({ "workspace_id": ws2, "pkg_id": r["pkg_id"], "template_id": "daily", "parent_id": "topic", "id_seed": "p1", "params": { "topic": "Mars" } })).await;
        let id = |old: &str| aiworkspace_core::plan::clone_id("p1", old);
        assert_eq!((p["roots"].clone(), p["ids"].get("sec")), (json!([id("s2"), id("s3")]), None), "{p}");
        srv.ws = ws2.clone();
        let listed = srv.rpc("doc.list", json!({ "at": "topic" })).await;
        let paths: Vec<&str> = listed["items"].as_array().unwrap().iter().filter_map(|i| i["path"].as_str()).collect();
        assert_eq!(paths, ["/surfaces/topic/2026-11", "/surfaces/topic/Mars daily", "/surfaces/topic/notes"], "{listed}");
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": id("hd") })).await["content"]["payload"]["source_ref"]["entity_id"], json!(id("hd-doc")));
        let doc = srv.rpc("doc.read", json!({ "entity_id": id("hd-doc") })).await;
        assert_eq!(doc["content"]["content"]["content"][0]["content"][0]["text"], "Headline", "{doc}");
        // the picture is this Workspace's now
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": id("s1-i1") })).await["content"]["payload"]["source_ref"]["entity_id"], json!(id("pic")));
        assert_eq!(srv.rpc("doc.read", json!({ "entity_id": id("pic") })).await["content"]["payload"]["object_id"], json!(pic));
        assert_eq!(srv.asset_bytes(&ws2, &pic).await, b"\x89PNG\r\n\x1a\nnot really".to_vec());
    })
}

/// What a template carries follows it on both creations: the placeholders in the words of its rich texts are filled
/// (nested blocks too; a number as text; an empty value leaves no empty text; one half of which is bold stays), and its
/// controls trace to the package they came in, so `ext.upgrade` takes them to its next version without naming it. The
/// canvas and the data stay as the Workspace has them, and a control built here since is never replaced silently.
#[test]
fn template_rich_texts_are_filled_and_template_controls_upgrade() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let source = workspace(&mut srv, "Team Tasks").await;
        let def = team_board_source(&srv).await;
        let text = |t: &str| json!({ "type": "text", "text": t });
        let para = |id: &str, content: Value| json!({ "type": "paragraph", "attrs": { "block_id": id }, "content": content });
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "guide", "type_id": "buckyos.richtext", "parent_id": "sf-content", "order_key": "g", "payload": { "content": { "type": "doc", "content": [
                para("p1", json!([text("Welcome, {{params.team_name}}! "), text("You are {{params.size}}.")])),
                para("p2", json!([text("{{params.motto}}")])),
                { "type": "bullet_list", "attrs": { "block_id": "l" }, "content": [{ "type": "list_item", "attrs": { "block_id": "i" }, "content": [para("p3", json!([text("ask {{params.team_name}}")]))] }] },
                para("p4", json!([text("{{params."), { "type": "text", "text": "team_name}}", "marks": [{ "type": "strong" }] }])),
                para("p5", json!([text("plain")])),
            ] } } },
            { "op": "entity.create", "entity_id": "guide-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "g", "placement": { "x": 300, "y": 0, "w": 300, "h": 300 },
              "payload": { "view": { "type": "richtext" }, "source_ref": { "entity_id": "guide" } } },
            // names people see: a table named with a placeholder beside one already called that, and its columns
            { "op": "entity.create", "entity_id": "plan", "type_id": "buckyos.table-source", "parent_id": "sf-content", "order_key": "h", "name": "Red plan", "payload": { "fields": [{ "field_id": "x", "name": "x", "type": "text" }] } },
            { "op": "entity.create", "entity_id": "team-plan", "type_id": "buckyos.table-source", "parent_id": "sf-content", "order_key": "i", "name": "{{params.team_name}} plan", "payload": { "fields": [
                { "field_id": "a", "name": "Red", "type": "text" }, { "field_id": "b", "name": "{{params.team_name}}", "type": "text" }, { "field_id": "c", "name": "{{params.motto}}", "type": "text" } ] } },
            { "op": "entity.create", "entity_id": "team-plan-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "h", "placement": { "x": 300, "y": 400, "w": 300, "h": 300 },
              "payload": { "view": { "type": "table" }, "title": "{{params.team_name}} plan", "source_ref": { "entity_id": "team-plan" } } },
            { "op": "entity.create", "entity_id": "report", "type_id": "buckyos.wish", "parent_id": "sf-content", "order_key": "j",
              "payload": { "title": "{{params.size}}", "prompt": "Report for {{params.team_name}}", "knowledge": "{{params.team_name}} is a team", "executor": "xllm", "output_mode": "overwrite", "inputs": [] } },
            { "op": "entity.create", "entity_id": "report-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "i", "placement": { "x": 700, "y": 400, "w": 300, "h": 300 },
              "payload": { "view": { "type": "wish" }, "source_ref": { "entity_id": "report" } } },
            { "op": "table.insert_records", "source_id": "team-plan", "records": [{ "record_id": "r1", "values": { "a": "{{params.size}}", "b": "{{params.size}} people" } }] },
        ])).await;
        let params = json!({ "team_name": { "type": "string", "default": "Team" }, "size": { "type": "number", "default": 3 }, "motto": { "type": "string" } });
        let install = |version: &str| {
            let spec = |id: &str, category: &str| json!({ "surfaces": ["sf"], "template": { "id": id, "title": "Team board", "params": params, "category": category } });
            json!({ "from": { "workspace_id": source, "templates": [spec("board", "workspace"), spec("page", "canvas")] }, "package": { "name": "team-kit", "version": version } })
        };
        assert_eq!(srv.rpc("ext.install", install("1.0.0")).await["action"], "installed");

        let made = srv.rpc("ext.create_from_template", json!({ "pkg_id": "team-kit", "template_id": "board", "params": { "team_name": "Red" } })).await;
        let created = made["workspace_id"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
        let existing = workspace(&mut srv, "Existing").await;
        let added = srv.rpc("ext.add_from_template", json!({ "pkg_id": "team-kit", "template_id": "page", "parent_id": "surfaces", "id_seed": "s1", "params": { "team_name": "Red" } })).await;
        let there = |id: &str| added["ids"][id].as_str().unwrap_or_else(|| panic!("{added}")).to_string();
        let places = [(created, def.clone(), "guide".to_string(), "kpi-1".to_string()), (existing, there(&def), there("guide"), there("kpi-1"))];
        for (ws, _, guide, _) in &places {
            let doc = srv.rpc("doc.read", json!({ "workspace_id": ws, "entity_id": guide })).await;
            let blocks = doc["content"]["content"]["content"].as_array().unwrap_or_else(|| panic!("{doc}"));
            let words: Vec<String> = blocks.iter().map(|b| {
                let inner = if b["type"] == "bullet_list" { &b["content"][0]["content"][0] } else { b };
                inner["content"].as_array().into_iter().flatten().map(|t| t["text"].as_str().unwrap()).collect()
            }).collect();
            assert_eq!(words, ["Welcome, Red! You are 3.", "", "ask Red", "{{params.team_name}}", "plain"], "{doc}");
            assert_eq!(blocks.iter().map(|b| b["attrs"]["block_id"].as_str().unwrap()).collect::<Vec<_>>(), ["p1", "p2", "l", "p4", "p5"], "the blocks keep their ids");
        }
        for (ws, id, block) in [(&places[0].0, "team-plan".to_string(), "team-plan-1".to_string()), (&places[1].0, there("team-plan"), there("team-plan-1"))] {
            let table = srv.rpc("doc.read", json!({ "workspace_id": ws, "entity_id": id })).await;
            assert_eq!(table["name"], "Red plan-2", "the name beside it is taken: {table}");
            let fields = &table["content"]["fields"];
            assert_eq!(fields.as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Red", "Red 2", "c"], "{fields}");
            let block = srv.rpc("doc.read", json!({ "workspace_id": ws, "entity_id": block })).await;
            assert_eq!(block["name"], "Red plan", "{block}");
        }
        for (ws, id) in [(&places[0].0, "report".to_string()), (&places[1].0, there("report"))] {
            let wish = srv.rpc("doc.read", json!({ "workspace_id": ws, "entity_id": id })).await["content"]["payload"].clone();
            assert_eq!((wish["prompt"].as_str(), wish["knowledge"].as_str()), (Some("Report for Red"), Some("Red is a team")), "{wish}");
            assert_eq!(wish["title"], "3", "a number is text in a title: {wish}");
        }
        for (ws, id) in [(&places[0].0, "team-plan".to_string()), (&places[1].0, there("team-plan"))] {
            let rows = srv.rpc("doc.read", json!({ "workspace_id": ws, "entity_id": id, "as": "body" })).await;
            assert!(rows["text"].as_str().unwrap_or_else(|| panic!("{rows}")).contains("r1,3,3 people,"), "{rows}");
        }

        // the next version of the package: another control, another label on the canvas
        srv.ws = source.clone();
        srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-next", &kpi_files(&component("kpi", json!({})), "Next")).await, "force": true })).await;
        srv.commit(json!([{ "op": "entity.set_props", "entity_id": "kpi-1", "key": "config", "props": { "label": "template 2" } }])).await;
        assert_eq!(srv.rpc("ext.install", install("1.1.0")).await["action"], "upgraded");
        for (ws, def, _, cell) in &places {
            srv.ws = ws.clone();
            let provenance = srv.rpc("doc.read", json!({ "entity_id": def })).await["content"]["payload"]["provenance"].clone();
            assert_eq!((provenance["pkg_id"].as_str(), provenance["version"].as_str()), (Some("team-kit"), Some("1.0.0")), "{provenance}");
            let item = json!([{ "def_entity_id": def }]);
            let r = srv.rpc("ext.upgrade", json!({ "items": item })).await;
            assert_eq!((r["controls"][0]["action"].as_str(), r["controls"][0]["to"].as_str()), (Some("upgraded"), Some("1.1.0")), "{r}");
            assert_eq!(srv.rpc("doc.read", json!({ "entity_id": cell })).await["content"]["payload"]["config"]["label"], "Red tasks", "the canvas stays");
            let again = srv.rpc("ext.upgrade", json!({ "items": item })).await;
            assert_eq!(again["status"], "unchanged", "{again}");
        }

        // built here since: not replaced without force
        srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-own", &kpi_files(&component("kpi", json!({})), "Own")).await, "force": true })).await;
        srv.ws = source.clone();
        srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi-third", &kpi_files(&component("kpi", json!({})), "Third")).await, "force": true })).await;
        assert_eq!(srv.rpc("ext.install", install("1.2.0")).await["action"], "upgraded");
        srv.ws = places[1].0.clone();
        let r = srv.rpc("ext.upgrade", json!({ "items": [{ "def_entity_id": places[1].1 }] })).await;
        assert_eq!(r["error"]["sub_code"], "EXT_LOCAL_CHANGES", "{r}");
    })
}

/// An Agent's library is its owner's (权限需求 R16; 画报单 V8): what the Agent packs and installs, the owner lists and
/// creates from; what the owner installed, the Agent lists and adds from; a read-only Agent reads it and changes nothing.
/// (Who may install a package file: `agents_install_package_files_under_rule_a`.)
#[test]
fn an_agents_library_is_its_owners() {
    run_test(|| async move {
        let tokens = json!({ "tok-alice": { "principal": "alice" }, "tok-cli": cli_identity(),
                             "tok-paper": { "principal": "did:agent:paper", "class": "agent", "owner": "alice" },
                             "tok-reader": { "principal": "did:agent:reader", "class": "agent", "owner": "alice", "agent_read_only": true } });
        let mut srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens).await;
        let ws = workspace(&mut srv, "Paper").await;
        let def = team_board_source(&srv).await;
        let spec = json!({ "id": "team-board", "title": "Team board" });
        let ok = |r: Value| { assert!(r.get("error").is_none() && r["result"]["error"].is_null(), "{r}"); r["result"].clone() };
        let listed = |r: &Value| -> Vec<String> { r["packages"].as_array().unwrap_or_else(|| panic!("{r}")).iter().map(|p| p["pkg_id"].as_str().unwrap().to_string()).collect() };

        // a package bound in alice's exports bucket: a read-only Agent installs nothing; the Agent of alice, an
        // administrator, installs it into her library for her (rule A: it is not high risk)
        let packed = srv.rpc("ext.pack", json!({ "entity_ids": [def], "templates": [{ "surfaces": ["sf"], "template": spec }], "package": { "name": "paper", "version": "1.0.0" } })).await;
        assert_eq!(packed["bucket_id"], "user/aiworkspace/alice/exports", "{packed}");
        let refused = srv.call_as("tok-reader", "ext.install", json!({ "pikg": { "bucket_id": packed["bucket_id"], "key": packed["key"] } })).await;
        assert_eq!(refused["result"]["error"]["code"], "PERMISSION_DENIED", "a read-only Agent installs nothing: {refused}");
        let inst = ok(srv.call_as("tok-paper", "ext.install", json!({ "pikg": { "bucket_id": packed["bucket_id"], "key": packed["key"] } })).await);
        assert_eq!((inst["record"]["approved_by"].as_str(), inst["record"]["acting_agent"].as_str()), (Some("alice"), Some("did:agent:paper")), "{inst}");
        let paper = inst["pkg_id"].as_str().unwrap_or_else(|| panic!("{inst}")).to_string();
        let mine = srv.rpc("ext.list_library", json!({})).await;
        assert_eq!((listed(&mine), mine["owner"].as_str()), (vec![paper.clone()], Some("alice")), "{mine}");
        let created = srv.rpc("ext.create_from_template", json!({ "pkg_id": paper, "template_id": "team-board" })).await;
        assert!(created["workspace_id"].as_str().is_some(), "{created}");

        // what alice installs, the Agent lists and adds from
        let canvas = json!({ "id": "team-board", "title": "Team board", "category": "canvas" });
        srv.rpc("ext.install", json!({ "from": { "workspace_id": ws, "templates": [{ "surfaces": ["sf"], "template": canvas }] }, "package": { "name": "alice-kit" } })).await;
        let theirs = ok(srv.call_as("tok-paper", "ext.list_library", json!({})).await);
        assert_eq!((listed(&theirs), theirs["owner"].as_str()), (vec!["alice-kit".to_string(), paper.clone()], Some("alice")), "{theirs}");
        let added = ok(srv.call_as("tok-paper", "ext.add_from_template", json!({ "pkg_id": "alice-kit", "template_id": "team-board", "parent_id": "surfaces", "id_seed": "agent" })).await);
        assert_eq!(added["created"], json!(true), "{added}");

        // a read-only Agent: reads, changes nothing
        assert_eq!(listed(&ok(srv.call_as("tok-reader", "ext.list_library", json!({})).await)), vec!["alice-kit".to_string(), paper.clone()]);
        let refused = srv.call_as("tok-reader", "ext.uninstall", json!({ "pkg_id": "alice-kit" })).await;
        assert_eq!(refused["result"]["error"]["code"], "PERMISSION_DENIED", "{refused}");
        // the Agent removes a package of the library: gone for alice too
        ok(srv.call_as("tok-paper", "ext.uninstall", json!({ "pkg_id": paper })).await);
        assert_eq!(listed(&srv.rpc("ext.list_library", json!({})).await), vec!["alice-kit".to_string()]);
    })
}

/// An `aiws` PIKG with one HTML control (`clock-pack.alice.bns.did` at `version`): sandboxed code, so an unsigned one is
/// of medium risk, and high when it came from a message or a link (§3.13).
fn html_pikg(version: &str) -> Vec<u8> {
    let c = json!({ "manifest_version": 1, "ident": { "author_did": ALICE, "name": "clock" }, "kind": "html", "title": "Clock", "allow_no_source": true,
                    "entry": { "html": "view.html", "css": "style.css" } });
    let sources = [("component.json", c.to_string().into_bytes()), ("style.css", b"#t{color:red}".to_vec()), ("view.html", b"<div id=t></div>".to_vec())];
    let digest = aiworkspace_store::ext::content_digest(sources.iter().map(|(n, b)| (*n, b.as_slice())));
    let manifest = json!({ "manifest_version": 1, "purpose": "aiws", "host_api": { "html": 2 }, "workspace_templates": [],
                           "controls": [{ "ident": "did:bns:alice#clock", "name": "clock", "kind": "html", "version": 1, "digest": digest, "dir": "controls/clock/", "title": "Clock" }] });
    let mut bundle: std::collections::BTreeMap<String, Vec<u8>> = sources.iter().map(|(n, b)| (format!("controls/clock/{n}"), b.clone())).collect();
    bundle.insert("aiws-manifest.json".into(), manifest.to_string().into_bytes());
    let spec = aiworkspace_store::pack::PackSpec { name: "clock-pack".into(), version: version.into(), show_name: "Clock".into(), owner: ALICE.into(), timestamp: 1_700_000_000 };
    aiworkspace_store::pack::pack(&spec, &bundle).unwrap().bytes
}

/// `html_pikg` with an `APPDOC.jwt` by `did` (its key `pem`): what `buckyos pikg sign --as-agent` makes of it.
fn signed_html_pikg(version: &str, did: &str, pem: &str) -> Vec<u8> {
    use std::io::Read;
    let bytes = html_pikg(version);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let mut body = Vec::new();
        file.read_to_end(&mut body).unwrap();
        entries.push((file.name().to_string(), body));
    }
    let app_doc: Value = serde_json::from_slice(&entries.iter().find(|(n, _)| n == "APPDOC.json").unwrap().1).unwrap();
    let jwt = buckyos_api::pikg::sign_app_doc_jwt(&app_doc, did, pem).unwrap();
    entries.insert(1, ("APPDOC.jwt".to_string(), jwt.into_bytes()));
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    aiworkspace_store::pack::stored_zip(&refs)
}

/// Rule A (PIKG round 2): a read-write Agent of an administrator installs a package file into its owner's library
/// without a password when it is not high risk, and removes one only when the risk recorded at install is not high; a
/// high one is its owner's to confirm (`[install:password_required]`). A package nobody here signed counts as coming
/// from outside when an Agent installs it (whatever source it names); one an Agent of the Zone signed is self-signed.
/// A read-only Agent and the Agent of a user who is not an administrator do neither. The App Installer records the
/// Agent it acted for.
#[test]
fn agents_install_package_files_under_rule_a() {
    run_test(|| async move {
        let (paper_pem, paper_jwk) = name_lib::generate_ed25519_key_pair();
        let paper_key = paper_jwk["x"].as_str().unwrap().to_string();
        let tokens = json!({ "tok-alice": { "principal": "alice" }, "tok-cli": cli_identity(), "tok-bob": { "principal": "bob" },
                             "tok-paper": { "principal": "did:agent:paper", "class": "agent", "owner": "alice", "signing_key": paper_key },
                             "tok-reader": { "principal": "did:agent:reader", "class": "agent", "owner": "alice", "agent_read_only": true },
                             "tok-bobs": { "principal": "did:agent:bobs", "class": "agent", "owner": "bob" },
                             "tok-cp": { "principal": "control-panel", "class": "service" } });
        let srv = Srv::start_with(tempfile::tempdir().unwrap(), model(), tokens).await;
        let ok = |r: Value| { assert!(r.get("error").is_none() && r["result"]["error"].is_null(), "{r}"); r["result"].clone() };
        let refused = |r: &Value, reason: &str| {
            let e = &r["result"]["error"];
            assert_eq!((e["code"].as_str(), e["data"]["install"].as_str()), (Some("PERMISSION_DENIED"), Some(reason)), "{r}");
            assert!(e["detail"].as_str().unwrap().starts_with(&format!("[install:{reason}] ")), "{r}");
        };
        let clock = "clock-pack.alice.bns.did";
        let bound = srv.nfs.put("alice", "exports", "aiws/clock.pikg", html_pikg("1.0.0")).await;
        let pikg = json!({ "bucket_id": bound["bucket_id"], "key": bound["key"] });

        refused(&srv.call_as("tok-reader", "ext.install", json!({ "pikg": pikg })).await, "session_not_allowed");
        refused(&srv.call_as("tok-bobs", "ext.install", json!({ "pikg": pikg })).await, "admin_required");
        refused(&srv.call_as("tok-bob", "ext.install", json!({ "pikg": pikg })).await, "session_not_allowed");
        // from a message, an unsigned package with HTML controls is high risk: alice confirms it herself
        let high = srv.call_as("tok-paper", "ext.install", json!({ "pikg": pikg, "source": { "kind": "message", "referrer": "did:bns:carol" } })).await;
        refused(&high, "password_required");
        let data = &high["result"]["error"]["data"];
        assert_eq!((data["owner"].as_str(), data["pkg_id"].as_str(), data["risk_level"].as_str(), data["security_level"].as_str()), (Some("alice"), Some(clock), Some("high"), Some("unsigned")), "{high}");
        assert!(srv.nfs.bound("alice", "exports", "aiws/clock.pikg").await.is_some(), "a refused upload stays for a retry");
        assert_eq!(srv.rpc("ext.list_library", json!({})).await["packages"], json!([]));
        let r = srv.call_as("tok-paper", "ext.install", json!({ "pikg": pikg, "source": { "kind": "system" } })).await;
        assert_eq!(r["result"]["error"]["code"], "INVALID_OPERATION", "{r}");
        // nobody signed it: an Agent saying it comes from its own command line does not lower the risk (counted as
        // from outside); the Agent signs what it built
        let unsigned = srv.call_as("tok-paper", "ext.install", json!({ "pikg": pikg })).await;
        refused(&unsigned, "password_required");
        assert!(unsigned["result"]["error"]["detail"].as_str().unwrap().contains("buckyos pikg sign"), "{unsigned}");
        assert_eq!(unsigned["result"]["error"]["data"]["risk_level"], "high", "{unsigned}");
        // alice's own command line rates the same file medium, as before
        let by_alice = ok(srv.call_as("tok-cli", "ext.install", json!({ "pikg": { "obj_id": bound["obj_id"] } })).await);
        assert_eq!(by_alice["record"]["risk_level"], "medium", "{by_alice}");
        ok(srv.call_as("tok-cli", "ext.uninstall", json!({ "pkg_id": clock })).await);
        // signed by the Agent (an Agent of this Zone): self-signed, low; it installs it for alice
        let signed = srv.nfs.put("alice", "exports", "aiws/clock-signed.pikg", signed_html_pikg("1.0.0", "did:agent:paper", &paper_pem)).await;
        let inst = ok(srv.call_as("tok-paper", "ext.install", json!({ "pikg": { "bucket_id": signed["bucket_id"], "key": signed["key"] } })).await);
        assert_eq!((inst["action"].as_str(), inst["record"]["risk_level"].as_str(), inst["record"]["security_level"].as_str(), inst["record"]["signer_did"].as_str()),
                   (Some("installed"), Some("low"), Some("self_signed"), Some("did:agent:paper")), "{inst}");
        assert_eq!((inst["record"]["approved_by"].as_str(), inst["record"]["acting_agent"].as_str(), inst["record"]["source"]["kind"].as_str()),
                   (Some("alice"), Some("did:agent:paper"), Some("cli")), "{inst}");
        let listed = srv.rpc("ext.list_library", json!({})).await;
        assert_eq!((listed["packages"][0]["approved_by"].as_str(), listed["packages"][0]["acting_agent"].as_str()), (Some("alice"), Some("did:agent:paper")), "{listed}");
        ok(srv.call_as("tok-paper", "ext.uninstall", json!({ "pkg_id": clock })).await);
        // signed by an Agent that is not this Zone's: a stranger, counted as from outside too
        let (stranger_pem, _) = name_lib::generate_ed25519_key_pair();
        let foreign = srv.nfs.put("alice", "exports", "aiws/clock-foreign.pikg", signed_html_pikg("1.0.0", "did:agent:elsewhere", &stranger_pem)).await;
        let r = srv.call_as("tok-paper", "ext.install", json!({ "pikg": { "bucket_id": foreign["bucket_id"], "key": foreign["key"] } })).await;
        refused(&r, "password_required");
        assert_eq!(r["result"]["error"]["data"]["security_level"], "stranger", "{r}");

        // the App Installer (alice confirmed with her password) records the Agent it acted for; an entry recorded high
        // is alice's to remove
        let cp = ok(srv.call_as("tok-cp", "ext.install", json!({ "pikg": { "obj_id": bound["obj_id"] }, "mode": "installer", "owner": "alice", "approved_by": "alice",
                                                                 "acting_agent": "did:agent:paper", "source": { "kind": "link" } })).await);
        assert_eq!((cp["record"]["risk_level"].as_str(), cp["record"]["acting_agent"].as_str(), cp["record"]["approved_by"].as_str()), (Some("high"), Some("did:agent:paper"), Some("alice")), "{cp}");
        let r = srv.call_as("tok-paper", "ext.uninstall", json!({ "pkg_id": clock })).await;
        refused(&r, "password_required");
        assert_eq!(r["result"]["error"]["data"]["risk_level"], "high", "{r}");
        ok(srv.call_as("tok-alice", "ext.uninstall", json!({ "pkg_id": clock })).await);

        // bob is no administrator: the App Installer put a package into his library; his Agent does not remove it, he does
        ok(srv.call_as("tok-cp", "ext.install", json!({ "pikg": { "obj_id": bound["obj_id"] }, "mode": "installer", "owner": "bob", "approved_by": "alice" })).await);
        refused(&srv.call_as("tok-bobs", "ext.uninstall", json!({ "pkg_id": clock })).await, "admin_required");
        ok(srv.call_as("tok-bob", "ext.uninstall", json!({ "pkg_id": clock })).await);
    })
}

/// The 控件机制 examples (src/frame/aiworkspace/examples/control-examples): each builds as it is and its definition carries what the hosts
/// need — the actions, the projected event with its default handler, the outline's `def_actions`; manifest 4's keys
/// are refused below it and checked (控件机制 TODO G13, G17, G19, H2).
#[test]
fn control_examples_and_manifests() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        workspace(&mut srv, "Examples").await;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/control-examples/controls");
        let files_of = |name: &str| -> Vec<(String, String)> {
            let mut files: Vec<(String, String)> = std::fs::read_dir(root.join(name)).unwrap()
                .map(|e| { let e = e.unwrap(); (e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).unwrap()) })
                .collect();
            files.sort();
            files
        };
        let mut defs = std::collections::BTreeMap::new();
        for name in ["tv-screen", "time-limited", "photo-vote", "listen-together"] {
            let files = files_of(name);
            let refs: Vec<(&str, String)> = files.iter().map(|(n, t)| (n.as_str(), t.clone())).collect();
            let r = srv.rpc("ext.build", json!({ "files": upload(&srv, name, &refs).await })).await;
            assert_eq!(r["status"], "accepted", "{name}: {r}");
            defs.insert(name, r["def_entity_id"].as_str().unwrap().to_string());
        }
        let payload = |v: Value| v["content"]["payload"].clone();
        let vote = payload(srv.rpc("doc.read", json!({ "entity_id": defs["photo-vote"] })).await);
        assert_eq!(vote["manifest_version"], 5);
        assert_eq!(vote["actions"][0]["id"], "prepare");
        // (manifest 5) what it binds when placed: the photo folder picked, a votes table of its own, then the ballot
        assert_eq!(vote["on_bind"][1]["create"]["table"]["fields"][0]["submitter"], true, "{vote}");
        assert_eq!(vote["on_init_control"], json!([{ "then": { "action": "prepare" } }]));
        assert_eq!(vote["events"]["pick"]["from"], json!({ "projection": "photos", "role": "pick" }));
        assert_eq!(vote["events"]["pick"]["on"]["what"], "toggle");
        assert_eq!(vote["events"]["pick"]["params"]["item"]["type"], "string");
        let listen = payload(srv.rpc("doc.read", json!({ "entity_id": defs["listen-together"] })).await);
        assert_eq!(listen["actions"].as_array().map(Vec::len), Some(6));
        assert_eq!(listen["html"]["api_version"], 5, "{listen}");
        assert_eq!(listen["on_bind"], "script", "{listen}");
        // an HTML control decides in its script (host API 5): declared steps are a composite's, "script" needs host_api 5
        let lt = files_of("listen-together");
        let build_html = async |c: &Value| {
            let files: Vec<(&str, String)> = lt.iter().map(|(n, t)| (n.as_str(), if n == "component.json" { c.to_string() } else { t.clone() })).collect();
            srv.rpc("ext.build", json!({ "files": upload(&srv, "lt-bad", &files).await })).await
        };
        let mut lc: Value = serde_json::from_str(&lt.iter().find(|(n, _)| n == "component.json").unwrap().1).unwrap();
        lc["on_bind"] = json!([{ "binding": "playlist", "pick": "one" }]);
        let r = build_html(&lc).await;
        assert!(diag_text(&r).contains("on_bind: an HTML control writes"), "{r}");
        lc["on_bind"] = json!("script");
        lc["host_api"] = json!(4);
        let r = build_html(&lc).await;
        assert!(diag_text(&r).contains("need host_api 5"), "{r}");
        lc["host_api"] = json!(5);
        lc["manifest_version"] = json!(4);
        let r = build_html(&lc).await;
        assert!(diag_text(&r).contains("needs manifest_version 5"), "{r}");
        let outline = srv.rpc("doc.outline", json!({})).await;
        let env = outline["entities"].as_array().unwrap().iter().find(|e| e["entity_id"] == defs["photo-vote"].as_str()).unwrap().clone();
        assert_eq!(env["def_actions"][0]["id"], "prepare", "{env}");
        assert!(env["composition"]["projections"]["cover"].is_object());

        // below manifest 4 the new keys get a hint; wrong shapes are refused
        let tv = files_of("tv-screen");
        let mut c: Value = serde_json::from_str(&tv.iter().find(|(n, _)| n == "component.json").unwrap().1).unwrap();
        let comp: Value = serde_json::from_str(&tv.iter().find(|(n, _)| n == "composition.json").unwrap().1).unwrap();
        let try_build = async |c: &Value, comp: &Value| {
            let files = [("component.json", c.to_string()), ("composition.json", comp.to_string())];
            srv.rpc("ext.build", json!({ "files": upload(&srv, "tv-bad", &files).await })).await
        };
        c["manifest_version"] = json!(3);
        let r = try_build(&c, &comp).await;
        assert!(diag_text(&r).contains("needs manifest_version 4"), "{r}");
        c["manifest_version"] = json!(4);
        c["actions"] = json!([{ "id": "go", "title": "Go", "run": { "kind": "delete" } }]);
        let r = try_build(&c, &comp).await;
        assert!(diag_text(&r).contains("actions[0].run"), "{r}");
        c.as_object_mut().unwrap().remove("actions");
        let mut bad = comp.clone();
        bad["media"] = json!({ "slot": "nope", "anchor": "broadcast" });
        let r = try_build(&c, &bad).await;
        assert!(diag_text(&r).contains("media:"), "{r}");
        let mut bad = comp.clone();
        bad["slots"]["screen"]["visible"] = json!({ "from": "first_open", "for_ms": "{{config.nope}}" });
        let r = try_build(&c, &bad).await;
        assert_eq!(r["error"]["code"], "BUILD_FAILED", "{r}");
        let mut bad = comp.clone();
        bad["projections"] = json!({ "p": { "source": { "kind": "viewer" }, "layout": { "algorithm": "list", "item": { "h": 20 } }, "template": { "nodes": [{ "id": "a", "view": "label" }] } } });
        bad["events"] = json!({ "tap": { "from": { "projection": "p" }, "on": { "kind": "forward" } } });
        let r = try_build(&c, &bad).await;
        assert!(diag_text(&r).contains("events.tap.on"), "{r}");

        // declared steps need manifest 5 and name what the control declares
        c["bindings"] = json!({ "clips": { "accepts": ["buckyos.dir"], "required": true } });
        c["on_bind"] = json!([{ "binding": "clips", "pick": "one" }]);
        let r = try_build(&c, &comp).await;
        assert!(diag_text(&r).contains("needs manifest_version 5"), "{r}");
        c["manifest_version"] = json!(5);
        c.as_object_mut().unwrap().remove("agent");
        c["ident"]["name"] = json!("tv-steps");
        let r = try_build(&c, &comp).await;
        assert_eq!(r["status"], "accepted", "{r}");
        c["on_bind"] = json!([{ "binding": "nope", "pick": "one" }]);
        let r = try_build(&c, &comp).await;
        assert!(diag_text(&r).contains("nope is not a declared binding"), "{r}");
        c["on_bind"] = json!([{ "binding": "clips", "pick": "many" }]);
        let r = try_build(&c, &comp).await;
        assert!(diag_text(&r).contains("clips takes one"), "{r}");
        c["on_bind"] = json!([{ "binding": "clips", "create": { "standard": "acme.ledger@1" } }]);
        let r = try_build(&c, &comp).await;
        assert!(diag_text(&r).contains("create one of"), "{r}");
        c.as_object_mut().unwrap().remove("on_bind");
        c["on_init_control"] = json!([{ "then": { "action": "go" } }]);
        let r = try_build(&c, &comp).await;
        assert!(diag_text(&r).contains("go is not a declared action"), "{r}");
    });
}

/// The manifest `ext.export` (package) answers for one control built from `files`, with those files under its `dir`.
async fn exported(srv: &Srv, id: &str, files: &[(&'static str, String)]) -> (Value, Vec<(String, Vec<u8>)>) {
    let r = srv.rpc("ext.export", json!({ "entity_ids": [id], "purpose": "package" })).await;
    let dir = r["manifest"]["controls"][0]["dir"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    (r["manifest"].clone(), files.iter().map(|(n, t)| (format!("{dir}{n}"), t.as_bytes().to_vec())).collect())
}

fn bundle(manifest: &Value, files: &[(String, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = files.iter().filter(|(p, _)| p != "aiws-manifest.json").cloned().collect();
    out.push(("aiws-manifest.json".into(), manifest.to_string().into_bytes()));
    out
}

/// A package carries its own migrations (M13): an upgrade without one applies the step from the version the
/// Workspace holds.
#[test]
fn an_upgrade_takes_the_packages_migration() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let ws1 = workspace(&mut srv, "Dev").await;
        let c = component("kpi", json!({}));
        let b = srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi", &kpi_files(&c, "Total")).await })).await;
        let dev_def = b["def_entity_id"].as_str().unwrap().to_string();
        let (m1, f1) = exported(&srv, &dev_def, &kpi_files(&c, "Total")).await;
        let v1 = srv.nfs.put("alice", "exports", "v1.pikg", pikg_v(&bundle(&m1, &f1).iter().map(|(p, b)| (p.as_str(), b.clone())).collect::<Vec<_>>(), "1.0.0", false)).await;
        assert_eq!(srv.cli("ext.install", json!({ "pikg": { "obj_id": v1["obj_id"] } })).await["action"], "installed");

        let _ws2 = workspace(&mut srv, "Use").await;
        let im = srv.rpc("ext.import", json!({ "items": [{ "pkg_id": "kpi-pack.alice.bns.did", "ident": "did:bns:alice#kpi" }] })).await;
        let def = im["controls"][0]["def_entity_id"].as_str().unwrap_or_else(|| panic!("{im}")).to_string();
        srv.commit(surface_ops()).await;
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "sales", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "s", "payload": { "fields": [{ "field_id": "amount", "name": "amount", "type": "number" }] } },
            { "op": "entity.create", "entity_id": "cell-1", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "a", "placement": { "x": 0, "y": 0, "w": 240, "h": 120 },
              "payload": { "view": { "type": "declarative" }, "def_ref": { "entity_id": def }, "config": { "label": "Mine" }, "bindings": { "sales": { "entity_id": "sales" } } } },
        ])).await;

        // 2.0.0 renames the binding and says so in its manifest
        srv.ws = ws1.clone();
        let mut c2 = component("kpi", json!({}));
        c2["bindings"] = json!({ "orders": { "accepts": ["buckyos.table-source"] } });
        let base = json!({ "def_rev": b["def_rev"], "dir_rev": b["dir_rev"] });
        assert_eq!(srv.rpc("ext.build", json!({ "files": upload(&srv, "kpi2", &kpi_files(&c2, "Orders")).await, "expect": base })).await["action"], "rebuilt");
        let (mut m2, f2) = exported(&srv, &dev_def, &kpi_files(&c2, "Orders")).await;
        let (from, to) = (m1["controls"][0]["version"].clone(), m2["controls"][0]["version"].clone());
        assert_ne!(from, to);
        m2["manifest_version"] = json!(6);
        m2["controls"][0]["migrations"] = json!([{ "from": from, "to": to, "bindings": { "rename": { "sales": "orders" } } }]);
        let refs = bundle(&m2, &f2);
        let v2 = srv.nfs.put("alice", "exports", "v2.pikg", pikg_v(&refs.iter().map(|(p, b)| (p.as_str(), b.clone())).collect::<Vec<_>>(), "2.0.0", false)).await;
        assert_eq!(srv.cli("ext.install", json!({ "pikg": { "obj_id": v2["obj_id"] } })).await["action"], "upgraded");
        let lib = srv.rpc("ext.list_library", json!({})).await;
        assert_eq!(lib["packages"][0]["controls"][0]["migrations"][0]["from"], from, "{lib}");

        srv.ws = _ws2.clone();
        let up = srv.rpc("ext.upgrade", json!({ "items": [{ "def_entity_id": def }] })).await;
        assert_eq!(up["controls"][0]["action"], "upgraded", "{up}");
        let cell = srv.rpc("doc.read", json!({ "entity_id": "cell-1" })).await["content"]["payload"].clone();
        assert_eq!((cell["config"]["label"].as_str(), cell["bindings"]["orders"]["entity_id"].as_str()), (Some("Mine"), Some("sales")), "{cell}");

        // a migration that does not end at the control's version is refused with the package
        let mut m3 = m2.clone();
        m3["controls"][0]["migrations"][0]["to"] = json!(99);
        let refs = bundle(&m3, &f2);
        let bad = srv.nfs.put("alice", "exports", "v3.pikg", pikg_v(&refs.iter().map(|(p, b)| (p.as_str(), b.clone())).collect::<Vec<_>>(), "3.0.0", false)).await;
        assert_eq!(srv.cli("ext.install", json!({ "pikg": { "obj_id": bad["obj_id"] } })).await["error"]["code"], "LIBRARY_PACKAGE_INVALID");
    })
}

/// The product's packages (M14): every user's library has them, at security level `system`; one a user removed stays
/// removed; a lower version of it is refused while it is there (rule 4).
#[test]
fn preinstalled_packages_seed_every_library() {
    run_test(|| async move {
        let dir = tempfile::tempdir().unwrap();
        let c = component("gauge", json!({}));
        let mut files: Vec<(String, Vec<u8>)> = kpi_files(&c, "Gauge").into_iter().map(|(n, t)| (format!("controls/gauge/{n}"), t.into_bytes())).collect();
        let digest = aiworkspace_store::ext::content_digest(files.iter().map(|(p, b)| (p.strip_prefix("controls/gauge/").unwrap(), b.as_slice())));
        let manifest = json!({ "manifest_version": 6, "purpose": "aiws", "host_api": { "declarative": 1 }, "workspace_templates": [],
                               "controls": [{ "ident": "did:bns:alice#gauge", "name": "gauge", "kind": "declarative", "version": 1, "digest": digest, "dir": "controls/gauge/" }] });
        files.push(("aiws-manifest.json".into(), manifest.to_string().into_bytes()));
        let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
        std::fs::write(dir.path().join("kpi-pack-2.0.0.pikg"), pikg_v(&refs, "2.0.0", false)).unwrap();
        std::fs::write(dir.path().join("kpi-pack-1.5.0.pikg"), pikg_v(&refs, "1.5.0", false)).unwrap();
        std::fs::write(dir.path().join("broken.pikg"), b"not a package").unwrap();
        let tokens = json!({ "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-cli": cli_identity() });
        let limits = aiworkspace_server::Limits { preinstalled_dir: Some(dir.path().to_path_buf()), ..Default::default() };
        let srv = Srv::start_with_limits(tempfile::tempdir().unwrap(), model(), tokens, limits).await;
        for token in ["tok-alice", "tok-bob"] {
            let lib = srv.call_as(token, "ext.list_library", json!({})).await["result"].clone();
            let pkg = &lib["packages"][0];
            assert_eq!((pkg["pkg_id"].as_str(), pkg["version"].as_str(), pkg["origin"].as_str(), pkg["security_level"].as_str(), pkg["source"]["kind"].as_str()),
                       (Some("kpi-pack.alice.bns.did"), Some("2.0.0"), Some("system"), Some("system"), Some("system")), "{token}: {lib}");
        }
        let older = srv.nfs.put("alice", "exports", "old.pikg", pikg_v(&refs, "1.0.0", false)).await;
        let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": older["obj_id"] } })).await;
        assert_eq!(r["error"]["data"]["version_rejection"]["code"], "downgrade", "{r}");
        srv.rpc("ext.uninstall", json!({ "pkg_id": "kpi-pack.alice.bns.did" })).await;
        assert_eq!(srv.rpc("ext.list_library", json!({})).await["packages"], json!([]));
    })
}

/// The shared PIKG vectors (test/app_installer_test/pikg_samples/vectors) of type `aiws` install through the system
/// reader: a `tar.gz` payload and a `dir` one (P6: its objects and chunks go into the named store, then the bundle is
/// checked as any other); a rejected one is refused.
#[test]
fn the_shared_aiws_vectors_install() {
    run_test(|| async move {
        let srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../test/app_installer_test/pikg_samples/vectors");
        // (`aiws-templates.pikg` is the paper package's season template alone, a canvas template. A chunk the store holds
        // already is skipped, not read from the package: the bad-chunk vector goes first)
        for (file, accept) in [("reject-dir-chunk-hash.pikg", false), ("reject-dir-missing-chunk.pikg", false), ("aiws-controls.pikg", true), ("aiws-dir.pikg", true), ("aiws-templates.pikg", true)] {
            let bytes = std::fs::read(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
            let put = srv.nfs.put("alice", "exports", file, bytes).await;
            let r = srv.cli("ext.install", json!({ "pikg": { "obj_id": put["obj_id"] } })).await;
            if accept {
                assert!(matches!(r["action"].as_str(), Some("installed" | "upgraded" | "satisfied")), "{file}: {r}");
            } else {
                assert_eq!(r["error"]["code"], "LIBRARY_PACKAGE_INVALID", "{file}: {r}");
            }
        }
    })
}

#[test]
fn table_card_renderer_travels_with_the_canvas() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        let ws = workspace(&mut srv, "Bookings").await;
        let files = ["component.json", "card.json", "render.jsx", "card.css"].map(|name| {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/card-renderer").join(name);
            (name, std::fs::read_to_string(path).unwrap())
        });
        let mut sources = upload(&srv, "booking-card", &files[2..]).await;
        sources.as_array_mut().unwrap().extend(files[..2].iter().map(|(name, text)| json!({ "name": name, "base64": base64::engine::general_purpose::STANDARD.encode(text) })));
        let built = srv.rpc("ext.build", json!({ "files": sources })).await;
        let def = built["def_entity_id"].as_str().unwrap_or_else(|| panic!("{built}"));
        let card = json!({ "mode": "summary", "title": "subject", "renderer": { "entity_id": def, "version": 1, "fields": { "billing": "rate" } } });
        srv.commit(surface_ops()).await;
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "bookings", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "t",
              "payload": { "fields": [{ "field_id": "subject", "name": "Subject", "type": "text" }, { "field_id": "rate", "name": "Rate", "type": "select", "options": [{ "option_id": "included", "label": "Included" }] }] } },
            { "op": "entity.create", "entity_id": "reservations", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "a", "placement": { "x": 0, "y": 0, "w": 320, "h": 160 },
              "payload": { "view": { "type": "table" }, "source_ref": { "entity_id": "bookings" }, "config": { "layout": "cards", "card": card } } }
        ])).await;
        let spec = json!({ "surfaces": ["sf"], "template": { "id": "bookings", "category": "canvas", "title": "Reservations" } });
        let export = srv.rpc("ext.export_template", spec.clone()).await;
        assert_eq!(export["controls"], json!([def]), "{export}");
        let mut bundle = std::collections::BTreeMap::new();
        for file in export["files"].as_array().unwrap() {
            bundle.insert(file["path"].as_str().unwrap().to_string(), base64::engine::general_purpose::STANDARD.decode(file["base64"].as_str().unwrap()).unwrap());
        }
        for (name, text) in &files {
            bundle.insert(format!("controls/card/{name}"), text.as_bytes().to_vec());
        }
        bundle.get_mut("controls/card/component.json").unwrap().push(b' ');
        let digest = aiworkspace_store::ext::content_digest(bundle.iter().filter_map(|(path, bytes)| Some((path.strip_prefix("controls/card/")?, bytes.as_slice()))));
        let manifest = json!({ "manifest_version": 7, "purpose": "aiws", "host_api": { "html": 8 }, "workspace_templates": [export["template"]],
            "controls": [{ "dir": "controls/card/", "ident": "did:bns:alice#booking-card", "name": "booking-card", "kind": "html", "version": 1, "digest": digest }] });
        let error = aiworkspace_store::library::verify_bundle(&manifest, &bundle).err().unwrap();
        assert!(error.detail.contains("template source files differ"), "{error:?}");
        let install = srv.rpc("ext.install", json!({ "from": { "workspace_id": ws, "templates": [spec] }, "package": { "name": "booking-kit", "version": "1.0.0" } })).await;
        assert_eq!(install["action"], "installed", "{install}");
        workspace(&mut srv, "Calendar").await;
        let added = srv.rpc("ext.add_from_template", json!({ "pkg_id": "booking-kit", "template_id": "bookings", "parent_id": "surfaces", "id_seed": "visit" })).await;
        let id = added["ids"][def].as_str().unwrap_or_else(|| panic!("{added}"));
        assert_ne!(id, def);
        let cell = srv.rpc("doc.read", json!({ "entity_id": added["ids"]["reservations"] })).await;
        let renderer = &cell["content"]["payload"]["config"]["card"]["renderer"];
        assert_eq!(renderer["entity_id"], id, "{cell}");
        assert_eq!(renderer["fields"]["billing"], "rate");
        let imported = srv.rpc("doc.read", json!({ "entity_id": id })).await;
        assert_eq!(imported["content"]["payload"]["html"]["js"], files[2].1);
        assert_eq!(imported["content"]["payload"]["html"]["css"], files[3].1);
    })
}
