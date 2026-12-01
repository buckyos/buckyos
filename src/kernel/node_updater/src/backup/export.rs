//! `node_updater export` (TODO §3.5). The source stays read-only; the backup only
//! counts once `backup.json` exists, which is written last after the copy was
//! read back and the source was found unchanged and still stopped.
use super::scope::{self, Layout};
use super::*;
use anyhow::{bail, ensure};
use buckyos_api::backup_checklist::ChecklistItem;
use buckyos_api::portable_name;
use std::collections::{BTreeMap, HashMap};
use std::io::BufWriter;

pub struct Args {
    pub dest: PathBuf,
    pub level: Level,
    pub dry_run: bool,
    pub stop: bool,
    pub leave_stopped: bool,
    pub exported_by: Option<String>,
    pub no_validate: bool,
}

/// One entry to copy. `path` is where it is now; `rel` is its `<root>` path.
#[derive(Clone)]
pub struct Planned {
    pub rel: String,
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub mtime_ns: Option<i128>,
    pub mode: Option<u32>,
    pub uid: Option<u32>,
    pub target: Option<String>,
}

#[derive(Default)]
pub struct Scan {
    pub entries: Vec<Planned>,
    pub unportable: Vec<Value>,
    pub warnings: Vec<String>,
    pub relocated: Vec<Relocated>,
    pub files: u64,
    pub bytes: u64,
    pub largest: u64,
}

fn planned(rel: String, path: PathBuf, meta: &fs::Metadata) -> Option<Planned> {
    let kind = if meta.is_symlink() {
        Kind::Link
    } else if meta.is_dir() {
        Kind::Dir
    } else if meta.is_file() {
        Kind::File
    } else {
        return None;
    };
    #[cfg(unix)]
    let (mode, uid) = {
        use std::os::unix::fs::MetadataExt;
        (Some(meta.mode() & 0o7777), Some(meta.uid()))
    };
    #[cfg(not(unix))]
    let (mode, uid) = (None, None);
    let target = (kind == Kind::Link)
        .then(|| fs::read_link(&path).ok())
        .flatten()
        .map(|t| t.to_string_lossy().replace('\\', "/"));
    Some(Planned {
        size: if kind == Kind::File { meta.len() } else { 0 },
        mtime_ns: mtime_ns(meta),
        rel,
        path,
        kind,
        mode,
        uid,
        target,
    })
}

#[derive(serde::Deserialize)]
struct NamedConfig {
    #[serde(default)]
    stores: Vec<NamedStore>,
}
#[derive(serde::Deserialize)]
struct NamedStore {
    #[serde(default)]
    store_id: Option<String>,
    #[serde(alias = "base_dir", alias = "root_path", alias = "store_path")]
    path: PathBuf,
}

/// Stores `storage/named_store.json` keeps outside `<root>`: (directory, payload path).
fn external_stores(layout: &Layout) -> Result<Vec<(PathBuf, String)>> {
    let file = layout.root.join("storage/named_store.json");
    let Ok(bytes) = fs::read(&file) else {
        return Ok(Vec::new());
    };
    let config: NamedConfig = serde_json::from_slice(&bytes).context("storage/named_store.json")?;
    let mut out = Vec::new();
    for (i, store) in config.stores.iter().enumerate() {
        if !store.path.is_absolute() || store.path.starts_with(&layout.root) {
            continue;
        }
        let name = store
            .store_id
            .clone()
            .filter(|s| portable_name::is_portable(s))
            .unwrap_or_else(|| format!("store-{}", i + 1));
        let mut rel = format!("storage/{name}");
        if layout.root.join(&rel).exists() || out.iter().any(|(_, r)| r == &rel) {
            rel = format!("storage/external-{}", i + 1);
        }
        out.push((store.path.clone(), rel));
    }
    Ok(out)
}

/// Everything a backup of `level` takes, with every name checked against the
/// portable-name rules (R1-R7) unless `check_names` is false.
pub fn scan(layout: &Layout, level: Level, check_names: bool) -> Result<Scan> {
    let mut out = Scan::default();
    let keep: &dyn Fn(&str) -> bool = match level {
        Level::Full => &scope::included,
        Level::Identity => &|rel: &str| {
            scope::identity(rel)
                || scope::IDENTITY.iter().any(|t| scope::matches(rel, t))
                    && !scope::is_program(rel)
        },
    };
    let mut bad = Vec::new();
    let mut visit = |found: scope::Found| -> Result<()> {
        if level == Level::Identity && !scope::identity(&found.rel) {
            return Ok(());
        }
        match planned(found.rel.clone(), found.path, &found.meta) {
            Some(p) => {
                if p.kind == Kind::File {
                    out.files += 1;
                    out.bytes += p.size;
                    out.largest = out.largest.max(p.size);
                }
                out.entries.push(p);
            }
            None => out
                .warnings
                .push(format!("skipped special file {}", found.rel)),
        }
        Ok(())
    };
    scope::walk(layout, scope::TOP, keep, &mut |n| bad.push(n), &mut visit)?;
    if level == Level::Full {
        for (dir, rel) in external_stores(layout)? {
            let outside = Layout {
                root: dir.clone(),
                security: dir.join(".none"),
            };
            let base = out.entries.len();
            let mut visit = |found: scope::Found| -> Result<()> {
                let r = if found.rel == "." {
                    rel.clone()
                } else {
                    format!("{rel}/{}", found.rel.trim_start_matches("./"))
                };
                if let Some(p) = planned(r, found.path, &found.meta) {
                    if p.kind == Kind::File {
                        out.files += 1;
                        out.bytes += p.size;
                        out.largest = out.largest.max(p.size);
                    }
                    out.entries.push(p);
                }
                Ok(())
            };
            scope::walk(&outside, &["."], &|_| true, &mut |n| bad.push(n), &mut visit)?;
            ensure!(out.entries.len() > base, "external store {} is missing", dir.display());
            out.relocated.push(Relocated {
                original: scope::native(&dir),
                payload: rel,
            });
        }
    }
    for name in bad {
        out.unportable
            .push(json!({"path": name, "rules": [], "reason": "name is not valid UTF-8", "conflict": null}));
    }
    if check_names {
        out.unportable.extend(unportable_names(
            out.entries.iter().map(|e| e.rel.as_str()),
            &[
                portable_name::Rule::R1,
                portable_name::Rule::R2,
                portable_name::Rule::R3,
                portable_name::Rule::R4,
                portable_name::Rule::R5,
                portable_name::Rule::R6,
            ],
            true,
        ));
    }
    Ok(out)
}

/// Names that break any of `rules`, and with `case_insensitive` the R7 pairs.
pub fn unportable_names<'a>(
    paths: impl Iterator<Item = &'a str>,
    rules: &[portable_name::Rule],
    case_insensitive: bool,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen: HashMap<(String, String), String> = HashMap::new();
    for path in paths {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let broken: Vec<_> = portable_name::check(name)
            .into_iter()
            .filter(|r| rules.contains(r))
            .collect();
        let mut conflict = Value::Null;
        if case_insensitive {
            let key = (portable_name::fold(parent), portable_name::fold(name));
            if let Some(other) = seen.get(&key) {
                conflict = other.clone().into();
            } else {
                seen.insert(key, path.to_string());
            }
        }
        if !broken.is_empty() || !conflict.is_null() {
            let mut rules: Vec<_> = broken.iter().map(|r| r.code()).collect();
            if !conflict.is_null() {
                rules.push(portable_name::Rule::R7.code());
            }
            let reason = broken
                .iter()
                .map(|r| r.describe())
                .chain((!conflict.is_null()).then(|| portable_name::Rule::R7.describe()))
                .collect::<Vec<_>>()
                .join("; ");
            out.push(json!({"path": path, "rules": rules, "reason": reason, "conflict": conflict}));
        }
    }
    out
}

pub struct Space {
    pub free: u64,
    pub filesystem: String,
}

#[cfg(target_os = "linux")]
pub fn space(path: &Path) -> io::Result<Space> {
    let v = rustix::fs::statvfs(path)?;
    let s = rustix::fs::statfs(path)?;
    let filesystem = match s.f_type as u64 {
        0x4d44 => "vfat",
        0x2011_bab0 => "exfat",
        0x5346_544e => "ntfs",
        0xef53 => "ext4",
        0x9123_683e => "btrfs",
        0x5846_5342 => "xfs",
        0x0102_1994 => "tmpfs",
        0x6573_5546 => "fuse",
        _ => "other",
    };
    Ok(Space {
        free: v.f_bavail * v.f_frsize,
        filesystem: filesystem.into(),
    })
}

#[cfg(target_os = "macos")]
pub fn space(path: &Path) -> io::Result<Space> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut s) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let name = unsafe { std::ffi::CStr::from_ptr(s.f_fstypename.as_ptr()) };
    Ok(Space {
        free: s.f_bavail * s.f_bsize as u64,
        filesystem: match name.to_string_lossy().as_ref() {
            "msdos" => "vfat".into(),
            other => other.to_string(),
        },
    })
}

#[cfg(windows)]
pub fn space(path: &Path) -> io::Result<Space> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetVolumeInformationW, GetVolumePathNameW,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut volume = [0u16; 512];
    let mut free = 0u64;
    let mut name = [0u16; 64];
    unsafe {
        if GetVolumePathNameW(wide.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) == 0 {
            return Err(io::Error::last_os_error());
        }
        if GetDiskFreeSpaceExW(
            volume.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        GetVolumeInformationW(
            volume.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        );
    }
    let len = name.iter().position(|c| *c == 0).unwrap_or(0);
    let fs = String::from_utf16_lossy(&name[..len]).to_ascii_lowercase();
    Ok(Space {
        free,
        filesystem: if fs == "fat32" || fs == "fat" { "vfat".into() } else { fs },
    })
}

/// Refuse a destination that cannot hold `bytes` with a margin, or a file of
/// `largest` bytes.
pub fn check_space(dest: &Path, bytes: u64, largest: u64) -> Result<Value> {
    let s = space(dest).with_context(|| format!("inspect {}", dest.display()))?;
    let estimate = json!({"bytes": bytes, "free_bytes": s.free, "max_file_bytes": largest, "filesystem": s.filesystem});
    let need = bytes + (bytes / 20).max(64 << 20);
    if s.free < need {
        return Err(refuse_with(
            "no_space",
            format!("{} has {} bytes free, the backup needs about {need}", dest.display(), s.free),
            json!({ "estimate": estimate }),
        ));
    }
    if s.filesystem == "vfat" && largest >= 4 << 30 {
        return Err(refuse_with(
            "no_space",
            format!("{} is FAT32, which cannot hold a file of {largest} bytes", dest.display()),
            json!({ "estimate": estimate }),
        ));
    }
    Ok(estimate)
}

fn stamp(time: u64) -> String {
    let days = (time / 86400) as i64;
    let secs = time % 86400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

pub fn new_backup_dir(dest: &Path, prefix: &str, host: &str, time: u64, caller: &Caller) -> Result<PathBuf> {
    let host = portable_name::fix(host);
    let base = format!("{prefix}-{host}-{}", stamp(time));
    for n in 1..100 {
        let name = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        let dir = dest.join(name);
        match fs::create_dir(&dir) {
            Ok(()) => {
                caller.private(&dir, true)?;
                return Ok(dir);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("create {}", dir.display())),
        }
    }
    bail!("too many backups named {base} in {}", dest.display())
}

/// Copy `entries` into `backup/payload`, writing the index. Returns the index digest.
pub fn copy(backup: &Path, entries: &[Planned], ui: &Ui, caller: &Caller, total: (u64, u64)) -> Result<String> {
    ui.phase("copy");
    let payload = backup.join(PAYLOAD);
    for dir in [payload.clone(), backup.join("index"), backup.join("verify")] {
        fs::create_dir_all(&dir)?;
        caller.private(&dir, true)?;
    }
    let users = Users::default();
    let index_path = backup.join(INDEX);
    let mut index = BufWriter::new(
        File::options()
            .write(true)
            .create_new(true)
            .open(&index_path)?,
    );
    let mut written: HashMap<String, String> = HashMap::new();
    let (mut files, mut bytes) = (0u64, 0u64);
    let mut last = std::time::Instant::now();
    let mut area = String::new();
    for e in entries {
        ui.check()?;
        let top = e.rel.split('/').next().unwrap_or_default().to_string();
        if top != area {
            area = top;
            ui.progress("copy", &format!("{area}/"), (files, bytes), total);
        }
        let to = e.rel.split('/').fold(payload.clone(), |p, c| p.join(c));
        let mut entry = IndexEntry {
            path: e.rel.clone(),
            kind: e.kind,
            size: None,
            sha256: None,
            mode: e.mode,
            owner: e.uid.and_then(|u| users.name(u)),
            mtime_ns: e.mtime_ns,
            target: e.target.clone(),
        };
        let folded = portable_name::fold(&e.rel);
        if e.kind != Kind::Link {
            if let Some(other) = written.get(&folded) {
                return Err(refuse_with(
                    "unportable_names",
                    format!("{} and {other} are the same name on the destination file system", e.rel),
                    json!({"unportable": [{"path": e.rel, "rules": ["R7"], "reason": portable_name::Rule::R7.describe(), "conflict": other}]}),
                ));
            }
            written.insert(folded, e.rel.clone());
        }
        // Parents outside the scope (`bin` of `bin/applist.json`) have no entry.
        if let Some((parent, _)) = e.rel.rsplit_once('/') {
            let mut dir = payload.clone();
            for c in parent.split('/') {
                dir.push(c);
                if !dir.exists() {
                    fs::create_dir(&dir)?;
                    caller.private(&dir, true)?;
                }
            }
        }
        match e.kind {
            Kind::Dir => {
                fs::create_dir(&to).with_context(|| format!("create {}", to.display()))?;
                caller.private(&to, true)?;
            }
            Kind::File => {
                let (size, digest) = copy_file(&e.path, &to)
                    .with_context(|| format!("copy {} to {}", e.path.display(), to.display()))?;
                caller.private(&to, false)?;
                if let Some(ns) = e.mtime_ns {
                    File::options()
                        .write(true)
                        .open(&to)?
                        .set_modified(system_time(ns))?;
                }
                entry.size = Some(size);
                entry.sha256 = Some(digest);
                files += 1;
                bytes += size;
            }
            Kind::Link => {}
        }
        serde_json::to_writer(&mut index, &entry)?;
        index.write_all(b"\n")?;
        if last.elapsed().as_millis() > 500 {
            last = std::time::Instant::now();
            ui.progress("copy", &format!("{area}/"), (files, bytes), total);
        }
    }
    ui.progress("copy", &format!("{area}/"), (files, bytes), total);
    let file = index.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()?;
    drop(file);
    caller.private(&index_path, false)?;
    Ok(sha256_file(&index_path)?.1)
}

fn copy_file(from: &Path, to: &Path) -> io::Result<(u64, String)> {
    let mut input = File::open(from)?;
    let mut output = File::options().write(true).create_new(true).open(to)?;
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
    Ok((size, format!("{:x}", hash.finalize())))
}

#[derive(Default)]
struct Users(std::cell::RefCell<HashMap<u32, Option<String>>>);

impl Users {
    fn name(&self, uid: u32) -> Option<String> {
        self.0
            .borrow_mut()
            .entry(uid)
            .or_insert_with(|| buckyos_api::node_control::lookup_os_user_by_uid(uid).map(|u| u.name))
            .clone()
    }
}

/// Re-read every copied file against the index.
pub fn read_back(backup: &Path, ui: &Ui, total: (u64, u64)) -> Result<()> {
    let (mut files, mut bytes) = (0u64, 0u64);
    for e in read_index(backup)? {
        ui.check()?;
        if e.kind != Kind::File {
            continue;
        }
        let path = e.path.split('/').fold(backup.join(PAYLOAD), |p, c| p.join(c));
        let (size, digest) = sha256_file(&path).with_context(|| format!("read back {}", e.path))?;
        ensure!(
            Some(size) == e.size && Some(&digest) == e.sha256.as_ref(),
            "the copy of {} does not match the source",
            e.path
        );
        files += 1;
        bytes += size;
        if files % 500 == 0 {
            ui.progress("readback", "", (files, bytes), total);
        }
    }
    Ok(())
}

/// Same entries, same sizes and modification times as when they were copied.
pub fn unchanged(layout: &Layout, level: Level, copied: &[Planned]) -> Result<()> {
    let again = scan(layout, level, false)?;
    let key = |p: &Planned| (p.kind, p.size, p.mtime_ns, p.target.clone());
    let before: BTreeMap<&str, _> = copied.iter().map(|p| (p.rel.as_str(), key(p))).collect();
    let after: BTreeMap<&str, _> = again.entries.iter().map(|p| (p.rel.as_str(), key(p))).collect();
    if before != after {
        let changed: Vec<_> = before
            .keys()
            .chain(after.keys())
            .filter(|k| before.get(*k) != after.get(*k))
            .take(20)
            .map(|k| k.to_string())
            .collect();
        return Err(refuse_with(
            "source_changed",
            format!("data changed while it was exported: {}", changed.join(", ")),
            json!({ "changed": changed }),
        ));
    }
    Ok(())
}

pub fn write_checklist(backup: &Path, items: &[ChecklistItem], caller: &Caller) -> Result<Value> {
    let path = backup.join(CHECKLIST);
    write_atomic(&path, &serde_json::to_vec_pretty(&json!({ "items": items }))?)?;
    caller.private(&path, false)?;
    let mut counts = BTreeMap::new();
    for c in ["share", "public", "ndn", "homestation", "aiws"] {
        counts.insert(c.to_string(), 0u64);
    }
    for item in items {
        let name = serde_json::to_value(item.category)?;
        *counts.entry(name.as_str().unwrap_or_default().to_string()).or_default() += 1;
    }
    Ok(serde_json::to_value(counts)?)
}

pub fn summarize(entries: &[Planned]) -> Vec<Area> {
    let mut areas: BTreeMap<String, Area> = BTreeMap::new();
    for e in entries.iter().filter(|e| e.kind == Kind::File) {
        let top = e.rel.split('/').next().unwrap_or_default();
        let a = areas.entry(top.to_string()).or_insert_with(|| Area {
            path: format!("{top}/"),
            ..Default::default()
        });
        a.files += 1;
        a.bytes += e.size;
    }
    areas.into_values().collect()
}

pub fn identity_of(layout: &Layout) -> Result<(Owner, Zone, Device, Value)> {
    let path = layout.root.join(NODE_IDENTITY);
    if !path.exists() {
        return Err(refuse("not_activated", "this node is not activated; there is nothing to export"));
    }
    let id = read_json(&path)?;
    let (owner, mut zone, device) = identity_summary(&id)?;
    let network = network(&layout.root);
    zone.hostname = zone_host(&zone.did, &network);
    Ok((owner, zone, device, network))
}

/// One OOD: `oods` of the Zone document has a single entry.
pub fn check_topology(root: &Path) -> Result<()> {
    let Ok(jwt) = fs::read_to_string(root.join("etc/zone_document.jwt")) else {
        return Ok(());
    };
    let claims = name_lib::decode_jwt_claim_without_verify(jwt.trim())
        .map_err(|e| anyhow::anyhow!("read etc/zone_document.jwt: {e}"))?;
    let oods = claims["oods"].as_array().map(Vec::len).unwrap_or(1);
    if oods != 1 {
        return Err(refuse(
            "unsupported_topology",
            format!("the Zone has {oods} OODs; only a single-OOD Desktop node can be exported"),
        ));
    }
    Ok(())
}

pub fn lock(layout: &Layout) -> Result<crate::transaction::Store> {
    crate::transaction::Store::open(&layout.root, &layout.security).map_err(|e| {
        if format!("{e:#}").contains("lock") {
            refuse("busy", "another node_updater is working on this installation")
        } else {
            e
        }
    })
}

pub fn refuse_pending(root: &Path) -> Result<()> {
    if let Some(p) = status::pending(root) {
        return Err(refuse(
            "busy",
            format!("an unfinished {p} must be completed first"),
        ));
    }
    Ok(())
}

pub fn validate(layout: &Layout, store: &crate::transaction::Store, report: &mut crate::Report) -> Result<()> {
    let work = store.work()?;
    let prepared = crate::readers::prepare(&layout.root, &layout.security, work.path(), &|_| Ok(false))
        .map_err(|e| {
            report.module = e.module.clone();
            report.area = e.area.clone();
            refuse(
                if e.unsupported { "unsupported_schema" } else { "migration_failed" },
                e.reason,
            )
        })?;
    report.source_build = prepared.source_build;
    Ok(())
}

pub fn run(layout: &Layout, args: &Args, report: &mut crate::Report, ui: &Ui) -> Result<()> {
    let root = &layout.root;
    ensure!(root.is_dir(), "{} is not a BuckyOS installation", root.display());
    report.extra.insert("node".into(), status::node(layout));
    let (owner, zone, device, network) = identity_of(layout)?;
    check_topology(root)?;
    let dest = crate::absolute_root(&args.dest)?;
    ensure!(dest.is_dir(), "{} is not a directory", dest.display());
    ensure!(
        !dest.starts_with(root) && !dest.starts_with(&layout.security),
        "the backup cannot be written inside the installation"
    );
    ui.phase("lock");
    let store = lock(layout)?;
    refuse_pending(root)?;
    if args.dry_run {
        ui.phase("scan");
        let found = scan(layout, args.level, true)?;
        report.extra.insert("unportable".into(), found.unportable.clone().into());
        report.extra.insert("warnings".into(), found.warnings.clone().into());
        let mut estimate = check_space(&dest, found.bytes, found.largest).map_err(|e| {
            if let Some(r) = e.downcast_ref::<Refusal>() {
                report.extra.extend(r.extra.clone());
            }
            e
        })?;
        estimate["files"] = found.files.into();
        report.extra.insert("estimate".into(), estimate);
        if !found.unportable.is_empty() {
            return Err(refuse(
                "unportable_names",
                format!("{} names cannot be stored on every host system", found.unportable.len()),
            ));
        }
        return Ok(());
    }
    let was_running = !live::running(root).is_empty();
    if args.stop {
        ui.phase("stop");
        live::stop(root)?;
    } else {
        live::ensure_stopped(root)?;
    }
    let result = export_stopped(layout, args, report, ui, &store, &dest, (owner, zone, device, network));
    drop(store);
    let ended = ui.last_phase();
    let restart = args.stop && was_running && !args.leave_stopped;
    let mut restarted = false;
    if restart {
        ui.phase("start");
        match live::start(root) {
            Ok(()) => restarted = true,
            Err(e) => report
                .extra
                .entry("warnings")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .map(|w| w.push(format!("{e:#}").into()))
                .unwrap_or(()),
        }
    }
    report.extra.insert("restarted".into(), restarted.into());
    if result.is_err() {
        ui.keep_phase(ended);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn export_stopped(
    layout: &Layout,
    args: &Args,
    report: &mut crate::Report,
    ui: &Ui,
    store: &crate::transaction::Store,
    dest: &Path,
    (owner, zone, device, network): (Owner, Zone, Device, Value),
) -> Result<()> {
    let root = &layout.root;
    let validated = !args.no_validate;
    if validated && args.level == Level::Full {
        ui.phase("validate");
        validate(layout, store, report)?;
    }
    ui.check()?;
    ui.phase("scan");
    let found = scan(layout, args.level, validated)?;
    report.extra.insert("unportable".into(), found.unportable.clone().into());
    let mut warnings = found.warnings.clone();
    if validated && !found.unportable.is_empty() {
        return Err(refuse(
            "unportable_names",
            format!("{} names cannot be stored on every host system", found.unportable.len()),
        ));
    }
    let mut estimate = check_space(dest, found.bytes, found.largest)?;
    estimate["files"] = found.files.into();
    report.extra.insert("estimate".into(), estimate);
    let caller = Caller::detect();
    let created = now();
    let prefix = match args.level {
        Level::Full => "BuckyOS-Backup",
        Level::Identity => "BuckyOS-Identity",
    };
    let backup = new_backup_dir(dest, prefix, &zone.hostname, created, &caller)?;
    report.extra.insert("backup".into(), json!({"path": scope::native(&backup)}));
    let outcome = (|| -> Result<Manifest> {
        let total = (found.files, found.bytes);
        let index_sha256 = copy(&backup, &found.entries, ui, &caller, total)?;
        let mut checklist = Value::Null;
        if args.level == Level::Full {
            ui.phase("checklist");
            let items = super::verify::build_checklist(layout, &zone.hostname, created, &mut warnings)?;
            checklist = write_checklist(&backup, &items, &caller)?;
        }
        ui.phase("readback");
        read_back(&backup, ui, total)?;
        ui.phase("recheck");
        live::ensure_stopped(root).map_err(|_| {
            refuse("source_changed", "BuckyOS was started while the data was exported")
        })?;
        unchanged(layout, args.level, &found.entries)?;
        let host_account = read_json(&root.join("etc/host_account.json"))
            .ok()
            .and_then(|v| v["account"].as_str().map(str::to_string));
        Ok(Manifest {
            schema: SCHEMA.into(),
            backup_id: uuid::Uuid::new_v4().to_string(),
            level: args.level,
            state: "complete".into(),
            created_at: created,
            finished_at: now(),
            owner,
            zone,
            device,
            exported_by: args.exported_by.clone(),
            source: Source {
                build: report.source_build.clone(),
                updater_build: buckyos_api::completed_install::target_build().into(),
                schemas: reader_schemas(),
                platform: platform(),
                edition: installed_edition(root).unwrap_or_else(|| "full".into()),
                root: scope::native(root),
                network,
                service_user: service_user(),
                host_account,
            },
            validated: validated && args.level == Level::Full,
            content: Content {
                files: found.files,
                bytes: found.bytes,
                index_sha256,
                areas: summarize(&found.entries),
            },
            warnings: warnings.clone(),
            checklist,
            relocated: found.relocated.clone(),
        })
    })();
    let manifest = match outcome {
        Ok(m) => m,
        Err(e) => {
            // Without backup.json the directory is not a backup. Remove what we wrote.
            let _ = fs::remove_dir_all(&backup);
            report.extra.remove("backup");
            if e.downcast_ref::<Refusal>().is_some() {
                return Err(e);
            }
            // A service that started meanwhile holds its files open or changes them.
            if !live::running(root).is_empty() {
                return Err(refuse("source_changed", format!("BuckyOS was started while the data was exported: {e:#}")));
            }
            return Err(refuse("io_failed", format!("{e:#}")));
        }
    };
    ui.phase("finalize");
    let path = backup.join(MANIFEST);
    write_atomic(&path, &serde_json::to_vec_pretty(&manifest)?)?;
    caller.private(&path, false)?;
    sync_dir(dest);
    ui.phase("selfcheck");
    super::inspect::check_backup(&backup, false)
        .with_context(|| format!("the new backup at {} cannot be read back", backup.display()))?;
    report.extra.insert(
        "backup".into(),
        json!({"path": scope::native(&backup), "backup_id": manifest.backup_id,
               "files": manifest.content.files, "bytes": manifest.content.bytes, "level": manifest.level}),
    );
    report.extra.insert("warnings".into(), warnings.into());
    Ok(())
}
