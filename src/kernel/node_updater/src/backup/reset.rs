//! `node_updater reset` (TODO §3.9): back to an installed, unactivated node. The
//! identity goes first so an interrupted reset leaves an unactivated node; a
//! second run finishes it. Also used by import to return to an empty node.
use super::scope::{self, Layout};
use super::*;
use anyhow::{bail, ensure};

pub struct Args {
    pub identity_backup: Option<PathBuf>,
    pub stop: bool,
    pub start_after: bool,
    pub interactive: bool,
    pub yes: bool,
}

pub fn remove(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Delete the backup scope (and transaction slots left inside it), keeping the
/// top-level directories, program files and this computer's files.
pub fn wipe(layout: &Layout, only: &dyn Fn(&str) -> bool) -> Result<()> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let keep = |rel: &str| scope::resettable(rel) && only(rel);
    let ancestors = |rel: &str| scope::TOP.iter().any(|t| scope::matches(rel, t) || scope::matches(t, rel));
    scope::walk(
        layout,
        scope::TOP,
        &|rel| keep(rel) || (ancestors(rel) && !scope::is_program(rel)),
        &mut |_| {},
        &mut |f| {
            if !keep(&f.rel) || (scope::TOP.contains(&f.rel.as_str()) && f.meta.is_dir()) {
                return Ok(());
            }
            if f.meta.is_dir() && !f.meta.is_symlink() {
                dirs.push(f.path);
            } else {
                files.push(f.path);
            }
            Ok(())
        },
    )?;
    for f in files {
        remove(&f).with_context(|| format!("delete {}", f.display()))?;
    }
    for d in dirs.into_iter().rev() {
        match fs::remove_dir(&d) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            // A program file or this computer's file is still inside.
            Err(_) if fs::read_dir(&d).map(|mut r| r.next().is_some()).unwrap_or(false) => {}
            Err(e) => return Err(e).with_context(|| format!("delete {}", d.display())),
        }
    }
    Ok(())
}

/// Logs and the non-program part of the download cache.
fn wipe_runtime(root: &Path) -> Result<()> {
    for area in ["logs", "data/cache", "tmp"] {
        let Ok(dir) = fs::read_dir(root.join(area)) else { continue };
        for e in dir.flatten() {
            let rel = format!("{area}/{}", e.file_name().to_string_lossy());
            if scope::is_program(&rel) || e.file_name() == "readme" || e.file_name() == "readme.md" {
                continue;
            }
            remove(&e.path()).with_context(|| format!("delete {}", e.path().display()))?;
        }
    }
    Ok(())
}

/// Application containers of this installation and the instance volumes no
/// container uses. A volume is named after the App and its owner only, so a
/// later Zone with the same App would mount it. A tree without the program
/// files (a test fixture) runs no containers.
fn remove_containers(root: &Path, warnings: &mut Vec<String>) {
    if !root.join("bin/node-daemon").exists() {
        return;
    }
    let runtime = fs::read_to_string(root.join("etc/container-runtime")).unwrap_or_default();
    if runtime.trim() == "wslc" {
        warnings.push("instance volumes of the WSL container runtime were not removed".into());
        return;
    }
    let docker = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("docker")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
    };
    let Some(ids) = docker(&["ps", "-aq", "--filter", "label=buckyos.app_instance_id"]) else {
        return;
    };
    let base = format!("{}{}", scope::native(root), std::path::MAIN_SEPARATOR);
    for id in ids.split_whitespace() {
        let mounts = docker(&["inspect", "-f", "{{range .Mounts}}{{.Source}}\t{{end}}", id]).unwrap_or_default();
        if mounts.split('\t').any(|m| m.starts_with(&base)) && docker(&["rm", "-f", id]).is_none() {
            warnings.push(format!("could not remove application container {id}"));
        }
    }
    let unused = docker(&["volume", "ls", "-q", "--filter", "dangling=true"]).unwrap_or_default();
    let volumes: Vec<&str> = unused
        .split_whitespace()
        .filter(|v| v.starts_with("buckyos-instance-"))
        .collect();
    if !volumes.is_empty() {
        let mut args = vec!["volume", "rm"];
        args.extend(&volumes);
        if docker(&args).is_none() {
            warnings.push(format!("could not remove instance volumes {}", volumes.join(" ")));
        }
    }
}

/// Put back the default data files of a fresh install that are missing: from the
/// installer's copy when there is one, otherwise from this build.
pub fn reseed(layout: &Layout) -> Result<()> {
    let defaults = layout.root.join(".buckyos_installer_defaults");
    for d in scope::INSTALL_SEED_DIRS {
        let dir = layout.real(d.trim_end_matches('/'));
        fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    }
    if defaults.is_dir() {
        let installer = Layout {
            root: defaults.clone(),
            security: defaults.join("security"),
        };
        let mut copy = Vec::new();
        scope::walk(&installer, &["bin", "etc", "data", "storage", "local", "security"], &|_| true, &mut |_| {}, &mut |f| {
            copy.push((f.rel, f.path, f.meta.is_dir()));
            Ok(())
        })?;
        for (rel, from, dir) in copy {
            if scope::is_program(&rel) {
                continue;
            }
            let to = layout.real(&rel);
            if to.exists() {
                continue;
            }
            if dir {
                fs::create_dir_all(&to)?;
            } else {
                fs::create_dir_all(to.parent().unwrap())?;
                fs::copy(&from, &to).with_context(|| format!("restore {}", to.display()))?;
            }
        }
        return Ok(());
    }
    for (rel, bytes) in scope::INSTALL_SEEDS {
        let to = layout.real(rel);
        if !to.exists() {
            fs::create_dir_all(to.parent().unwrap())?;
            fs::write(&to, bytes).with_context(|| format!("restore {}", to.display()))?;
        }
    }
    Ok(())
}

/// Leave no data an empty node would not have: used by import to undo itself.
pub fn to_empty(layout: &Layout) -> Result<()> {
    let id = layout.root.join(NODE_IDENTITY);
    if id.exists() {
        fs::remove_file(&id)?;
        sync_dir(id.parent().unwrap());
    }
    wipe(layout, &|_| true)?;
    let state = layout.root.join(".node-updater");
    for name in ["transaction.json"] {
        remove(&state.join(name))?;
    }
    if let Ok(dir) = fs::read_dir(&state) {
        for e in dir.flatten() {
            if e.file_name().to_string_lossy().starts_with("prepare-") {
                remove(&e.path())?;
            }
        }
    }
    reseed(layout)
}

/// The identity backup taken before a reset, in the backup format at level `identity`.
pub fn identity_backup(layout: &Layout, dest: &Path, ui: &Ui) -> Result<PathBuf> {
    let (owner, zone, device, network) = export::identity_of(layout)?;
    let caller = Caller::detect();
    fs::create_dir_all(dest).with_context(|| format!("create {}", dest.display()))?;
    let found = export::scan(layout, Level::Identity, false)?;
    ensure!(
        found.entries.iter().any(|e| e.rel == NODE_IDENTITY),
        "the node identity is missing"
    );
    let created = now();
    let backup = export::new_backup_dir(dest, "BuckyOS-Identity", &zone.hostname, created, &caller)?;
    let written = (|| -> Result<()> {
        let total = (found.files, found.bytes);
        let index_sha256 = export::copy(&backup, &found.entries, ui, &caller, total)?;
        export::read_back(&backup, ui, total)?;
        let manifest = Manifest {
            schema: SCHEMA.into(),
            backup_id: uuid::Uuid::new_v4().to_string(),
            level: Level::Identity,
            state: "complete".into(),
            created_at: created,
            finished_at: now(),
            owner,
            zone,
            device,
            exported_by: None,
            source: Source {
                build: None,
                updater_build: buckyos_api::completed_install::target_build().into(),
                schemas: Value::Null,
                platform: platform(),
                edition: installed_edition(&layout.root).unwrap_or_else(|| "full".into()),
                root: scope::native(&layout.root),
                network,
                service_user: service_user(),
                host_account: None,
            },
            validated: false,
            content: Content {
                files: found.files,
                bytes: found.bytes,
                index_sha256,
                areas: export::summarize(&found.entries),
            },
            warnings: found.warnings.clone(),
            checklist: Value::Null,
            relocated: Vec::new(),
        };
        let path = backup.join(MANIFEST);
        write_atomic(&path, &serde_json::to_vec_pretty(&manifest)?)?;
        caller.private(&path, false)?;
        super::inspect::check_backup(&backup, true)?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = fs::remove_dir_all(&backup);
        return Err(e.context(format!("back up the identity files to {}", dest.display())));
    }
    Ok(backup)
}

pub fn run(layout: &Layout, args: &Args, report: &mut crate::Report, ui: &Ui) -> Result<()> {
    let root = &layout.root;
    ensure!(root.is_dir(), "{} is not a BuckyOS installation", root.display());
    report.extra.insert("identity_backup".into(), Value::Null);
    report.extra.insert("started".into(), false.into());
    ui.phase("lock");
    let store = export::lock(layout)?;
    if args.stop {
        ui.phase("stop");
        live::stop(root)?;
    } else {
        live::ensure_stopped(root)?;
    }
    let activated = root.join(NODE_IDENTITY).exists();
    let message = format!(
        "Reset BuckyOS at {} to a newly installed, unactivated node? This deletes the Zone's data on this computer{}.",
        root.display(),
        if activated { "; the identity files are backed up first" } else { "" }
    );
    if args.interactive {
        if !crate::preflight::ask(&message)? {
            return Err(refuse("cancelled", "reset declined"));
        }
    } else if !args.yes {
        bail!("silent reset requires --yes");
    }
    if activated {
        ui.phase("identity_backup");
        let dest = match &args.identity_backup {
            Some(d) => d.clone(),
            None => Caller::detect()
                .home()
                .context("no home directory for the identity backup")?
                .join("buckyos_backup"),
        };
        let backup = identity_backup(layout, &dest, ui)?;
        report.extra.insert("identity_backup".into(), scope::native(&backup).into());
    }
    let state = root.join(".node-updater");
    write_atomic(
        &state.join(status::PENDING_RESET),
        &serde_json::to_vec(&json!({"started_at": now()}))?,
    )?;
    ui.phase("delete");
    let id = root.join(NODE_IDENTITY);
    if id.exists() {
        fs::remove_file(&id)?;
        sync_dir(id.parent().unwrap());
    }
    wipe(layout, &|rel| scope::identity(rel))?;
    wipe(layout, &|_| true)?;
    wipe_runtime(root)?;
    let mut warnings = Vec::new();
    remove_containers(root, &mut warnings);
    report.extra.insert("warnings".into(), warnings.into());
    remove(&root.join(RESTORE_RECORD))?;
    remove(&state.join("transaction.json"))?;
    ui.phase("seed");
    reseed(layout)?;
    remove(&state.join(status::PENDING_RESTORE))?;
    remove(&state.join(status::PENDING_RESET))?;
    drop(store);
    report.recovery = "committed";
    if args.start_after {
        ui.phase("start");
        live::start(root)?;
        report.extra.insert("started".into(), true.into());
    }
    Ok(())
}
