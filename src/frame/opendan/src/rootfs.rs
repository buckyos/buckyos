//! AgentRoot layout, the identity it belongs to, and its sync from the
//! agent package. Files the agent (or its owner) changed locally are never
//! overwritten by a newer package: the manifest remembers what was
//! installed and from which package, a file is replaced or removed only
//! while it still equals what was installed; `agent.toml` is merged by key.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use libopendan::agent_root::{read_root_identity, read_sync_manifest, SyncEntry as Entry, SyncManifest as Manifest};
pub use libopendan::agent_root::{Origin, RootIdentity, IDENTITY_FILE, SYNC_MANIFEST};
use libopendan::protocol::SkillKind;
use libopendan::state::ROLE_SUPPLEMENT_FILE;
use libopendan::OpenDanError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use toml_edit::{Decor, DocumentMut, Item, Key, TableLike};

/// Next to the AgentRoots: AgentRoots of earlier agents of the same name.
pub const ARCHIVE_DIR: &str = ".archived";

fn is_empty_dir(dir: &Path) -> Result<bool> {
    match fs::read_dir(dir) {
        Ok(mut rd) => Ok(rd.next().is_none()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e).with_context(|| format!("read_dir {}", dir.display())),
    }
}

/// Move the AgentRoot aside without replacing an earlier archive.
fn archive_root(agent_root: &Path, timestamp: u64) -> Result<PathBuf> {
    use std::io::ErrorKind;

    let parent = agent_root.parent().unwrap_or(Path::new("."));
    let archives = parent.join(ARCHIVE_DIR);
    fs::create_dir_all(&archives)?;
    let name = agent_root.file_name().map(|n| n.to_string_lossy()).unwrap_or("agent".into());
    let stem = format!("{name}-{timestamp}");
    let mut target = archives.join(&stem);
    let mut suffix = 0u64;
    loop {
        match libopendan::fsutil::publish_dir(agent_root, &target) {
            Ok(true) => return Ok(target),
            Ok(false) => {}
            Err(libopendan::OpenDanError::Io { source, .. })
                if matches!(source.kind(), ErrorKind::ResourceBusy | ErrorKind::CrossesDevices) =>
            {
                // A bind mount stays in place. Reserve an empty destination before copying into it.
                match fs::create_dir(&target) {
                    Ok(()) => {
                        archive_by_copy(agent_root, &target)?;
                        return Ok(target);
                    }
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.into()),
                }
            }
            Err(e) => return Err(e.into()),
        }
        suffix += 1;
        target = archives.join(format!("{stem}-{suffix}"));
    }
}

fn archive_by_copy(agent_root: &Path, target: &Path) -> std::io::Result<()> {
    copy_tree(agent_root, target)?;
    for entry in fs::read_dir(agent_root)? {
        let path = entry?.path();
        if fs::symlink_metadata(&path)?.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Copies a directory tree without following symlinks (they are copied as links).
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&src, &dst)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(&src)?, &dst)?;
            #[cfg(not(unix))]
            fs::copy(&src, &dst).map(|_| ())?;
        } else {
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Claim a new or hand-prepared AgentRoot. A conflicting identity moves the old root into
/// `<parent>/.archived/<name>-<ms>`, with a numeric suffix if that name is occupied. An identity
/// record that cannot be read stops the claim and leaves the AgentRoot as it is.
pub fn claim(agent_root: &Path, identity: &RootIdentity) -> Result<Option<PathBuf>> {
    let path = agent_root.join(IDENTITY_FILE);
    let mut archived = None;
    if !is_empty_dir(agent_root)? {
        let stored = read_root_identity(agent_root).map_err(|e| match e {
            OpenDanError::Json { .. } => anyhow::Error::new(e).context(format!(
                "{} is damaged; repair or remove it by hand (without it the AgentRoot is taken as it is)",
                path.display()
            )),
            e => e.into(),
        })?;
        match stored {
            None => {}
            Some(stored) if stored.same_agent(identity) => {
                if stored.agent_doc_object_id.is_some() || identity.agent_doc_object_id.is_none() {
                    return Ok(None);
                }
            }
            Some(stored) => {
                let target = archive_root(agent_root, libopendan::now_ms())
                    .with_context(|| format!("archive {}", agent_root.display()))?;
                log::warn!(
                    "rootfs: {} belonged to {} ({:?}); archived to {}",
                    agent_root.display(),
                    stored.agent_did,
                    stored.agent_doc_object_id.map(|o| o.to_string()),
                    target.display()
                );
                archived = Some(target);
            }
        }
    }
    ensure_layout(agent_root)?;
    libopendan::fsutil::atomic_replace_json(&path, identity)
        .with_context(|| format!("write {}", path.display()))?;
    Ok(archived)
}

/// The owner's supplement to the role, read by the behavior catalog after
/// `role.md`. Empty: no file.
pub fn write_role_supplement(agent_root: &Path, text: &str) -> Result<()> {
    let path = agent_root.join(ROLE_SUPPLEMENT_FILE);
    let text = text.trim();
    if text.is_empty() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("remove {}", path.display()))
            }
            _ => Ok(()),
        };
    }
    if fs::read_to_string(&path).is_ok_and(|cur| cur == format!("{text}\n")) {
        return Ok(());
    }
    libopendan::fsutil::atomic_replace(&path, format!("{text}\n").as_bytes())
        .with_context(|| format!("write {}", path.display()))
}

/// The template's packages as deployed for the Agent: its `agent` sub package and, when the template has one, its
/// `agent_skills` sub package. Without `agent_skills` the files an earlier one brought are removed like any other
/// file the template dropped.
#[derive(Debug, Clone, Copy)]
pub struct Packages<'a> {
    pub agent: &'a Path,
    pub skills: Option<&'a Path>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptReason {
    /// The template changed the file and the Agent changed it too.
    Modified,
    /// The template dropped the file; the Agent changed it, so it stays as the Agent's own.
    ModifiedRemoved,
    /// An installed skill package owns it.
    SkillPackage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub path: String,
    /// `agent.toml`: keys the template changed that keep the Agent's own value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<KeptReason>,
}

/// What a sync from the template's packages does to the AgentRoot. `kept` lists only files whose template change
/// does not reach the Agent; a file only the Agent changed is `unchanged`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlan {
    pub added: Vec<PlanItem>,
    pub updated: Vec<PlanItem>,
    pub kept: Vec<PlanItem>,
    pub removed: Vec<PlanItem>,
    pub unchanged: usize,
}

impl SyncPlan {
    pub fn summary(&self) -> String {
        format!(
            "added={} updated={} kept={} removed={} unchanged={}",
            self.added.len(),
            self.updated.len(),
            self.kept.len(),
            self.removed.len(),
            self.unchanged
        )
    }

    fn push(&mut self, path: &str, action: Action) {
        let item = |kept_keys: Vec<String>, reason: Option<KeptReason>| PlanItem {
            path: path.to_string(),
            kept_keys,
            reason,
        };
        match action {
            Action::Added => self.added.push(item(Vec::new(), None)),
            Action::Updated(keys) => self.updated.push(item(keys, None)),
            Action::Kept(reason, keys) => self.kept.push(item(keys, Some(reason))),
            Action::Removed => self.removed.push(item(Vec::new(), None)),
            Action::Unchanged => self.unchanged += 1,
        }
    }
}

enum Action {
    Added,
    Updated(Vec<String>),
    Kept(KeptReason, Vec<String>),
    Removed,
    Unchanged,
}

pub fn ensure_layout(agent_root: &Path) -> Result<()> {
    for rel in LAYOUT {
        let dir = agent_root.join(rel);
        fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    }
    Ok(())
}

const LAYOUT: [&str; 12] = ["", ".meta", "behaviors", "cmd_skills", "plan_skills", "goal_skills", "goal_checks", "skills_drafts", "tools", "memory", "workspace", "sessions"];

fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sha256_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    Ok(sha256_bytes(&bytes))
}

fn read_opt(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("read_dir {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let ty = entry.file_type()?;
        if ty.is_symlink() {
            log::warn!("rootfs: skip package symlink {}", path.display());
        } else if ty.is_dir() {
            collect(&path, out)?;
        } else if ty.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn rel_key(root: &Path, path: &Path) -> Result<String> {
    Ok(path
        .strip_prefix(root)?
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/"))
}

fn copy(source: &Path, target: &Path) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    fs::copy(source, target)
        .with_context(|| format!("copy {} -> {}", source.display(), target.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perm = fs::metadata(source)?.permissions();
        perm.set_mode(perm.mode() | 0o200);
        fs::set_permissions(target, perm)?;
    }
    Ok(())
}

/// Removes a file the template dropped and the directories it leaves empty, never a directory of the layout.
fn remove(agent_root: &Path, key: &str) -> Result<()> {
    let target = agent_root.join(key);
    fs::remove_file(&target).with_context(|| format!("remove {}", target.display()))?;
    let mut dir = target.parent();
    while let Some(d) = dir {
        let rel = rel_key(agent_root, d).unwrap_or_default();
        if rel.is_empty() || LAYOUT.contains(&rel.as_str()) || !is_empty_dir(d)? {
            break;
        }
        fs::remove_dir(d).with_context(|| format!("remove {}", d.display()))?;
        dir = d.parent();
    }
    Ok(())
}

/// The manifest is the Loader's only persistent state of its own: it is
/// written with a real fsync and a damaged one, or one of another version,
/// stops the start instead of being taken for an empty one (which would
/// overwrite local changes).
fn load_manifest(path: &Path) -> Result<Manifest> {
    match read_sync_manifest(path) {
        Ok(manifest) => Ok(manifest.unwrap_or_else(Manifest::empty)),
        Err(e @ OpenDanError::Json { .. }) => Err(anyhow::Error::new(e).context(format!(
            "{} is damaged; repair or remove it by hand (removing it makes the next sync keep every file that differs from the package)",
            path.display()
        ))),
        Err(e) => Err(e.into()),
    }
}

fn save_manifest(path: &Path, manifest: &Manifest) -> Result<()> {
    libopendan::fsutil::atomic_replace_json(path, manifest)
        .with_context(|| format!("write {}", path.display()))
}

/// Paths an installed skill package owns (`cmd_skills/<name>/`): a sync neither replaces nor removes them.
fn skill_owned(agent_root: &Path) -> Result<Vec<String>> {
    if !agent_root.join(".meta").is_dir() {
        return Ok(Vec::new());
    }
    Ok(libopendan::skills::installed_paths(agent_root)?)
}

fn owned_by(owned: &[String], key: &str) -> bool {
    owned.iter().any(|p| key == p || (p.ends_with('/') && key.starts_with(p.as_str())))
}

/// One file of a package against the AgentRoot: replaced only while it still equals what was installed.
fn sync_file(
    agent_root: &Path,
    key: &str,
    source: &Path,
    origin: Origin,
    previous: Option<&Entry>,
    apply: bool,
) -> Result<(Action, Entry)> {
    let source_hash = sha256_file(source)?;
    if key == AGENT_TOML && origin == Origin::Agent {
        if let Some(merged) = merge_agent_toml(agent_root, source, &source_hash, previous, apply)? {
            return Ok(merged);
        }
    }
    let target = agent_root.join(key);
    let existing = target.is_file().then(|| sha256_file(&target)).transpose()?;
    // A merged `agent.toml` holds the Agent's own values: never replaced as a whole.
    let untouched = match (existing.as_deref(), previous) {
        (None, _) => true,
        (Some(cur), Some(p)) => cur == p.installed_sha256 && (key != AGENT_TOML || p.installed_sha256 == p.source_sha256),
        (Some(cur), None) => cur == source_hash,
    };
    let template_changed = previous.is_none_or(|p| p.source_sha256 != source_hash);
    let action = match (&existing, untouched) {
        (None, _) => Action::Added,
        (Some(cur), true) if *cur != source_hash => Action::Updated(Vec::new()),
        (Some(_), true) => Action::Unchanged,
        (Some(_), false) if template_changed => Action::Kept(KeptReason::Modified, Vec::new()),
        (Some(_), false) => Action::Unchanged,
    };
    if apply && matches!(action, Action::Added | Action::Updated(_)) {
        copy(source, &target)?;
    }
    if apply && key == AGENT_TOML && origin == Origin::Agent && untouched {
        write_base(agent_root, &fs::read_to_string(source).with_context(|| format!("read {}", source.display()))?)?;
    }
    let installed_sha256 = match (untouched, previous) {
        (true, _) => source_hash.clone(),
        (false, Some(p)) => p.installed_sha256.clone(),
        (false, None) => source_hash.clone(),
    };
    Ok((action, Entry { source_sha256: source_hash, installed_sha256, origin }))
}

fn run(agent_root: &Path, packages: Packages, apply: bool) -> Result<SyncPlan> {
    let mut sources: BTreeMap<String, (PathBuf, Origin)> = BTreeMap::new();
    for (origin, root) in [(Origin::Agent, Some(packages.agent)), (Origin::AgentSkills, packages.skills)] {
        let Some(root) = root else { continue };
        if !root.is_dir() {
            bail!("agent package directory {} does not exist", root.display());
        }
        let mut files = Vec::new();
        collect(root, &mut files)?;
        for source in files {
            let key = rel_key(root, &source)?;
            if key.starts_with(".meta/") {
                continue;
            }
            sources.insert(key, (source, origin));
        }
    }
    let manifest_path = agent_root.join(SYNC_MANIFEST);
    let mut manifest = load_manifest(&manifest_path)?;
    let owned = skill_owned(agent_root)?;
    let mut plan = SyncPlan::default();
    for (key, (source, origin)) in &sources {
        if owned_by(&owned, key) {
            let changed = match manifest.files.get(key) {
                Some(p) => p.source_sha256 != sha256_file(source)?,
                None => true,
            };
            plan.push(key, if changed { Action::Kept(KeptReason::SkillPackage, Vec::new()) } else { Action::Unchanged });
            continue;
        }
        let (action, entry) = sync_file(agent_root, key, source, *origin, manifest.files.get(key), apply)?;
        plan.push(key, action);
        manifest.files.insert(key.clone(), entry);
    }
    let dropped: Vec<String> = manifest
        .files
        .iter()
        .filter(|(key, _)| !sources.contains_key(*key))
        .map(|(key, _)| key.clone())
        .collect();
    for key in dropped {
        let entry = manifest.files.remove(&key).expect("listed");
        if owned_by(&owned, &key) {
            continue;
        }
        let target = agent_root.join(&key);
        match target.is_file().then(|| sha256_file(&target)).transpose()? {
            None => {}
            Some(cur) if cur == entry.installed_sha256 => {
                if apply {
                    remove(agent_root, &key)?;
                }
                plan.push(&key, Action::Removed);
            }
            Some(_) => plan.push(&key, Action::Kept(KeptReason::ModifiedRemoved, Vec::new())),
        }
    }
    if apply {
        save_manifest(&manifest_path, &manifest)?;
    }
    Ok(plan)
}

/// Syncs the AgentRoot from the template's packages: new files are copied, files the Agent left untouched follow
/// the template, files the template dropped are removed while untouched, `agent.toml` is merged by key, and files
/// the Agent changed or an installed skill package owns stay.
pub fn sync(agent_root: &Path, packages: Packages) -> Result<SyncPlan> {
    run(agent_root, packages, true)
}

/// What [`sync`] would do, without changing anything.
pub fn plan(agent_root: &Path, packages: Packages) -> Result<SyncPlan> {
    run(agent_root, packages, false)
}

// ---------------------------------------------------------------------------
// agent.toml
// ---------------------------------------------------------------------------

const AGENT_TOML: &str = "agent.toml";
/// The template's text of `agent.toml` the AgentRoot was last synced from: the base of the next key merge.
pub const TOML_BASE: &str = ".meta/rootfs_base/agent.toml";

fn write_base(agent_root: &Path, text: &str) -> Result<()> {
    let path = agent_root.join(TOML_BASE);
    if read_opt(&path)?.as_deref() == Some(text) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    libopendan::fsutil::atomic_replace(&path, text.as_bytes()).with_context(|| format!("write {}", path.display()))
}

type Leaves = BTreeMap<Vec<String>, toml::Value>;

fn leaves(table: &toml::Table, prefix: &mut Vec<String>, out: &mut Leaves) {
    for (key, value) in table {
        prefix.push(key.clone());
        match value {
            toml::Value::Table(t) => leaves(t, prefix, out),
            other => {
                out.insert(prefix.clone(), other.clone());
            }
        }
        prefix.pop();
    }
}

fn leaves_of(table: &toml::Table) -> Leaves {
    let mut out = Leaves::new();
    leaves(table, &mut Vec::new(), &mut out);
    out
}

fn differing(a: &Leaves, b: &Leaves) -> BTreeSet<Vec<String>> {
    a.keys()
        .chain(b.keys())
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect()
}

fn set_path(table: &mut toml::Table, path: &[String], value: toml::Value) {
    let (last, parents) = path.split_last().expect("a leaf has a key");
    let mut at = table;
    for key in parents {
        let slot = at.entry(key.clone()).or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if !slot.is_table() {
            *slot = toml::Value::Table(toml::Table::new());
        }
        at = slot.as_table_mut().expect("a table");
    }
    at.insert(last.clone(), value);
}

fn remove_path(table: &mut toml::Table, path: &[String]) {
    let (last, parents) = path.split_last().expect("a leaf has a key");
    let mut at = table;
    for key in parents {
        match at.get_mut(key).and_then(toml::Value::as_table_mut) {
            Some(next) => at = next,
            None => return,
        }
    }
    at.remove(last);
}

struct TomlMerge {
    /// `None`: the Agent's file already is the merge.
    text: Option<String>,
    applied: Vec<String>,
    kept: Vec<String>,
}

const MERGE_HEADER: &str = "# The template's agent.toml with this Agent's own values for: ";
const MERGE_HEADER_BASE: &str = "# The template's text: ";

/// The Agent's text without the header an earlier merge put on top of it.
fn without_header(text: &str) -> &str {
    let mut rest = text;
    for line in [MERGE_HEADER, MERGE_HEADER_BASE] {
        if rest.starts_with(line) {
            rest = rest.split_once('\n').map_or("", |(_, r)| r);
        }
    }
    rest
}

fn edit_leaf<'a>(root: &'a dyn TableLike, path: &[String]) -> Option<(&'a Key, &'a Item)> {
    let (last, parents) = path.split_last()?;
    let mut at = root;
    for key in parents {
        at = at.get(key)?.as_table_like()?;
    }
    at.get_key_value(last)
}

fn decor_text(d: &Decor) -> (Option<&str>, Option<&str>) {
    (d.prefix().and_then(|r| r.as_str()), d.suffix().and_then(|r| r.as_str()))
}

fn same_decor(a: &Decor, b: &Decor) -> bool {
    decor_text(a) == decor_text(b)
}

/// The comments around a value, or above the first table of an array of tables.
fn item_decor(item: &Item) -> Option<&Decor> {
    match item {
        Item::Value(v) => Some(v.decor()),
        Item::ArrayOfTables(a) => a.get(0).map(toml_edit::Table::decor),
        _ => None,
    }
}

fn item_decor_mut(item: &mut Item) -> Option<&mut Decor> {
    match item {
        Item::Value(v) => Some(v.decor_mut()),
        Item::ArrayOfTables(a) => a.get_mut(0).map(toml_edit::Table::decor_mut),
        _ => None,
    }
}

/// Tables moved from the Agent's document take their place from where they are put.
fn unplace(item: &mut Item) {
    let tables: Vec<&mut toml_edit::Table> = match item {
        Item::Table(t) => vec![t],
        Item::ArrayOfTables(a) => a.iter_mut().collect(),
        _ => return,
    };
    for table in tables {
        table.set_position(None);
        for (_, child) in table.iter_mut() {
            unplace(child);
        }
    }
}

fn insert_formatted(at: &mut dyn TableLike, key: &Key, item: Item) {
    at.insert(key.get(), item);
    if let Some(mut k) = at.key_mut(key.get()) {
        *k.leaf_decor_mut() = key.leaf_decor().clone();
        *k.dotted_decor_mut() = key.dotted_decor().clone();
    }
}

/// Puts the Agent's value of `path` into the template's document. Missing tables on the way are the Agent's (without
/// their other keys); the comments around the key and value stay the template's unless the Agent changed them.
fn put_edit_leaf(merged: &mut DocumentMut, local: &DocumentMut, base: &DocumentMut, path: &[String]) -> Option<()> {
    let (last, parents) = path.split_last()?;
    let mut at: &mut dyn TableLike = merged.as_table_mut();
    let mut from: &dyn TableLike = local.as_table();
    for name in parents {
        let (key, parent) = from.get_key_value(name)?;
        from = parent.as_table_like()?;
        if !at.get(name).is_some_and(Item::is_table_like) {
            let mut fresh = parent.clone();
            fresh.as_table_like_mut()?.clear();
            unplace(&mut fresh);
            insert_formatted(at, key, fresh);
        }
        at = at.get_mut(name)?.as_table_like_mut()?;
    }
    let (key, item) = from.get_key_value(last)?;
    let mut value = item.clone();
    unplace(&mut value);
    let Some((mut template_key, template_item)) = at.get_key_value_mut(last) else {
        insert_formatted(at, key, value);
        return Some(());
    };
    let base_leaf = edit_leaf(base.as_table(), path);
    if !base_leaf.is_some_and(|(base_key, _)| same_decor(base_key.leaf_decor(), key.leaf_decor())) {
        *template_key.leaf_decor_mut() = key.leaf_decor().clone();
    }
    let base_decor = base_leaf.and_then(|(_, i)| item_decor(i));
    if let (Some(own), Some(template), Some(base)) = (item_decor(item), item_decor(template_item), base_decor) {
        if same_decor(own, base) && item.is_value() == template_item.is_value() {
            *item_decor_mut(&mut value).expect("the same kind") = template.clone();
        }
    }
    *template_item = value;
    Some(())
}

fn remove_edit_leaf(merged: &mut DocumentMut, path: &[String]) {
    let (last, parents) = path.split_last().expect("a leaf has a key");
    let mut at: &mut dyn TableLike = merged.as_table_mut();
    for key in parents {
        match at.get_mut(key).and_then(Item::as_table_like_mut) {
            Some(next) => at = next,
            None => return,
        }
    }
    at.remove(last);
}

/// The merge as text: the template's document, its layout and comments included, with the Agent's own keys put in.
fn render_merge(base: &str, local: &str, template: &str, own: &BTreeSet<Vec<String>>) -> Option<String> {
    let base: DocumentMut = base.parse().ok()?;
    let local: DocumentMut = without_header(local).parse().ok()?;
    let mut merged: DocumentMut = template.parse().ok()?;
    for path in own {
        if edit_leaf(local.as_table(), path).is_some() {
            put_edit_leaf(&mut merged, &local, &base, path)?;
        } else {
            remove_edit_leaf(&mut merged, path);
        }
    }
    Some(merged.to_string())
}

/// Three-way merge by key: keys the Agent changed since `base` keep its values, every other key is the template's.
/// The text is the template's with the Agent's keys put in. `None` when one of the texts is not TOML.
fn merge_toml(base: &str, local: &str, template: &str) -> Option<TomlMerge> {
    let base_t: toml::Table = toml::from_str(base).ok()?;
    let local_t: toml::Table = toml::from_str(local).ok()?;
    let template_t: toml::Table = toml::from_str(template).ok()?;
    let (base_l, local_l, template_l) = (leaves_of(&base_t), leaves_of(&local_t), leaves_of(&template_t));
    let own = differing(&base_l, &local_l);
    let changed = differing(&base_l, &template_l);
    let mut merged = template_t.clone();
    for path in &own {
        match local_l.get(path) {
            Some(value) => set_path(&mut merged, path, value.clone()),
            None => remove_path(&mut merged, path),
        }
    }
    let show = |paths: Vec<&Vec<String>>| paths.into_iter().map(|p| p.join(".")).collect::<Vec<_>>();
    let text = if merged == local_t {
        None
    } else if merged == template_t {
        Some(template.to_string())
    } else {
        let names = show(own.iter().collect()).join(", ").replace(char::is_control, " ");
        let body = match render_merge(base, local, template, &own) {
            Some(text) if toml::from_str::<toml::Table>(&text).is_ok_and(|t| t == merged) => text,
            _ => {
                log::warn!("rootfs: agent.toml merge could not keep the template's layout; written plain");
                toml::to_string(&merged).ok()?
            }
        };
        Some(format!("{MERGE_HEADER}{names}.\n{MERGE_HEADER_BASE}{TOML_BASE}\n{body}"))
    };
    Some(TomlMerge {
        text,
        applied: show(changed.difference(&own).collect()),
        kept: show(changed.intersection(&own).collect()),
    })
}

/// `agent.toml` is merged by key once the template's previous text is known (kept at [`TOML_BASE`]; the current
/// one when the template did not change it). `None`: synced like any other file.
fn merge_agent_toml(
    agent_root: &Path,
    source: &Path,
    source_hash: &str,
    previous: Option<&Entry>,
    apply: bool,
) -> Result<Option<(Action, Entry)>> {
    let target = agent_root.join(AGENT_TOML);
    let Some(local) = read_opt(&target)? else { return Ok(None) };
    let template = fs::read_to_string(source).with_context(|| format!("read {}", source.display()))?;
    let base = match read_opt(&agent_root.join(TOML_BASE))? {
        Some(base) => base,
        None if previous.is_some_and(|p| p.source_sha256 == source_hash) => template.clone(),
        None => return Ok(None),
    };
    let Some(merge) = merge_toml(&base, &local, &template) else {
        log::warn!("rootfs: {} is not TOML on one side; synced as a whole file", target.display());
        return Ok(None);
    };
    let action = match (merge.applied.is_empty(), merge.kept.is_empty()) {
        (true, true) => Action::Unchanged,
        (true, false) => Action::Kept(KeptReason::Modified, merge.kept),
        (false, _) => Action::Updated(merge.kept),
    };
    let installed = merge.text.as_deref().unwrap_or(&local);
    if apply {
        if let Some(text) = &merge.text {
            libopendan::fsutil::atomic_replace(&target, text.as_bytes())
                .with_context(|| format!("write {}", target.display()))?;
        }
        write_base(agent_root, &template)?;
    }
    Ok(Some((
        action,
        Entry {
            source_sha256: source_hash.to_string(),
            installed_sha256: sha256_bytes(installed.as_bytes()),
            origin: Origin::Agent,
        },
    )))
}

// ---------------------------------------------------------------------------
// built-in skills
// ---------------------------------------------------------------------------

static PACKAGES: std::sync::Mutex<BTreeMap<PathBuf, (PathBuf, Option<PathBuf>)>> =
    std::sync::Mutex::new(BTreeMap::new());

/// The packages the Loader synced `agent_root` from, for [`restore_builtin_skill`].
pub fn register_packages(agent_root: &Path, packages: Packages) {
    PACKAGES.lock().expect("packages").insert(
        agent_root.to_path_buf(),
        (packages.agent.to_path_buf(), packages.skills.map(Path::to_path_buf)),
    );
}

/// After an installed skill package that replaced a skill of the template is removed: the template's copy of
/// `<kind dir>/<name>/` comes back from the Agent's packages at once. `false`: the template has no such skill, the
/// Loader runs without a package, or a skill package still owns it.
pub fn restore_builtin_skill(agent_root: &Path, kind: SkillKind, name: &str) -> Result<bool> {
    let Some((agent, skills)) = PACKAGES.lock().expect("packages").get(agent_root).cloned() else {
        return Ok(false);
    };
    let dir = format!("{}/{name}", kind.dir());
    if owned_by(&skill_owned(agent_root)?, &format!("{dir}/")) {
        return Ok(false);
    }
    let mut sources: BTreeMap<String, (PathBuf, Origin)> = BTreeMap::new();
    for (origin, root) in [(Origin::Agent, Some(agent)), (Origin::AgentSkills, skills)] {
        let Some(root) = root else { continue };
        let at = root.join(&dir);
        if !at.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect(&at, &mut files)?;
        for source in files {
            sources.insert(rel_key(&root, &source)?, (source, origin));
        }
    }
    if sources.is_empty() {
        return Ok(false);
    }
    let manifest_path = agent_root.join(SYNC_MANIFEST);
    let mut manifest = load_manifest(&manifest_path)?;
    for (key, (source, origin)) in &sources {
        let (_, entry) = sync_file(agent_root, key, source, *origin, manifest.files.get(key), true)?;
        manifest.files.insert(key.clone(), entry);
    }
    save_manifest(&manifest_path, &manifest)?;
    log::info!("rootfs: {dir} restored from the template ({} files)", sources.len());
    Ok(true)
}

/// `opendan rootfs-plan --agent-root <dir> --package <dir> [--skills-package <dir>]`: what a sync from these
/// packages would do to the AgentRoot, as JSON (`SyncPlan`).
pub fn plan_main(args: &[String]) -> i32 {
    let mut agent_root = None;
    let mut package = None;
    let mut skills = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let slot = match arg.as_str() {
            "--agent-root" => &mut agent_root,
            "--package" => &mut package,
            "--skills-package" => &mut skills,
            other => {
                eprintln!("opendan rootfs-plan: unknown argument {other}");
                return 2;
            }
        };
        *slot = it.next().map(PathBuf::from);
    }
    let (Some(agent_root), Some(package)) = (agent_root, package) else {
        eprintln!("usage: opendan rootfs-plan --agent-root <dir> --package <dir> [--skills-package <dir>]");
        return 2;
    };
    match plan(&agent_root, Packages { agent: &package, skills: skills.as_deref() }) {
        Ok(plan) => {
            println!("{}", serde_json::to_string(&plan).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("opendan rootfs-plan: {e:#}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sync_agent(pkg: &Path, root: &Path) -> SyncPlan {
        sync(root, Packages { agent: pkg, skills: None }).unwrap()
    }

    fn paths(items: &[PlanItem]) -> Vec<&str> {
        items.iter().map(|i| i.path.as_str()).collect()
    }

    #[test]
    fn package_updates_reach_untouched_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let (pkg, root) = (dir.path().join("pkg"), dir.path().join("root"));
        fs::create_dir_all(pkg.join("behaviors")).unwrap();
        fs::write(pkg.join("role.md"), "role v1").unwrap();
        fs::write(pkg.join("behaviors/do.toml"), "v1").unwrap();
        ensure_layout(&root).unwrap();
        let r = sync_agent(&pkg, &root);
        assert_eq!((r.added.len(), r.updated.len(), r.kept.len()), (2, 0, 0));

        fs::write(root.join("role.md"), "my own role").unwrap();
        fs::write(pkg.join("role.md"), "role v2").unwrap();
        fs::write(pkg.join("behaviors/do.toml"), "v2").unwrap();
        let r = sync_agent(&pkg, &root);
        assert_eq!((paths(&r.updated), paths(&r.kept)), (vec!["behaviors/do.toml"], vec!["role.md"]));
        assert_eq!(r.kept[0].reason, Some(KeptReason::Modified));
        assert_eq!(fs::read_to_string(root.join("role.md")).unwrap(), "my own role");
        assert_eq!(fs::read_to_string(root.join("behaviors/do.toml")).unwrap(), "v2");
        // Still preserved on the next start, and files the agent created
        // itself are never touched.
        fs::create_dir_all(root.join("cmd_skills/mine")).unwrap();
        fs::write(root.join("cmd_skills/mine/SKILL.md"), "x").unwrap();
        let r = sync_agent(&pkg, &root);
        assert_eq!((r.unchanged, r.kept.len()), (2, 0));
        assert_eq!(fs::read_to_string(root.join("role.md")).unwrap(), "my own role");
        assert!(root.join("cmd_skills/mine/SKILL.md").is_file());
    }

    #[test]
    fn a_file_prepared_by_hand_is_never_taken_for_the_templates() {
        let dir = tempfile::tempdir().unwrap();
        let (pkg, root) = (dir.path().join("pkg"), dir.path().join("root"));
        fs::create_dir_all(&pkg).unwrap();
        fs::write(pkg.join("role.md"), "role v1").unwrap();
        ensure_layout(&root).unwrap();
        fs::write(root.join("role.md"), "by hand").unwrap();
        for _ in 0..2 {
            sync_agent(&pkg, &root);
            assert_eq!(fs::read_to_string(root.join("role.md")).unwrap(), "by hand");
        }
    }

    #[test]
    fn a_new_package_keeps_what_was_changed_before_the_first_sync() {
        let dir = tempfile::tempdir().unwrap();
        let (pkg, next, root) = (dir.path().join("pkg"), dir.path().join("next"), dir.path().join("root"));
        for (package, version) in [(&pkg, "v1"), (&next, "v2")] {
            fs::create_dir_all(package).unwrap();
            fs::write(package.join("role.md"), format!("role {version}")).unwrap();
            fs::write(package.join("self.md"), format!("self {version}")).unwrap();
        }
        ensure_layout(&root).unwrap();
        fs::write(root.join("role.md"), "by hand").unwrap();
        sync_agent(&pkg, &root);

        let r = sync_agent(&next, &root);
        assert_eq!(fs::read_to_string(root.join("role.md")).unwrap(), "by hand");
        assert_eq!(fs::read_to_string(root.join("self.md")).unwrap(), "self v2");
        assert_eq!((paths(&r.kept), paths(&r.updated)), (vec!["role.md"], vec!["self.md"]));
        assert_eq!(r.kept[0].reason, Some(KeptReason::Modified));
    }

    #[test]
    fn files_the_template_dropped_go_unless_the_agent_changed_them() {
        let dir = tempfile::tempdir().unwrap();
        let (pkg, skills, root) = (dir.path().join("pkg"), dir.path().join("skills"), dir.path().join("root"));
        fs::create_dir_all(pkg.join("cmd_skills/old/references")).unwrap();
        fs::create_dir_all(skills.join("cmd_skills/extra")).unwrap();
        fs::write(pkg.join("role.md"), "role").unwrap();
        fs::write(pkg.join("cmd_skills/old/SKILL.md"), "old").unwrap();
        fs::write(pkg.join("cmd_skills/old/references/more.md"), "more").unwrap();
        fs::write(pkg.join("self.md"), "self").unwrap();
        fs::write(skills.join("cmd_skills/extra/SKILL.md"), "extra").unwrap();
        ensure_layout(&root).unwrap();
        sync(&root, Packages { agent: &pkg, skills: Some(&skills) }).unwrap();
        fs::write(root.join("self.md"), "my self").unwrap();
        fs::write(root.join("notes.md"), "the agent's own").unwrap();

        fs::remove_dir_all(pkg.join("cmd_skills/old")).unwrap();
        fs::remove_file(pkg.join("self.md")).unwrap();
        // The agent package alone does not remove what the skills package brought.
        let before = plan(&root, Packages { agent: &pkg, skills: Some(&skills) }).unwrap();
        assert_eq!(paths(&before.removed), vec!["cmd_skills/old/SKILL.md", "cmd_skills/old/references/more.md"]);
        assert_eq!(paths(&before.kept), vec!["self.md"]);
        assert_eq!(before.kept[0].reason, Some(KeptReason::ModifiedRemoved));
        assert!(root.join("cmd_skills/old/SKILL.md").is_file(), "a plan changes nothing");
        let r = sync(&root, Packages { agent: &pkg, skills: Some(&skills) }).unwrap();
        assert_eq!(r, before);
        assert!(!root.join("cmd_skills/old").exists(), "the emptied directory goes too");
        assert!(root.join("cmd_skills").is_dir() && root.join("cmd_skills/extra/SKILL.md").is_file());
        assert_eq!(fs::read_to_string(root.join("self.md")).unwrap(), "my self");
        assert!(root.join("notes.md").is_file());
        // No longer the template's: a later template bringing it back keeps the agent's.
        fs::write(pkg.join("self.md"), "self v2").unwrap();
        let r = sync_agent(&pkg, &root);
        assert_eq!(fs::read_to_string(root.join("self.md")).unwrap(), "my self");
        // A template without the skills package drops what it brought.
        assert_eq!(paths(&r.removed), vec!["cmd_skills/extra/SKILL.md"]);
        assert!(!root.join("cmd_skills/extra").exists());
    }

    #[test]
    fn an_older_manifest_stops_the_sync() {
        let dir = tempfile::tempdir().unwrap();
        let (pkg, root) = (dir.path().join("pkg"), dir.path().join("root"));
        fs::create_dir_all(&pkg).unwrap();
        fs::write(pkg.join("role.md"), "role").unwrap();
        ensure_layout(&root).unwrap();
        fs::write(root.join("gone.md"), "x").unwrap();
        let hash = sha256_bytes(b"x");
        let older = serde_json::json!({ "version": 1, "files": { "gone.md": { "source_sha256": hash, "installed_sha256": hash } } }).to_string();
        fs::write(root.join(SYNC_MANIFEST), &older).unwrap();
        let err = format!("{:#}", sync(&root, Packages { agent: &pkg, skills: None }).unwrap_err());
        assert!(err.contains("found version 1, expected version 2") && err.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT), "{err}");
        assert!(root.join("gone.md").is_file() && !root.join("role.md").exists());
        assert_eq!(fs::read_to_string(root.join(SYNC_MANIFEST)).unwrap(), older, "the manifest is left as it is");
        // Version 2 entries carry their origin.
        let unmarked = serde_json::json!({ "version": 2, "files": { "gone.md": { "source_sha256": hash, "installed_sha256": hash } } }).to_string();
        fs::write(root.join(SYNC_MANIFEST), unmarked).unwrap();
        assert!(sync(&root, Packages { agent: &pkg, skills: None }).is_err());
    }

    #[test]
    fn agent_toml_is_merged_by_key() {
        let dir = tempfile::tempdir().unwrap();
        let (pkg, root) = (dir.path().join("pkg"), dir.path().join("root"));
        fs::create_dir_all(&pkg).unwrap();
        let v1 = "# the template\n[loader]\nidle_unload_secs = 900\nwebui = true\n\n[runtime]\nlanguage = \"en\"\n";
        fs::write(pkg.join("agent.toml"), v1).unwrap();
        ensure_layout(&root).unwrap();
        sync_agent(&pkg, &root);
        assert_eq!(fs::read_to_string(root.join(TOML_BASE)).unwrap(), v1);

        // Untouched: the template's text, comments and all.
        let v2 = "# the template v2\n[loader]\nidle_unload_secs = 600\nwebui = true\n\n[runtime]\nlanguage = \"en\"\n";
        fs::write(pkg.join("agent.toml"), v2).unwrap();
        let r = sync_agent(&pkg, &root);
        assert_eq!(paths(&r.updated), vec!["agent.toml"]);
        assert_eq!(fs::read_to_string(root.join("agent.toml")).unwrap(), v2);

        // The agent's own value of one key stays; the template's other changes arrive.
        fs::write(root.join("agent.toml"), v2.replace("language = \"en\"", "language = \"zh\"")).unwrap();
        let v3 = "# the template v3\n[loader]\n# seconds before an idle Agent unloads\nidle_unload_secs = 300\nwebui = false\n\n[runtime]\nlanguage = \"fr\"\n\n[loader.goals]\nenabled = false\n";
        fs::write(pkg.join("agent.toml"), v3).unwrap();
        let planned = plan(&root, Packages { agent: &pkg, skills: None }).unwrap();
        assert_eq!(paths(&planned.updated), vec!["agent.toml"]);
        assert_eq!(planned.updated[0].kept_keys, vec!["runtime.language".to_string()]);
        let r = sync_agent(&pkg, &root);
        assert_eq!(r, planned);
        let merged: toml::Table = toml::from_str(&fs::read_to_string(root.join("agent.toml")).unwrap()).unwrap();
        assert_eq!(merged["runtime"]["language"].as_str(), Some("zh"));
        assert_eq!(merged["loader"]["idle_unload_secs"].as_integer(), Some(300));
        assert_eq!(merged["loader"]["webui"].as_bool(), Some(false));
        assert_eq!(merged["loader"]["goals"]["enabled"].as_bool(), Some(false));
        let text = fs::read_to_string(root.join("agent.toml")).unwrap();
        assert!(text.contains("# the template v3\n[loader]\n# seconds before an idle Agent unloads\nidle_unload_secs = 300\n"), "{text}");
        assert_eq!(fs::read_to_string(root.join(TOML_BASE)).unwrap(), v3);
        // Nothing new: the merged file stays as it is.
        let r = sync_agent(&pkg, &root);
        assert_eq!((r.updated.len(), r.kept.len(), r.unchanged), (0, 0, 1));
        // Only the agent's key changed in the template: kept, nothing to apply.
        let v4 = v3.replace("language = \"fr\"", "language = \"de\"");
        fs::write(pkg.join("agent.toml"), &v4).unwrap();
        let r = sync_agent(&pkg, &root);
        assert_eq!(paths(&r.kept), vec!["agent.toml"]);
        assert_eq!(r.kept[0].kept_keys, vec!["runtime.language".to_string()]);
        // Not TOML: synced as a whole file, the agent's text stays.
        fs::write(root.join("agent.toml"), "not = [toml").unwrap();
        fs::write(pkg.join("agent.toml"), v4.replace("300", "200")).unwrap();
        let r = sync_agent(&pkg, &root);
        assert_eq!(paths(&r.kept), vec!["agent.toml"]);
        assert_eq!(fs::read_to_string(root.join("agent.toml")).unwrap(), "not = [toml");
    }

    #[test]
    fn the_merged_agent_toml_is_the_templates_text_with_the_agents_keys() {
        let base = "# Agent settings\n[loader]\n# seconds\nidle_unload_secs = 900\nwebui = true\nold = 1\ndropped = 1\n\n[runtime]\nlanguage = \"en\" # reply language\n\n[[channel]]\nkind = \"msg\"\n";
        let local = base
            .replace("# seconds\nidle_unload_secs = 900", "# I unload late\nidle_unload_secs = 3600")
            .replace("dropped = 1", "dropped = 2 # still mine")
            .replace("[runtime]\n", "[runtime]\n# my own\nmine = { a = 1, b = 2 }\n")
            .replace("kind = \"msg\"", "kind = \"msg\"\n\n[[channel]]\nkind = \"web\"");
        let template = "# Agent settings v2\n[loader]\n# seconds before an idle Agent unloads\nidle_unload_secs = 600\nwebui = false # the web UI\n\n[runtime]\n# the reply language\nlanguage = \"fr\" # reply language\n\n[goals]\nenabled = true\n\n[[channel]]\nkind = \"msg\"\n";
        let merge = merge_toml(base, &local, template).unwrap();
        assert_eq!((merge.applied, merge.kept), (
            vec!["goals.enabled".to_string(), "loader.old".to_string(), "loader.webui".to_string(), "runtime.language".to_string()],
            vec!["loader.dropped".to_string(), "loader.idle_unload_secs".to_string()],
        ));
        let text = merge.text.unwrap();
        let body = "# Agent settings v2\n[loader]\n# I unload late\nidle_unload_secs = 3600\nwebui = false # the web UI\ndropped = 2 # still mine\n\n[runtime]\n# the reply language\nlanguage = \"fr\" # reply language\n# my own\nmine = { a = 1, b = 2 }\n\n[goals]\nenabled = true\n\n[[channel]]\nkind = \"msg\"\n\n[[channel]]\nkind = \"web\"\n";
        let header = format!("{MERGE_HEADER}channel, loader.dropped, loader.idle_unload_secs, runtime.mine.a, runtime.mine.b.\n{MERGE_HEADER_BASE}{TOML_BASE}\n");
        assert_eq!(text, format!("{header}{body}"));
        assert!(merge_toml(template, &text, template).unwrap().text.is_none(), "already the merge");
        // The next template: one header, the Agent's comments stay.
        let next = template.replace("webui = false # the web UI", "# the web UI\nwebui = true");
        let again = merge_toml(template, &text, &next).unwrap().text.unwrap();
        let body = body.replace("webui = false # the web UI", "# the web UI\nwebui = true");
        assert_eq!(again, format!("{header}{body}"));
        // The Agent put the template's value back: the key follows the template again, comments and all.
        let reverted = again.replace("# I unload late\nidle_unload_secs = 3600", "idle_unload_secs = 600");
        let newer = next.replace("# seconds before an idle Agent unloads\nidle_unload_secs = 600", "# seconds (default 300)\nidle_unload_secs = 300");
        let back = merge_toml(&next, &reverted, &newer).unwrap().text.unwrap();
        assert!(back.starts_with(&format!("{MERGE_HEADER}channel, loader.dropped, runtime.mine.a, runtime.mine.b.\n{MERGE_HEADER_BASE}")), "{back}");
        assert!(back.contains("[loader]\n# seconds (default 300)\nidle_unload_secs = 300\n# the web UI\nwebui = true\ndropped = 2 # still mine\n"), "{back}");
    }

    #[test]
    fn a_removed_skill_package_gives_back_the_templates_skill() {
        use base64::Engine;
        let dir = tempfile::tempdir().unwrap();
        let (pkg, root) = (dir.path().join("pkg"), dir.path().join("root"));
        fs::create_dir_all(pkg.join("cmd_skills/demo/references")).unwrap();
        fs::write(pkg.join("cmd_skills/demo/SKILL.md"), "package demo").unwrap();
        fs::write(pkg.join("cmd_skills/demo/references/more.md"), "package more").unwrap();
        ensure_layout(&root).unwrap();
        sync_agent(&pkg, &root);
        assert!(!restore_builtin_skill(&root, SkillKind::Work, "demo").unwrap(), "no packages registered yet");
        register_packages(&root, Packages { agent: &pkg, skills: None });
        let file = |t: &str| libopendan::skills::SkillFile {
            content: base64::engine::general_purpose::STANDARD.encode(t),
        };
        let skill = libopendan::skills::SkillPackage {
            package: "demo-skills".into(),
            version: "1.0.0".into(),
            files: [("cmd_skills/demo/SKILL.md".to_string(), file("installed demo"))].into_iter().collect(),
            ..Default::default()
        };
        libopendan::skills::install(&root, &skill, true, "owner", None).unwrap();
        assert!(!restore_builtin_skill(&root, SkillKind::Work, "demo").unwrap(), "the skill package still owns it");
        libopendan::skills::remove(&root, SkillKind::Work, "demo", "owner").unwrap();
        assert!(!root.join("cmd_skills/demo").exists());
        assert!(restore_builtin_skill(&root, SkillKind::Work, "demo").unwrap());
        assert_eq!(fs::read_to_string(root.join("cmd_skills/demo/SKILL.md")).unwrap(), "package demo");
        assert_eq!(fs::read_to_string(root.join("cmd_skills/demo/references/more.md")).unwrap(), "package more");
        assert!(!restore_builtin_skill(&root, SkillKind::Work, "absent").unwrap());
        let r = sync_agent(&pkg, &root);
        assert_eq!(r.unchanged, 2, "restored as the template's own");
    }

    fn identity(did: &str, doc: Option<&str>) -> RootIdentity {
        RootIdentity::new(
            did.to_string(),
            doc.map(|d| ndn_lib::ObjId::new(&format!("agentdoc:{}", d.repeat(32))).unwrap()),
        )
    }

    #[test]
    fn package_sync_leaves_installed_skills_alone() {
        use base64::Engine;
        let dir = tempfile::tempdir().unwrap();
        let (pkg, root) = (dir.path().join("pkg"), dir.path().join("root"));
        fs::create_dir_all(pkg.join("cmd_skills/demo")).unwrap();
        fs::create_dir_all(pkg.join("tools/demo/bin")).unwrap();
        fs::write(pkg.join("cmd_skills/demo/SKILL.md"), "package demo").unwrap();
        fs::write(pkg.join("tools/demo/bin/demo"), "package tool").unwrap();
        ensure_layout(&root).unwrap();
        let file = |t: &str| libopendan::skills::SkillFile {
            content: base64::engine::general_purpose::STANDARD.encode(t),
        };
        let skill = libopendan::skills::SkillPackage {
            package: "demo-skills".into(),
            version: "1.0.0".into(),
            files: [
                ("cmd_skills/demo/SKILL.md".to_string(), file("installed demo")),
                ("cmd_skills/demo/references/more.md".to_string(), file("installed reference")),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        libopendan::skills::install(&root, &skill, false, "owner", None).unwrap();
        let r = sync_agent(&pkg, &root);
        assert_eq!(paths(&r.kept), vec!["cmd_skills/demo/SKILL.md"]);
        assert_eq!(r.kept[0].reason, Some(KeptReason::SkillPackage));
        assert_eq!(fs::read_to_string(root.join("cmd_skills/demo/SKILL.md")).unwrap(), "installed demo");
        assert_eq!(fs::read_to_string(root.join("tools/demo/bin/demo")).unwrap(), "package tool", "the Agent package's own tools are the package's");
        assert!(root.join("goal_skills").is_dir());
    }

    #[test]
    fn a_mounted_agentroot_is_archived_by_copy_and_emptied_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("agents").join("xiaobai.example.com");
        fs::create_dir_all(root.join("memory/deep")).unwrap();
        fs::write(root.join("memory/deep/notes.md"), "kept").unwrap();
        fs::write(root.join("agent.toml"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("memory/deep/notes.md", root.join("link")).unwrap();
        let target = dir.path().join("agents").join(ARCHIVE_DIR).join("xiaobai.example.com-1");
        archive_by_copy(&root, &target).unwrap();
        assert_eq!(fs::read_to_string(target.join("memory/deep/notes.md")).unwrap(), "kept");
        #[cfg(unix)]
        assert_eq!(fs::read_link(target.join("link")).unwrap(), Path::new("memory/deep/notes.md"));
        assert!(root.is_dir(), "the mount point stays");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }

    #[test]
    fn archives_created_in_the_same_millisecond_remain_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("agent");
        let empty = dir.path().join(ARCHIVE_DIR).join("agent-42");
        fs::create_dir_all(&empty).unwrap();
        let mut archived = Vec::new();
        for note in ["first", "second"] {
            fs::create_dir(&root).unwrap();
            fs::write(root.join("notes"), note).unwrap();
            archived.push(archive_root(&root, 42).unwrap());
        }
        assert!(is_empty_dir(&empty).unwrap());
        assert_ne!(archived[0], archived[1]);
        assert_eq!(fs::read_to_string(archived[0].join("notes")).unwrap(), "first");
        assert_eq!(fs::read_to_string(archived[1].join("notes")).unwrap(), "second");
    }

    #[test]
    fn an_agentroot_of_another_agent_is_archived() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("agents").join("xiaobai.example.com");
        let first = identity("did:web:xiaobai.example.com", Some("aa"));
        assert_eq!(claim(&root, &first).unwrap(), None);
        fs::write(root.join("memory/notes.md"), "kept").unwrap();
        // The same agent keeps its AgentRoot.
        assert_eq!(claim(&root, &first).unwrap(), None);
        assert!(root.join("memory/notes.md").is_file());
        // Deleted and created again under the same name: a new AgentDocument.
        let second = identity("did:web:xiaobai.example.com", Some("bb"));
        let archived = claim(&root, &second).unwrap().expect("archived");
        assert!(archived.starts_with(dir.path().join("agents").join(ARCHIVE_DIR)));
        assert!(archived.file_name().unwrap().to_string_lossy().starts_with("xiaobai.example.com-"));
        assert_eq!(fs::read_to_string(archived.join("memory/notes.md")).unwrap(), "kept");
        assert!(!root.join("memory/notes.md").exists());
        let stored: RootIdentity = serde_json::from_str(&fs::read_to_string(root.join(IDENTITY_FILE)).unwrap()).unwrap();
        assert_eq!(stored, second);
        // A record that cannot be read stops the claim; the AgentRoot stays.
        fs::write(root.join("memory/notes.md"), "kept").unwrap();
        fs::write(root.join(IDENTITY_FILE), "{").unwrap();
        let err = format!("{:#}", claim(&root, &second).unwrap_err());
        assert!(err.contains("damaged"), "{err}");
        let pre_release = serde_json::json!({ "agent_did": "did:web:xiaobai.example.com" }).to_string();
        fs::write(root.join(IDENTITY_FILE), &pre_release).unwrap();
        let err = format!("{:#}", claim(&root, &second).unwrap_err());
        assert!(err.contains("found no schema") && err.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT), "{err}");
        assert_eq!(fs::read_to_string(root.join(IDENTITY_FILE)).unwrap(), pre_release, "the record is left as it is");
        assert_eq!(fs::read_to_string(root.join("memory/notes.md")).unwrap(), "kept");
        assert_eq!(fs::read_dir(dir.path().join("agents").join(ARCHIVE_DIR)).unwrap().count(), 1, "nothing more is archived");
        // A directory nobody claimed yet is taken as it is.
        let prepared = dir.path().join("agents").join("prepared");
        fs::create_dir_all(&prepared).unwrap();
        fs::write(prepared.join("role.md"), "by hand").unwrap();
        assert_eq!(claim(&prepared, &identity("did:web:prepared.example.com", None)).unwrap(), None);
        assert!(prepared.join("role.md").is_file() && prepared.join(IDENTITY_FILE).is_file());
    }

    #[test]
    fn an_identity_without_a_document_learns_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        assert_eq!(claim(&root, &identity("did:bns:jarvis", None)).unwrap(), None);
        assert_eq!(claim(&root, &identity("did:bns:jarvis", Some("aa"))).unwrap(), None);
        let stored: RootIdentity = serde_json::from_str(&fs::read_to_string(root.join(IDENTITY_FILE)).unwrap()).unwrap();
        assert!(stored.agent_doc_object_id.is_some());
        // A development run without a document is the same agent.
        assert_eq!(claim(&root, &identity("did:bns:jarvis", None)).unwrap(), None);
        assert!(claim(&root, &identity("did:bns:other", None)).unwrap().is_some());
    }

    #[test]
    fn the_role_supplement_file_follows_the_setting() {
        let dir = tempfile::tempdir().unwrap();
        ensure_layout(dir.path()).unwrap();
        let path = dir.path().join(ROLE_SUPPLEMENT_FILE);
        write_role_supplement(dir.path(), "  默认使用日语回答。\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "默认使用日语回答。\n");
        write_role_supplement(dir.path(), " ").unwrap();
        assert!(!path.exists());
        write_role_supplement(dir.path(), "").unwrap();
    }

    #[test]
    fn a_damaged_manifest_stops_the_sync() {
        let dir = tempfile::tempdir().unwrap();
        let (pkg, root) = (dir.path().join("pkg"), dir.path().join("root"));
        fs::create_dir_all(&pkg).unwrap();
        fs::write(pkg.join("role.md"), "role").unwrap();
        ensure_layout(&root).unwrap();
        fs::write(root.join(SYNC_MANIFEST), "{ not json").unwrap();
        let err = format!("{:#}", sync(&root, Packages { agent: &pkg, skills: None }).unwrap_err());
        assert!(err.contains("damaged"), "{err}");
        assert!(!root.join("role.md").exists());
    }
}
