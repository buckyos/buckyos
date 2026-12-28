//! Extension controls over kRPC (扩展控件 P0, README “Extension controls”): `ext.build` authorizes each file object at
//! the NDM gateway with the caller's own token before the store stages and composes it; the library methods act on
//! the caller's own library — an Agent's is its owner's (`aiworkspace_store::library`); `ext.install` takes a `.pikg`
//! object or a Workspace export.

use crate::{authorize_object, blocking, s, strings, AppState};
use aiworkspace_core::{Code, WsError, WsResult};
use aiworkspace_store::ext::{BuildInput, BuildOpts, IncomingFile, SourceFile};
use aiworkspace_store::library::{has_html_controls, read_pikg, Package, CANVAS_CATEGORIES, MAX_PACKAGE_BYTES, MIGRATION_PARTS};
use buckyos_api::pikg::PikgReader;
use buckyos_api::pikg_trust::{assess, classify_signer_resolving, parse_pikg_version, PikgInstallRecord, PikgRiskLevel, PikgSecurityLevel, PikgSourceKind, PikgSourceRecord};
use buckyos_api::PikgActorKind;
use aiworkspace_store::service::require_may_own;
use aiworkspace_store::{Caller, CallerClass};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Services allowed to install for another user (`mode: installer`): the control panel's App Installer, by its
/// service id (`appid` of its session) or, with static test identities, its principal.
const INSTALLER_PRINCIPALS: &[&str] = &["control-panel", "control_panel"];

fn is_installer(caller: &Caller) -> bool {
    caller.class == CallerClass::Service
        && (INSTALLER_PRINCIPALS.contains(&caller.principal.as_str()) || caller.app_id.as_deref().is_some_and(|a| INSTALLER_PRINCIPALS.contains(&a)))
}

fn opts(p: &Value) -> WsResult<BuildOpts> {
    let expect = match p.get("expect").filter(|e| !e.is_null()) {
        None => None,
        Some(e) => Some((
            e.get("def_rev").and_then(Value::as_u64).ok_or_else(|| WsError::invalid_op("expect.def_rev required"))?,
            e.get("dir_rev").and_then(Value::as_u64).unwrap_or(0),
        )),
    };
    Ok(BuildOpts {
        id_seed: p.get("id_seed").map(|s| s.as_str().map(str::to_owned).ok_or_else(|| WsError::invalid_op("expected a string for id_seed"))).transpose()?,
        folder_id: p.get("folder_id").and_then(Value::as_str).map(str::to_string),
        expect,
        force: p.get("force") == Some(&json!(true)),
        dry_run: p.get("dry_run") == Some(&json!(true)),
        // a build that names its package is an import across Zones: same rules as `ext.import`
        import: p.get("provenance").is_some_and(Value::is_object),
        upgrade: p.get("upgrade") == Some(&json!(true)),
        migration: migration(p.get("migration"))?,
        idempotency_key: p.get("idempotency_key").and_then(Value::as_str).map(str::to_string),
    })
}

/// `migration`: `{ <ident>: Migration }`, or one bare Migration for every control of the call (kept under `*`).
fn migration(v: Option<&Value>) -> WsResult<serde_json::Map<String, Value>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(serde_json::Map::new()) };
    let o = v.as_object().ok_or_else(|| WsError::invalid_op("migration must be { <ident>: Migration } or a Migration"))?;
    let check = |m: &Value| -> WsResult<()> {
        let o = m.as_object().ok_or_else(|| WsError::invalid_op("a Migration is an object"))?;
        if let Some(k) = o.keys().find(|k| !MIGRATION_PARTS.contains(&k.as_str())) {
            return Err(WsError::invalid_op(format!("migration: unknown key {k} ({})", MIGRATION_PARTS.join(", "))));
        }
        Ok(())
    };
    if o.keys().all(|k| MIGRATION_PARTS.contains(&k.as_str())) {
        check(v)?;
        return Ok(serde_json::Map::from_iter([("*".to_string(), v.clone())]));
    }
    for m in o.values() {
        check(m)?;
    }
    Ok(o.clone())
}

/// `ext.build { workspace_id, files, folder_id?, expect?, force?, provenance?, dry_run?, idempotency_key? }`.
pub async fn build(state: &Arc<AppState>, p: &Value, caller: &Caller, token: &str) -> WsResult<Value> {
    let workspace = s(p, "workspace_id")?.to_string();
    let files = IncomingFile::parse_list(p.get("files"))?;
    for f in &files {
        if let IncomingFile::Object { obj_id, .. } = f {
            let id = ndn_lib::ObjId::new(obj_id).map_err(|e| WsError::invalid_op(format!("{}: {e}", f.name())))?;
            authorize_object(state, token, &id).await?;
        }
    }
    let opts = opts(p)?;
    let provenance = p.get("provenance").filter(|v| v.is_object()).cloned();
    let (st, c) = (state.clone(), caller.clone());
    blocking(move || {
        let max = st.limits.max_asset_bytes;
        st.with_ws(&workspace, |ws| {
            let sources = ws.ext_stage_files(&c, files, max, opts.dry_run)?;
            ws.ext_build(&c, vec![BuildInput { files: sources, provenance, implicit: false }], &opts)
        })
    })
    .await
}

/// The library the caller's library methods use: its own; an Agent's is its owner's (权限需求 R16), as the Workspaces
/// it creates are, so what it installs is there for the owner and what the owner installed is there for it.
fn library_of(caller: &Caller) -> WsResult<&str> {
    require_may_own(caller)?;
    Ok(caller.owner_principal())
}

/// [`library_of`] for a change to it: a read-only Agent changes nothing of its owner's.
fn library_to_change(caller: &Caller) -> WsResult<&str> {
    if caller.agent_read_only {
        return Err(WsError::denied("a read-only agent cannot change its owner's library"));
    }
    library_of(caller)
}

/// The command line (`buckyos`, websdk cli) of an account, opened with the account's private key.
fn is_cli(caller: &Caller) -> bool {
    buckyos_api::is_user_cli_session(
        matches!(caller.class, CallerClass::Account { restricted: false, .. }),
        caller.app_id.as_deref().unwrap_or_default(),
        caller.auth_method.as_deref().and_then(buckyos_api::AuthMethod::parse),
    )
}

/// A refusal of rule A (PIKG round 2), with the reason every landing side uses: `[install:<reason>] …`.
fn install_refused(reason: &str, detail: impl std::fmt::Display, data: Value) -> WsError {
    let mut data = data;
    data["install"] = json!(reason);
    WsError::denied(format!("[install:{reason}] {detail}")).with_data(data)
}

/// Rule A for an Agent: a high-risk package (or an entry recorded without a risk level) is its owner's to confirm with
/// their password.
fn password_required(owner: &str, pkg_id: &str, what: &str, record: Option<&PikgInstallRecord>) -> WsError {
    install_refused(
        "password_required",
        format!("{pkg_id} {what}: an Agent does not install or remove it for {owner}; ask {owner} to confirm with their password (the system installer dialog, or their own command line)"),
        json!({ "owner": owner, "pkg_id": pkg_id, "risk_level": record.map(|r| r.risk_level), "security_level": record.map(|r| r.security_level) }),
    )
}

/// Rule A for a package file installed by the caller into its own library (`mode: dev`): an administrator's command
/// line (counts as confirmed with the password), or a read-write Agent of an administrator acting for its owner —
/// `Some(agent DID)`, below `high` risk only (checked once the package is read). Anyone else goes through the system
/// installer.
async fn direct_installer(state: &Arc<AppState>, caller: &Caller) -> WsResult<Option<String>> {
    if caller.is_agent() {
        if caller.agent_read_only {
            return Err(install_refused("session_not_allowed", "a read-only Agent installs no package: its owner, or another of the owner's Agents, installs it", json!({})));
        }
        let owner = library_of(caller)?;
        if !state.auth.is_admin(owner).await {
            return Err(install_refused("admin_required", format!("{owner} is not a Zone administrator: only an administrator, or an administrator's Agent, installs a package file"), json!({ "owner": owner })));
        }
        return Ok(Some(caller.principal.clone()));
    }
    if !is_cli(caller) {
        return Err(install_refused(
            "session_not_allowed",
            "a package file is installed through the system installer (`buckyos app install <package>`), by an administrator's Agent, or with `buckyos aiws library install` by an administrator signed in with their private key",
            json!({}),
        ));
    }
    if !state.auth.is_admin(&caller.principal).await {
        return Err(install_refused("admin_required", "only a Zone administrator installs a package file", json!({})));
    }
    Ok(None)
}

/// `source` of an installer call (rule 3, I12): `{ kind, referrer?, curator?, note? }`.
fn source_record(p: &Value, default: PikgSourceKind) -> WsResult<PikgSourceRecord> {
    match p.get("source") {
        None | Some(Value::Null) => Ok(PikgSourceRecord { kind: default, ..Default::default() }),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| WsError::invalid_op(format!("source: {{ kind, referrer?, curator?, note? }}: {e}"))),
    }
}

/// Read a package file through the system reader and assess it (rule 3, rule 6: one function for every landing side):
/// the security level from the verified signer as `installer` knows it (`classify_signer_resolving`, as the front
/// door), the risk level from it, the content, the source and the actor who installs it (an Agent rates a package
/// nobody here signed as coming from outside). Also says whether the risk counted it so.
pub async fn read_and_assess(state: &Arc<AppState>, reader: &PikgReader, installer: &str, approved_by: &str, source: PikgSourceRecord, system: bool, actor: PikgActorKind) -> WsResult<(Package, bool)> {
    let mut pkg = read_pikg(reader, &state.svc.objects).await?;
    let inspection = reader.inspection();
    let (level, trusted_by) = match (&inspection.signature, system) {
        (_, true) => (PikgSecurityLevel::System, None),
        (None, false) => (PikgSecurityLevel::Unsigned, None),
        (Some(sig), false) => {
            classify_signer_resolving(Some(sig), &inspection.app_doc.controller.to_string(), state.auth.signer_directory(installer).await).await
        }
    };
    let trust = assess(&inspection.app_doc, has_html_controls(&pkg.manifest), level, inspection.signature.clone(), source.kind)
        .with_trusted_by(trusted_by)
        .for_actor(actor);
    let counted_as_outside = trust.counted_as_outside;
    pkg.record = Some(PikgInstallRecord {
        app_id: pkg.pkg_id.clone(),
        version: pkg.version.clone(),
        app_doc_object_id: inspection.app_doc_object_id.to_string(),
        pikg_digest: reader.pikg_digest().to_string(),
        security_level: trust.security_level,
        risk_level: trust.risk_level,
        signer_did: trust.signer.map(|s| s.signer_did),
        approved_by: approved_by.to_string(),
        approved_at: ((state.svc.clock)() / 1000).max(0) as u64,
        acting_agent: None,
        source,
        dev_overwrite: false,
    });
    Ok((pkg, counted_as_outside))
}

/// Read the product's preinstalled packages (M14, `Limits::preinstalled_dir`, every `*.pikg` in it) for the library to
/// seed each user's with, at security level `system`. A package that does not read is left out and logged.
pub async fn load_preinstalled(state: &Arc<AppState>) {
    let Some(dir) = state.limits.preinstalled_dir.clone() else { return };
    let mut paths: Vec<std::path::PathBuf> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "pikg")).collect(),
        Err(e) => {
            log::info!("no preinstalled AI Workspace packages ({}: {e})", dir.display());
            return;
        }
    };
    paths.sort();
    let mut packages: Vec<Package> = Vec::new();
    for path in paths {
        let read = async {
            let reader = PikgReader::open(&path, None).await.map_err(|e| WsError::new(Code::LibraryPackageInvalid, e.to_string()))?;
            read_and_assess(state, &reader, "system", "system", PikgSourceRecord { kind: PikgSourceKind::System, ..Default::default() }, true, PikgActorKind::None)
                .await
                .map(|(pkg, _)| pkg)
        };
        match read.await {
            // one version of a package: the newest file wins
            Ok(pkg) => match packages.iter_mut().find(|p| p.pkg_id == pkg.pkg_id) {
                Some(held) if parse_pikg_version(&pkg.version) > parse_pikg_version(&held.version) => *held = pkg,
                Some(_) => {}
                None => packages.push(pkg),
            },
            Err(e) => log::warn!("preinstalled package {} left out: {}", path.display(), e.detail),
        }
    }
    log::info!("preinstalled AI Workspace packages: {}", packages.iter().map(|p| format!("{} {}", p.pkg_id, p.version)).collect::<Vec<_>>().join(", "));
    state.library.set_preinstalled(packages);
}

/// `ext.install { pikg: { obj_id } | { bucket_id, key }, mode?, owner?, approved_by?, acting_agent?, source? }` — a
/// package file into a library, under rule A (PIKG round 2): `installer` is the App Installer's (control-panel, which
/// applied rule A; any user's library, `approved_by`, `acting_agent` and `source` as it recorded them); `dev` (the
/// default) is the caller's own library: an administrator's command line (XW6), or a read-write Agent of an
/// administrator for its owner — `approved_by` the owner, `acting_agent` the Agent — when the package is not `high`
/// risk (`[install:password_required]` otherwise). `source` there is what the caller says of the file (default `cli`).
/// Or `{ from: { workspace_id, entity_ids, templates? }, package }`: a Workspace's own controls and templates saved
/// into its owner's library — no package install, anyone who may own one.
pub async fn install(state: &Arc<AppState>, p: &Value, caller: &Caller, token: &str) -> WsResult<Value> {
    if let Some(pikg) = p.get("pikg") {
        let installer = match p.get("mode").and_then(Value::as_str).unwrap_or("dev") {
            "installer" if is_installer(caller) => true,
            "installer" => return Err(WsError::denied("mode installer is the App Installer's")),
            "dev" => false,
            m => return Err(WsError::invalid_op(format!("mode {m:?}: dev or installer"))),
        };
        // an Agent's own install (`agent`) is held to rule A's risk bound below; the App Installer's `acting_agent` is
        // only recorded (the control panel applied rule A)
        let (owner, approved_by, source, acting_agent, agent) = if installer {
            let owner = s(p, "owner")?.to_string();
            let approved_by = p.get("approved_by").and_then(Value::as_str).filter(|a| !a.is_empty()).unwrap_or(&owner).to_string();
            let acting_agent = p.get("acting_agent").and_then(Value::as_str).filter(|a| !a.is_empty()).map(str::to_string);
            (owner, approved_by, source_record(p, PikgSourceKind::Upload)?, acting_agent, false)
        } else {
            let agent = direct_installer(state, caller).await?;
            let owner = library_to_change(caller)?.to_string();
            // where the file came from, as the caller says (a message or a link raises the risk of an unsigned one)
            let source = source_record(p, PikgSourceKind::Cli)?;
            if source.kind == PikgSourceKind::System {
                return Err(WsError::invalid_op("source kind system is the product's preinstalled packages"));
            }
            (owner.clone(), owner, source, agent.clone(), agent.is_some())
        };
        // a package the caller bound into its own `exports` bucket (consumed once installed), or an object: the
        // Installer hands over the staged package it already verified, anyone else proves it may read it
        let bound = pikg.get("bucket_id").is_some();
        if bound && installer {
            return Err(WsError::invalid_op("the App Installer hands over the staged object"));
        }
        if !bound && !installer {
            let id = ndn_lib::ObjId::new(s(pikg, "obj_id")?).map_err(|e| WsError::invalid_op(e.to_string()))?;
            authorize_object(state, token, &id).await?;
        }
        let (st, c, pk) = (state.clone(), caller.clone(), pikg.clone());
        let (binding, obj_id) = blocking(move || {
            let binding = if bound { Some(crate::own_binding(&st, &c, &pk, aiworkspace_store::objects::EXPORTS)?) } else { None };
            let obj_id = match &binding {
                Some((_, _, obj)) => obj.clone(),
                None => s(&pk, "obj_id")?.to_string(),
            };
            if st.svc.objects.file_size(&obj_id)? > MAX_PACKAGE_BYTES {
                return Err(WsError::limit("a control package is limited to 256 MiB"));
            }
            Ok((binding, obj_id))
        })
        .await?;
        let id = ndn_lib::ObjId::new(&obj_id).map_err(|e| WsError::invalid_op(e.to_string()))?;
        let reader = PikgReader::open_named(state.svc.objects.named_store(), &id, None).await.map_err(|e| WsError::new(Code::LibraryPackageInvalid, e.to_string()))?;
        // the risk is the one of the actor who acted: an Agent here, or the one the App Installer names
        let actor = if agent || acting_agent.is_some() {
            PikgActorKind::Agent
        } else if installer {
            PikgActorKind::Admin
        } else {
            PikgActorKind::Cli
        };
        let (mut pkg, outside) = read_and_assess(state, &reader, &approved_by, &approved_by, source, false, actor).await?;
        if let Some(record) = pkg.record.as_mut() {
            if agent && record.risk_level == PikgRiskLevel::High {
                let mut what = format!("{} is high risk (security level {}, from {})", pkg.version, json!(record.security_level).as_str().unwrap_or(""), json!(record.source.kind).as_str().unwrap_or(""));
                if outside {
                    what.push_str("; nobody this Zone knows signed it, so a package an Agent installs counts as coming from outside (if you built it, sign it first: `buckyos pikg sign <pikg> --as-agent`, and install the signed file)");
                }
                return Err(password_required(&owner, &pkg.pkg_id, &what, Some(record)));
            }
            record.acting_agent = acting_agent;
        }
        let st = state.clone();
        return blocking(move || {
            let result = st.library.install(&owner, pkg, (st.svc.clock)())?;
            if let Some((bucket, key, _)) = binding {
                st.svc.objects.unbind(&bucket, &key)?;
            }
            Ok(result)
        })
        .await;
    }
    let owner = library_to_change(caller)?.to_string();
    let from = p.get("from").ok_or_else(|| WsError::invalid_op("pikg { obj_id } or from { workspace_id, entity_ids } required"))?;
    let workspace = s(from, "workspace_id")?.to_string();
    let ids = entity_ids(from)?;
    let templates = templates(from)?;
    let package = p.get("package").cloned().unwrap_or(Value::Null);
    let pkg_id = package.get("name").and_then(Value::as_str).filter(|n| is_package_name(n)).ok_or_else(|| WsError::invalid_op("package.name: [a-z0-9][a-z0-9.-]{0,127}"))?.to_string();
    let version = package.get("version").and_then(Value::as_str).filter(|v| !v.is_empty() && v.len() <= 64).unwrap_or("0.1.0").to_string();
    let title = package.get("title").and_then(Value::as_str).unwrap_or(&pkg_id).to_string();
    let (st, c) = (state.clone(), caller.clone());
    blocking(move || {
        // export straight into the library: the same bundle a .pikg carries, without packing it
        let (manifest, mut files, _) = st.with_ws(&workspace, |ws| ws.ext_bundle_files(&c, &ids, &templates))?;
        files.remove(aiworkspace_store::library::MANIFEST_FILE);
        let author = c.did().map(str::to_string).unwrap_or_else(|| c.principal.clone());
        let pkg = Package { pkg_id, version, title, author, manifest, files, record: None, app_doc_object_id: None };
        st.library.install(&owner, pkg, (st.svc.clock)())
    })
    .await
}

/// `ext.uninstall { pkg_id }`: the package leaves the caller's library (an Agent's: its owner's; not a read-only Agent).
/// An Agent removes an entry of a package file only as rule A lets it install one: its owner is an administrator and
/// the risk level recorded at install is not `high` (an entry without a record counts as `high`). A Workspace's own
/// entries are no package install.
pub async fn uninstall(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let owner = library_to_change(caller)?.to_string();
    let pkg_id = s(p, "pkg_id")?.to_string();
    let agent_of_admin = if caller.is_agent() { Some(state.auth.is_admin(&owner).await) } else { None };
    let st = state.clone();
    blocking(move || {
        st.library.uninstall(&owner, &pkg_id, |origin, record| match agent_of_admin {
            Some(_) if origin == "workspace" => Ok(()),
            Some(false) => Err(install_refused("admin_required", format!("{owner} is not a Zone administrator: only an administrator, or an administrator's Agent, removes a package file"), json!({ "owner": owner }))),
            Some(true) if record.is_some_and(|r| r.risk_level != PikgRiskLevel::High) => Ok(()),
            Some(true) => Err(password_required(&owner, &pkg_id, if record.is_some() { "was installed as high risk" } else { "has no install record (counts as high risk)" }, record)),
            None => Ok(()),
        })
    })
    .await
}

/// `ext.pack { workspace_id, entity_ids, package: { name, version?, title? } }` (P1, Q20): the controls (with what they
/// build on) packed as an `aiws` PIKG by the service and bound into the caller's own `exports` bucket as
/// `<name>-<version>.pikg`; the answer says how to fetch it (`download`, as `ws.export`) and how to install it
/// (`ext.install { pikg: { bucket_id, key } }`). The owner is the caller's DID; the package is not signed.
pub fn pack(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    require_may_own(caller)?;
    let ids = entity_ids(p)?;
    let package = p.get("package").cloned().unwrap_or(Value::Null);
    let name = s(&package, "name")?.to_string();
    let version = package.get("version").and_then(Value::as_str).unwrap_or("0.1.0").to_string();
    let owner = match caller.did() {
        Some(did) if did.starts_with("did:bns:") => did.to_string(),
        _ => format!("did:bns:{}", caller.principal),
    };
    let (_, files, built) = state.with_ws(s(p, "workspace_id")?, |ws| ws.ext_bundle_files(caller, &ids, &templates(p)?))?;
    let spec = aiworkspace_store::pack::PackSpec {
        show_name: package.get("title").and_then(Value::as_str).unwrap_or(&name).to_string(),
        name,
        version,
        owner,
        timestamp: built.unwrap_or_else(|| ((state.svc.clock)() / 1000).max(0) as u64),
    };
    let packed = aiworkspace_store::pack::pack(&spec, &files)?;
    let key = format!("{}-{}.pikg", spec.name, spec.version);
    let tmp = aiworkspace_store::export::TempFile::new(&key)?;
    std::fs::write(&tmp.0, &packed.bytes).map_err(|e| WsError::io(e.to_string()))?;
    let objects = &state.svc.objects;
    let obj_id = objects.store_file(&tmp.0, &key)?;
    let bucket = aiworkspace_store::objects::bucket_id(&caller.principal, aiworkspace_store::objects::EXPORTS)?;
    let version = objects.bind(&bucket, &key, &obj_id)?;
    let token = objects.read_token(&bucket, &key, aiworkspace_store::export::DOWNLOAD_TOKEN_MS)?;
    let download = json!({ "bucket_id": bucket, "key": key, "version": version, "obj_id": obj_id, "token": token });
    Ok(json!({ "ok": true, "bucket_id": download["bucket_id"], "key": download["key"], "obj_id": download["obj_id"], "size": packed.bytes.len(),
               "digest": format!("sha256:{}", aiworkspace_core::canonical::sha256_hex(&packed.bytes)), "app_doc_object_id": packed.app_doc_object_id,
               "app_did": packed.app_did, "pkg_id": packed.pkg_id, "version": spec.version, "payload_digest": packed.payload_digest,
               "tar_digest": packed.tar_digest, "download": download }))
}

/// `entity_ids` (definitions or instances); may be empty when templates are given.
fn entity_ids(p: &Value) -> WsResult<Vec<String>> {
    match p.get("entity_ids") {
        None if p.get("templates").is_some() => Ok(Vec::new()),
        _ => strings(p, "entity_ids"),
    }
}

/// `templates: [{ surfaces, data?, template }]` of a pack or an install (P3).
fn templates(p: &Value) -> WsResult<Vec<Value>> {
    match p.get("templates") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= 32 && a.iter().all(|t| t.get("surfaces").is_some_and(Value::is_array) && t.get("template").is_some_and(Value::is_object)) => Ok(a.clone()),
        Some(_) => Err(WsError::invalid_op("templates: at most 32 { surfaces: [ids], data?: [ids], template: { id, title, … } }")),
    }
}

/// `ext.export_template { workspace_id, surfaces, data?, template }` (P3, Q32): the template's manifest item, the
/// definitions it needs and its files (`templates/<id>/…`, base64) for a client writing a bundle.
pub fn export_template(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    use base64::Engine;
    let data = p.get("data").map(|_| strings(p, "data")).transpose()?.unwrap_or_default();
    let (item, controls, files, dropped) = state.with_ws(s(p, "workspace_id")?, |ws| ws.ext_export_template(caller, &strings(p, "surfaces")?, &data, p.get("template").unwrap_or(&Value::Null)))?;
    let files: Vec<Value> = files.iter().map(|(path, b)| json!({ "path": path, "size": b.len(), "base64": base64::engine::general_purpose::STANDARD.encode(b) })).collect();
    Ok(json!({ "ok": true, "template": item, "controls": controls, "files": files, "dropped_permission_entries": dropped }))
}

/// `params` of a creation from a template: `{ <name>: value }`.
fn template_params(p: &Value) -> WsResult<serde_json::Map<String, Value>> {
    match p.get("params") {
        None | Some(Value::Null) => Ok(serde_json::Map::new()),
        Some(Value::Object(o)) => Ok(o.clone()),
        Some(_) => Err(WsError::invalid_op("params must be { <name>: value }")),
    }
}

/// A template's `category` (N2; `null` before manifest 6, usable both ways).
fn category(item: &Value) -> Option<&str> {
    item.get("category").and_then(Value::as_str)
}

/// `ext.create_from_template { pkg_id, template_id, title?, params?, data? }` (P3): a new Workspace from a template of
/// the caller's library (a `workspace` one, N2), with its permission design; installing a template never creates one.
/// The Workspace records the package, template and version it came from (M18; it does not follow later versions). A
/// scene template takes `data` fitting its schema (场景模板 schema TODO §3.6): refused with every problem otherwise,
/// bound mechanically and recorded as `template_data` when it fits.
pub fn create_from_template(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let pkg_id = s(p, "pkg_id")?;
    let lt = state.library.template(library_of(caller)?, pkg_id, s(p, "template_id")?)?;
    if let Some(c) = category(&lt.files.item).filter(|c| CANVAS_CATEGORIES.contains(c)) {
        return Err(WsError::invalid_op(format!("{} is a {c} template: add it into a Workspace (ext.add_from_template)", s(p, "template_id")?)));
    }
    let data = match p.get("data") {
        None | Some(Value::Null) => None,
        Some(d) => Some(d),
    };
    let origin = json!({ "pkg_id": pkg_id, "template_id": lt.files.item["id"], "version": lt.version });
    let mut out = state.svc.create_from_template(caller, p.get("title").and_then(Value::as_str), &lt.files, &template_params(p)?, data, &origin)?;
    out["pkg_id"] = p["pkg_id"].clone();
    Ok(out)
}

/// `ext.template_schema { pkg_id, template_id }` (场景模板 schema TODO S12/S13): what a scene template's data is — its
/// schema URL and ObjId, the type of its instances, the schema with every `$ref` replaced (for a form), the documents
/// it uses by URL (for a validator), the wizard and the bindings. A template without data answers `data: null`.
pub fn template_schema(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let pkg_id = s(p, "pkg_id")?;
    let lt = state.library.template(library_of(caller)?, pkg_id, s(p, "template_id")?)?;
    let item = &lt.files.item;
    let mut out = json!({ "ok": true, "pkg_id": pkg_id, "template_id": item["id"], "version": lt.version, "params": item.get("params").cloned().unwrap_or(json!({})), "data": null });
    let Some(decl) = item.get("data") else { return Ok(out) };
    let url = decl["schema"].as_str().unwrap_or("");
    let schemas = lt.files.schemas()?;
    let documents = schemas.closure(url).map_err(WsError::invalid_schema)?;
    let root = aiworkspace_store::scene::schema_obj_id(&documents[url])?;
    out["data"] = decl.clone();
    out["schema"] = json!({ "url": url, "obj_id": root, "obj_type": schemas.obj_type(url).map_err(WsError::invalid_schema)?, "title": documents[url].get("title"),
                            "final": aiworkspace_store::scene::is_final(url), "dereferenced": schemas.dereferenced(url)?, "documents": documents });
    Ok(out)
}

/// `ext.add_from_template { workspace_id, pkg_id, template_id, parent_id, id_seed?, title?, params? }`: the Surfaces of a
/// template of the caller's library (a `canvas` or a standard built on canvases, N2) added under `parent_id` of an
/// existing Workspace (README “Workspace templates”). The HTML controls it brings are trusted when its package's risk
/// level is low, else only when the caller manages them (§3.13, S3). The canvas records the package, template, version
/// and seed (M18): adding the same seed again answers what that addition made.
pub fn add_from_template(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    if p.get("instance_id").is_some() {
        if s(p, "parent_id")? != "surfaces" || ["pkg_id", "template_id", "migration", "theme_only", "dry_run"].iter().any(|k| p.get(k).is_some()) {
            return Err(WsError::invalid_op("instance pages require parent_id surfaces and no library template"));
        }
        return state.with_ws(s(p, "workspace_id")?, |ws| ws.template_instance(caller, s(p, "instance_id")?, s(p, "id_seed")?, &p["page"]));
    }
    let pkg_id = s(p, "pkg_id")?;
    let lt = state.library.template(library_of(caller)?, pkg_id, s(p, "template_id")?)?;
    if let Some(migrate) = p.get("migration") {
        if migrate != true || category(&lt.files.item) != Some("workspace") || s(p, "parent_id")? != "data" || p.get("theme_only").is_some() || !p["dry_run"].is_boolean() {
            return Err(WsError::invalid_op("migration requires a workspace template, parent_id data and dry_run"));
        }
        let required: Vec<String> = lt.files.item["requires"]["controls"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        let mut inputs = Vec::new();
        for control in state.library.controls(library_of(caller)?, pkg_id, Some(&required), true)? {
            if control.provenance["version"] != lt.version {
                return Err(WsError::new(Code::RevisionConflict, "package changed during migration"));
            }
            inputs.push(BuildInput { files: state.library.sources(&control)?, provenance: Some(control.provenance), implicit: false });
        }
        return state.with_ws(s(p, "workspace_id")?, |ws| ws.template_migrate(caller, &lt.files, inputs, p, state.limits.max_asset_bytes));
    }
    if p.get("theme_only").is_some_and(|v| !v.is_boolean()) {
        return Err(WsError::invalid_op("theme_only must be a boolean"));
    }
    if p["theme_only"] == true {
        if category(&lt.files.item) != Some("workspace") || s(p, "parent_id")? != "data" {
            return Err(WsError::invalid_op("theme_only needs a workspace template and parent_id data"));
        }
        if p.get("dry_run").is_some_and(|v| !v.is_boolean()) || p.get("variant").is_some_and(|v| !v.is_string()) {
            return Err(WsError::invalid_op("dry_run must be a boolean and variant a string"));
        }
        if p.get("expect_digest").is_some_and(|v| v != &lt.files.item["digest"]) {
            return Err(WsError::new(Code::RevisionConflict, "template changed since preview"));
        }
        let expected = p["expect_theme_rev"].as_u64().ok_or_else(|| WsError::invalid_op("expected expect_theme_rev from the workspace root"))?;
        let mut out = state.with_ws(s(p, "workspace_id")?, |ws| ws.template_theme(caller, &lt.files, expected, p["variant"].as_str(), p["dry_run"] == true))?;
        out["pkg_id"] = p["pkg_id"].clone();
        out["template_id"] = p["template_id"].clone();
        out["version"] = json!(lt.version);
        return Ok(out);
    }
    if p.get("dry_run").is_some() || p.get("expect_theme_rev").is_some() || p.get("expect_digest").is_some() || p.get("variant").is_some() {
        return Err(WsError::invalid_op("theme arguments require theme_only"));
    }
    if category(&lt.files.item) == Some("workspace") {
        return Err(WsError::invalid_op(format!("{} is a workspace template: make a new Workspace from it (ext.create_from_template)", s(p, "template_id")?)));
    }
    let seed = match p.get("id_seed") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(|| WsError::invalid_op("id_seed must be a string of 1…64 bytes"))?),
    };
    let params = template_params(p)?;
    let source = aiworkspace_store::template::TemplateSource { pkg_id, version: &lt.version, vouch_html: lt.risk_low };
    let mut out = state.with_ws(s(p, "workspace_id")?, |ws| ws.template_add(caller, &lt.files, &source, s(p, "parent_id")?, seed, p.get("title").and_then(Value::as_str), &params))?;
    out["pkg_id"] = p["pkg_id"].clone();
    Ok(out)
}

/// A package name of a library entry made from a Workspace (`[a-z0-9][a-z0-9.-]{0,127}`; a PIKG's is its AppId).
fn is_package_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 128 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'-'))
}

/// `ext.import { workspace_id, folder_id?, items: [{ pkg_id, ident }] }`: same-Zone, from the caller's library.
pub fn import(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let library = library_of(caller)?;
    let items = p.get("items").and_then(Value::as_array).filter(|i| !i.is_empty() && i.len() <= 64).ok_or_else(|| WsError::invalid_op("items: 1…64 { pkg_id, ident }"))?;
    let mut by_pkg: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for it in items {
        by_pkg.entry(s(it, "pkg_id")?.to_string()).or_default().push(s(it, "ident")?.to_string());
    }
    // what the items build on comes from the same package, once (P1, Q16)
    let mut controls = Vec::new();
    for (pkg, idents) in by_pkg {
        for c in state.library.controls(library, &pkg, Some(&idents), true)? {
            let files = state.library.sources(&c)?;
            controls.push((c, files));
        }
    }
    let mut opts = opts(p)?;
    opts.import = true;
    let max = state.limits.max_asset_bytes;
    state.with_ws(s(p, "workspace_id")?, |ws| {
        let mut inputs = Vec::new();
        for (c, files) in controls {
            // the library's objects are in this service's store already: staging binds them into the Workspace
            let incoming = files.iter().map(|f| IncomingFile::Object { name: f.name.clone(), obj_id: f.obj_id.clone() }).collect();
            let staged: Vec<SourceFile> = ws.ext_stage_files(caller, incoming, max, opts.dry_run)?;
            inputs.push(BuildInput { files: staged, provenance: Some(c.provenance), implicit: c.implicit });
        }
        ws.ext_build(caller, inputs, &opts)
    })
}

/// `ext.upgrade { workspace_id, items: [{ def_entity_id, pkg_id? }], migration?, force?, dry_run?, idempotency_key? }` (P2,
/// Q30): rebuild each definition from the version of its package in the caller's library (`pkg_id`, else its
/// `provenance.pkg_id`), with the definitions of the same package it builds on, dependencies first.
pub fn upgrade(state: &Arc<AppState>, p: &Value, caller: &Caller) -> WsResult<Value> {
    let library = library_of(caller)?;
    let workspace = s(p, "workspace_id")?.to_string();
    let items = p.get("items").and_then(Value::as_array).filter(|i| !i.is_empty() && i.len() <= 64).ok_or_else(|| WsError::invalid_op("items: 1…64 { def_entity_id, pkg_id? }"))?;
    let mut opts = opts(p)?;
    opts.import = true;
    opts.upgrade = true;
    let max = state.limits.max_asset_bytes;
    state.with_ws(&workspace, |ws| {
        let mut held: BTreeMap<String, u64> = BTreeMap::new();
        let mut by_pkg: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for it in items {
            let def = ws.ext_definition(s(it, "def_entity_id")?)?;
            let id = def.entity_id.as_str();
            let ident = def.name.clone().ok_or_else(|| WsError::invalid_op(format!("{id} has no control identity (never built)")))?;
            let pkg = match it.get("pkg_id").and_then(Value::as_str) {
                Some(p) => p.to_string(),
                None => def.payload.get("provenance").and_then(|p| p.get("pkg_id")).and_then(Value::as_str).map(str::to_string)
                    .ok_or_else(|| WsError::invalid_op(format!("{ident} was not imported from a package: name pkg_id")))?,
            };
            held.insert(ident.clone(), def.payload.get("version").and_then(Value::as_u64).unwrap_or(1));
            by_pkg.entry(pkg).or_default().push(ident);
        }
        let mut inputs = Vec::new();
        for (pkg, idents) in by_pkg {
            for c in state.library.controls(library, &pkg, Some(&idents), true)? {
                // the package's own migration from the version held here, unless the caller gave one (M13)
                let ident = c.summary["ident"].as_str().unwrap_or("").to_string();
                if let Some(from) = held.get(&ident).filter(|_| !opts.migration.contains_key(&ident) && !opts.migration.contains_key("*")) {
                    let step = c.summary["migrations"].as_array().into_iter().flatten().find(|m| m["from"].as_u64() == Some(*from) && m["to"] == c.summary["version"]);
                    if let Some(step) = step {
                        let m: serde_json::Map<String, Value> = MIGRATION_PARTS.iter().filter_map(|k| step.get(*k).map(|v| (k.to_string(), v.clone()))).collect();
                        opts.migration.insert(ident, Value::Object(m));
                    }
                }
                let files = state.library.sources(&c)?;
                let incoming = files.iter().map(|f| IncomingFile::Object { name: f.name.clone(), obj_id: f.obj_id.clone() }).collect();
                let staged: Vec<SourceFile> = ws.ext_stage_files(caller, incoming, max, opts.dry_run)?;
                inputs.push(BuildInput { files: staged, provenance: Some(c.provenance), implicit: c.implicit });
            }
        }
        ws.ext_build(caller, inputs, &opts)
    })
}

/// The synchronous `ext.*` methods.
pub fn dispatch(state: &Arc<AppState>, method: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    match method {
        "ext.export" => state.with_ws(s(p, "workspace_id")?, |ws| ws.ext_export(caller, &strings(p, "entity_ids")?, p.get("purpose").and_then(Value::as_str).unwrap_or("package"))),
        "ext.list_library" => {
            let owner = library_of(caller)?;
            let mut out = state.library.list(owner)?;
            out["owner"] = json!(owner);
            Ok(out)
        }
        "ext.library_entry" => {
            let owner = match p.get("owner").and_then(Value::as_str) {
                Some(o) if o != caller.owner_principal() && is_installer(caller) => o,
                Some(o) if o != caller.owner_principal() => return Err(WsError::denied("only the App Installer reads another user's library")),
                _ => library_of(caller)?,
            };
            Ok(json!({ "ok": true, "owner": owner, "installed": state.library.entry(owner, s(p, "pkg_id")?)? }))
        }
        "ext.library_bundle" => {
            let idents = p.get("idents").map(|_| strings(p, "idents")).transpose()?;
            state.library.bundle(library_of(caller)?, s(p, "pkg_id")?, idents.as_deref())
        }
        "ext.import" => import(state, p, caller),
        "ext.pack" => pack(state, p, caller),
        "ext.upgrade" => upgrade(state, p, caller),
        "ext.export_template" => export_template(state, p, caller),
        "ext.create_from_template" => create_from_template(state, p, caller),
        "ext.template_schema" => template_schema(state, p, caller),
        "ext.add_from_template" => add_from_template(state, p, caller),
        _ => Err(WsError::new(Code::InvalidOperation, crate::UNKNOWN_METHOD)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn package_names() {
        assert!(super::is_package_name("acme-kpi"));
        assert!(super::is_package_name("kpi.alice.bns.did"));
        assert!(!super::is_package_name("Acme"));
        assert!(!super::is_package_name(""));
    }
}
