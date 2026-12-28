use super::*;
use std::fs;
use std::io;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRdbInstance {
    pub path: PathBuf,
    pub backend: RdbBackend,
    pub version: u32,
    pub partition: RdbPartition,
    pub schema: Option<String>,
}

pub fn resolve_app_rdb(
    root: &Path,
    appid: &str,
    owner: &str,
    configs: &HashMap<String, RdbInstanceConfig>,
    name: &str,
    partition: Option<RdbPartition>,
) -> std::result::Result<AppRdbInstance, &'static str> {
    if !valid_segment(name) {
        return Err("invalid_instance_name");
    }
    let cfg = configs.get(name).ok_or("instance_not_declared")?;
    let paths = layout(root, appid, owner, configs).map_err(|(_, code)| code)?;
    let partition = match partition {
        Some(RdbPartition::Storage | RdbPartition::Local) => {
            return Err(RDB_ERR_PARTITION_NOT_ALLOWED_FOR_APP)
        }
        Some(partition) => partition,
        None if cfg.partitions.len() == 1 => cfg.partitions[0],
        None => return Err(RDB_ERR_PARTITION_AMBIGUOUS),
    };
    let (_, _, path) = paths
        .into_iter()
        .find(|(id, part, _)| *id == name && *part == partition)
        .ok_or(RDB_ERR_PARTITION_NOT_DECLARED)?;
    Ok(AppRdbInstance {
        path,
        backend: cfg.backend,
        version: cfg.version as u32,
        partition,
        schema: pick_schema(cfg),
    })
}

pub fn app_rdb_paths<'a>(
    root: &Path,
    appid: &str,
    owner: &str,
    configs: &'a HashMap<String, RdbInstanceConfig>,
) -> Result<Vec<(&'a str, RdbPartition, PathBuf)>> {
    layout(root, appid, owner, configs).map_err(|(name, code)| {
        let cfg = &configs[name];
        let partitions = cfg
            .partitions
            .iter()
            .map(|part| part.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let hint = match code {
            "invalid_partitions" | RDB_ERR_PARTITION_NOT_ALLOWED_FOR_APP => {
                "declare user_data or cache (or both), each once"
            }
            "unsupported_backend" => "this node supports sqlite for applications",
            "invalid_version" => "use a SQLite schema version between 1 and 2147483647",
            "invalid_instance_name" => "use a plain, portable instance name",
            "instance_path_conflict" => "choose a separate database for each instance",
            _ => "omit connection or use a private path under $partdata",
        };
        RPCErrors::ReasonError(format!(
            "{code}: appid={appid} instance_id={name} partitions=[{partitions}] {hint}"
        ))
    })
}

type Layout<'a> = Vec<(&'a str, RdbPartition, PathBuf)>;

fn layout<'a>(
    root: &Path,
    appid: &str,
    owner: &str,
    configs: &'a HashMap<String, RdbInstanceConfig>,
) -> std::result::Result<Layout<'a>, (&'a str, &'static str)> {
    let mut paths = Layout::new();
    let mut claimed = HashMap::new();
    let mut names: Vec<_> = configs.keys().map(String::as_str).collect();
    names.sort_unstable();
    for name in names {
        let cfg = &configs[name];
        validate_declaration(cfg, true).map_err(|(code, _, _)| (name, code))?;
        validate_app_config(name, cfg).map_err(|code| (name, code))?;
        let files = resolve_sqlite_paths(root, appid, Some(owner), name, cfg)
            .map_err(|_| (name, RDB_ERR_PARTITION_PATH_ESCAPE))?;
        for (part, path) in files {
            let key = PathBuf::from(
                path.to_string_lossy()
                    .to_lowercase()
                    .nfc()
                    .collect::<String>(),
            );
            if claimed.insert(key, name).is_some() {
                return Err((name, "instance_path_conflict"));
            }
            paths.push((name, part, path));
        }
    }
    for (key, name) in &claimed {
        if key
            .ancestors()
            .skip(1)
            .any(|parent| claimed.contains_key(parent))
        {
            return Err((name, "instance_path_conflict"));
        }
    }
    Ok(paths)
}

pub(super) fn validate_app_config(
    name: &str,
    cfg: &RdbInstanceConfig,
) -> std::result::Result<(), &'static str> {
    if !valid_segment(name) {
        return Err("invalid_instance_name");
    }
    if cfg.backend != RdbBackend::Sqlite {
        return Err("unsupported_backend");
    }
    if !(1..=i32::MAX as u64).contains(&cfg.version) {
        return Err("invalid_version");
    }
    if cfg.connection.is_empty() {
        return Ok(());
    }
    if (cfg.connection.contains("$appdata") && cfg.partitions != [RdbPartition::UserData])
        || (cfg.partitions.len() > 1
            && !cfg.connection.contains("$partdata")
            && !cfg.connection.contains("$partition"))
    {
        return Err(RDB_ERR_PARTITION_PLACEHOLDER_CONFLICT);
    }
    let path = cfg
        .connection
        .strip_prefix("sqlite://")
        .or_else(|| cfg.connection.strip_prefix("sqlite:"))
        .unwrap_or(&cfg.connection);
    let path = path.strip_suffix("?mode=rwc").unwrap_or(path);
    let relative = path
        .strip_prefix("$partdata/")
        .or_else(|| path.strip_prefix("$appdata/"))
        .ok_or(RDB_ERR_PARTITION_PATH_ESCAPE)?;
    if relative.split('/').any(|segment| {
        !valid_segment(
            &segment
                .replace("$partition", "user_data")
                .replace("$instance", name),
        )
    }) {
        return Err(RDB_ERR_PARTITION_PATH_ESCAPE);
    }
    Ok(())
}

fn valid_segment(s: &str) -> bool {
    if s.is_empty()
        || s.trim() != s
        || s.ends_with('.')
        || s.starts_with(".node-updater-")
        || s.chars()
            .any(|c| c.is_control() || r#"/\:?*$%<>"|"#.contains(c))
    {
        return false;
    }
    let base = s.split('.').next().unwrap().trim_end().to_ascii_lowercase();
    !matches!(base.as_str(), "con" | "prn" | "aux" | "nul")
        && !(base.len() == 4
            && (base.starts_with("com") || base.starts_with("lpt"))
            && base.as_bytes()[3].is_ascii_digit())
}

pub(crate) fn app_rdb_directory(owner: &str, appid: &str, part: RdbPartition) -> Option<String> {
    if [owner, appid].iter().any(|s| {
        !valid_segment(s)
            || s.ends_with("-shm")
            || !s.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
            })
    }) {
        return None;
    }
    match part {
        RdbPartition::UserData if !matches!(owner, "home" | "srv" | "var" | "cache" | ".fsdb") => {
            Some(format!("data/{owner}/{appid}"))
        }
        RdbPartition::Cache => Some(format!("data/cache/@rdb/{owner}/{appid}")),
        _ => None,
    }
}

pub fn validate_app_owned_path(root: &Path, relative: &str) -> io::Result<()> {
    if relative.split('/').any(|part| !valid_segment(part)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    validate_directories(root, Path::new(relative))
}

fn validate_directories(root: &Path, relative: &Path) -> io::Result<()> {
    let mut dir = root.to_path_buf();
    for component in relative {
        dir.push(component);
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() && !crate::completed_install::is_link(&meta) => {}
            Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

const SQLITE_SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

pub(super) fn validate_file(root: &Path, base: &Path, path: &Path) -> io::Result<()> {
    let relative = path
        .strip_prefix(base)
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    if relative.as_os_str().is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let parent = path
        .parent()
        .and_then(|dir| dir.strip_prefix(root).ok())
        .ok_or(io::ErrorKind::InvalidInput)?;
    validate_directories(root, parent)?;
    if relative.iter().next().is_some_and(|part| part.eq_ignore_ascii_case(".buckyos-rdb")) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if relative.iter().any(|part| {
        let part = part.to_string_lossy().to_ascii_lowercase();
        SQLITE_SIDECARS.iter().any(|suffix| part.ends_with(suffix))
    }) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    validate_app_sqlite_files(path)
}

pub(crate) fn app_rdb_paths_overlap(a: &Path, b: &Path) -> bool {
    let normalize = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase().nfc().collect::<String>());
    let (a, b) = (normalize(a), normalize(b));
    a.starts_with(&b) || b.starts_with(&a)
}

pub fn validate_app_sqlite_files(path: &Path) -> io::Result<()> {
    for suffix in [""].into_iter().chain(SQLITE_SIDECARS) {
        let mut candidate = path.as_os_str().to_owned();
        candidate.push(suffix);
        let candidate = Path::new(&candidate);
        match fs::symlink_metadata(candidate) {
            Ok(meta)
                if meta.is_file()
                    && !crate::completed_install::is_link(&meta)
                    && single_link(candidate, &meta)? => {}
            Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn single_link(_: &Path, meta: &fs::Metadata) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(meta.nlink() == 1)
}

#[cfg(windows)]
fn single_link(path: &Path, _: &fs::Metadata) -> io::Result<bool> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let file = fs::File::options()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.nNumberOfLinks == 1)
}
