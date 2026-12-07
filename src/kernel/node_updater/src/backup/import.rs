//! `node_updater import` (TODO §3.7): an empty node receives the backup, the
//! import conversions and the ordinary migration run, and only then the node
//! identity is written. Any failure returns the node to empty.
use super::inspect::{self, payload_path};
use super::scope::{self, Layout};
use super::*;
use anyhow::{bail, ensure};

pub struct Args {
    pub backup: PathBuf,
    pub owner_proof: Option<PathBuf>,
    /// The device document the owner signed again for this edition (`inspect`'s `device_doc`).
    pub device_doc: Option<PathBuf>,
    pub skip_owner_check: bool,
    pub stop: bool,
    pub start_after: bool,
}

pub const PROOF_PURPOSE: &str = "buckyos.backup.restore";

pub fn check_proof(path: &Path, manifest: &Manifest) -> Result<()> {
    let jwt = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let claims = inspect::verify_jwt(&jwt, &manifest.owner.public_key, true)
        .map_err(|e| refuse("owner_mismatch", format!("the restore is not signed by the Zone owner: {e:#}")))?;
    let field = |k: &str| claims[k].as_str().unwrap_or_default().to_string();
    let lifetime = claims["exp"].as_u64().unwrap_or(0).saturating_sub(claims["iat"].as_u64().unwrap_or(0));
    if field("purpose") != PROOF_PURPOSE
        || field("backup_id") != manifest.backup_id
        || field("zone_did") != manifest.zone.did
        || field("owner_did") != manifest.owner.did
        || lifetime > 600
    {
        return Err(refuse("owner_mismatch", "the owner proof is for another restore"));
    }
    Ok(())
}

/// Write order: data first, the identity last (§3.7 step 4, S14).
fn rank(rel: &str) -> u8 {
    match rel.split('/').next().unwrap_or_default() {
        "data" | "storage" | "var" | "bin" => 0,
        "local" => 1,
        "etc" => 2,
        _ => 3,
    }
}

struct Owners {
    #[cfg(unix)]
    host: Option<(String, u32, u32)>,
    #[cfg(unix)]
    root: bool,
}

impl Owners {
    #[cfg(unix)]
    fn new(manifest: &Manifest) -> Self {
        let host = manifest.source.host_account.as_ref().and_then(|name| {
            buckyos_api::node_control::lookup_os_user(name).map(|u| (name.clone(), u.uid, u.gid))
        });
        Self {
            host,
            root: rustix::process::geteuid().is_root(),
        }
    }

    #[cfg(not(unix))]
    fn new(_: &Manifest) -> Self {
        Self {}
    }

    /// U5: Unix sources keep their mode; the host account's files go to the
    /// same account here; the security directory is always private.
    fn apply(&self, path: &Path, e: &IndexEntry, security: bool, warnings: &mut Vec<String>) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if security {
                Some(if e.kind == Kind::Dir { 0o700 } else { 0o600 })
            } else {
                e.mode.map(|m| m & 0o777)
            };
            if let Some(mode) = mode {
                fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
            }
            if let (Some(owner), true) = (&e.owner, self.root) {
                match &self.host {
                    Some((name, uid, gid)) if name == owner => {
                        std::os::unix::fs::chown(path, Some(*uid), Some(*gid))?
                    }
                    _ => {}
                }
            }
        }
        #[cfg(not(unix))]
        let _ = (path, e, security);
        let _ = warnings;
        Ok(())
    }
}

fn link(target: &str, at: &Path, dir: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        let _ = dir;
        std::os::unix::fs::symlink(target, at)
    }
    #[cfg(windows)]
    {
        let target = target.replace('/', "\\");
        if dir {
            std::os::windows::fs::symlink_dir(target, at)
        } else {
            std::os::windows::fs::symlink_file(target, at)
        }
    }
}

fn copy_in(
    backup: &Path,
    index: &[IndexEntry],
    layout: &Layout,
    manifest: &Manifest,
    ui: &Ui,
    warnings: &mut Vec<String>,
) -> Result<()> {
    ui.phase("copy");
    let owners = Owners::new(manifest);
    let mut order: Vec<&IndexEntry> = index
        .iter()
        .filter(|e| scope::included(&e.path) && scope::safe_here(&e.path) && e.path != NODE_IDENTITY)
        .collect();
    order.sort_by_key(|e| rank(&e.path));
    let total = (
        order.iter().filter(|e| e.kind == Kind::File).count() as u64,
        order.iter().filter_map(|e| e.size).sum::<u64>(),
    );
    let (mut files, mut bytes) = (0u64, 0u64);
    let mut skipped_links = Vec::new();
    let mut last = std::time::Instant::now();
    for e in order {
        ui.check()?;
        let to = layout.real(&e.path);
        let security = e.path == "security" || e.path.starts_with("security/");
        match e.kind {
            Kind::Dir => {
                fs::create_dir_all(&to).with_context(|| format!("create {}", to.display()))?;
                owners.apply(&to, e, security, warnings)?;
            }
            Kind::File => {
                let from = payload_path(backup, &e.path);
                fs::create_dir_all(to.parent().unwrap())?;
                let mut input = File::open(&from).with_context(|| format!("open {} in the backup", e.path))?;
                let mut output = File::create(&to).with_context(|| format!("write {}", to.display()))?;
                let mut hash = Sha256::new();
                let mut buf = vec![0u8; 1 << 20];
                let mut size = 0u64;
                loop {
                    let n = input.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    output.write_all(&buf[..n])?;
                    hash.update(&buf[..n]);
                    size += n as u64;
                }
                output.sync_all()?;
                if let Some(ns) = e.mtime_ns {
                    output.set_modified(system_time(ns))?;
                }
                drop(output);
                if Some(size) != e.size || e.sha256.as_deref() != Some(&format!("{:x}", hash.finalize())) {
                    return Err(refuse_with(
                        "backup_invalid",
                        format!("{} is damaged in the backup", e.path),
                        json!({ "damaged": e.path }),
                    ));
                }
                owners.apply(&to, e, security, warnings)?;
                files += 1;
                bytes += size;
            }
            Kind::Link => {
                let target = e.target.clone().unwrap_or_default();
                let dir = index.iter().any(|o| o.kind == Kind::Dir && {
                    let parent = e.path.rsplit_once('/').map(|p| p.0).unwrap_or("");
                    let joined = format!("{parent}/{target}");
                    o.path == joined || o.path == target
                });
                fs::create_dir_all(to.parent().unwrap())?;
                if link(&target, &to, dir).is_err() {
                    skipped_links.push(e.path.clone());
                }
            }
        }
        if last.elapsed().as_millis() > 500 {
            last = std::time::Instant::now();
            ui.progress("copy", "", (files, bytes), total);
        }
    }
    ui.progress("copy", "", (files, bytes), total);
    if !skipped_links.is_empty() {
        warnings.push(format!(
            "{} symbolic links could not be created: {}",
            skipped_links.len(),
            skipped_links.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(())
}

fn migrate(layout: &Layout, store: &crate::transaction::Store, report: &mut crate::Report) -> Result<()> {
    let build = buckyos_api::completed_install::target_build();
    let work = store.work()?;
    let prepared = crate::readers::prepare(&layout.root, &layout.security, work.path())
        .map_err(|e| {
            report.module = e.module.clone();
            report.area = e.area.clone();
            report.source_build = e.source_build.clone();
            refuse(
                if e.unsupported { "unsupported_schema" } else { "migration_failed" },
                e.reason,
            )
        })?;
    report.source_build = prepared.source_build.clone();
    store
        .apply(&prepared.changes, work.path(), build)
        .map_err(|e| e.cause.context("migrate the restored data"))?;
    report.changed_areas = prepared.changes.len();
    Ok(())
}

pub fn run(layout: &Layout, args: &Args, report: &mut crate::Report, ui: &Ui) -> Result<()> {
    let root = &layout.root;
    ensure!(root.is_dir(), "{} is not a BuckyOS installation", root.display());
    report.extra.insert("started".into(), false.into());
    ui.phase("lock");
    let store = export::lock(layout)?;
    if args.stop {
        ui.phase("stop");
        live::stop(root)?;
    } else {
        live::ensure_stopped(root)?;
    }
    let state = root.join(".node-updater");
    if state.join(status::PENDING_RESET).exists() {
        return Err(refuse("busy", "an unfinished reset must be completed first: run reset again"));
    }
    store.recover(buckyos_api::completed_install::target_build())?;
    if state.join(status::PENDING_RESTORE).exists() {
        ui.phase("clean");
        reset::to_empty(layout)?;
        fs::remove_file(state.join(status::PENDING_RESTORE))?;
    }
    let mut leftover = status::residual(layout);
    if root.join(NODE_IDENTITY).exists() {
        leftover.insert(0, NODE_IDENTITY.to_string());
    }
    if !leftover.is_empty() {
        return Err(refuse_with(
            "not_empty",
            "this node is activated or holds data; reset it before restoring",
            json!({ "residual": leftover }),
        ));
    }
    let inspected = inspect::inspect(
        &inspect::Args {
            backup: args.backup.clone(),
            layout: Some(layout.clone()),
            deep: false,
        },
        report,
        ui,
    )?;
    let manifest = &inspected.manifest;
    if manifest.level != Level::Full {
        return Err(refuse("backup_invalid", "an identity backup cannot be restored as a node"));
    }
    match (&args.owner_proof, args.skip_owner_check) {
        (Some(proof), _) => check_proof(proof, manifest)?,
        (None, true) => {}
        (None, false) => bail!("--owner-proof or --skip-owner-check is required"),
    }
    let mut resigned = None;
    if let Some(payload) = report.extra.get("device_doc").filter(|v| !v.is_null()).cloned() {
        match &args.device_doc {
            Some(path) => {
                let jwt = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
                let doc = super::device_doc::check_signed(&jwt, &inspected.backup, manifest, root)?;
                resigned = Some((jwt, doc));
            }
            None if args.skip_owner_check => {
                let mut w: Vec<Value> = report.extra.get("warnings").and_then(|w| w.as_array().cloned()).unwrap_or_default();
                w.push("the device document says the old edition's container support; without the owner's signature some Apps will not be placed".into());
                report.extra.insert("warnings".into(), w.into());
            }
            None => {
                return Err(refuse_with(
                    "device_doc_required",
                    "this edition needs the device document signed again by the owner",
                    json!({ "device_doc": payload }),
                ))
            }
        }
    } else if args.device_doc.is_some() {
        bail!("this node does not need a new device document");
    }
    write_atomic(
        &state.join(status::PENDING_RESTORE),
        &serde_json::to_vec(&json!({"backup_id": manifest.backup_id, "started_at": now()}))?,
    )?;
    let mut warnings: Vec<String> = report.extra.get("warnings").and_then(|w| serde_json::from_value(w.clone()).ok()).unwrap_or_default();
    let outcome = (|| -> Result<Value> {
        ui.phase("clean");
        reset::wipe(layout, &|_| true)?;
        ui.allow_cancel(true);
        copy_in(&inspected.backup, &inspected.index, layout, manifest, ui, &mut warnings).map_err(|e| {
            if e.downcast_ref::<Refusal>().is_some() {
                e
            } else {
                refuse("io_failed", format!("{e:#}"))
            }
        })?;
        ui.allow_cancel(false);
        reset::reseed(layout)?;
        ui.phase("convert");
        let mut convert = convert::Convert {
            root,
            manifest,
            warnings: &mut warnings,
        };
        crate::readers::run_conversions(&mut convert)?;
        if let Some((jwt, doc)) = &resigned {
            super::device_doc::install(root, &layout.security, manifest, jwt, doc)?;
        }
        ui.phase("migrate");
        migrate(layout, &store, report)?;
        // The identity last: until it exists the node starts unactivated (S14).
        ui.phase("finalize");
        let target = root.join(NODE_IDENTITY);
        write_atomic(&target, &fs::read(payload_path(&inspected.backup, NODE_IDENTITY))?)?;
        #[cfg(unix)]
        if let Some(mode) = inspected.index.iter().find(|e| e.path == NODE_IDENTITY).and_then(|e| e.mode) {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o777))?;
        }
        let record = json!({
            "schema": RESTORE_SCHEMA,
            "backup_id": manifest.backup_id,
            "source": {"build": manifest.source.build, "platform": manifest.source.platform,
                       "edition": manifest.source.edition, "root": manifest.source.root},
            "target": {"build": buckyos_api::completed_install::target_build(), "platform": platform(),
                       "edition": installed_edition(root), "root": scope::native(root)},
            "restored_at": now(),
            "warnings": warnings,
        });
        write_atomic(&root.join(RESTORE_RECORD), &serde_json::to_vec_pretty(&record)?)?;
        fs::remove_file(state.join(status::PENDING_RESTORE))?;
        Ok(record)
    })();
    let record = match outcome {
        Ok(record) => record,
        Err(e) => {
            report.extra.insert("warnings".into(), warnings.into());
            let pending = state.join(status::PENDING_RESTORE);
            return match reset::to_empty(layout).and_then(|_| Ok(reset::remove(&pending)?)) {
                Ok(()) => {
                    report.recovery = "rolled_back";
                    Err(e)
                }
                Err(undo) => {
                    report.recovery = "incomplete";
                    Err(e.context(format!("returning to an empty node also failed: {undo:#}")))
                }
            };
        }
    };
    drop(store);
    report.recovery = "committed";
    report.extra.insert("restore".into(), record);
    report.extra.insert("warnings".into(), warnings.into());
    if args.start_after {
        ui.phase("start");
        match live::start(root) {
            Ok(()) => {
                report.extra.insert("started".into(), true.into());
            }
            Err(e) => {
                // The data is complete; a start problem is reported, not rolled back.
                report.extra.insert("start_error".into(), format!("{e:#}").into());
            }
        }
    }
    report.extra.insert("node".into(), status::node(layout));
    Ok(())
}
