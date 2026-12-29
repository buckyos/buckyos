//! What a backup holds (TODO §3.3): the data areas an overwrite install keeps,
//! minus logs, caches, program files and what belongs to this computer.
use anyhow::{ensure, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/project_paths.rs"));

/// Top-level entries of a full backup. `security` is the security directory,
/// wherever it is.
pub const TOP: &[&str] = &[
    "data",
    "storage",
    "var",
    "bin/applist.json",
    "local",
    "etc",
    "security",
];

/// Files of this installation and computer (some written by the installers),
/// never exported and kept on import.
pub const MACHINE: &[&str] = &[
    "etc/machine.json",
    "etc/product.json",
    "etc/product-profiles",
    "etc/desktop_runtime.json",
    "etc/container-runtime",
    "etc/cyfs_gateway",
    "etc/.last-buckyos-install.json",
    "etc/.last-buckyos-restore.json",
    "etc/devenv.json",
    "local/node_daemon/com.buckyos.runtime.plist",
    "local/node_daemon/paios_images_state.json",
];

/// Caches and run state inside the exported areas. The executor's records are
/// history owned by the executor's uid, which another computer does not have.
/// What the model runtime deployed holds this computer's paths and processes.
const SKIPPED: &[&str] = &[
    "local/did_docs",
    "local/app_native",
    "local/model_runtime",
    "local/node_daemon/node_daemon.lock",
    "local/node_daemon/run.plist",
    "local/node_daemon/desktop_status.json",
    "local/node_daemon/executor",
    "local/node_daemon/root_pkg_env",
    "local/node_daemon/finder_cache.json",
    "data/cache",
    "data/.fsdb/archive",
    "data/.fsdb/zip_downloads",
    "data/var/control-panel/oauth.sqlite",
    "data/var/cyfs_gateway/config_cache",
    "data/var/cyfs_gateway/*_saved.json",
    "data/home/*/agents/*/.cache",
    "etc/cross_zone_socks*.json",
];

/// What the identity backup made before a reset holds (TODO §3.9).
pub const IDENTITY: &[&str] = &[
    "etc/node_identity.json",
    "etc/zone_document.jwt",
    "etc/*.zone.json",
    "etc/*.zone_lkgs.json",
    "etc/sn_zone_info.json",
    "etc/node_gateway_params.json",
    "etc/.buckycli",
    "local/identity",
    "security",
];

fn glob_component(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, tail)) => {
            name.len() >= head.len() + tail.len() && name.starts_with(head) && name.ends_with(tail)
        }
    }
}

/// `rel` is `pattern` or inside it. One `*` per component, within the component.
pub fn matches(pattern: &str, rel: &str) -> bool {
    let p: Vec<_> = pattern.trim_end_matches('/').split('/').collect();
    let r: Vec<_> = rel.split('/').collect();
    r.len() >= p.len() && p.iter().zip(&r).all(|(p, r)| glob_component(p, r))
}

pub fn is_program(rel: &str) -> bool {
    PROGRAM_PATHS.iter().any(|p| matches(p, rel))
}

pub fn is_machine(rel: &str) -> bool {
    MACHINE.iter().any(|m| matches(m, rel))
}

/// SQLite's shared-memory index is rebuilt from the database and its WAL.
fn sqlite_shm(rel: &str) -> bool {
    rel.ends_with("-shm")
}

/// Inside a full backup.
pub fn included(rel: &str) -> bool {
    TOP.iter().any(|t| matches(t, rel))
        && !is_program(rel)
        && !is_machine(rel)
        && !SKIPPED.iter().any(|s| matches(s, rel))
        && !sqlite_shm(rel)
        && !rel
            .split('/')
            .any(|c| c.starts_with(".node-updater-"))
}

/// What a reset deletes: the data areas with their caches and run state, but
/// not the program files or this computer's files.
pub fn resettable(rel: &str) -> bool {
    TOP.iter().any(|t| matches(t, rel)) && !is_program(rel) && !is_machine(rel)
}

pub fn identity(rel: &str) -> bool {
    IDENTITY.iter().any(|t| matches(t, rel)) && !is_program(rel)
}

/// A relative path whose components stay below their base on every host system.
/// Characters only some systems reject are left to the portable-name rules.
pub fn safe_relative(rel: &str) -> bool {
    !rel.is_empty()
        && rel
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\0'))
}

/// `safe_relative`, and every component is a plain name on this system.
pub fn safe_here(rel: &str) -> bool {
    safe_relative(rel) && (!cfg!(windows) || !rel.contains(['\\', ':']))
}

/// Where `<root>`-relative paths live on this node. `security/...` is the
/// security directory, which may be outside the root.
#[derive(Debug, Clone)]
pub struct Layout {
    pub root: PathBuf,
    pub security: PathBuf,
}

impl Layout {
    pub fn new(root: PathBuf, security: PathBuf) -> Result<Self> {
        if security.starts_with(&root) {
            ensure!(
                security == root.join("security"),
                "a security directory inside the installation must be {}",
                root.join("security").display()
            );
        }
        Ok(Self { root, security })
    }

    pub fn real(&self, rel: &str) -> PathBuf {
        let mut parts = rel.split('/');
        let base = match parts.next() {
            Some("security") => self.security.clone(),
            Some(first) => self.root.join(first),
            None => self.root.clone(),
        };
        parts.fold(base, |p, c| p.join(c))
    }
}

pub struct Found {
    pub rel: String,
    pub path: PathBuf,
    pub meta: fs::Metadata,
}

/// Every entry under `top` (sorted, parents first) for which `keep` holds.
/// Names that are not valid UTF-8 are reported through `bad_name`.
pub fn walk(
    layout: &Layout,
    top: &[&str],
    keep: &dyn Fn(&str) -> bool,
    bad_name: &mut dyn FnMut(String),
    visit: &mut dyn FnMut(Found) -> Result<()>,
) -> Result<()> {
    fn go(
        path: PathBuf,
        rel: String,
        keep: &dyn Fn(&str) -> bool,
        bad_name: &mut dyn FnMut(String),
        visit: &mut dyn FnMut(Found) -> Result<()>,
    ) -> Result<()> {
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        };
        let dir = meta.is_dir();
        visit(Found {
            rel: rel.clone(),
            path: path.clone(),
            meta,
        })?;
        if !dir {
            return Ok(());
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(&path).with_context(|| format!("list {}", path.display()))? {
            let name = entry?.file_name();
            match name.to_str() {
                Some(n) => names.push(n.to_string()),
                None => bad_name(format!("{rel}/{}", name.to_string_lossy())),
            }
        }
        names.sort();
        for name in names {
            let child = format!("{rel}/{name}");
            if keep(&child) {
                go(path.join(&name), child, keep, bad_name, visit)?;
            }
        }
        Ok(())
    }
    for t in top {
        if keep(t) {
            go(layout.real(t), t.to_string(), keep, bad_name, visit)?;
        }
    }
    Ok(())
}

/// The absolute path a persisted `location` names once the installation moved
/// from `from` (as the source system wrote it) to `to`. Either separator is
/// accepted, so a Windows path maps onto a Unix root and back.
pub fn relocate(location: &str, from: &str, to: &Path) -> Option<PathBuf> {
    let norm = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_string();
    let (loc, base) = (norm(location), norm(from));
    let windows = base.len() >= 2 && base.as_bytes()[1] == b':';
    let same = |a: &str, b: &str| {
        if windows {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let rest = if loc.len() == base.len() {
        same(&loc, &base).then_some("")?
    } else if loc.len() > base.len() && loc.as_bytes()[base.len()] == b'/' {
        same(&loc[..base.len()], &base).then(|| &loc[base.len() + 1..])?
    } else {
        return None;
    };
    let mut out = to.to_path_buf();
    for c in rest.split('/').filter(|c| !c.is_empty()) {
        if c == "." || c == ".." {
            return None;
        }
        out.push(c);
    }
    Some(out)
}

/// The written form of `path` for a persisted record on this system.
pub fn native(path: &Path) -> String {
    let s = path.to_string_lossy().to_string();
    #[cfg(windows)]
    return s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s);
    #[cfg(not(windows))]
    s
}

