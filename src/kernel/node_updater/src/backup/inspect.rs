//! `node_updater inspect` (TODO §3.6): what a backup is, whether this node can
//! restore it and what changes on the way. Never writes the backup or the node.
use super::scope::{self, Layout};
use super::*;
use buckyos_api::portable_name::Rule;
use jsonwebtoken::{jwk::Jwk, DecodingKey, Validation};

pub struct Args {
    pub backup: PathBuf,
    pub layout: Option<Layout>,
    pub deep: bool,
}

/// `dir` itself, or the single backup inside it. Several: `backup_invalid`
/// with `candidates` for the caller to choose from.
pub fn locate(dir: &Path) -> Result<PathBuf> {
    if dir.join(MANIFEST).is_file() {
        return Ok(dir.to_path_buf());
    }
    let mut candidates: Vec<String> = fs::read_dir(dir)
        .with_context(|| format!("open {}", dir.display()))?
        .flatten()
        .filter(|e| e.path().join(MANIFEST).is_file())
        .map(|e| scope::native(&e.path()))
        .collect();
    candidates.sort();
    if candidates.len() == 1 {
        return Ok(PathBuf::from(&candidates[0]));
    }
    Err(refuse_with(
        "backup_invalid",
        if candidates.is_empty() {
            format!("{} is not a BuckyOS backup", dir.display())
        } else {
            format!("{} holds {} backups; choose one", dir.display(), candidates.len())
        },
        json!({ "candidates": candidates }),
    ))
}

fn invalid(reason: impl Into<String>) -> anyhow::Error {
    refuse("backup_invalid", reason)
}

pub fn verify_jwt(jwt: &str, key: &Value, require_exp: bool) -> Result<Value> {
    let jwk: Jwk = serde_json::from_value(key.clone()).context("owner public key")?;
    let key = DecodingKey::from_jwk(&jwk).context("owner public key")?;
    let mut validation = Validation::new(jsonwebtoken::Algorithm::EdDSA);
    validation.validate_aud = false;
    if !require_exp {
        validation.required_spec_claims.clear();
        validation.validate_exp = false;
    }
    Ok(jsonwebtoken::decode::<Value>(jwt.trim(), &key, &validation)?.claims)
}

pub fn payload_path(backup: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(backup.join(PAYLOAD), |p, c| p.join(c))
}

/// §3.6 step 1 and, with `deep`, every payload file against its digest.
pub fn check_backup(backup: &Path, deep: bool) -> Result<(Manifest, Vec<IndexEntry>)> {
    let manifest: Manifest = serde_json::from_slice(
        &fs::read(backup.join(MANIFEST)).map_err(|e| invalid(format!("read backup.json: {e}")))?,
    )
    .map_err(|e| invalid(format!("backup.json: {e}")))?;
    if manifest.schema != SCHEMA {
        return Err(invalid(format!("unknown backup format {}", manifest.schema)));
    }
    if manifest.state != "complete" {
        return Err(invalid("the backup did not finish"));
    }
    let (_, digest) = sha256_file(&backup.join(INDEX)).map_err(|e| invalid(format!("index: {e}")))?;
    if digest != manifest.content.index_sha256 {
        return Err(invalid("the index does not match backup.json"));
    }
    let index = read_index(backup).map_err(|e| invalid(format!("{e:#}")))?;
    let files = index.iter().filter(|e| e.kind == Kind::File).count() as u64;
    let bytes: u64 = index.iter().filter_map(|e| e.size).sum();
    if files != manifest.content.files || bytes != manifest.content.bytes {
        return Err(invalid("the index and backup.json disagree on the content"));
    }
    let entry = |rel: &str| index.iter().find(|e| e.path == rel && e.kind == Kind::File);
    let identity_entry = entry(NODE_IDENTITY).ok_or_else(|| invalid("the backup has no node identity"))?;
    let identity_file = payload_path(backup, NODE_IDENTITY);
    let identity_bytes = fs::read(&identity_file).map_err(|e| invalid(format!("node identity: {e}")))?;
    let (_, identity_digest) = sha256_file(&identity_file)?;
    if Some(&identity_digest) != identity_entry.sha256.as_ref() {
        return Err(invalid("the node identity in the backup was modified"));
    }
    let identity: Value = serde_json::from_slice(&identity_bytes).map_err(|e| invalid(format!("node identity: {e}")))?;
    let (owner, zone, device) = identity_summary(&identity).map_err(|e| invalid(format!("{e:#}")))?;
    if owner.did != manifest.owner.did
        || owner.public_key != manifest.owner.public_key
        || zone.did != manifest.zone.did
        || device.did != manifest.device.did
        || device.name != manifest.device.name
    {
        return Err(refuse(
            "owner_mismatch",
            "backup.json names a different owner, Zone or device than the data it holds",
        ));
    }
    if let Some(doc) = entry("etc/zone_document.jwt") {
        let path = payload_path(backup, &doc.path);
        let (_, d) = sha256_file(&path)?;
        if Some(&d) != doc.sha256.as_ref() {
            return Err(invalid("the Zone document in the backup was modified"));
        }
        let claims = verify_jwt(&fs::read_to_string(&path)?, &owner.public_key, false)
            .map_err(|e| refuse("owner_mismatch", format!("the Zone document is not signed by the owner: {e:#}")))?;
        if claims["id"] != zone.did.as_str() {
            return Err(refuse("owner_mismatch", "the Zone document is for another Zone"));
        }
    }
    if deep {
        for e in index.iter().filter(|e| e.kind == Kind::File && scope::safe_here(&e.path)) {
            let path = payload_path(backup, &e.path);
            let ok = sha256_file(&path)
                .map(|(size, d)| Some(size) == e.size && Some(&d) == e.sha256.as_ref())
                .unwrap_or(false);
            if !ok {
                return Err(refuse_with(
                    "backup_invalid",
                    format!("{} is missing or damaged in the backup", e.path),
                    json!({ "damaged": e.path }),
                ));
            }
        }
    }
    Ok((manifest, index))
}

pub fn modules(manifest: &Manifest) -> Vec<Value> {
    let local = reader_schemas();
    let newer = crate::newer_build(manifest.source.build.as_deref());
    let mut out = Vec::new();
    let Some(source) = manifest.source.schemas.as_object() else {
        return out;
    };
    for (id, schema) in source {
        let here = local.get(id);
        let (action, reason) = match here {
            Some(h) if h == schema => ("same", String::new()),
            None => ("unsupported", "this version does not know this data".to_string()),
            Some(_) if newer => (
                "unsupported",
                "the data is newer than this BuckyOS; upgrade this node first".to_string(),
            ),
            Some(h) if id == "application-config"
                && schema.as_str().is_some_and(|source| *h == format!("{source}, aiws.directory/1")) =>
            {
                ("convert", String::new())
            }
            Some(h) if id == "service-settings" && schema.as_str().is_some_and(|source| {
                *h == source
                    .replace(crate::readers::SMB_SETTINGS_VER0, "")
                    .replace(crate::readers::AIWORKSPACE_SETTINGS_V1, buckyos_api::AIWORKSPACE_SETTINGS_SCHEMA)
            }) => ("convert", String::new()),
            Some(_) if id == "aicc" && *schema == crate::readers::AICC_STORAGE_V11.to_string() => {
                ("convert", String::new())
            }
            Some(_) if id == "msg-center" && *schema == crate::readers::MSG_CENTER_STORAGE_V13.to_string() => {
                ("convert", String::new())
            }
            Some(_) if id == "nfs-server" && *schema == crate::readers::BUCKET_INDEX_VER0 => {
                ("convert", String::new())
            }
            Some(_) if id == "nfs-metadata" && *schema == crate::readers::FILEDB_VER0 => {
                ("convert", String::new())
            }
            Some(_) if id == "aiworkspace" && *schema == crate::readers::AIWORKSPACE_VER0 => {
                ("convert", String::new())
            }
            Some(_) if id == "agent-storage" && *schema == crate::readers::AGENT_STORAGE_VER0 => {
                ("convert", String::new())
            }
            Some(_) => (
                "unsupported",
                "the backup was made by a pre-release build of BuckyOS; the official release cannot restore it".to_string(),
            ),
        };
        out.push(json!({"id": id, "source": schema, "local": here, "action": action, "reason": reason}));
    }
    out
}

/// The rules a name must pass to be stored on this host system (TODO §3.14).
pub fn local_rules() -> (&'static [Rule], bool) {
    if cfg!(windows) {
        (&[Rule::R1, Rule::R2, Rule::R3, Rule::R4], true)
    } else if cfg!(target_os = "macos") {
        (&[Rule::R1, Rule::R5], true)
    } else {
        (&[Rule::R1, Rule::R5], false)
    }
}

pub fn relocations(manifest: &Manifest, root: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = manifest
        .relocated
        .iter()
        .map(|r| (r.original.clone(), payload_like(root, &r.payload)))
        .collect();
    out.push((manifest.source.root.clone(), root.to_path_buf()));
    out
}

fn payload_like(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
}

/// §3.6 step 3: read the payload with this version's readers, as an import would.
pub fn dry_run(backup: &Path, manifest: &Manifest, report: &mut crate::Report) -> Result<crate::readers::Prepared> {
    let payload = crate::absolute_root(&backup.join(PAYLOAD))?;
    let work = tempfile::tempdir()?;
    let relocations = relocations(manifest, &payload);
    crate::readers::prepare_relocated(
        &payload,
        &payload.join("security"),
        work.path(),
        &relocations,
    )
    .map_err(|e| {
        report.module = e.module.clone();
        report.area = e.area.clone();
        refuse(
            if e.unsupported { "unsupported_schema" } else { "backup_invalid" },
            e.reason,
        )
    })
}

/// Apps of the backup this node's edition will not run, and Agents beyond its limit.
/// Whether the node runs containers follows the device document, which the owner
/// signs again at import when the edition changes (`device_doc`).
pub fn not_runnable(snapshot: &crate::readers::RawConfig, root: &Path, source_edition: &str) -> Vec<Value> {
    let Ok(product) = buckyos_api::ProductProfile::load_installed(root) else {
        return Vec::new();
    };
    let _ = source_edition;
    let mut out = Vec::new();
    let mut agents = 0usize;
    for (k, v) in snapshot {
        let Ok(key) = std::str::from_utf8(k) else { continue };
        let parts: Vec<_> = key.split('/').collect();
        match parts.as_slice() {
            ["users", _, "apps", app, "spec"] => {
                let Ok(spec) = serde_json::from_slice::<buckyos_api::AppServiceSpec>(v) else {
                    continue;
                };
                if !spec.is_installed() {
                    continue;
                }
                if let Err(denied) =
                    product.admit_app(&spec.app_doc, buckyos_api::AdmissionOrigin::Deployed)
                {
                    out.push(json!({"app": app, "reason": denied.to_string()}));
                }
            }
            ["users", _, "agents", _, "spec"] => agents += 1,
            _ => {}
        }
    }
    if let Some(max) = product.capabilities.max_running_agents {
        if agents > max as usize {
            out.push(json!({"app": "agents", "reason": format!("{agents} Agents; this edition runs {max} at a time")}));
        }
    }
    out
}

pub fn conversions(manifest: &Manifest, root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let local_root = scope::native(root);
    if manifest.source.root != local_root {
        out.push(format!(
            "Agent session locations move from {} to {local_root}",
            manifest.source.root
        ));
    }
    let (from, to) = (platform_os(&manifest.source.platform), std::env::consts::OS);
    if from != to {
        out.push(format!("host system changes from {from} to {to}: file permissions are set for {to}"));
        if to != "linux" && manifest.source.host_account.is_some() {
            out.push("the host account for Agents (Linux only) is not restored".into());
        }
    }
    for r in &manifest.relocated {
        out.push(format!("the external store {} moves to {}", r.original, r.payload));
    }
    if let Some(local) = installed_edition(root) {
        if local != manifest.source.edition {
            out.push(format!("edition changes from {} to {local}", manifest.source.edition));
        }
    }
    out
}

/// Links in the backup that this host may not be able to create.
pub fn links_warning(index: &[IndexEntry]) -> Option<String> {
    let links = index.iter().filter(|e| e.kind == Kind::Link).count();
    (cfg!(windows) && links > 0).then(|| {
        format!("{links} symbolic links; Windows creates them only with the right privilege, the others are skipped")
    })
}

pub fn check_environment(manifest: &Manifest, root: &Path) -> Result<()> {
    let here = network(root);
    let there = &manifest.source.network;
    if here["web3_bridge"]["bns"] != there["web3_bridge"]["bns"] || here["bns_host"] != there["bns_host"] {
        return Err(refuse_with(
            "environment_mismatch",
            format!(
                "the backup is from network {} and this node is on {}",
                there["bns_host"], here["bns_host"]
            ),
            json!({"source_network": there, "local_network": here}),
        ));
    }
    Ok(())
}

pub fn summary(backup: &Path, m: &Manifest) -> Value {
    json!({
        "path": scope::native(backup), "backup_id": m.backup_id, "level": m.level,
        "created_at": m.created_at, "finished_at": m.finished_at,
        "owner": m.owner, "zone": m.zone, "device": m.device, "exported_by": m.exported_by,
        "source": {"build": m.source.build, "platform": m.source.platform, "edition": m.source.edition, "root": m.source.root},
        "validated": m.validated, "content": {"files": m.content.files, "bytes": m.content.bytes},
        "checklist": m.checklist, "warnings": m.warnings,
    })
}

/// Everything import needs to know before it changes anything.
pub struct Inspected {
    pub backup: PathBuf,
    pub manifest: Manifest,
    pub index: Vec<IndexEntry>,
}

pub fn inspect(args: &Args, report: &mut crate::Report, ui: &Ui) -> Result<Inspected> {
    ui.phase("inspect");
    let backup = locate(&args.backup).map_err(|e| {
        if let Some(r) = e.downcast_ref::<Refusal>() {
            report.extra.extend(r.extra.clone());
        }
        e
    })?;
    let (manifest, index) = check_backup(&backup, args.deep)?;
    report.extra.insert("backup".into(), summary(&backup, &manifest));
    let mods = modules(&manifest);
    report.extra.insert("modules".into(), mods.clone().into());
    let mut warnings: Vec<String> = Vec::new();
    warnings.extend(links_warning(&index));
    if let Some(m) = mods.iter().find(|m| m["action"] == "unsupported") {
        report.module = m["id"].as_str().unwrap_or_default().into();
        return Err(refuse("unsupported_schema", m["reason"].as_str().unwrap_or_default()));
    }
    let (rules, insensitive) = local_rules();
    let unportable = export::unportable_names(index.iter().map(|e| e.path.as_str()), rules, insensitive);
    report.extra.insert("unportable".into(), unportable.clone().into());
    if manifest.level == Level::Full {
        let prepared = dry_run(&backup, &manifest, report)?;
        if let Some(layout) = &args.layout {
            report.extra.insert(
                "not_runnable".into(),
                not_runnable(&prepared.snapshot, &layout.root, &manifest.source.edition).into(),
            );
        }
    }
    if let Some(layout) = &args.layout {
        let mut local = status::node(layout);
        let dest = if layout.root.is_dir() { layout.root.clone() } else { layout.root.parent().map(Path::to_path_buf).unwrap_or_default() };
        if let Ok(s) = export::space(&dest) {
            local["free_bytes"] = s.free.into();
            if s.free < manifest.content.bytes + (64 << 20) {
                warnings.push(format!("{} has {} bytes free; the backup holds {}", dest.display(), s.free, manifest.content.bytes));
            }
        }
        report.extra.insert("local".into(), local);
        // R8: Windows' default limit is 260 characters (TODO §3.14); the data stays
        // restorable (Rust writes long paths), some runtimes may not read them.
        if cfg!(windows) {
            let base = scope::native(&layout.root).chars().count() + 1;
            let long: Vec<&str> = index
                .iter()
                .map(|e| e.path.as_str())
                .filter(|p| base + p.chars().count() >= 260)
                .collect();
            if !long.is_empty() {
                warnings.push(format!(
                    "{} paths exceed Windows' 260-character limit under {}, e.g. {}",
                    long.len(),
                    scope::native(&layout.root),
                    long[0]
                ));
            }
        }
        let mut changes = conversions(&manifest, &layout.root);
        let resign = if manifest.level == Level::Full {
            super::device_doc::to_sign(&backup, &manifest, &layout.root)?
        } else {
            None
        };
        if let Some(doc) = &resign {
            changes.push(format!(
                "the owner signs the device document again: this node {} containers",
                // `true` is the default and is left out of the document.
                if doc["support_container"] == false { "runs no" } else { "runs" }
            ));
        }
        report.extra.insert("device_doc".into(), resign.unwrap_or(Value::Null));
        report.extra.insert("conversions".into(), changes.into());
        check_environment(&manifest, &layout.root)?;
    }
    report.extra.insert("warnings".into(), warnings.into());
    if !unportable.is_empty() {
        return Err(refuse(
            "unportable_names",
            format!("{} names in the backup cannot be stored on this system", unportable.len()),
        ));
    }
    Ok(Inspected {
        backup,
        manifest,
        index,
    })
}

pub fn run(args: &Args, report: &mut crate::Report, ui: &Ui) -> Result<()> {
    let result = inspect(args, report, ui).map(drop);
    // Whether this backup can be restored on this node at all; an activated node
    // (`local.state`) is reset first.
    let restorable = result.is_ok() && report.extra["backup"]["level"] == "full";
    report.extra.insert("restorable".into(), restorable.into());
    result
}
