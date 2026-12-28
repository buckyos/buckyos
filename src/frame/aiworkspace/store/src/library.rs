//! The control library (扩展控件 P0, A5): what each user of this deployment may bring into any Workspace. Packages
//! come as an `aiws` PIKG (the Installer, or a client in dev mode) or straight from a Workspace export; their files
//! are FileObjects bound in the user's `library` bucket (`<pkg_id>/<version>/<path>`), the index is
//! `library.sqlite` in the service data folder. Workspaces keep their own copies: uninstalling never touches them.

use crate::docdb::db_err;
use crate::ext::{compose, content_digest, file_object_id, SourceFile};
use crate::objects::{bucket_id, ObjectStore, StoreSink};
use crate::template::{verify_templates, TemplateFiles};
use aiworkspace_core::canonical::sha256_hex;
use aiworkspace_core::materialize::{ObjectSink, ObjectSource};
use aiworkspace_core::types::MANIFEST_VERSION;
use aiworkspace_core::{Code, WsError, WsResult};
use buckyos_api::pikg::{PikgError, PikgReader};
use buckyos_api::pikg_trust::{decide_version, PikgInstallRecord, PikgRiskLevel, PikgSecurityLevel, PikgVersionDecision, PikgVersionRuleOptions};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, Once};

/// The bucket of a user's library.
pub const LIBRARY: &str = "library";
/// The root file of a bundle.
pub const MANIFEST_FILE: &str = "aiws-manifest.json";
/// The PIKG sub-package of a control package.
pub const AIWS_SUB_PACKAGE: &str = "aiws";
/// Files of one package (all controls).
pub const MAX_PACKAGE_FILES: usize = 4096;
/// Unpacked bytes of one package (design/pikg/types.md: the `aiws` limit, the whole package and its payload).
pub const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
/// A template's `category` (manifest 6, N2): a whole Workspace (with its permission design; only for a new one), a
/// canvas (added into an existing Workspace), or a registered standard built on canvases.
pub const TEMPLATE_CATEGORIES: &[&str] = &["workspace", "canvas", "paper"];
/// Categories added into an existing Workspace (`ext.add_from_template`), never made into a new one.
pub const CANVAS_CATEGORIES: &[&str] = &["canvas", "paper"];

fn invalid(detail: impl Into<String>) -> WsError {
    WsError::new(Code::LibraryPackageInvalid, detail)
}

/// A package ready to be recorded: who it is, its manifest, and its files by path (`controls/<dir>/<name>`).
#[derive(Debug, Clone)]
pub struct Package {
    pub pkg_id: String,
    pub version: String,
    pub title: String,
    pub author: String,
    pub manifest: Value,
    pub files: BTreeMap<String, Vec<u8>>,
    /// What rule 3 records for a package file (design/pikg/types.md); `None` for a Workspace's own controls and templates
    /// saved into its owner's library, which is no package install.
    pub record: Option<PikgInstallRecord>,
    /// The AppDoc's object id of a package file: what “the same content” means for it (rule 4).
    pub app_doc_object_id: Option<String>,
}

impl Package {
    /// Where the entry came from: `system` (preinstalled), `pikg` (a package file) or `workspace` (saved from one).
    pub fn origin(&self) -> &'static str {
        match &self.record {
            Some(r) if r.security_level == PikgSecurityLevel::System => "system",
            Some(_) => "pikg",
            None => "workspace",
        }
    }
}

/// The AppId of an App DID (buckyos-websdk `appIdFromDid`): `did:web:<host>` → `<host>`, `did:<m>:<id>` → `<id>.<m>.did`.
pub fn app_id_from_did(did: &str) -> WsResult<String> {
    let mut parts = did.splitn(3, ':');
    let (Some("did"), Some(method), Some(id)) = (parts.next(), parts.next(), parts.next()) else { return Err(invalid(format!("{did} is not a DID"))) };
    let label_ok = |l: &str| !l.is_empty() && l.len() <= 63 && l.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') && !l.starts_with('-') && !l.ends_with('-');
    if method.is_empty() || !id.split('.').all(label_ok) {
        return Err(invalid(format!("App DID {did} must use lowercase DNS labels")));
    }
    Ok(if method == "web" { id.to_string() } else { format!("{id}.{method}.did") })
}

/// Check a bundle: the manifest (README “AIWS manifest”), every control's files, digest and `component.json` (the same
/// composer a build uses), its Workspace templates (P3), nothing outside the controls' and templates' directories.
/// Answers each control with its files, and each template.
pub fn verify_bundle(manifest: &Value, files: &BTreeMap<String, Vec<u8>>) -> WsResult<(Vec<(Value, Vec<SourceFile>)>, Vec<TemplateFiles>)> {
    let m = manifest.as_object().ok_or_else(|| invalid("aiws-manifest.json must be an object"))?;
    for k in m.keys() {
        if !matches!(k.as_str(), "manifest_version" | "purpose" | "host_api" | "controls" | "workspace_templates") {
            return Err(invalid(format!("aiws-manifest.json: unknown key {k}")));
        }
    }
    let version = match m.get("manifest_version").and_then(Value::as_u64) {
        Some(v) if (1..=MANIFEST_VERSION).contains(&v) => v,
        v => return Err(WsError::new(Code::UnsupportedVersion, format!("aiws-manifest.json manifest_version {v:?}: this service reads 1…{MANIFEST_VERSION}"))),
    };
    if m.get("purpose").and_then(Value::as_str) != Some("aiws") {
        return Err(invalid("aiws-manifest.json purpose must be aiws"));
    }
    let templates = m.get("workspace_templates").and_then(Value::as_array).filter(|t| t.len() <= 32).ok_or_else(|| invalid("aiws-manifest.json: workspace_templates lists at most 32 templates"))?;
    if !templates.is_empty() && version < 3 {
        return Err(invalid("aiws-manifest.json: workspace_templates need manifest_version 3"));
    }
    let controls = m.get("controls").and_then(Value::as_array).filter(|c| (!c.is_empty() || !templates.is_empty()) && c.len() <= 256).ok_or_else(|| invalid("aiws-manifest.json lists 1…256 controls (or none beside a template)"))?;
    let mut out = Vec::new();
    let mut definitions = BTreeMap::new();
    let mut html_api = 0;
    let mut claimed: Vec<String> = Vec::new();
    for c in controls {
        let dir = c.get("dir").and_then(Value::as_str).filter(|d| d.starts_with("controls/") && d.ends_with('/') && d.len() > 10 && !d[9..d.len() - 1].contains('/'))
            .ok_or_else(|| invalid(format!("control {}: dir must be controls/<name>/", c["ident"])))?;
        if claimed.iter().any(|d| d == dir) {
            return Err(invalid(format!("{dir} is listed twice")));
        }
        claimed.push(dir.to_string());
        let mut sources = Vec::new();
        for (path, bytes) in files.range(dir.to_string()..) {
            let Some(name) = path.strip_prefix(dir) else { break };
            sources.push(SourceFile { name: name.to_string(), obj_id: file_object_id(bytes)?, bytes: bytes.clone() });
        }
        let digest = content_digest(sources.iter().map(|f| (f.name.as_str(), f.bytes.as_slice())));
        if c.get("digest").and_then(Value::as_str) != Some(digest.as_str()) {
            return Err(invalid(format!("{dir}: the files do not match the manifest digest (tampered or incomplete)")));
        }
        let composed = compose(&sources).map_err(|d| invalid(format!("{dir}: {}", d.iter().filter(|x| x["severity"] == "error").map(|x| format!("{}: {}", x["file"].as_str().unwrap_or(""), x["message"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("; "))))?;
        if c.get("ident").and_then(Value::as_str) != Some(composed.ident.as_str()) || c.get("kind").and_then(Value::as_str) != Some(composed.kind.as_str())
            || c.get("name").and_then(Value::as_str) != Some(composed.name.as_str()) {
            return Err(invalid(format!("{dir}: ident, name and kind must match its component.json")));
        }
        if !c.get("version").and_then(Value::as_u64).is_some_and(|v| v >= 1) {
            return Err(invalid(format!("{dir}: version must be a positive integer")));
        }
        let listed: Vec<&str> = c.get("deps").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        let mut declared: Vec<&str> = composed.deps.iter().map(String::as_str).collect();
        let mut sorted = listed.clone();
        sorted.sort_unstable();
        declared.sort_unstable();
        if sorted != declared {
            return Err(invalid(format!("{dir}: deps must match its component.json")));
        }
        if let Some(m) = c.get("migrations") {
            if version < 6 {
                return Err(invalid(format!("{dir}: migrations need manifest_version 6")));
            }
            check_migrations(m, c["version"].as_u64().unwrap_or(0)).map_err(|d| invalid(format!("{dir}: {d}")))?;
        }
        html_api = html_api.max(composed.payload.get("html").and_then(|h| h["api_version"].as_u64()).unwrap_or(0));
        if definitions.insert(composed.ident.clone(), composed).is_some() {
            return Err(invalid(format!("{dir}: duplicate control identity")));
        }
        out.push((c.clone(), sources));
    }
    // what a control builds on travels with it (P1, Q16): every dependency is another control of this bundle
    let idents: Vec<&str> = controls.iter().filter_map(|c| c.get("ident").and_then(Value::as_str)).collect();
    for (c, _) in &out {
        for dep in c.get("deps").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if !idents.contains(&dep) {
                return Err(invalid(format!("{} depends on {dep}, which the package does not carry", c["ident"].as_str().unwrap_or(""))));
            }
        }
    }
    let declared = manifest["host_api"]["html"].as_u64().unwrap_or(0);
    if declared.max(html_api) >= 8 && declared != html_api {
        return Err(invalid("host_api.html does not match the controls"));
    }
    let checked = verify_templates(templates, files, &idents, version)?;
    for tf in &checked {
        verify_template_controls(tf, &definitions)?;
    }
    let template_dirs: Vec<String> = checked.iter().filter_map(|t| t.item["id"].as_str()).map(|id| format!("templates/{id}/")).collect();
    for path in files.keys() {
        if path != MANIFEST_FILE && !claimed.iter().chain(template_dirs.iter()).any(|d| path.starts_with(d.as_str())) {
            return Err(invalid(format!("{path} belongs to no control or template of the manifest")));
        }
    }
    Ok((out, checked))
}

fn verify_template_controls(tf: &TemplateFiles, definitions: &BTreeMap<String, crate::ext::Composed>) -> WsResult<()> {
    let plan = aiworkspace_core::materialize::load_ops(tf, &tf.content_root()?, &|_| None)
        .map_err(|e| invalid(format!("template {}: {}", tf.item["id"], e.detail)))?;
    let mut used = Vec::new();
    let mut html = 0;
    for op in plan.ops.iter().filter(|o| o["type_id"] == aiworkspace_core::model::TYPE_BLOCK_DEF) {
        let payload = &op["payload"];
        let ident = aiworkspace_core::types::ident_string(&payload["ident"]).map_err(|e| invalid(e.detail))?;
        let api = payload["html"]["api_version"].as_u64().unwrap_or(0);
        if api >= 8 || definitions.get(&ident).is_some_and(|d| d.payload.get("html").and_then(|h| h["api_version"].as_u64()).unwrap_or(0) >= 8) {
            let def = definitions.get(&ident).ok_or_else(|| invalid(format!("missing control {ident}")))?;
            if def.payload.iter().any(|(k, v)| payload.get(k) != Some(v)) {
                return Err(invalid(format!("{ident}: template definition differs from the control")));
            }
            let dir = &payload["source_dir"]["entity_id"];
            let members = plan.ops.iter().find(|o| o["entity_id"] == *dir && o["type_id"] == aiworkspace_core::model::TYPE_DIR)
                .and_then(|o| o["payload"]["members"].as_object()).ok_or_else(|| invalid(format!("{ident}: missing sources")))?;
            let mismatch = || invalid(format!("{ident}: template source files differ from the control"));
            if members.len() != def.members.len() {
                return Err(mismatch());
            }
            for (name, file) in &def.members {
                let member = members.get(name).filter(|m| m["kind"] == "file").ok_or_else(mismatch)?;
                let id = member["object_id"].as_str().filter(|id| id.starts_with("cyfile:")).ok_or_else(mismatch)?;
                let bytes = tf.get_file(id).map_err(|e| invalid(e.detail))?;
                if file["object_id"] != id && file["object_id"] != file_object_id(&bytes)? {
                    return Err(mismatch());
                }
            }
        }
        html = html.max(api);
        used.push(ident);
    }
    let requires = &tf.item["requires"];
    let claimed = requires["host_api"]["html"].as_u64().unwrap_or(0);
    if claimed.max(html) >= 8 {
        used.sort();
        let mut declared: Vec<_> = requires["controls"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        declared.sort_unstable();
        if claimed != html || declared != used {
            return Err(invalid(format!("template {}: requires does not match its definitions", tf.item["id"])));
        }
    }
    Ok(())
}

/// The parts of a Migration (`ext.upgrade`, P2).
pub const MIGRATION_PARTS: &[&str] = &["config", "bindings", "slots", "events"];

/// A control's `migrations` (manifest 6, M13): at most 32 `{ from, to, config?, bindings?, slots?, events? }`, each
/// from an older control version to this one (`to` is the control's `version`), one per `from`. `ext.upgrade` takes the
/// one whose `from` is the version a Workspace holds when its caller gives none.
fn check_migrations(m: &Value, version: u64) -> Result<(), String> {
    let list = m.as_array().filter(|l| l.len() <= 32).ok_or("migrations is a list of at most 32 { from, to, config?, bindings?, slots?, events? }")?;
    let mut froms = HashSet::new();
    for step in list {
        let o = step.as_object().ok_or("a migration is an object")?;
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "from" | "to") && !MIGRATION_PARTS.contains(&k.as_str())) {
            return Err(format!("migration: unknown key {k} (from, to, {})", MIGRATION_PARTS.join(", ")));
        }
        let from = o.get("from").and_then(Value::as_u64).filter(|f| *f >= 1 && *f < version).ok_or("migration.from is an older control version (1…version-1)")?;
        if o.get("to").and_then(Value::as_u64) != Some(version) {
            return Err(format!("migration.to must be the control's version {version}"));
        }
        if !froms.insert(from) {
            return Err(format!("two migrations from version {from}"));
        }
        if MIGRATION_PARTS.iter().filter_map(|k| o.get(*k)).any(|p| !p.is_object()) {
            return Err("each part of a migration is an object".into());
        }
    }
    Ok(())
}

/// A bundle's files from a `tar.gz` (the `aiws` sub-package): regular files only, no links, nothing escaping the root.
pub fn untar_bundle(bytes: &[u8]) -> WsResult<BTreeMap<String, Vec<u8>>> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let mut out = BTreeMap::new();
    let mut total = 0u64;
    for entry in archive.entries().map_err(|e| invalid(format!("aiws payload: {e}")))? {
        let mut entry = entry.map_err(|e| invalid(format!("aiws payload: {e}")))?;
        let kind = entry.header().entry_type();
        let path = entry.path().map_err(|e| invalid(format!("aiws payload path: {e}")))?.to_string_lossy().to_string();
        let path = path.trim_start_matches("./").to_string();
        if kind.is_dir() || path.is_empty() {
            continue;
        }
        if !kind.is_file() {
            return Err(invalid(format!("aiws payload entry {path} is not a regular file")));
        }
        if path.starts_with('/') || path.contains('\\') || path.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
            return Err(invalid(format!("aiws payload entry {path} escapes its root")));
        }
        total += entry.size();
        if total > MAX_PACKAGE_BYTES || out.len() >= MAX_PACKAGE_FILES {
            return Err(WsError::limit("a control package is limited to 256 MiB and 4096 files"));
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut data).map_err(|e| invalid(format!("aiws payload {path}: {e}")))?;
        if out.insert(path.clone(), data).is_some() {
            return Err(invalid(format!("aiws payload lists {path} twice")));
        }
    }
    Ok(out)
}

/// The bundle of a `dir`-form `aiws` sub-package (P6): its closure imported object by object into the named store (what
/// is there already skipped), then its files read back within the package limits.
async fn dir_bundle(reader: &PikgReader, store: &ObjectStore) -> WsResult<BTreeMap<String, Vec<u8>>> {
    let listed = reader.dir_files(AIWS_SUB_PACKAGE).map_err(pikg_err)?;
    if listed.len() > MAX_PACKAGE_FILES || listed.iter().map(|f| f.size).sum::<u64>() > MAX_PACKAGE_BYTES {
        return Err(WsError::limit("a control package is limited to 256 MiB and 4096 files"));
    }
    // a library file is one chunk (the store writes no chunk lists yet): a bigger one is refused before anything is imported
    if let Some(f) = listed.iter().find(|f| f.size > aiworkspace_core::canonical::MAX_CHUNK_SIZE) {
        return Err(WsError::limit(format!("aiws payload {}: {} bytes; a file of a control package is at most 32 MiB", f.path, f.size)));
    }
    let ndm = store.named_store();
    reader.import_dir_content(AIWS_SUB_PACKAGE, &ndm).await.map_err(pikg_err)?;
    let mut out = BTreeMap::new();
    for f in listed {
        let (mut r, _) = ndm.open_reader(&f.file_obj_id, None).await.map_err(|e| invalid(format!("aiws payload {}: {e}", f.path)))?;
        let mut data = Vec::with_capacity(f.size as usize);
        tokio::io::AsyncReadExt::read_to_end(&mut r, &mut data).await.map_err(|e| invalid(format!("aiws payload {}: {e}", f.path)))?;
        if data.len() as u64 != f.size {
            return Err(invalid(format!("aiws payload {}: {} bytes, its FileObject says {}", f.path, data.len(), f.size)));
        }
        out.insert(f.path, data);
    }
    Ok(out)
}

fn pikg_err(e: PikgError) -> WsError {
    match e {
        PikgError::Io(d) => WsError::io(d),
        e => invalid(e.to_string()),
    }
}

/// Read an `aiws` PIKG (design/pikg/format.md) through the system reader (`PikgReader`: structure, limits, signature,
/// payload digests), then what only a control package has: `app_type: aiws` with exactly one sub-package `aiws`
/// (nothing to run), and the bundle inside it — a `tar.gz` payload, or a `dir` one (P6) whose objects and chunks go
/// into the named store, what is there already skipped. The record (rule 3) is the caller's.
pub async fn read_pikg(reader: &PikgReader, store: &ObjectStore) -> WsResult<Package> {
    let inspection = reader.inspection();
    let app_doc = serde_json::to_value(&inspection.app_doc).map_err(|e| invalid(format!("APPDOC: {e}")))?;
    if app_doc.get("app_type").and_then(Value::as_str) != Some("aiws") {
        return Err(invalid("not a control package: the AppDoc's app_type is not aiws"));
    }
    let pkg_list = app_doc.get("pkg_list").and_then(Value::as_object).ok_or_else(|| invalid("APPDOC.pkg_list missing"))?;
    if pkg_list.len() != 1 || !pkg_list.contains_key(AIWS_SUB_PACKAGE) {
        return Err(invalid("an aiws package has exactly one sub-package, `aiws` (no docker, web or native packages)"));
    }
    let did = app_doc.get("did").and_then(Value::as_str).ok_or_else(|| invalid("APPDOC.did missing"))?;
    let pkg_id = app_id_from_did(did)?;
    let version = app_doc.get("version").and_then(Value::as_str).filter(|v| !v.is_empty() && v.len() <= 64).ok_or_else(|| invalid("APPDOC.version missing"))?.to_string();
    let (digest, entry) = inspection.package_meta.content_index.iter().find(|(_, e)| e.sub_pkg_name == AIWS_SUB_PACKAGE).ok_or_else(|| invalid("PACKAGE_META.json indexes no `aiws` payload"))?;
    if entry.size > MAX_PACKAGE_BYTES {
        return Err(WsError::limit("a control package is limited to 256 MiB"));
    }
    let mut files = match entry.format.as_str() {
        "tar.gz" => {
            let tmp = crate::export::TempFile::new("aiws.tar.gz")?;
            reader.copy_content_to_file(digest, &tmp.0).await.map_err(pikg_err)?;
            untar_bundle(&std::fs::read(&tmp.0).map_err(|e| WsError::io(e.to_string()))?)?
        }
        "dir" => dir_bundle(reader, store).await?,
        other => return Err(invalid(format!("the aiws payload's form {other:?} is neither tar.gz nor dir"))),
    };
    let manifest_bytes = files.remove(MANIFEST_FILE).ok_or_else(|| invalid("the aiws payload has no aiws-manifest.json"))?;
    let manifest: Value = serde_json::from_slice(&manifest_bytes).map_err(|e| invalid(format!("aiws-manifest.json: {e}")))?;
    let title = app_doc.get("show_name").and_then(Value::as_str).filter(|s| !s.is_empty()).or(app_doc.get("name").and_then(Value::as_str)).unwrap_or(&pkg_id).to_string();
    let author = app_doc.get("author").and_then(Value::as_str).unwrap_or("").to_string();
    Ok(Package { pkg_id, version, title, author, manifest, files, record: None, app_doc_object_id: Some(inspection.app_doc_object_id.to_string()) })
}

/// Does a bundle carry HTML controls (code a browser runs: the content class of §3.13)?
pub fn has_html_controls(manifest: &Value) -> bool {
    manifest.get("controls").and_then(Value::as_array).into_iter().flatten().any(|c| c.get("kind").and_then(Value::as_str) == Some("html"))
}

pub struct Library {
    conn: Mutex<Connection>,
    objects: Arc<ObjectStore>,
    /// What the product preinstalls into every user's library (M14), and the owners seeded since this process began.
    preinstalled: Mutex<Vec<Package>>,
    seeded: Mutex<BTreeMap<String, Arc<Once>>>,
    clock: crate::workspace::Clock,
}

pub const SCHEMA_VERSION: u32 = 2;

pub const DDL: &str = "
CREATE TABLE IF NOT EXISTS library_packages (
  owner TEXT NOT NULL, pkg_id TEXT NOT NULL, version TEXT NOT NULL, title TEXT NOT NULL, author TEXT NOT NULL,
  origin TEXT NOT NULL, digest TEXT NOT NULL, app_doc_object_id TEXT, record_json TEXT, manifest_json TEXT NOT NULL,
  installed_at INTEGER NOT NULL,
  PRIMARY KEY (owner, pkg_id));
CREATE TABLE IF NOT EXISTS library_templates (
  owner TEXT NOT NULL, pkg_id TEXT NOT NULL, template_id TEXT NOT NULL, title TEXT NOT NULL, info_json TEXT NOT NULL, files_json TEXT NOT NULL,
  PRIMARY KEY (owner, pkg_id, template_id));
CREATE TABLE IF NOT EXISTS library_controls (
  owner TEXT NOT NULL, pkg_id TEXT NOT NULL, ident TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL, version INTEGER NOT NULL,
  digest TEXT NOT NULL, dir TEXT NOT NULL, info_json TEXT NOT NULL, files_json TEXT NOT NULL,
  PRIMARY KEY (owner, pkg_id, ident));
CREATE TABLE IF NOT EXISTS library_seeded (
  owner TEXT NOT NULL, pkg_id TEXT NOT NULL, version TEXT NOT NULL,
  PRIMARY KEY (owner, pkg_id));
";

/// The refusal of rule 4 as the library answers it.
fn version_refused(pkg_id: &str, r: &buckyos_api::pikg_trust::PikgVersionRejection) -> WsError {
    invalid(format!("{pkg_id}: {r}")).with_data(json!({ "version_rejection": r }))
}

impl Library {
    pub fn open(path: &Path, objects: Arc<ObjectStore>, clock: crate::workspace::Clock) -> WsResult<Library> {
        let conn = Connection::open(path).map_err(db_err)?;
        buckyos_sqlite_schema::initialize(&conn, SCHEMA_VERSION, &[DDL]).map_err(db_err)?;
        conn.pragma_update(None, "journal_mode", "WAL").map_err(db_err)?;
        conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(db_err)?;
        Ok(Library { conn: Mutex::new(conn), objects, preinstalled: Mutex::new(Vec::new()), seeded: Mutex::new(BTreeMap::new()), clock })
    }

    /// The packages the product preinstalls (M14, security level `system`): each user's library gets them the first
    /// time this process opens it, by rule 4 — a newer one replaces an older one, the same is satisfied, an older or a
    /// different one at the same version leaves the library alone — and a version once seeded is not seeded again
    /// (a user who removed it keeps it removed until a newer version comes with the product).
    pub fn set_preinstalled(&self, packages: Vec<Package>) {
        if let Ok(mut p) = self.preinstalled.lock() {
            *p = packages;
        }
        if let Ok(mut s) = self.seeded.lock() {
            s.clear();
        }
    }

    fn seed(&self, owner: &str) {
        let Ok(once) = self.seeded.lock().map(|mut owners| owners.entry(owner.to_string()).or_insert_with(|| Arc::new(Once::new())).clone()) else { return };
        once.call_once(|| self.seed_owner(owner));
    }

    fn seed_owner(&self, owner: &str) {
        let packages = self.preinstalled.lock().map(|p| p.clone()).unwrap_or_default();
        for pkg in packages {
            let seeded: Option<String> = self.conn.lock().ok().and_then(|c| c.query_row("SELECT version FROM library_seeded WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg.pkg_id], |r| r.get(0)).optional().ok().flatten());
            let newer = match (seeded.as_deref().and_then(buckyos_api::pikg_trust::parse_pikg_version), buckyos_api::pikg_trust::parse_pikg_version(&pkg.version)) {
                (Some(done), Some(offered)) => offered > done,
                (None, _) => true,
                _ => false,
            };
            if !newer {
                continue;
            }
            let (pkg_id, version) = (pkg.pkg_id.clone(), pkg.version.clone());
            match self.install_unseeded(owner, pkg, (self.clock)()) {
                Ok(r) => log::info!("preinstalled {pkg_id} {version} for {owner}: {}", r["action"]),
                Err(e) => log::warn!("preinstalled {pkg_id} {version} for {owner} left out: {}", e.detail),
            }
            if let Ok(c) = self.conn.lock() {
                let _ = c.execute("INSERT OR REPLACE INTO library_seeded (owner, pkg_id, version) VALUES (?1, ?2, ?3)", params![owner, pkg_id, version]);
            }
        }
    }

    /// The entry of `pkg_id` in `owner`'s library (`ext.library_entry`, the Installer's plan): version, content
    /// identity and record.
    pub fn entry(&self, owner: &str, pkg_id: &str) -> WsResult<Option<Value>> {
        self.seed(owner);
        let conn = self.conn.lock().map_err(|_| WsError::io("library lock poisoned"))?;
        conn.query_row("SELECT version, origin, app_doc_object_id, digest, record_json FROM library_packages WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg_id], |r| {
            Ok(json!({ "version": r.get::<_, String>(0)?, "origin": r.get::<_, String>(1)?, "app_doc_object_id": r.get::<_, Option<String>>(2)?, "digest": r.get::<_, String>(3)?,
                       "record": r.get::<_, Option<String>>(4)?.and_then(|t| serde_json::from_str::<Value>(&t).ok()) }))
        })
        .optional()
        .map_err(db_err)
    }

    /// Record a package for `owner` (`ext.install`): verify it, store its files, index it. Versions follow rule 4
    /// (design/pikg/types.md): the same version with the same content (the AppDoc's object id; a Workspace's own entry:
    /// its content digest) is `satisfied`, with other content refused; a higher version is an upgrade replacing the
    /// lower; a lower one is refused.
    pub fn install(&self, owner: &str, pkg: Package, now_ms: i64) -> WsResult<Value> {
        self.seed(owner);
        self.install_unseeded(owner, pkg, now_ms)
    }

    fn install_unseeded(&self, owner: &str, pkg: Package, now_ms: i64) -> WsResult<Value> {
        let (controls, templates) = verify_bundle(&pkg.manifest, &pkg.files)?;
        let digests: Vec<&str> = controls.iter().filter_map(|(c, _)| c["digest"].as_str()).chain(templates.iter().filter_map(|t| t.item["digest"].as_str())).collect();
        let digest = format!("sha256:{}", sha256_hex(serde_json::to_string(&digests).unwrap_or_default().as_bytes()));
        let content_id = pkg.app_doc_object_id.clone().unwrap_or_else(|| digest.clone());
        let conn = self.conn.lock().map_err(|_| WsError::io("library lock poisoned"))?;
        let existing: Option<(String, String)> = conn
            .query_row("SELECT version, COALESCE(app_doc_object_id, digest) FROM library_packages WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg.pkg_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db_err)?;
        let decision = decide_version(existing.as_ref().map(|(v, d)| (v.as_str(), d.as_str())), &pkg.version, &content_id, PikgVersionRuleOptions::default())
            .map_err(|r| version_refused(&pkg.pkg_id, &r))?;
        let summary = |action: &str| {
            let mut out = json!({ "ok": true, "pkg_id": pkg.pkg_id, "version": pkg.version, "action": action, "origin": pkg.origin(),
                "controls": controls.iter().map(|(c, _)| json!({ "ident": c["ident"], "name": c["name"], "kind": c["kind"], "version": c["version"], "title": c["title"] })).collect::<Vec<_>>(),
                "templates": templates.iter().map(|t| t.item["id"].clone()).collect::<Vec<_>>() });
            if let Some((v, _)) = existing.as_ref().filter(|_| action == "upgraded") {
                out["previous_version"] = json!(v);
            }
            if let Some(r) = &pkg.record {
                out["record"] = json!(r);
            }
            out
        };
        let replaced = match decision {
            PikgVersionDecision::Satisfied => return Ok(summary("satisfied")),
            PikgVersionDecision::Install => None,
            _ => existing.as_ref().map(|(v, _)| v.clone()),
        };
        let bucket = bucket_id(owner, LIBRARY)?;
        let mut sink = StoreSink::new(&self.objects);
        let mut rows = Vec::new();
        for (c, files) in &controls {
            let dir = c["dir"].as_str().unwrap_or("");
            let mut listed = Vec::new();
            for f in files {
                let oid = sink.put_file(&f.bytes)?;
                self.objects.bind(&bucket, &format!("{}/{}/{dir}{}", pkg.pkg_id, pkg.version, f.name), &oid)?;
                listed.push(json!({ "name": f.name, "obj_id": oid, "size": f.bytes.len() }));
            }
            rows.push((c.clone(), listed));
        }
        // a template's files are retained like a control's (FileObjects bound in the library), its objects and chunks
        // verified into the store now and again when a Workspace is created from it
        let mut template_rows = Vec::new();
        for t in &templates {
            t.load_into(&self.objects)?;
            let id = t.item["id"].as_str().unwrap_or("");
            let mut listed = Vec::new();
            for (name, bytes) in &t.files {
                let oid = sink.put_file(bytes)?;
                self.objects.bind(&bucket, &format!("{}/{}/templates/{id}/{name}", pkg.pkg_id, pkg.version), &oid)?;
                listed.push(json!({ "name": name, "obj_id": oid, "size": bytes.len() }));
            }
            template_rows.push((t.item.clone(), listed));
        }
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        if let Some(old) = &replaced {
            self.unbind_package(&tx, owner, &pkg.pkg_id, old)?;
        }
        tx.execute("DELETE FROM library_controls WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg.pkg_id]).map_err(db_err)?;
        tx.execute("DELETE FROM library_templates WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg.pkg_id]).map_err(db_err)?;
        for (item, files) in &template_rows {
            tx.execute(
                "INSERT INTO library_templates (owner, pkg_id, template_id, title, info_json, files_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![owner, pkg.pkg_id, item["id"].as_str(), item["title"].as_str(), item.to_string(), Value::Array(files.clone()).to_string()],
            )
            .map_err(db_err)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO library_packages (owner, pkg_id, version, title, author, origin, digest, app_doc_object_id, record_json, manifest_json, installed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![owner, pkg.pkg_id, pkg.version, pkg.title, pkg.author, pkg.origin(), digest, pkg.app_doc_object_id, pkg.record.as_ref().map(|r| json!(r).to_string()),
                    pkg.manifest.to_string(), now_ms],
        )
        .map_err(db_err)?;
        for (c, files) in rows {
            let info = json!({ "title": c.get("title"), "description": c.get("description"), "catalog": c.get("catalog"), "deps": c.get("deps"), "migrations": c.get("migrations") });
            tx.execute(
                "INSERT INTO library_controls (owner, pkg_id, ident, name, kind, version, digest, dir, info_json, files_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![owner, pkg.pkg_id, c["ident"].as_str(), c["name"].as_str(), c["kind"].as_str(), c["version"].as_i64(), c["digest"].as_str(), c["dir"].as_str(),
                        info.to_string(), Value::Array(files).to_string()],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(summary(if replaced.is_some() { "upgraded" } else { "installed" }))
    }

    fn unbind_package(&self, conn: &Connection, owner: &str, pkg_id: &str, version: &str) -> WsResult<()> {
        let bucket = bucket_id(owner, LIBRARY)?;
        for (item, files) in self.template_rows(conn, owner, pkg_id)? {
            let id = item["id"].as_str().unwrap_or("");
            for f in files {
                let _ = self.objects.unbind(&bucket, &format!("{pkg_id}/{version}/templates/{id}/{}", f["name"].as_str().unwrap_or("")));
            }
        }
        for (dir, files) in self.rows(conn, owner, pkg_id)?.into_iter().map(|r| (r.dir, r.files)) {
            for f in files {
                let _ = self.objects.unbind(&bucket, &format!("{pkg_id}/{version}/{dir}{}", f["name"].as_str().unwrap_or("")));
            }
        }
        Ok(())
    }

    fn rows(&self, conn: &Connection, owner: &str, pkg_id: &str) -> WsResult<Vec<ControlRow>> {
        let mut st = conn.prepare("SELECT ident, name, kind, version, digest, dir, info_json, files_json FROM library_controls WHERE owner = ?1 AND pkg_id = ?2 ORDER BY dir").map_err(db_err)?;
        let rows = st
            .query_map(params![owner, pkg_id], |r| {
                Ok(ControlRow {
                    ident: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    version: r.get(3)?,
                    digest: r.get(4)?,
                    dir: r.get(5)?,
                    info: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or(Value::Null),
                    files: serde_json::from_str::<Vec<Value>>(&r.get::<_, String>(7)?).unwrap_or_default(),
                })
            })
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    fn template_rows(&self, conn: &Connection, owner: &str, pkg_id: &str) -> WsResult<Vec<(Value, Vec<Value>)>> {
        let mut st = conn.prepare("SELECT info_json, files_json FROM library_templates WHERE owner = ?1 AND pkg_id = ?2 ORDER BY template_id").map_err(db_err)?;
        let rows = st
            .query_map(params![owner, pkg_id], |r| Ok((serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or(Value::Null), serde_json::from_str::<Vec<Value>>(&r.get::<_, String>(1)?).unwrap_or_default())))
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The title of the schema document `url` a template carries (its `schemas/` files), else the system's.
    fn schema_title(&self, files: &[Value], url: &str) -> Option<Value> {
        let named = crate::scene::document_file(url);
        let mut docs: Vec<&Value> = files.iter().filter(|f| f["name"].as_str().is_some_and(|n| n.starts_with(crate::scene::SCHEMAS_DIR))).collect();
        docs.sort_by_key(|f| f["name"].as_str() != Some(named.as_str()));
        for f in docs {
            let Ok(bytes) = self.objects.get_file(f["obj_id"].as_str().unwrap_or("")) else { continue };
            let Ok(doc) = serde_json::from_slice::<Value>(&bytes) else { continue };
            if doc["$id"] == json!(url) {
                return doc.get("title").cloned();
            }
        }
        crate::scene::system_documents().get(url).and_then(|d| d.get("title")).cloned()
    }

    /// A template of a package with its files read back (`ext.create_from_template`, `ext.add_from_template`), with the
    /// version it is at and whether its package's risk level is low (§3.13: what decides whether the HTML controls
    /// it brings into a Workspace are trusted).
    pub fn template(&self, owner: &str, pkg_id: &str, template_id: &str) -> WsResult<LibraryTemplate> {
        self.seed(owner);
        let conn = self.conn.lock().map_err(|_| WsError::io("library lock poisoned"))?;
        let (version, record): (String, Option<String>) = conn
            .query_row("SELECT version, record_json FROM library_packages WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| WsError::not_found(format!("{pkg_id} is not in your library")))?;
        let (item, files) = self.template_rows(&conn, owner, pkg_id)?.into_iter().find(|(i, _)| i["id"] == json!(template_id)).ok_or_else(|| WsError::not_found(format!("{pkg_id} has no template {template_id} in your library")))?;
        let mut bytes = BTreeMap::new();
        for f in files {
            bytes.insert(f["name"].as_str().unwrap_or("").to_string(), self.objects.get_file(f["obj_id"].as_str().unwrap_or(""))?);
        }
        let risk_low = record.and_then(|r| serde_json::from_str::<PikgInstallRecord>(&r).ok()).is_some_and(|r| r.risk_level == PikgRiskLevel::Low);
        Ok(LibraryTemplate { files: TemplateFiles { item, files: bytes }, version, risk_low })
    }

    /// `ext.list_library`: the owner's packages, each with its record (rule 3), its controls and its templates.
    pub fn list(&self, owner: &str) -> WsResult<Value> {
        self.seed(owner);
        let conn = self.conn.lock().map_err(|_| WsError::io("library lock poisoned"))?;
        let mut st = conn.prepare("SELECT pkg_id, version, title, author, origin, installed_at, app_doc_object_id, record_json, manifest_json FROM library_packages WHERE owner = ?1 ORDER BY title, pkg_id").map_err(db_err)?;
        type Row = (String, String, String, String, String, i64, Option<String>, Option<String>, String);
        let pkgs: Vec<Row> = st
            .query_map([owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)))
            .map_err(db_err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(db_err)?;
        let mut out = Vec::new();
        for (pkg_id, version, title, author, origin, installed_at, app_doc_object_id, record, manifest) in pkgs {
            let controls: Vec<Value> = self.rows(&conn, owner, &pkg_id)?.into_iter().map(|r| r.summary()).collect();
            let templates: Vec<Value> = self.template_rows(&conn, owner, &pkg_id)?.into_iter()
                .map(|(t, files)| {
                    // a scene template: which schema its data is, by URL and title (场景模板 schema TODO §3.8, S14)
                    let data = t.get("data").map(|d| json!({ "schema": d["schema"], "schema_obj_id": d.get("schema_obj_id"), "title": self.schema_title(&files, d["schema"].as_str().unwrap_or("")) }));
                    json!({ "id": t["id"], "title": t["title"], "description": t.get("description"), "params": t.get("params").cloned().unwrap_or(json!({})), "requires": t["requires"],
                            "meta": t.get("meta"), "category": t.get("category"), "data": data })
                })
                .collect();
            let manifest_version = serde_json::from_str::<Value>(&manifest).ok().and_then(|m| m["manifest_version"].as_i64());
            let record: Option<PikgInstallRecord> = record.and_then(|r| serde_json::from_str(&r).ok());
            out.push(json!({ "pkg_id": pkg_id, "version": version, "title": title, "author": author, "origin": origin, "manifest_version": manifest_version,
                             "installed_at": aiworkspace_core::value::format_utc_ms(installed_at), "app_doc_object_id": app_doc_object_id,
                             "pikg_digest": record.as_ref().map(|r| &r.pikg_digest), "security_level": record.as_ref().map(|r| r.security_level),
                             "risk_level": record.as_ref().map(|r| r.risk_level), "signer_did": record.as_ref().and_then(|r| r.signer_did.as_ref()),
                             "approved_by": record.as_ref().map(|r| &r.approved_by), "acting_agent": record.as_ref().and_then(|r| r.acting_agent.as_ref()),
                             "source": record.as_ref().map(|r| &r.source),
                             "controls": controls, "templates": templates }));
        }
        Ok(json!({ "ok": true, "packages": out }))
    }

    /// `ext.uninstall`: the package leaves the library (Workspaces keep what they imported, D4). `allow` sees the entry's
    /// origin and record (rule 3) first and may refuse.
    pub fn uninstall(&self, owner: &str, pkg_id: &str, allow: impl FnOnce(&str, Option<&PikgInstallRecord>) -> WsResult<()>) -> WsResult<Value> {
        self.seed(owner);
        let conn = self.conn.lock().map_err(|_| WsError::io("library lock poisoned"))?;
        let entry: Option<(String, String, Option<String>)> = conn
            .query_row("SELECT version, origin, record_json FROM library_packages WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()
            .map_err(db_err)?;
        let Some((version, origin, record)) = entry else { return Err(WsError::not_found(format!("{pkg_id} is not in your library"))) };
        allow(&origin, record.and_then(|r| serde_json::from_str::<PikgInstallRecord>(&r).ok()).as_ref())?;
        self.unbind_package(&conn, owner, pkg_id, &version)?;
        conn.execute("DELETE FROM library_controls WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg_id]).map_err(db_err)?;
        conn.execute("DELETE FROM library_templates WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg_id]).map_err(db_err)?;
        conn.execute("DELETE FROM library_packages WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg_id]).map_err(db_err)?;
        Ok(json!({ "ok": true, "removed": pkg_id, "version": version }))
    }

    /// The controls of a package with their files (objects in the named store) and the provenance an import records.
    /// With `with_deps`, what the chosen controls build on comes along (marked `implicit`), each once.
    pub fn controls(&self, owner: &str, pkg_id: &str, idents: Option<&[String]>, with_deps: bool) -> WsResult<Vec<LibraryControl>> {
        self.seed(owner);
        let conn = self.conn.lock().map_err(|_| WsError::io("library lock poisoned"))?;
        let version: Option<String> = conn.query_row("SELECT version FROM library_packages WHERE owner = ?1 AND pkg_id = ?2", params![owner, pkg_id], |r| r.get(0)).optional().map_err(db_err)?;
        let Some(version) = version else { return Err(WsError::not_found(format!("{pkg_id} is not in your library"))) };
        let rows = self.rows(&conn, owner, pkg_id)?;
        let mut wanted: Vec<(String, bool)> = idents.map(<[String]>::to_vec).unwrap_or_else(|| rows.iter().map(|r| r.ident.clone()).collect()).into_iter().map(|i| (i, false)).collect();
        let mut out: Vec<LibraryControl> = Vec::new();
        let mut i = 0;
        while i < wanted.len() {
            let (want, implicit) = wanted[i].clone();
            i += 1;
            if out.iter().any(|c| c.summary["ident"] == want.as_str()) {
                continue;
            }
            let row = rows.iter().find(|r| r.ident == want).ok_or_else(|| WsError::not_found(format!("{pkg_id} has no control {want}")))?;
            let summary = row.summary();
            if with_deps {
                for dep in summary["deps"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    if !wanted.iter().any(|(w, _)| w == dep) {
                        wanted.push((dep.to_string(), true));
                    }
                }
            }
            out.push(LibraryControl {
                summary,
                provenance: json!({ "pkg_id": pkg_id, "version": version, "digest": row.digest }),
                files: row.files.iter().map(|f| (f["name"].as_str().unwrap_or("").to_string(), f["obj_id"].as_str().unwrap_or("").to_string())).collect(),
                implicit,
            });
        }
        Ok(out)
    }

    /// `ext.library_bundle`: a package's chosen controls with their bytes (base64), for a client that builds them
    /// into a Workspace of another Zone.
    pub fn bundle(&self, owner: &str, pkg_id: &str, idents: Option<&[String]>) -> WsResult<Value> {
        use base64::Engine;
        let mut controls = Vec::new();
        for c in self.controls(owner, pkg_id, idents, true)? {
            let mut files = Vec::new();
            for (name, oid) in &c.files {
                let bytes = self.objects.get_file(oid)?;
                files.push(json!({ "name": name, "obj_id": oid, "size": bytes.len(), "base64": base64::engine::general_purpose::STANDARD.encode(&bytes) }));
            }
            let mut v = c.summary.clone();
            v["files"] = json!(files);
            v["provenance"] = c.provenance.clone();
            controls.push(v);
        }
        Ok(json!({ "ok": true, "pkg_id": pkg_id, "controls": controls }))
    }

    /// The files of a library control read back for a build.
    pub fn sources(&self, control: &LibraryControl) -> WsResult<Vec<SourceFile>> {
        control.files.iter().map(|(name, oid)| Ok(SourceFile { name: name.clone(), obj_id: oid.clone(), bytes: self.objects.get_file(oid)? })).collect()
    }
}

struct ControlRow {
    ident: String,
    name: String,
    kind: String,
    version: i64,
    digest: String,
    dir: String,
    info: Value,
    files: Vec<Value>,
}

impl ControlRow {
    fn summary(&self) -> Value {
        json!({ "ident": self.ident, "name": self.name, "kind": self.kind, "version": self.version, "digest": self.digest, "dir": self.dir,
                "title": self.info.get("title"), "description": self.info.get("description"), "catalog": self.info.get("catalog"),
                "deps": self.info.get("deps").filter(|d| d.is_array()).cloned().unwrap_or(json!([])),
                "migrations": self.info.get("migrations").filter(|m| m.is_array()).cloned().unwrap_or(json!([])) })
    }
}

/// A template of the library as a creation needs it.
pub struct LibraryTemplate {
    pub files: TemplateFiles,
    /// The version of its package in the library (what a Workspace or canvas made from it records, M18).
    pub version: String,
    /// Its package was recorded with risk level low (§3.13).
    pub risk_low: bool,
}

/// A control of the library as an import needs it.
#[derive(Debug, Clone)]
pub struct LibraryControl {
    pub summary: Value,
    pub provenance: Value,
    /// `(name, obj_id)` of its files.
    pub files: Vec<(String, String)>,
    /// Brought along as a dependency of a chosen control.
    pub implicit: bool,
}
