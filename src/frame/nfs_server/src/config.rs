//! Server configuration. v1 is CLI-args-only (nfs_server.md N2: 静态配置起步).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ExportRoot {
    /// Logical name: becomes the first path segment under current-Zone `cyfs:///`.
    pub id: String,
    /// Absolute local directory that backs this root.
    pub path: PathBuf,
}

/// How requests are authenticated (see auth.rs).
#[derive(Debug, Clone, Default)]
pub enum AuthMode {
    /// Standalone without an auth config: every request acts with full access.
    #[default]
    Disabled,
    /// BuckyOS service mode: verify-hub session tokens via the service runtime.
    Runtime,
    /// Standalone tests: tokens signed by a fixed key, `zone_owner` gets full access.
    TestKey { public_key: String, zone_owner: String },
}

/// Where share snapshots go (share/snapshot.rs).
#[derive(Debug, Clone, Default)]
pub enum NamedStoreSource {
    /// No named store: sharing reports itself blocked.
    #[default]
    None,
    /// BuckyOS service mode: the node's shared store ($BUCKYOS_ROOT/storage/named_store.json).
    Runtime,
    /// Standalone/tests: a single local bucket in this directory.
    Dir(PathBuf),
}

/// Share module settings (notepads/done/share-content-mgr-tech-design-todo.md).
#[derive(Debug, Clone)]
pub struct ShareConfig {
    /// Origin of share links, e.g. `https://share.<zone>`; links are `<base>/s/{token}`.
    pub base_url: Option<String>,
    /// Origin serving `srv/publish` anonymously, e.g. `https://public.<zone>`.
    pub public_base_url: Option<String>,
    /// Zone host; requests whose host is `share.<zone>` only reach `/s/*`.
    pub zone_host: Option<String>,
    /// Snapshots up to this many bytes finish inside the request (D7: 64 MiB).
    pub sync_threshold: u64,
    pub max_total_size: u64,
    pub max_items: u64,
}

impl Default for ShareConfig {
    fn default() -> Self {
        ShareConfig {
            base_url: None,
            public_base_url: None,
            zone_host: None,
            sync_threshold: 64 * 1024 * 1024,
            max_total_size: 64 * 1024 * 1024 * 1024,
            max_items: 20_000,
        }
    }
}

/// NDM gateway settings (ndm/).
#[derive(Debug, Clone)]
pub struct NdmConfig {
    /// An unfinished upload session idle this long is discarded with its staged bytes.
    pub session_ttl_secs: u64,
    /// Staged bytes of unfinished uploads per caller; older sessions are evicted first.
    pub principal_quota: u64,
}

impl Default for NdmConfig {
    fn default() -> Self {
        NdmConfig { session_ttl_secs: 3600, principal_quota: 512 * 1024 * 1024 }
    }
}

/// ZIP downloads of folders and selections (zip_download.rs).
#[derive(Debug, Clone)]
pub struct ZipConfig {
    /// Original size of everything in one ZIP.
    pub max_bytes: u64,
    /// Files and directories in one ZIP.
    pub max_items: u64,
    /// Space all temporary ZIPs together may take.
    pub max_stored_bytes: u64,
    /// How long a finished ZIP can be downloaded.
    pub keep_secs: u64,
    /// ZIPs counted and packed at the same time.
    pub workers: usize,
}

impl Default for ZipConfig {
    fn default() -> Self {
        ZipConfig {
            max_bytes: 2 * 1024 * 1024 * 1024,
            max_items: 10_000,
            max_stored_bytes: 8 * 1024 * 1024 * 1024,
            keep_secs: 3600,
            workers: 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HostRealm {
    pub export: ExportRoot,
    pub label: String,
}

impl HostRealm {
    pub fn new(root: PathBuf, label: String) -> Self {
        HostRealm { export: ExportRoot { id: crate::acl::HOST_ROOT.to_string(), path: root }, label }
    }

    pub fn computer() -> Self {
        let root = if cfg!(windows) { PathBuf::new() } else { PathBuf::from("/") };
        HostRealm::new(root, host_label())
    }
}

pub fn host_label() -> String {
    sysinfo::System::host_name().filter(|n| !n.is_empty()).unwrap_or_else(|| "Computer".to_string())
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct AuthTestConfig {
    pub public_key: String,
    pub zone_owner: String,
    #[serde(default)]
    pub installed_apps: std::collections::BTreeSet<buckyos_api::AppId>,
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub listen: String,
    /// Directory holding filedb.sqlite and the upload staging area.
    pub data_dir: PathBuf,
    pub exports: Vec<ExportRoot>,
    pub host: Option<HostRealm>,
    /// Where SMB mounts are attached (`<mount_dir>/<mount id>`); in service mode outside `$BUCKYOS_ROOT`.
    pub mount_dir: PathBuf,
    /// Reconciler scan interval; 0 disables the background loop.
    pub scan_interval_secs: u64,
    /// Enables `POST /nfs/v1/debug/{action}` (test/dev only).
    pub debug_api: bool,
    pub max_list: usize,
    pub max_batch: usize,
    pub replay_window: u64,
    pub lease_ttl_secs: u64,
    pub copy_test: Option<buckyos_api::NfsCopyTestConfig>,
    pub auth: AuthMode,
    pub named_store: NamedStoreSource,
    pub share: ShareConfig,
    pub ndm: NdmConfig,
    /// Standalone: what each app declares (`--bucket-specs`); service mode reads app specs.
    pub bucket_specs: std::collections::HashMap<String, crate::bucket::spec::AppBuckets>,
    /// The GC host may evict class-0 named-store objects (off until every writer retains).
    pub gc_evict: bool,
    /// Total size the preview cache keeps (least recently used results go first).
    pub preview_cache_mib: u64,
    /// Where to look for ffmpeg/ffprobe instead of the standard search (tests).
    pub preview_tool_dirs: Option<Vec<PathBuf>>,
    /// All anonymous `/ndn/` responses together; 0 turns the limit off.
    pub ndn_anonymous_bytes_per_sec: u64,
    /// What one app may keep in the `public-cache` bucket.
    pub public_cache_app_bytes: u64,
    /// Archive browsing limits (index, decode workers, disk budget).
    pub archive: crate::archive::ArchiveConfig,
    pub zip: ZipConfig,
}

impl ServerConfig {
    pub fn new(data_dir: PathBuf, exports: Vec<ExportRoot>) -> Self {
        ServerConfig {
            listen: "127.0.0.1:3260".to_string(),
            mount_dir: data_dir.join("mnt"),
            data_dir,
            exports,
            host: None,
            scan_interval_secs: 0,
            debug_api: false,
            max_list: 1000,
            max_batch: 64,
            replay_window: 128,
            lease_ttl_secs: 600,
            copy_test: None,
            auth: AuthMode::Disabled,
            named_store: NamedStoreSource::None,
            share: ShareConfig::default(),
            ndm: NdmConfig::default(),
            bucket_specs: Default::default(),
            gc_evict: false,
            preview_cache_mib: buckyos_api::NfsServerSettings::default().preview_cache_mib,
            preview_tool_dirs: None,
            ndn_anonymous_bytes_per_sec: buckyos_api::NfsServerSettings::default().ndn_anonymous_bytes_per_sec,
            public_cache_app_bytes: buckyos_api::NfsServerSettings::default().public_cache_app_mib * 1024 * 1024,
            archive: Default::default(),
            zip: Default::default(),
        }
    }

    pub fn root(&self, id: &str) -> Option<&ExportRoot> {
        if id == crate::acl::HOST_ROOT {
            return self.host.as_ref().map(|h| &h.export);
        }
        self.exports.iter().find(|r| r.id == id)
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("filedb.sqlite")
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.data_dir.join("staging")
    }

    pub fn zip_dir(&self) -> PathBuf {
        self.data_dir.join("zip_downloads")
    }

    pub fn ndm_staging_dir(&self) -> PathBuf {
        self.data_dir.join("ndm_uploads")
    }
}

/// Builds the buckyos-mode config: the whole `cyfs:///` namespace is backed
/// by `data_root` ($BUCKYOS_ROOT/data) — every visible first-level directory
/// becomes an export root, a symlinked one exported as its target directory —
/// and filedb + staging live in `data_root/.fsdb`
/// (dot-prefixed, so the db itself never shows up in the namespace).
///
/// The export list is a startup snapshot: directories created directly under
/// `data_root` after start appear on the next service restart.
pub fn config_from_data_root(data_root: &Path) -> std::io::Result<ServerConfig> {
    std::fs::create_dir_all(data_root)?;
    let mut exports = Vec::new();
    for entry in std::fs::read_dir(data_root)? {
        let entry = entry?;
        let name = match entry.file_name().into_string() {
            Ok(n) => n,
            Err(_) => continue, // non-UTF-8 name: cannot be addressed over the protocol
        };
        if name.starts_with('.') || name.starts_with('@') {
            continue;
        }
        let file_type = entry.file_type()?;
        let path = if file_type.is_symlink() {
            match link_target_dir(&entry.path()) {
                Some(path) => path,
                None => continue,
            }
        } else if file_type.is_dir() {
            entry.path()
        } else {
            continue;
        };
        exports.push(ExportRoot { id: name, path });
    }
    exports.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(ServerConfig::new(data_root.join(".fsdb"), exports))
}

fn link_target_dir(link: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(link).ok().filter(|p| p.is_dir())?;
    #[cfg(windows)]
    if let Some(s) = real.to_str() {
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return Some(PathBuf::from(format!(r"\\{}", unc)));
        }
        if let Some(local) = s.strip_prefix(r"\\?\").filter(|l| l.get(..2).is_some_and(crate::fsutil::is_drive_name)) {
            return Some(PathBuf::from(local));
        }
    }
    Some(real)
}

/// Parses `name=/abs/path` export specs from the CLI.
pub fn parse_export_spec(spec: &str) -> Result<ExportRoot, String> {
    let (id, path) = spec
        .split_once('=')
        .ok_or_else(|| format!("invalid export spec '{}', expected name=/abs/path", spec))?;
    if id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "invalid export root name '{}': [A-Za-z0-9_-]+ only",
            id
        ));
    }
    let p = PathBuf::from(path);
    if !p.is_absolute() {
        return Err(format!("export path '{}' must be absolute", path));
    }
    Ok(ExportRoot { id: id.to_string(), path: p })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_apps_are_validated_and_deduplicated() {
        let parse = |apps| {
            serde_json::from_value::<AuthTestConfig>(serde_json::json!({
                "public_key": "test", "zone_owner": "alice", "installed_apps": apps
            }))
        };
        let config = parse(vec!["photos", "photos", "editor.example.bns.did"]).unwrap();
        assert_eq!(config.installed_apps.len(), 2);
        for invalid in ["", "app:photos", "photos@alice", "photos, admin", "photos\ng, editor, app"] {
            assert!(parse(vec!["photos", invalid]).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn data_root_discovery() {
        let tmp = std::env::temp_dir().join(format!("nfs_cfg_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("home")).unwrap();
        std::fs::create_dir_all(tmp.join("srv")).unwrap();
        std::fs::create_dir_all(tmp.join(".fsdb")).unwrap();
        std::fs::create_dir_all(tmp.join(".hidden")).unwrap();
        std::fs::write(tmp.join("stray.txt"), b"x").unwrap();

        let cfg = config_from_data_root(&tmp).unwrap();
        let ids: Vec<&str> = cfg.exports.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["home", "srv"]); // sorted; dot-dirs and files skipped
        assert_eq!(cfg.data_dir, tmp.join(".fsdb"));
        assert_eq!(cfg.db_path(), tmp.join(".fsdb").join("filedb.sqlite"));

        // A missing data root is created rather than rejected.
        let fresh = tmp.join("nested").join("data");
        let cfg = config_from_data_root(&fresh).unwrap();
        assert!(cfg.exports.is_empty());
        assert!(fresh.is_dir());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn data_root_follows_symlinked_dirs() {
        let tmp = std::env::temp_dir().join(format!("nfs_cfg_link_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let data = tmp.join("data");
        std::fs::create_dir_all(data.join("home")).unwrap();
        std::fs::create_dir_all(tmp.join("photos")).unwrap();
        std::fs::write(tmp.join("photos").join("a.jpg"), b"x").unwrap();
        #[cfg(unix)]
        let link = |target: &Path, at: &Path| std::os::unix::fs::symlink(target, at).unwrap();
        #[cfg(windows)]
        let link = |target: &Path, at: &Path| {
            let status = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(at)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
        };
        link(&tmp.join("photos"), &data.join("Photo"));
        link(&tmp.join("missing"), &data.join("Gone"));

        let cfg = config_from_data_root(&data).unwrap();
        let ids: Vec<&str> = cfg.exports.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["Photo", "home"]);
        let photo = &cfg.exports[0].path;
        assert!(!std::fs::symlink_metadata(photo).unwrap().file_type().is_symlink());
        assert!(!photo.to_string_lossy().starts_with(r"\\?\"));
        assert!(photo.join("a.jpg").is_file());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn export_spec_parsing() {
        let r = parse_export_spec("home=/tmp/x").unwrap();
        assert_eq!(r.id, "home");
        assert_eq!(r.path, PathBuf::from("/tmp/x"));
        assert!(parse_export_spec("noequals").is_err());
        assert!(parse_export_spec("bad name=/x").is_err());
        assert!(parse_export_spec("rel=relative/path").is_err());
    }
}
