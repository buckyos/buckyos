//! Local-filesystem passthrough helpers: safe relative paths, native ids,
//! metadata snapshots and content-type guessing.

use crate::error::{invalid, NfsError, NfsResult};
use buckyos_api::portable_name::{self, Rule};
use serde_json::json;
use std::collections::HashSet;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const MAX_NAME_BYTES: usize = 255;
pub const MAX_DEPTH: usize = 128;

/// Validates a single path segment (an entry name). This is the loose check for
/// names that may already exist; a new name in the Zone also has to pass
/// `check_new_name` or be given by `batch_name` / `NameSet` (design/path_usage.md
/// "文件名规则").
pub fn validate_name(name: &str) -> NfsResult<()> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(invalid(format!("invalid name '{}'", name)));
    }
    if is_staging_name(name) {
        return Err(invalid("reserved staging name"));
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(invalid("name too long"));
    }
    if name.bytes().any(|b| b == b'/' || b == 0) || name.contains('\\') {
        return Err(invalid(format!("name '{}' contains forbidden characters", name)));
    }
    Ok(())
}

pub fn is_staging_name(name: &str) -> bool {
    name.starts_with(".nfs_import_") || name.starts_with(".nfs_tmp_")
}

/// The names in `dir`, for R7. macOS and Windows keep a name that differs from an
/// existing one only by case or Unicode form out on their own; elsewhere the
/// directory is read.
pub fn r7_siblings(dir: &Path) -> NfsResult<Vec<String>> {
    if cfg!(any(target_os = "macos", windows)) {
        return Ok(Vec::new());
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    Ok(entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect())
}

/// INVALID_ARGUMENT for a name the user chose that breaks the file name rules:
/// `reason: "unportable_name"`, `rules` (codes), and `conflict` for R7.
pub fn unportable(name: &str, rules: &[Rule], conflict: Option<&str>) -> NfsError {
    let text: Vec<String> = rules
        .iter()
        .map(|r| match (r, conflict) {
            (Rule::R7, Some(other)) => format!("{}: {} ('{}')", r.code(), r.describe(), other),
            _ => format!("{}: {}", r.code(), r.describe()),
        })
        .collect();
    let codes: Vec<&str> = rules.iter().map(|r| r.code()).collect();
    let mut e = invalid(format!(
        "'{}' cannot be used as a name: {}",
        name,
        text.join("; ")
    ))
    .with("reason", json!("unportable_name"))
    .with("name", json!(name))
    .with("rules", json!(codes));
    if let Some(other) = conflict {
        e = e.with("conflict", json!(other));
    }
    e
}

/// A new name the user typed (mkdir, rename, move target): all rules, R7 against
/// `siblings` other than `except` (the entry being renamed).
pub fn check_new_name(name: &str, siblings: &[String], except: Option<&str>) -> NfsResult<()> {
    validate_name(name)?;
    let broken = portable_name::check(name);
    if !broken.is_empty() {
        return Err(unportable(name, &broken, None));
    }
    let others = siblings
        .iter()
        .map(String::as_str)
        .filter(|s| Some(*s) != except);
    if let Some(other) = portable_name::conflict(name, others) {
        return Err(unportable(name, &[Rule::R7], Some(other)));
    }
    Ok(())
}

/// The name a new entry brought in as part of a batch (an upload) gets in `dir`:
/// `name` when an entry of that name exists, so the caller's rules for an existing
/// target apply; otherwise `portable_name::fix(name)` (the same, when an entry of
/// the fixed name exists), numbered by `portable_name::unique` when it collides
/// with another name under R7.
pub fn batch_name(dir: &Path, name: &str) -> NfsResult<String> {
    if std::fs::symlink_metadata(dir.join(name)).is_ok() {
        return Ok(name.to_string());
    }
    let fixed = portable_name::fix(name);
    validate_name(&fixed)?;
    if fixed != name && std::fs::symlink_metadata(dir.join(&fixed)).is_ok() {
        return Ok(fixed);
    }
    let siblings = r7_siblings(dir)?;
    if portable_name::conflict(&fixed, siblings.iter().map(String::as_str)).is_none() {
        return Ok(fixed);
    }
    Ok(portable_name::unique(
        &fixed,
        siblings.iter().map(String::as_str),
    ))
}

/// Names of the entries of one new directory brought in as a batch (a folder
/// upload, a copied folder): `assign` keeps a portable name that is still free and
/// turns the rest into fixed, numbered ones. Give it the portable names first
/// (`batch_order`) so those keep their names.
pub struct NameSet {
    names: Vec<String>,
    keys: HashSet<String>,
}

impl NameSet {
    /// `existing`: names that stay in the directory whatever is assigned.
    pub fn new<'a>(existing: impl IntoIterator<Item = &'a str>) -> Self {
        let mut set = NameSet {
            names: Vec::new(),
            keys: HashSet::new(),
        };
        for name in existing {
            set.take(name.to_string());
        }
        set
    }

    fn take(&mut self, name: String) {
        self.keys.insert(portable_name::fold(&name));
        self.names.push(name);
    }

    pub fn assign(&mut self, name: &str) -> String {
        let fixed = portable_name::fix(name);
        let out = if self.keys.contains(&portable_name::fold(&fixed)) {
            portable_name::unique(&fixed, self.names.iter().map(String::as_str))
        } else {
            fixed
        };
        self.take(out.clone());
        out
    }
}

/// The order a batch of names is assigned in: portable names first, each group
/// sorted, so the result does not depend on directory order.
pub fn batch_order(names: &mut [String]) {
    names.sort_by(|a, b| {
        (!portable_name::is_portable(a), a).cmp(&(!portable_name::is_portable(b), b))
    });
}

/// One name a batch changed, as `{"from", "to"}` paths relative to the place the
/// batch was written to.
pub fn renamed_entry(from: &str, to: &str) -> serde_json::Value {
    json!({"from": from, "to": to})
}

/// Normalizes a client-supplied absolute-within-realm path ("/a/b/c" or "a/b/c")
/// into a clean relative path with validated segments. "" means the realm root.
pub fn normalize_rel(path: &str) -> NfsResult<String> {
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return Err(invalid("path may not contain '..'")),
            s => {
                validate_name(s)?;
                out.push(s);
            }
        }
    }
    if out.len() > MAX_DEPTH {
        return Err(invalid("path too deep"));
    }
    Ok(out.join("/"))
}

/// Joins a normalized relative path onto an export root.
pub fn join_root(root: &Path, rel: &str) -> PathBuf {
    #[cfg(windows)]
    if root.as_os_str().is_empty() {
        return windows_drive_path(rel).map(PathBuf::from).unwrap_or_default();
    }
    if rel.is_empty() {
        root.to_path_buf()
    } else {
        let mut p = root.to_path_buf();
        for seg in rel.split('/') {
            p.push(seg);
        }
        p
    }
}

pub fn is_drive_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

pub fn windows_drive_path(rel: &str) -> Option<String> {
    let mut parts = rel.split('/').filter(|s| !s.is_empty());
    let drive = parts.next().filter(|d| is_drive_name(d))?;
    let rest: Vec<&str> = parts.collect();
    Some(format!("{}\\{}", drive.to_ascii_uppercase(), rest.join("\\")))
}

pub fn host_join(root: &Path, rel: &str) -> Option<PathBuf> {
    if root.as_os_str().is_empty() {
        return if rel.is_empty() { Some(PathBuf::new()) } else { windows_drive_path(rel).map(PathBuf::from) };
    }
    Some(join_root(root, rel))
}

pub fn windows_drives() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    (b'A'..=b'Z')
        .map(|d| format!("{}:", d as char))
        .filter(|d| Path::new(&format!("{}\\", d)).is_dir())
        .collect()
}

pub fn file_uri(rel: &str) -> String {
    const SET: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
        .add(b' ').add(b'"').add(b'#').add(b'%').add(b'<').add(b'>').add(b'?')
        .add(b'[').add(b'\\').add(b']').add(b'^').add(b'`').add(b'{').add(b'|').add(b'}').add(b'~');
    let segs: Vec<String> = rel
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| percent_encoding::utf8_percent_encode(s, SET).to_string())
        .collect();
    let mut out = format!("file:///{}", segs.join("/"));
    if segs.len() == 1 && is_drive_name(&segs[0]) {
        out.push('/');
    }
    out
}

pub fn rel_join(rel: &str, name: &str) -> String {
    if rel.is_empty() {
        name.to_string()
    } else {
        format!("{}/{}", rel, name)
    }
}

/// Splits "a/b/c" into ("a/b", "c"); "" has no parent.
pub fn rel_split(rel: &str) -> Option<(String, String)> {
    if rel.is_empty() {
        return None;
    }
    match rel.rsplit_once('/') {
        Some((p, n)) => Some((p.to_string(), n.to_string())),
        None => Some((String::new(), rel.to_string())),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FileId {
    pub ino: u64,
    pub dev: u64,
}

#[cfg(unix)]
pub fn file_id(meta: &Metadata) -> FileId {
    use std::os::unix::fs::MetadataExt;
    FileId { ino: meta.ino(), dev: meta.dev() }
}

#[cfg(not(unix))]
pub fn file_id(_meta: &Metadata) -> FileId {
    // Degraded on non-unix: handles cannot validate the native id (documented).
    FileId { ino: 0, dev: 0 }
}

/// Metadata and native id read from one handle; unlike `file_id`, real on Windows too.
pub fn native_stat(path: &Path, follow: bool) -> std::io::Result<(Metadata, FileId)> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let reparse = if follow { 0 } else { win::FILE_FLAG_OPEN_REPARSE_POINT };
        let file = std::fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(win::FILE_FLAG_BACKUP_SEMANTICS | reparse)
            .open(path)?;
        native_stat_of(&file)
    }
    #[cfg(not(windows))]
    {
        let meta = if follow { std::fs::metadata(path)? } else { std::fs::symlink_metadata(path)? };
        let id = file_id(&meta);
        Ok((meta, id))
    }
}

pub fn native_stat_of(file: &std::fs::File) -> std::io::Result<(Metadata, FileId)> {
    let meta = file.metadata()?;
    #[cfg(windows)]
    let id = win::file_id(file)?;
    #[cfg(not(windows))]
    let id = file_id(&meta);
    Ok((meta, id))
}

/// Opens a file or directory for changing its times (`File::set_times`).
pub fn open_for_times(path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .access_mode(win::FILE_WRITE_ATTRIBUTES)
            .custom_flags(win::FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
    }
    #[cfg(not(windows))]
    std::fs::File::open(path)
}

/// Makes entries created in or removed from `dir` durable. NTFS journals directory changes and
/// gives directory handles no flush, so on Windows this is a no-op.
pub fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let _ = dir;
        Ok(())
    }
    #[cfg(not(windows))]
    std::fs::File::open(dir)?.sync_all()
}

#[cfg(windows)]
mod win {
    use std::os::windows::io::AsRawHandle;

    pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    pub const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    pub const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;

    /// `BY_HANDLE_FILE_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct ByHandleFileInformation {
        attributes: u32,
        creation_time: [u32; 2],
        last_access_time: [u32; 2],
        last_write_time: [u32; 2],
        volume_serial_number: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(file: std::os::windows::raw::HANDLE, info: *mut ByHandleFileInformation) -> i32;
    }

    pub fn file_id(file: &std::fs::File) -> std::io::Result<super::FileId> {
        let mut info = ByHandleFileInformation::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(super::FileId {
            ino: (info.index_high as u64) << 32 | info.index_low as u64,
            dev: info.volume_serial_number as u64,
        })
    }
}

#[derive(Debug, Clone)]
pub struct NodeMeta {
    pub kind: &'static str, // "file" | "dir" | "symlink"
    pub size: u64,
    pub mtime: i64,
    pub mtime_ns: i64,
    /// When the inode last changed; the mtime where the system keeps no such time (Windows).
    pub ctime: i64,
    pub ctime_ns: i64,
    pub id: FileId,
    pub birth: Option<std::time::SystemTime>,
    pub link: bool,
    pub special: bool,
}

impl NodeMeta {
    /// Opaque token of the content and identity seen here: equal only while the file was not
    /// changed or replaced. Two changes within one tick of the file system clock look the same.
    pub fn version(&self) -> String {
        format!("{:x}-{:x}-{:x}-{:x}", self.size, self.mtime_ns, self.id.ino, self.ctime_ns)
    }
}

/// lstat with the real file id on Windows too, for a version that has to tell a replaced file.
pub fn native_meta(path: &Path) -> std::io::Result<NodeMeta> {
    let (meta, id) = native_stat(path, false)?;
    Ok(NodeMeta { id, ..node_meta(&meta) })
}

/// `native_meta` of a file that is open.
pub fn native_meta_of(file: &std::fs::File) -> std::io::Result<NodeMeta> {
    let (meta, id) = native_stat_of(file)?;
    Ok(NodeMeta { id, ..node_meta(&meta) })
}

/// The modification time in nanoseconds since 1970.
pub fn mtime_ns(meta: &Metadata) -> i64 {
    match meta.modified().map(|t| t.duration_since(UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_nanos() as i64,
        Ok(Err(e)) => -(e.duration().as_nanos() as i64),
        Err(_) => 0,
    }
}

#[cfg(unix)]
fn ctime_ns(meta: &Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    meta.ctime().saturating_mul(1_000_000_000).saturating_add(meta.ctime_nsec())
}

#[cfg(not(unix))]
fn ctime_ns(meta: &Metadata) -> i64 {
    mtime_ns(meta)
}

pub fn node_meta(meta: &Metadata) -> NodeMeta {
    let kind = if meta.is_dir() {
        "dir"
    } else if meta.file_type().is_symlink() {
        "symlink"
    } else {
        "file"
    };
    let (mtime_ns, ctime_ns) = (mtime_ns(meta), ctime_ns(meta));
    let secs = |ns: i64| ns.max(0) / 1_000_000_000;
    let ft = meta.file_type();
    let special = !ft.is_dir() && !ft.is_file() && !ft.is_symlink();
    NodeMeta {
        kind,
        size: meta.len(),
        mtime: secs(mtime_ns),
        mtime_ns,
        ctime: secs(ctime_ns),
        ctime_ns,
        id: file_id(meta),
        birth: meta.created().ok(),
        link: false,
        special,
    }
}

/// lstat: does not follow a final symlink (list semantics).
pub fn lstat(path: &Path) -> NfsResult<NodeMeta> {
    Ok(node_meta(&std::fs::symlink_metadata(path)?))
}

pub fn host_meta(path: &Path) -> NfsResult<NodeMeta> {
    if path.as_os_str().is_empty() {
        return Ok(NodeMeta { kind: "dir", size: 0, mtime: 0, mtime_ns: 0, ctime: 0, ctime_ns: 0, id: FileId { ino: 0, dev: 0 }, birth: None, link: false, special: false });
    }
    let own = std::fs::symlink_metadata(path)?;
    if !own.file_type().is_symlink() {
        return Ok(node_meta(&own));
    }
    match std::fs::metadata(path) {
        Ok(target) => Ok(NodeMeta { link: true, ..node_meta(&target) }),
        Err(_) => Ok(node_meta(&own)),
    }
}

#[cfg(unix)]
pub fn os_readable(path: &Path, dir: bool) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    let mode = if dir { libc::R_OK | libc::X_OK } else { libc::R_OK };
    unsafe { libc::access(c.as_ptr(), mode) == 0 }
}

#[cfg(not(unix))]
pub fn os_readable(_path: &Path, _dir: bool) -> bool {
    true
}

/// Bytes this process may still write on the disk that holds `dir`.
#[cfg(unix)]
pub fn disk_free(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut space = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: statvfs only writes the struct, which is read after it reported success.
    unsafe {
        if libc::statvfs(dir.as_ptr(), space.as_mut_ptr()) != 0 {
            return None;
        }
        let space = space.assume_init();
        Some((space.f_bavail as u64).saturating_mul(space.f_frsize as u64))
    }
}

#[cfg(not(unix))]
pub fn disk_free(dir: &Path) -> Option<u64> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .iter()
        .filter(|d| dir.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().components().count())
        .map(|d| d.available_space())
}

/// stat: follows symlinks (resolve default per NFSP D2).
pub fn stat_follow(path: &Path) -> NfsResult<NodeMeta> {
    Ok(node_meta(&std::fs::metadata(path)?))
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Minimal extension → content-type map for the data plane.
pub fn content_type_for(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("txt") | Some("md") | Some("log") => "text/plain; charset=utf-8",
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("css") => "text/css",
        Some("js") | Some("mjs") => "text/javascript",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("pdf") => "application/pdf",
        Some("zip") => "application/zip",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("heic") => "image/heic",
        Some("heif") => "image/heif",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        _ => "application/octet-stream",
    }
}

/// Simple glob matcher supporting `*` and `?` (for list name_glob filters).
pub fn glob_match(pattern: &str, name: &str) -> bool {
    fn inner(p: &[u8], n: &[u8]) -> bool {
        if p.is_empty() {
            return n.is_empty();
        }
        match p[0] {
            b'*' => {
                // Collapse consecutive '*'
                let rest = &p[1..];
                (0..=n.len()).any(|i| inner(rest, &n[i..]))
            }
            b'?' => !n.is_empty() && inner(&p[1..], &n[1..]),
            c => !n.is_empty() && n[0] == c && inner(&p[1..], &n[1..]),
        }
    }
    inner(pattern.as_bytes(), name.as_bytes())
}

impl NfsError {
    /// Attaches path context to IO-derived errors (helper).
    pub fn ctx(mut self, what: &str) -> NfsError {
        self.message = format!("{}: {}", what, self.message);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rejects_escape() {
        assert_eq!(normalize_rel("/a/b/").unwrap(), "a/b");
        assert_eq!(normalize_rel("a//b/./c").unwrap(), "a/b/c");
        assert_eq!(normalize_rel("/").unwrap(), "");
        assert!(normalize_rel("../x").is_err());
        assert!(normalize_rel("a/../../b").is_err());
        assert!(normalize_rel("a/b\\c").is_err());
    }

    #[test]
    fn host_paths() {
        assert_eq!(windows_drive_path("C:/Users/alice").as_deref(), Some("C:\\Users\\alice"));
        assert_eq!(windows_drive_path("d:").as_deref(), Some("D:\\"));
        assert_eq!(windows_drive_path(""), None);
        assert_eq!(windows_drive_path("Users/alice"), None);
        assert_eq!(file_uri(""), "file:///");
        assert_eq!(file_uri("Users/alice/My Doc.txt"), "file:///Users/alice/My%20Doc.txt");
        assert_eq!(file_uri("C:/Users/alice/a.txt"), "file:///C:/Users/alice/a.txt");
        assert_eq!(file_uri("C:"), "file:///C:/");
        assert_eq!(file_uri("a/中文/x#y?z%w.txt"), "file:///a/%E4%B8%AD%E6%96%87/x%23y%3Fz%25w.txt");
        assert_eq!(file_uri("a/^`{}|[]<>\"';=&+$,!~*()@:"), "file:///a/%5E%60%7B%7D%7C%5B%5D%3C%3E%22';=&+$,!%7E*()@:");
        assert_eq!(file_uri("tmp/\u{7f}\u{1}é"), "file:///tmp/%7F%01%C3%A9");
        assert!(normalize_rel("/Users/../etc").is_err());
        assert!(normalize_rel("C:/..").is_err());
    }

    #[test]
    fn split_and_join() {
        assert_eq!(rel_split("a/b/c"), Some(("a/b".into(), "c".into())));
        assert_eq!(rel_split("a"), Some(("".into(), "a".into())));
        assert_eq!(rel_split(""), None);
        assert_eq!(rel_join("", "x"), "x");
        assert_eq!(rel_join("a", "x"), "a/x");
    }

    #[test]
    fn new_names_follow_the_rules_and_say_which_they_break() {
        let e = check_new_name("a:b", &[], None).unwrap_err();
        assert_eq!(e.code.as_str(), "INVALID_ARGUMENT");
        assert_eq!(e.details["reason"], "unportable_name");
        assert_eq!(e.details["rules"], json!(["R2"]));
        assert!(e.message.contains("R2"), "{}", e.message);
        assert_eq!(check_new_name("aux.txt", &[], None).unwrap_err().details["rules"], json!(["R4"]));
        assert_eq!(check_new_name("e\u{301}.txt", &[], None).unwrap_err().details["rules"], json!(["R6"]));
        let siblings = vec!["Docs".to_string(), "a.txt".to_string()];
        let e = check_new_name("docs", &siblings, None).unwrap_err();
        assert_eq!(e.details["rules"], json!(["R7"]));
        assert_eq!(e.details["conflict"], "Docs");
        // Renaming an entry to another case of its own name is fine.
        check_new_name("A.txt", &siblings, Some("a.txt")).unwrap();
        check_new_name("报告 2026.pdf", &siblings, None).unwrap();
        // The loose check still runs first.
        assert!(check_new_name(".nfs_tmp_x", &[], None).is_err());
    }

    #[test]
    fn a_batch_keeps_portable_names_and_fixes_the_rest() {
        let mut names: Vec<String> = ["a?.txt", "b.txt", "a_.txt", "B.TXT", "e\u{301}.txt"].iter().map(|s| s.to_string()).collect();
        batch_order(&mut names);
        let mut set = NameSet::new([]);
        let got: Vec<(String, String)> = names.iter().map(|n| (n.clone(), set.assign(n))).collect();
        let to = |from: &str| got.iter().find(|(f, _)| f == from).unwrap().1.clone();
        assert_eq!(to("a_.txt"), "a_.txt");
        assert_eq!(to("a?.txt"), "a_ (2).txt");
        assert_eq!(to("B.TXT"), "B.TXT");
        assert_eq!(to("b.txt"), "b (2).txt");
        assert_eq!(to("e\u{301}.txt"), "\u{e9}.txt");
        assert!(got.iter().all(|(_, t)| portable_name::is_portable(t)));
    }

    #[test]
    fn an_uploaded_name_is_fixed_unless_it_names_an_existing_entry() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a:b.txt"), b"old").unwrap();
        std::fs::write(dir.path().join("c_.txt"), b"x").unwrap();
        assert_eq!(batch_name(dir.path(), "a:b.txt").unwrap(), "a:b.txt");
        assert_eq!(batch_name(dir.path(), "n?.txt").unwrap(), "n_.txt");
        assert_eq!(batch_name(dir.path(), "c?.txt").unwrap(), "c_.txt");
        assert_eq!(batch_name(dir.path(), "ok.txt").unwrap(), "ok.txt");
        if !cfg!(any(target_os = "macos", windows)) {
            assert_eq!(batch_name(dir.path(), "C_.TXT").unwrap(), "C_ (2).TXT");
        }
    }

    #[test]
    fn globs() {
        assert!(glob_match("*.jpg", "a.jpg"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("*.jpg", "a.png"));
        assert!(glob_match("*", "anything"));
        assert!(glob_match("**", "x"));
        assert!(glob_match("", ""));
    }

    #[test]
    fn content_types() {
        assert_eq!(content_type_for("x.PNG"), "image/png");
        assert_eq!(content_type_for("noext"), "application/octet-stream");
    }
}
