//! ZIP downloads for browsers, which cannot write folders: one temporary ZIP of what the user
//! selected in Files (`zip_start` / `zip_status` / `zip_cancel`, `GET /nfs/v1/zip/{id}/{name}`).
//!
//! The ZIP is built completely before it is served, so a failure never leaves a broken download.
//! What the user sees in Files but the ZIP cannot hold is reported item by item, never dropped.

use crate::acl::{Actor, Level, HOST_ROOT};
use crate::archive::cache::create_private_sync;
use crate::bucket::projection::ProjAt;
use crate::config::ZipConfig;
use crate::error::*;
use crate::fsutil::{disk_free, node_meta, rel_split, unix_now, NodeMeta};
use crate::namespace::{Node, Rows};
use crate::state::SharedState;
use crate::types::{Locator, WantMask, WireRef};
use axum::extract::{Path as AxPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use buckyos_api::portable_name;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use zip::write::{ExtendedFileOptions, FileOptions};
use zip::{CompressionMethod, ZipWriter};

/// Left free on the disk whatever is packed.
const DISK_RESERVE: u64 = 512 * 1024 * 1024;
/// How long a selection that is already over the limit is still counted, to tell its real size.
const COUNT_ON: Duration = Duration::from_secs(10);
/// How often a file that changes while it is read is read again.
const REREADS: u32 = 4;
const IN_ADDRESS: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'.').remove(b'-').remove(b'_');
const EXTENDED_TIMESTAMP: u16 = 0x5455;
const STORED: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "jxl", "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv",
    "mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "wma", "zip", "7z", "rar", "gz", "tgz", "bz2", "tbz2", "xz", "txz",
    "zst", "tzst", "lz4", "br", "cab", "dmg", "deb", "rpm", "apk", "ipa", "jar", "docx", "xlsx", "pptx", "odt", "ods",
    "odp", "epub", "woff", "woff2", "pikg",
];

#[derive(Debug, Clone, Serialize)]
struct Omission {
    path: String,
    reason: &'static str,
}

enum Phase {
    Queued,
    Counting,
    Packing,
    Ready { size: u64, expires_at: i64 },
    Failed { error: NfsError, at: Instant },
}

pub struct ZipTask {
    id: String,
    owner: Actor,
    name: String,
    file: PathBuf,
    phase: Mutex<Phase>,
    omitted: Mutex<Vec<Omission>>,
    items: AtomicU64,
    bytes: AtomicU64,
    packed_items: AtomicU64,
    packed_bytes: AtomicU64,
    /// Share of `max_stored_bytes` this task may fill or has filled.
    reserved: AtomicU64,
    cancelled: AtomicBool,
}

impl ZipTask {
    fn enter(&self, phase: Phase) {
        *self.phase.lock().unwrap() = phase;
    }

    fn check_cancelled(&self) -> NfsResult<()> {
        match self.cancelled.load(Ordering::Relaxed) {
            true => Err(cancelled()),
            false => Ok(()),
        }
    }

    fn json(&self) -> Value {
        let phase = self.phase.lock().unwrap();
        let count = |n: &AtomicU64| n.load(Ordering::Relaxed);
        let omitted = self.omitted.lock().unwrap();
        let mut out = json!({
            "id": self.id,
            "name": self.name,
            "items": count(&self.items),
            "bytes": count(&self.bytes),
            "packed_items": count(&self.packed_items),
            "packed_bytes": count(&self.packed_bytes),
            "omitted_count": omitted.len(),
        });
        out["state"] = json!(match &*phase {
            Phase::Queued => "queued",
            Phase::Counting => "counting",
            Phase::Packing => "packing",
            Phase::Ready { size, expires_at } => {
                out["size"] = json!(size);
                out["expires_at"] = json!(expires_at);
                // Some clients (Android's WebView among them) take the name from the address.
                out["url"] = json!(format!("/nfs/v1/zip/{}/{}", self.id, percent_encoding::utf8_percent_encode(&self.name, IN_ADDRESS)));
                out["omitted"] = json!(*omitted);
                "ready"
            }
            Phase::Failed { error, .. } => {
                out["error"] = error.to_json();
                out["omitted"] = json!(*omitted);
                "failed"
            }
        });
        out
    }
}

fn cancelled() -> NfsError {
    NfsError::new(ErrorCode::NotFound, "the ZIP download was cancelled")
}

fn no_task() -> NfsError {
    not_found("no such ZIP download")
}

pub struct ZipMgr {
    config: ZipConfig,
    dir: PathBuf,
    tasks: Mutex<HashMap<String, Arc<ZipTask>>>,
    workers: Arc<tokio::sync::Semaphore>,
    /// Files that could not be deleted yet (Windows keeps one that is being sent).
    leftovers: Mutex<Vec<PathBuf>>,
}

impl ZipMgr {
    pub fn new(dir: PathBuf, config: ZipConfig) -> NfsResult<ZipMgr> {
        match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => log::warn!("clear {}: {}", dir.display(), e),
            _ => {}
        }
        std::fs::create_dir_all(&dir)?;
        Ok(ZipMgr {
            workers: Arc::new(tokio::sync::Semaphore::new(config.workers.max(1))),
            config,
            dir,
            tasks: Default::default(),
            leftovers: Default::default(),
        })
    }

    pub fn describe(&self) -> Value {
        json!({"max_bytes": self.config.max_bytes, "max_items": self.config.max_items})
    }

    fn find(&self, actor: &Actor, id: &str) -> NfsResult<Arc<ZipTask>> {
        let tasks = self.tasks.lock().unwrap();
        tasks.get(id).filter(|t| same_user(&t.owner, actor)).cloned().ok_or_else(no_task)
    }

    fn remove(&self, id: &str) {
        let Some(task) = self.tasks.lock().unwrap().remove(id) else { return };
        task.cancelled.store(true, Ordering::Relaxed);
        if matches!(*task.phase.lock().unwrap(), Phase::Ready { .. }) {
            self.discard(&task.file);
        }
    }

    fn discard(&self, file: &Path) {
        if let Err(e) = std::fs::remove_file(file) {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("delete {}: {}", file.display(), e);
                self.leftovers.lock().unwrap().push(file.to_path_buf());
            }
        }
    }

    fn reserve(&self, task: &ZipTask, bytes: u64) -> NfsResult<()> {
        let tasks = self.tasks.lock().unwrap();
        let others: u64 = tasks.values().filter(|t| t.id != task.id).map(|t| t.reserved.load(Ordering::Relaxed)).sum();
        if others.saturating_add(bytes) > self.config.max_stored_bytes {
            return Err(NfsError::new(ErrorCode::QuotaExceeded, "other ZIP downloads take up the space for now; try again later")
                .with("reason", json!("zip_busy")));
        }
        if let Some(free) = disk_free(&self.dir) {
            if free < bytes.saturating_add(DISK_RESERVE) {
                return Err(NfsError::new(ErrorCode::QuotaExceeded, "the server has too little free disk space for this ZIP")
                    .with("reason", json!("zip_disk_full"))
                    .with("free_bytes", json!(free))
                    .with("bytes", json!(bytes)));
            }
        }
        task.reserved.store(bytes, Ordering::Relaxed);
        Ok(())
    }

    fn finish(&self, task: &ZipTask, done: NfsResult<u64>) {
        let tasks = self.tasks.lock().unwrap();
        let phase = match done {
            Ok(size) if tasks.contains_key(&task.id) => {
                task.reserved.store(size, Ordering::Relaxed);
                Phase::Ready { size, expires_at: unix_now() + self.config.keep_secs as i64 }
            }
            other => {
                task.reserved.store(0, Ordering::Relaxed);
                self.discard(&task.file);
                Phase::Failed { error: other.err().unwrap_or_else(cancelled), at: Instant::now() }
            }
        };
        task.enter(phase);
    }

    pub fn sweep(&self) {
        let keep = Duration::from_secs(self.config.keep_secs);
        let over: Vec<String> = {
            let tasks = self.tasks.lock().unwrap();
            let over = |t: &ZipTask| match &*t.phase.lock().unwrap() {
                Phase::Ready { expires_at, .. } => *expires_at <= unix_now(),
                Phase::Failed { at, .. } => at.elapsed() >= keep,
                _ => false,
            };
            tasks.values().filter(|t| over(t)).map(|t| t.id.clone()).collect()
        };
        over.iter().for_each(|id| self.remove(id));
        let leftovers = std::mem::take(&mut *self.leftovers.lock().unwrap());
        leftovers.iter().for_each(|file| self.discard(file));
    }
}

fn same_user(a: &Actor, b: &Actor) -> bool {
    match (a.user_id(), b.user_id()) {
        (Some(a), Some(b)) => a == b,
        (None, None) => a == b,
        _ => false,
    }
}

pub async fn sweeper_loop(state: SharedState) {
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        state.zips.sweep();
    }
}

#[derive(Debug, Deserialize)]
struct StartItem {
    at: Locator,
    /// The entry's name where it was selected; a reference may be called other than its target.
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StartArgs {
    items: Vec<StartItem>,
    name: String,
    /// The user's UTC offset: a ZIP also keeps times as wall clock time, which some tools only read.
    #[serde(default)]
    utc_offset_minutes: i64,
}

pub async fn dispatch(state: &SharedState, actor: &Actor, method: &str, args: &Value) -> NfsResult<Value> {
    if !matches!(actor, Actor::Admin(_) | Actor::User(_)) {
        return Err(crate::access::denied("read", actor));
    }
    let task = || args["id"].as_str().ok_or_else(|| invalid(format!("{method} requires id"))).and_then(|id| state.zips.find(actor, id));
    match method {
        "zip_start" => start(state, actor, serde_json::from_value(args.clone()).map_err(|e| invalid(format!("bad zip_start args: {e}")))?).await,
        "zip_status" => Ok(task()?.json()),
        "zip_cancel" => {
            state.zips.remove(&task()?.id);
            Ok(json!({}))
        }
        other => Err(NfsError::new(ErrorCode::Unsupported, format!("unknown method '{other}'"))),
    }
}

async fn start(state: &SharedState, actor: &Actor, args: StartArgs) -> NfsResult<Value> {
    if args.items.is_empty() {
        return Err(invalid("zip_start requires items"));
    }
    for name in args.items.iter().filter_map(|i| i.name.as_deref()) {
        crate::fsutil::validate_name(name)?;
    }
    if let Some(user) = actor.user_id() {
        crate::bucket::spec::sync_projection_names(state, user).await;
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let stem = portable_name::fix(&args.name);
    let task = Arc::new(ZipTask {
        name: portable_name::fix(&format!("{stem}.zip")),
        file: state.zips.dir.join(&id),
        id: id.clone(),
        owner: actor.clone(),
        phase: Mutex::new(Phase::Queued),
        omitted: Default::default(),
        items: Default::default(),
        bytes: Default::default(),
        packed_items: Default::default(),
        packed_bytes: Default::default(),
        reserved: Default::default(),
        cancelled: Default::default(),
    });
    state.zips.tasks.lock().unwrap().insert(id, task.clone());
    let out = task.json();
    let state = state.clone();
    tokio::spawn(async move {
        let permit = state.zips.workers.clone().acquire_owned().await;
        let (st, tk) = (state.clone(), task.clone());
        let started = Instant::now();
        let done = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            tk.check_cancelled()?;
            tk.enter(Phase::Counting);
            let mut job = Job::new(&st, &tk, args.utc_offset_minutes);
            let counted = job.count(args.items);
            *tk.omitted.lock().unwrap() = std::mem::take(&mut job.omitted);
            counted?;
            tk.enter(Phase::Packing);
            let packed = job.pack();
            tk.omitted.lock().unwrap().append(&mut job.omitted);
            packed
        })
        .await
        .unwrap_or_else(|e| Err(internal(format!("zip task: {e}"))));
        match &done {
            Ok(size) => log::info!("zip {} for {}: {} items, {} bytes in {:?}", task.id, task.owner.label(), task.items.load(Ordering::Relaxed), size, started.elapsed()),
            Err(e) => log::info!("zip {} for {} ended: {}", task.id, task.owner.label(), e),
        }
        state.zips.finish(&task, done);
    });
    Ok(out)
}

enum Source {
    Dir,
    Native { root: String, rel: String },
    Projection { rel: String },
}

struct Entry {
    path: String,
    source: Source,
    size: u64,
    mtime: i64,
}

struct Job<'a> {
    state: &'a SharedState,
    task: &'a ZipTask,
    utc_offset_minutes: i64,
    entries: Vec<Entry>,
    omitted: Vec<Omission>,
    items: u64,
    bytes: u64,
    over_since: Option<Instant>,
}

/// Why an item is left out, or None when the error ends the whole task.
fn omission(e: &NfsError) -> Option<&'static str> {
    Some(match (e.details["reason"].as_str(), e.code) {
        (Some("broken_link"), _) => "broken_link",
        (Some("directory_link"), _) => "directory_link",
        (Some("special_file"), _) => "special",
        (_, ErrorCode::Unavailable) => "offline",
        (_, ErrorCode::PermissionDenied) => "denied",
        (_, ErrorCode::NotFound | ErrorCode::Stale | ErrorCode::NotAContainer) => "gone",
        _ => return None,
    })
}

/// `name`, or `name (2)` and so on when an earlier item took it.
fn numbered(name: &str, taken: &mut HashSet<String>) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 16 => name.split_at(i),
        _ => (name, ""),
    };
    let mut out = name.to_string();
    let mut n = 2;
    while !taken.insert(portable_name::fold(&out)) {
        out = format!("{stem} ({n}){ext}");
        n += 1;
    }
    out
}

impl<'a> Job<'a> {
    fn new(state: &'a SharedState, task: &'a ZipTask, utc_offset_minutes: i64) -> Self {
        Job { state, task, utc_offset_minutes, entries: Vec::new(), omitted: Vec::new(), items: 0, bytes: 0, over_since: None }
    }

    fn omit(&mut self, path: String, reason: &'static str) {
        self.omitted.push(Omission { path, reason });
    }

    fn count(&mut self, items: Vec<StartItem>) -> NfsResult<()> {
        let actor = &self.task.owner;
        let mut taken = HashSet::new();
        let mut open = Vec::new();
        for item in items {
            self.task.check_cancelled()?;
            let shown = |name: Option<String>| {
                name.or_else(|| item.at.path.as_ref().or(item.at.uri.as_ref()).and_then(|p| rel_split(p)).map(|(_, n)| n)).unwrap_or_else(|| "?".into())
            };
            let node = match self.state.resolve_for(actor, &item.at, Level::Traverse, "read") {
                Ok(node) => node,
                Err(e) => match omission(&e) {
                    Some(reason) => {
                        self.omit(shown(item.name), reason);
                        continue;
                    }
                    None => return Err(e),
                },
            };
            match &node {
                Node::Native { root, .. } if root == HOST_ROOT => return Err(crate::access::host_unsupported("A ZIP download")),
                Node::Native { .. } | Node::Projection(_) => {}
                Node::Archive(_) => {
                    return Err(NfsError::new(ErrorCode::Unsupported, "items inside an archive cannot be packed; download the archive").with("reason", json!("archive")))
                }
                _ => return Err(NfsError::new(ErrorCode::Unsupported, format!("a {} cannot be downloaded", node.kind()))),
            }
            let name = numbered(&item.name.unwrap_or_else(|| node.display_name()), &mut taken);
            self.add(node, name, false, &mut open)?;
        }
        let want = WantMask::from_opt(&Some(vec!["base".into()]));
        while let Some((node, dir)) = open.pop() {
            let Rows { rows, omitted, .. } = match self.state.container_rows(actor, &node, &want) {
                Ok(rows) => rows,
                Err(e) => {
                    self.omit(dir, omission(&e).unwrap_or("unreadable"));
                    continue;
                }
            };
            for o in omitted {
                self.omit(format!("{dir}/{}", o.name), o.reason);
            }
            for row in rows {
                self.task.check_cancelled()?;
                if self.over_since.is_some_and(|since| since.elapsed() > COUNT_ON) {
                    return Err(self.too_large(true));
                }
                let path = format!("{dir}/{}", row.name);
                let target = &row.json["target"];
                match target["target_state"].as_str() {
                    None => {}
                    Some("denied") => {
                        self.omit(path, "denied");
                        continue;
                    }
                    Some("offline") => {
                        self.omit(path, "offline");
                        continue;
                    }
                    Some(_) => {
                        self.omit(path, "gone");
                        continue;
                    }
                }
                let resolved = serde_json::from_value::<WireRef>(target["ref"].clone())
                    .map_err(NfsError::from)
                    .and_then(|r| self.state.resolve_ref_for(actor, &r, Level::Traverse, "read"));
                match resolved {
                    Ok(child) => self.add(child, path, row.json["binding"] == "reference", &mut open)?,
                    Err(e) => self.omit(path, omission(&e).unwrap_or("unsupported")),
                }
            }
        }
        if self.over_since.is_some() {
            return Err(self.too_large(false));
        }
        if self.entries.is_empty() {
            return Err(nothing());
        }
        Ok(())
    }

    fn add(&mut self, node: Node, path: String, reference: bool, open: &mut Vec<(Node, String)>) -> NfsResult<()> {
        let (source, size, mtime) = match &node {
            Node::Native { .. } | Node::Projection(_) if reference && node.is_container() => {
                self.omit(path, "directory_link");
                return Ok(());
            }
            Node::Native { meta, .. } if meta.kind == "dir" => (Source::Dir, 0, meta.mtime),
            Node::Native { root, rel, meta, .. } => match self.look(root, rel, meta) {
                Ok(meta) => (Source::Native { root: root.clone(), rel: rel.clone() }, meta.size, meta.mtime),
                Err(e) => {
                    self.omit(path, omission(&e).unwrap_or("unreadable"));
                    return Ok(());
                }
            },
            Node::Projection(p) => match &p.at {
                ProjAt::File { binding, .. } => (Source::Projection { rel: p.rel.clone() }, binding.size, binding.created_at / 1000),
                _ => (Source::Dir, 0, 0),
            },
            _ => {
                self.omit(path, "unsupported");
                return Ok(());
            }
        };
        self.items += 1;
        self.bytes = self.bytes.saturating_add(size);
        self.task.items.store(self.items, Ordering::Relaxed);
        self.task.bytes.store(self.bytes, Ordering::Relaxed);
        let limits = &self.state.zips.config;
        if self.over_since.is_none() && (self.items > limits.max_items || self.bytes > limits.max_bytes || self.omitted.len() as u64 > limits.max_items) {
            self.over_since = Some(Instant::now());
            self.entries = Vec::new();
        }
        if matches!(source, Source::Dir) {
            open.push((node, path.clone()));
        }
        if self.over_since.is_none() {
            self.entries.push(Entry { path, source, size, mtime });
        }
        Ok(())
    }

    /// What reading the file will find, a symlink followed; mounts that went away say so.
    fn look(&self, root: &str, rel: &str, meta: &NodeMeta) -> NfsResult<NodeMeta> {
        if meta.special {
            return Err(NfsError::new(ErrorCode::PermissionDenied, "not a regular file").with("reason", json!("special_file")));
        }
        if meta.kind != "symlink" {
            return Ok(meta.clone());
        }
        if let Some(e) = self.state.mount_offline(root, rel) {
            return Err(e);
        }
        let cfg = self.state.config.root(root).ok_or_else(|| stale("root gone"))?;
        self.state.follow_symlink(&self.task.owner, &crate::fsutil::join_root(&cfg.path, rel))
    }

    fn too_large(&self, partial: bool) -> NfsError {
        let limits = &self.state.zips.config;
        NfsError::new(ErrorCode::QuotaExceeded, "the selection is too large for one ZIP")
            .with("reason", json!("zip_too_large"))
            .with("items", json!(self.items))
            .with("bytes", json!(self.bytes))
            .with("max_items", json!(limits.max_items))
            .with("max_bytes", json!(limits.max_bytes))
            .with("partial", json!(partial))
    }

    /// The most the packed ZIP takes: Deflate may grow data slightly, each entry has two headers.
    fn estimate(&self) -> u64 {
        let headers: u64 = self.entries.iter().map(|e| 256 + 2 * e.path.len() as u64).sum();
        self.bytes + self.bytes / 1000 + headers
    }

    fn pack(&mut self) -> NfsResult<u64> {
        self.state.zips.reserve(self.task, self.estimate())?;
        let file = create_private_sync(&self.task.file)?;
        let tail = file.try_clone()?;
        let mut zip = ZipWriter::new(std::io::BufWriter::with_capacity(256 * 1024, file));
        for entry in std::mem::take(&mut self.entries) {
            self.task.check_cancelled()?;
            match entry.source {
                Source::Dir => zip.add_directory(entry.path, self.options(entry.mtime)?).map_err(zip_error)?,
                _ => {
                    if !self.pack_file(&mut zip, &tail, entry)? {
                        continue;
                    }
                }
            }
            self.task.packed_items.fetch_add(1, Ordering::Relaxed);
        }
        if self.task.packed_items.load(Ordering::Relaxed) == 0 {
            return Err(nothing());
        }
        let out = zip.finish().map_err(zip_error)?;
        out.into_inner().map_err(|e| NfsError::from(e.into_error()))?;
        Ok(tail.metadata()?.len())
    }

    fn options(&self, mtime: i64) -> NfsResult<FileOptions<'static, ExtendedFileOptions>> {
        let mtime = if mtime > 0 { mtime } else { unix_now() };
        let mut options = FileOptions::<ExtendedFileOptions>::default();
        if let Ok(secs) = i32::try_from(mtime) {
            let mut data = vec![1u8];
            data.extend(secs.to_le_bytes());
            options.add_extra_data(EXTENDED_TIMESTAMP, data.into(), false).map_err(zip_error)?;
        }
        Ok(match wall_clock(mtime + self.utc_offset_minutes.clamp(-1440, 1440) * 60) {
            Some(time) => options.last_modified_time(time),
            None => options,
        })
    }

    /// False when the file is left out.
    fn pack_file(&mut self, zip: &mut ZipWriter<std::io::BufWriter<std::fs::File>>, mut tail: &std::fs::File, entry: Entry) -> NfsResult<bool> {
        let before = self.task.packed_bytes.load(Ordering::Relaxed);
        let mut counted = entry.size;
        for attempt in 0..REREADS {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(200 << attempt));
            }
            let mut content = match self.open(&entry.source) {
                Ok(content) => content,
                Err(e) => match omission(&e) {
                    Some(reason) => {
                        self.bytes -= counted;
                        self.task.bytes.store(self.bytes, Ordering::Relaxed);
                        self.omit(entry.path, reason);
                        return Ok(false);
                    }
                    None => return Err(e),
                },
            };
            self.bytes = self.bytes - counted + content.size;
            self.task.bytes.store(self.bytes, Ordering::Relaxed);
            if self.bytes > self.state.zips.config.max_bytes {
                return Err(self.too_large(true));
            }
            if content.size > counted {
                self.state.zips.reserve(self.task, self.task.reserved.load(Ordering::Relaxed) + (content.size - counted))?;
            }
            counted = content.size;
            let ext = entry.path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            let method = if STORED.contains(&ext.as_str()) { CompressionMethod::Stored } else { CompressionMethod::Deflated };
            let options = self.options(content.mtime)?.compression_method(method).large_file(content.size >= u32::MAX as u64 / 2);
            zip.start_file(entry.path.as_str(), options).map_err(zip_error)?;
            if self.copy(zip, &mut content, before)? && content.unchanged()? {
                return Ok(true);
            }
            zip.abort_file().map_err(zip_error)?;
            zip_end(tail.stream_position().and_then(|end| tail.set_len(end)))?;
            self.task.packed_bytes.store(before, Ordering::Relaxed);
        }
        Err(NfsError::new(ErrorCode::Unavailable, format!("'{}' keeps changing while it is read", entry.path))
            .with("reason", json!("source_changing"))
            .with("path", json!(entry.path)))
    }

    /// False when the content is not as long as it was when it was opened.
    fn copy(&self, zip: &mut impl Write, content: &mut Content, before: u64) -> NfsResult<bool> {
        let mut buf = vec![0u8; 256 * 1024];
        let mut total = 0u64;
        loop {
            self.task.check_cancelled()?;
            let n = content.reader.read(&mut buf)?;
            total += n as u64;
            if n == 0 || total > content.size {
                return Ok(total == content.size);
            }
            zip.write_all(&buf[..n])?;
            self.task.packed_bytes.store(before + total, Ordering::Relaxed);
        }
    }

    fn open(&self, source: &Source) -> NfsResult<Content> {
        let actor = &self.task.owner;
        match source {
            Source::Dir => Err(invalid("a directory has no content")),
            Source::Native { root, rel } => {
                let node = self.state.resolve_native(root, rel)?;
                self.state.require(actor, &node, Level::Read, "read")?;
                let Node::Native { root, rel, meta, .. } = &node else { return Err(stale("the file is gone")) };
                if meta.kind == "dir" {
                    return Err(stale("the file became a directory"));
                }
                let (file, meta) = self.state.open_file(actor, root, rel, meta)?;
                Ok(Content { size: meta.size, mtime: meta.mtime, reader: Reader::File(file), version: Some(meta.version()) })
            }
            Source::Projection { rel } => {
                let node = self.state.projection_at(crate::acl::HOME_ROOT, rel)?.ok_or_else(|| stale("no longer projected"))?;
                let ProjAt::File { binding, .. } = &node.at else { return Err(stale("no longer a file")) };
                let (size, mtime) = (binding.size, binding.created_at / 1000);
                let obj_id = binding.obj_id.clone().ok_or_else(|| stale("the file has no content"))?;
                self.state.require(actor, &Node::Projection(Box::new(node)), Level::Read, "read")?;
                let handle = tokio::runtime::Handle::current();
                // An empty file object names no content.
                if size == 0 {
                    return Ok(Content { size, mtime, reader: Reader::Object(Box::new(tokio::io::empty()), handle), version: None });
                }
                let reader = handle.block_on(async {
                    let id = ndn_lib::ObjId::new(&obj_id).map_err(|e| internal(format!("bad object id: {e}")))?;
                    let ndm = self.state.share.store(&self.state.config).await?;
                    let content = crate::preview::content_of(ndm, &id).await.map_err(|e| not_found(e.message))?;
                    let (reader, _) = ndm.open_reader(&content, None).await.map_err(|e| not_found(format!("the content is not available: {e}")))?;
                    Ok::<_, NfsError>(reader)
                })?;
                Ok(Content { size, mtime, reader: Reader::Object(Box::new(reader), handle), version: None })
            }
        }
    }
}

struct Content {
    reader: Reader,
    size: u64,
    mtime: i64,
    /// None for an object, whose content never changes.
    version: Option<String>,
}

impl Content {
    fn unchanged(&self) -> NfsResult<bool> {
        match (&self.reader, &self.version) {
            (Reader::File(file), Some(version)) => Ok(node_meta(&file.metadata()?).version() == *version),
            _ => Ok(true),
        }
    }
}

enum Reader {
    File(std::fs::File),
    Object(Box<dyn tokio::io::AsyncRead + Send + Unpin>, tokio::runtime::Handle),
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Reader::File(file) => file.read(buf),
            Reader::Object(reader, handle) => handle.block_on(reader.read(buf)),
        }
    }
}

fn nothing() -> NfsError {
    NfsError::new(ErrorCode::NotFound, "nothing in the selection can be downloaded").with("reason", json!("zip_empty"))
}

fn zip_end(done: std::io::Result<()>) -> NfsResult<()> {
    done.map_err(NfsError::from)
}

fn zip_error(e: zip::result::ZipError) -> NfsError {
    match e {
        zip::result::ZipError::Io(e) => NfsError::from(e),
        e => internal(format!("zip: {e}")),
    }
}

/// The date and time of day `secs` after 1970, in the range a ZIP can hold.
fn wall_clock(secs: i64) -> Option<zip::DateTime> {
    let (days, time) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    zip::DateTime::from_date_and_time(u16::try_from(year).ok()?, month as u8, day as u8, (time / 3600) as u8, (time / 60 % 60) as u8, (time % 60) as u8).ok()
}

pub async fn handler(
    State(state): State<SharedState>,
    AxPath((id, _name)): AxPath<(String, String)>,
    Query(mut q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    match open_ready(&state, &id, &headers).await {
        Ok((name, file, size)) => {
            let etag = format!("\"zip-{id}\"");
            let range = match crate::server::parse_range(headers.get(header::RANGE).and_then(|v| v.to_str().ok()), size) {
                Ok(range) => range,
                Err(()) => return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))]).into_response(),
            };
            q.insert("download".into(), String::new());
            let mut response = crate::server::serve_file(file, 0, size, range, &etag, &name, &q, false).await;
            // Made here, not what somebody uploaded; the type decides the extension some clients give it.
            response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
            response
        }
        Err(e) => crate::server::envelope_error(&state, e),
    }
}

async fn open_ready(state: &SharedState, id: &str, headers: &HeaderMap) -> NfsResult<(String, tokio::fs::File, u64)> {
    let actor = crate::auth::authenticate(state, &crate::auth::Credentials::from_headers(headers)).await?;
    let actor = crate::auth::require_file_actor(state, actor, None, "read").await?;
    let task = state.zips.find(&actor, id)?;
    let size = match &*task.phase.lock().unwrap() {
        Phase::Ready { size, expires_at } if *expires_at > unix_now() => *size,
        _ => return Err(no_task()),
    };
    Ok((task.name.clone(), tokio::fs::File::open(&task.file).await?, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_clock_dates() {
        let of = |secs| wall_clock(secs).map(|t| (t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second()));
        assert_eq!(of(951_827_696), Some((2000, 2, 29, 12, 34, 56)));
        assert_eq!(of(1_798_761_600), Some((2027, 1, 1, 0, 0, 0)));
        assert_eq!(of(0), None);
    }

    #[test]
    fn repeated_names_are_numbered() {
        let mut taken = HashSet::new();
        let names: Vec<String> = ["a.txt", "A.txt", "a.txt", "docs", "docs", ".env", ".env"].iter().map(|n| numbered(n, &mut taken)).collect();
        assert_eq!(names, ["a.txt", "A (2).txt", "a (3).txt", "docs", "docs (2)", ".env", ".env (2)"]);
    }
}
