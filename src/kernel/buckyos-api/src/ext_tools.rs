//! Extension tool packages (`app_type = ext_tools`, design/pikg/format.md §5): tools every Agent of a machine shares.
//! A package is a PIKG with one payload per platform, each a tree for `$BUCKYOS_ROOT/tools` and an `ext-manifest.json`
//! at its root. It is never an App: no AppSpec, no service; a node's reconciler installs it from the Zone's desired state.

use crate::pikg_trust::{decide_version, PikgInstallRecord, PikgVersionDecision, PikgVersionRuleOptions};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// `pkg_list` is a map, so each platform's payload has its own key: `ext_tools_<os>_<arch>`.
pub const EXT_TOOLS_SUB_PKG_PREFIX: &str = "ext_tools_";
/// At the root of every payload.
pub const EXT_TOOLS_MANIFEST_FILE: &str = "ext-manifest.json";
pub const EXT_TOOLS_MANIFEST_SCHEMA: &str = "buckyos.ext_tools/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtToolsPlatform {
    /// The name `ext-manifest.json` and the payload directories use.
    pub name: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub key: &'static str,
}

const fn platform(name: &'static str, os: &'static str, arch: &'static str, key: &'static str) -> ExtToolsPlatform {
    ExtToolsPlatform { name, os, arch, key }
}

pub const EXT_TOOLS_PLATFORMS: [ExtToolsPlatform; 5] = [
    platform("linux-x86_64", "linux", "x86_64", "ext_tools_linux_x86_64"),
    platform("linux-aarch64", "linux", "aarch64", "ext_tools_linux_aarch64"),
    platform("darwin-arm64", "macos", "aarch64", "ext_tools_darwin_arm64"),
    platform("darwin-x86_64", "macos", "x86_64", "ext_tools_darwin_x86_64"),
    platform("windows-x86_64", "windows", "x86_64", "ext_tools_windows_x86_64"),
];

pub fn ext_tools_platform(name: &str) -> Option<&'static ExtToolsPlatform> {
    EXT_TOOLS_PLATFORMS.iter().find(|p| p.name == name)
}

pub fn ext_tools_platform_of_key(key: &str) -> Option<&'static ExtToolsPlatform> {
    EXT_TOOLS_PLATFORMS.iter().find(|p| p.key == key)
}

pub fn is_ext_tools_sub_pkg(key: &str) -> bool {
    key.starts_with(EXT_TOOLS_SUB_PKG_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtToolsRequire {
    pub id: String,
    pub version: String,
}

/// A command the package guarantees: `bin/<command>` in every payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtToolsCommand {
    pub command: String,
    pub version_probe: String,
    /// A no-network check, relative to the payload root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoke: Option<String>,
    /// The online items the command cannot run without. Until all of them are there it is waiting, not broken.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
}

pub const EXT_TOOLS_ONLINE_FORMATS: [&str; 2] = ["zip", "tar.gz"];

/// Where one platform gets an online item: the upstream's own address, and what to do with the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtToolsOnlineSource {
    pub url: String,
    /// Hex, of the archive.
    pub sha256: String,
    /// Of the archive.
    pub size_bytes: u64,
    /// `zip` or `tar.gz`.
    pub format: String,
    /// Unpack below this directory of the item instead of at its root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
    /// `[from, to]` inside the item, after unpacking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rename: Vec<(String, String)>,
    /// A directory of the payload, `online/<id>` or below, laid over the item last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<String>,
}

/// Something the package only declares: a node downloads it from the upstream after the package is installed, to
/// `tools/online/<id>/`. The package neither carries nor distributes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtToolsOnlineItem {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub desc: String,
    /// Whose it is, where it comes from and under what terms.
    #[serde(default)]
    pub license: String,
    /// Download once the package is installed, without being asked.
    #[serde(default)]
    pub auto: bool,
    /// By platform name; a platform without an entry has no such item.
    pub platforms: BTreeMap<String, ExtToolsOnlineSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtToolsManifest {
    pub schema: String,
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub requires: Vec<ExtToolsRequire>,
    /// Packages that cannot be enabled together with this one: two packages providing one command must say so.
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_extensions: Option<String>,
    #[serde(default)]
    pub provides: Vec<ExtToolsCommand>,
    pub platforms: Vec<String>,
    #[serde(default)]
    pub size_bytes: BTreeMap<String, u64>,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub desc: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub online: Vec<ExtToolsOnlineItem>,
}

fn safe_version(version: &str) -> bool {
    !version.is_empty() && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// An online item comes from an `https` address and from nowhere else. The tests of this crate serve theirs from the
/// loopback address.
pub(crate) fn online_url_allowed(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    if parsed.host_str().is_none_or(str::is_empty) {
        return false;
    }
    parsed.scheme() == "https" || (cfg!(test) && parsed.scheme() == "http" && parsed.host_str() == Some("127.0.0.1"))
}

impl ExtToolsOnlineSource {
    fn problem(&self, item: &str) -> Option<String> {
        if !online_url_allowed(&self.url) {
            return Some(format!("url `{}` must be an https address", self.url));
        }
        if self.sha256.len() != 64 || !self.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some("sha256 must be 64 hex digits".to_string());
        }
        if self.size_bytes == 0 {
            return Some("size_bytes must be the size of the archive".to_string());
        }
        if !EXT_TOOLS_ONLINE_FORMATS.contains(&self.format.as_str()) {
            return Some(format!("format `{}` must be zip or tar.gz", self.format));
        }
        if self.into.as_deref().is_some_and(|path| !safe_relative(path)) {
            return Some("into must be a relative path inside the item".to_string());
        }
        if self.rename.iter().any(|(from, to)| !safe_relative(from) || !safe_relative(to) || from == to) {
            return Some("rename must be [from, to] pairs of relative paths inside the item".to_string());
        }
        let root = format!("online/{item}");
        if self.overlay.as_deref().is_some_and(|path| !safe_relative(path) || !(path == root || path.starts_with(&format!("{root}/")))) {
            return Some(format!("overlay must be {root} or a directory below it"));
        }
        None
    }
}

fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}

fn safe_command(command: &str) -> bool {
    !command.is_empty()
        && !command.starts_with('.')
        && command.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.starts_with('/')
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

impl ExtToolsManifest {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let manifest: Self = serde_json::from_str(raw).map_err(|e| format!("{EXT_TOOLS_MANIFEST_FILE}: {e}"))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), String> {
        let fail = |message: String| Err(format!("{EXT_TOOLS_MANIFEST_FILE}: {message}"));
        if self.schema != EXT_TOOLS_MANIFEST_SCHEMA {
            return fail(format!("schema must be {EXT_TOOLS_MANIFEST_SCHEMA}"));
        }
        if !safe_id(&self.id) {
            return fail(format!("id `{}` must be lowercase letters, digits and `-`", self.id));
        }
        if self.version.trim().is_empty() || !self.version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-')) {
            return fail(format!("version `{}` must be letters, digits and `._+-`", self.version));
        }
        if let Some(path) = &self.object_extensions {
            if !safe_relative(path) || !path.starts_with(&format!("store/{}/", self.id)) {
                return fail("object_extensions must be under the package store directory".into());
            }
        }
        if self.provides.is_empty() && self.online.is_empty() && self.object_extensions.is_none() {
            return fail("a package provides commands or declares online items".to_string());
        }
        let mut items = BTreeSet::new();
        for item in &self.online {
            if !safe_id(&item.id) {
                return fail(format!("online: id `{}` must be lowercase letters, digits and `-`", item.id));
            }
            if !items.insert(item.id.as_str()) {
                return fail(format!("online: `{}` is listed twice", item.id));
            }
            if !safe_version(&item.version) {
                return fail(format!("online `{}`: version `{}` must be letters, digits and `._+-`", item.id, item.version));
            }
            if item.platforms.is_empty() {
                return fail(format!("online `{}`: platforms must not be empty", item.id));
            }
            for (platform, source) in &item.platforms {
                if !self.platforms.contains(platform) {
                    return fail(format!("online `{}`: `{platform}` is not a platform of the package", item.id));
                }
                if let Some(problem) = source.problem(&item.id) {
                    return fail(format!("online `{}` on {platform}: {problem}", item.id));
                }
            }
        }
        let mut commands = BTreeSet::new();
        for provided in &self.provides {
            if !safe_command(&provided.command) {
                return fail(format!("`{}` is not a command name", provided.command));
            }
            if !commands.insert(provided.command.as_str()) {
                return fail(format!("command `{}` is listed twice", provided.command));
            }
            if provided.version_probe.trim().is_empty() {
                return fail(format!("command `{}` has no version_probe", provided.command));
            }
            if provided.smoke.as_deref().is_some_and(|s| !safe_relative(s)) {
                return fail(format!("command `{}`: smoke must be a relative path inside the payload", provided.command));
            }
            let mut needed = BTreeSet::new();
            for need in &provided.needs {
                if !items.contains(need.as_str()) {
                    return fail(format!("command `{}`: needs `{need}`, which is not an online item of the package", provided.command));
                }
                if !needed.insert(need.as_str()) {
                    return fail(format!("command `{}`: needs `{need}` twice", provided.command));
                }
            }
        }
        if self.platforms.is_empty() {
            return fail("platforms must not be empty".to_string());
        }
        if let Some(unknown) = self.platforms.iter().find(|p| ext_tools_platform(p).is_none()) {
            return fail(format!("unknown platform `{unknown}`"));
        }
        if let Some(required) = self.requires.iter().find(|r| r.id == self.id || !safe_id(&r.id)) {
            return fail(format!("requires `{}`: not another package's id", required.id));
        }
        if self.conflicts.contains(&self.id) {
            return fail("a package cannot conflict with itself".to_string());
        }
        Ok(())
    }
}

/// `true`: the file or symlink target is a program this payload's platform can run.
fn launcher_runs(path: &Path, windows: bool) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    if !windows {
        use std::os::unix::fs::PermissionsExt;
        return metadata.permissions().mode() & 0o111 != 0;
    }
    let _ = windows;
    true
}

/// The script a payload runs for `provides[].smoke`: a Windows payload has a `.ps1` next to where the `.sh` would be.
pub fn ext_tools_smoke_path(dir: &Path, smoke: &str, windows: bool) -> std::path::PathBuf {
    let path = dir.join(smoke);
    if windows {
        return path.with_extension("ps1");
    }
    path
}

/// What is wrong with the payload directory of `platform`: the layout of a package (`ext-manifest.json`, `bin/`,
/// `smoke/`, `store/<id>/`, `online/<item>/` and nothing else), and a launcher in `bin/` for every command it provides
/// and for nothing else: `provides` is all the system knows of which package provides a command.
pub fn ext_tools_payload_errors(manifest: &ExtToolsManifest, platform: &ExtToolsPlatform, dir: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    let manifest_path = dir.join(EXT_TOOLS_MANIFEST_FILE);
    match std::fs::read_to_string(&manifest_path).map_err(|e| e.to_string()).and_then(|raw| ExtToolsManifest::parse(&raw)) {
        Ok(found) if &found == manifest => {}
        Ok(_) => errors.push(format!("{}: differs from the package's manifest", manifest_path.display())),
        Err(e) => errors.push(format!("{}: {e}", manifest_path.display())),
    }
    if let Some(path) = &manifest.object_extensions {
        let prefix = format!("store/{}/", manifest.id);
        if let Err(error) = crate::object_extensions::load_object_extensions(&manifest.id, &manifest.version, &dir.join(&prefix), path.strip_prefix(&prefix).unwrap_or("")) {
            errors.push(error);
        }
    }
    let windows = platform.os == "windows";
    for provided in &manifest.provides {
        let bin = dir.join("bin");
        let suffixes: &[&str] = if windows { &["", ".exe", ".cmd", ".bat", ".ps1"] } else { &[""] };
        if !suffixes.iter().any(|s| launcher_runs(&bin.join(format!("{}{s}", provided.command)), windows)) {
            errors.push(format!("bin/{}: no executable launcher", provided.command));
        }
        if let Some(smoke) = &provided.smoke {
            if !ext_tools_smoke_path(dir, smoke, windows).is_file() {
                errors.push(format!("{smoke}: the smoke script of `{}` is missing", provided.command));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(dir.join("bin")) {
        let suffixes: &[&str] = if windows { &[".exe", ".cmd", ".bat", ".ps1", ""] } else { &[""] };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let declared = suffixes.iter().any(|s| name.strip_suffix(s).is_some_and(|command| manifest.provides.iter().any(|p| p.command == command)));
            if !declared {
                errors.push(format!("bin/{name}: not in provides"));
            }
        }
    }
    let read = std::fs::read_dir(dir).map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect::<Vec<_>>());
    match read {
        Ok(entries) => {
            for name in entries {
                if ![EXT_TOOLS_MANIFEST_FILE, "bin", "store", "smoke", "online"].contains(&name.as_str()) {
                    errors.push(format!("{name}: a package only holds {EXT_TOOLS_MANIFEST_FILE}, bin/, smoke/, store/{}/ and online/<item>/", manifest.id));
                }
            }
        }
        Err(e) => errors.push(format!("{}: {e}", dir.display())),
    }
    if let Ok(entries) = std::fs::read_dir(dir.join("online")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !manifest.online.iter().any(|item| item.id == name) {
                errors.push(format!("online/{name}: not an online item of the package"));
            }
        }
    }
    for item in &manifest.online {
        if let Some(overlay) = item.platforms.get(platform.name).and_then(|source| source.overlay.as_ref()) {
            if !dir.join(overlay).is_dir() {
                errors.push(format!("{overlay}: the overlay of online item `{}` is missing", item.id));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(dir.join("store")) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy() != manifest.id {
                errors.push(format!("store/{}: a package only writes store/{}/", entry.file_name().to_string_lossy(), manifest.id));
            }
        }
    }
    errors
}

/// The commands of the standard layer (`baseline::STANDARD_TOOLS`; libopendan's tests keep the two equal). No package may
/// provide one: `tools/bin` comes before `bin/agent-tools` on the PATH, so it would shadow an Agent's identity and control
/// commands.
pub const EXT_TOOLS_RESERVED_COMMANDS: &[&str] = &[
    "xcall",
    "agent-session", "agent_tool", "ai_provider", "ai_provider_test", "ai_quota", "aicc-tool", "ask_user", "buckyos",
    "caption_image", "detect_image", "edit_image", "edit_video", "enhance_audio", "extend_video", "gen_image", "gen_music",
    "gen_video", "import_office", "import_table", "inpaint_image", "llm_understand_media", "materialize_resource",
    "ocr_image", "remove_bg", "resume_aicc_task", "segment_image", "site", "speech_to_text", "text_to_speech",
    "upscale_image", "upscale_video", "video_edit", "voice", "xagent",
];

/// Administrator's choice for one package: `system/ext_tools/desired/<id>`, written by control-panel only.
pub const EXT_TOOLS_DESIRED_PREFIX: &str = "system/ext_tools/desired/";
pub const EXT_TOOLS_DESIRED_SCHEMA: &str = "buckyos.ext_tools.desired/1";

pub fn ext_tools_desired_key(id: &str) -> String {
    format!("{EXT_TOOLS_DESIRED_PREFIX}{id}")
}

/// What a node's reconciler reports: `nodes/<node>/ext_tools/<id>`.
pub fn ext_tools_node_status_key(node_id: &str, id: &str) -> String {
    format!("nodes/{node_id}/ext_tools/{id}")
}

/// The administrator asking a node to download an online item again: `nodes/<node>/ext_tools_online/<item>`, written by
/// control-panel only. A package the release seeded has no desired state to carry it, and a node reads its own keys only.
pub fn ext_tools_online_request_prefix(node_id: &str) -> String {
    format!("nodes/{node_id}/ext_tools_online")
}

pub fn ext_tools_online_request_key(node_id: &str, item: &str) -> String {
    format!("{}/{item}", ext_tools_online_request_prefix(node_id))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtToolsOnlineRequest {
    /// The package that declares the item.
    pub package: String,
    /// A node downloads again when this is later than the request its record answered.
    pub request_ms: u64,
    pub by: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtToolsOnlineState {
    /// Never downloaded, or what is there is another version.
    Missing,
    Downloading,
    Ready,
    /// The one automatic download, or the last one asked for, did not work. Nothing retries it but a new request.
    Failed,
}

/// One online item on one tools root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtToolsOnlineStatus {
    pub state: ExtToolsOnlineState,
    /// The version the package declares.
    pub version: String,
    pub size_bytes: u64,
    pub downloaded_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub updated_at_ms: u64,
}

/// A version of a package the desired state names, or named before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtToolsVersionRef {
    pub version: String,
    pub pikg_digest: String,
    #[serde(default)]
    pub content_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_doc_object_id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seed: bool,
}

/// The administrator's choice for one package, under its manifest `id`: the one name a tools root has room for.
/// `app_id` says whose package of that name it is (design/pikg/types.md §3.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtToolsDesired {
    pub schema: String,
    /// Empty only on the record that disables a package the Zone had no record of.
    pub app_id: String,
    pub version: String,
    /// `sha256:<hex>` of the `.pikg` file.
    pub pikg_digest: String,
    /// The FileObject of the `.pikg`: the named object the Repo pins. Empty for a package from the seed.
    #[serde(default)]
    pub content_id: String,
    /// What the package is, whatever the file around it (a signed and an unsigned file share it).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_doc_object_id: String,
    /// Each node takes it from the seed of its own release (`bin/ext-tools`), not from the Repo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seed: bool,
    pub enabled: bool,
    /// The platforms the package has a payload for.
    pub platforms: Vec<String>,
    /// The ids it requires: a node installs those first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    pub by: String,
    pub at_ms: u64,
    /// The version this one replaced: the one version “back to the previous version” goes to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<ExtToolsVersionRef>,
    /// Rule 3 (design/pikg/types.md): who approved it, at which security and risk level, from where.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<PikgInstallRecord>,
}

impl ExtToolsDesired {
    /// The record under `system/ext_tools/desired/<id>`.
    pub fn parse(id: &str, raw: &str) -> Result<Self, String> {
        crate::completed_install::decode_marked_json(ext_tools_desired_key(id), raw, EXT_TOOLS_DESIRED_SCHEMA)
    }

    pub fn version_ref(&self) -> ExtToolsVersionRef {
        ExtToolsVersionRef {
            version: self.version.clone(),
            pikg_digest: self.pikg_digest.clone(),
            content_id: self.content_id.clone(),
            app_doc_object_id: self.app_doc_object_id.clone(),
            seed: self.seed,
        }
    }
}

/// One package in a node's target state: the scheduler multiplied the desired state with the node's platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeExtTools {
    pub version: String,
    pub pikg_digest: String,
    #[serde(default)]
    pub content_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_doc_object_id: String,
    /// Install it from this node's release seed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seed: bool,
    pub enabled: bool,
    /// The payload for the node's own OS; `None`: the package does not support the platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    /// The payload for the node's containers; `None`: the node has none, or the package has no such payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_payload: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
}

impl NodeExtTools {
    /// Whether what a root holds (its `.pikg` digest and AppDoc object id) is this package: the same file, or the same
    /// AppDoc in another file (signed, or zipped again), which changes nothing on disk.
    pub fn is_same_package(&self, pikg_digest: Option<&str>, app_doc_object_id: Option<&str>) -> bool {
        pikg_digest == Some(self.pikg_digest.as_str())
            || (!self.app_doc_object_id.is_empty() && app_doc_object_id == Some(self.app_doc_object_id.as_str()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtToolsStage {
    Queued,
    Downloading,
    Verifying,
    Staging,
    Checking,
    Active,
    Removing,
    Removed,
    Failed,
    Unsupported,
}

/// A node's report for one package and one target (`native`: `$BUCKYOS_ROOT/tools`; `container`: the node's tools volume).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtToolsTargetStatus {
    pub stage: ExtToolsStage,
    /// The version in use there, which a failed upgrade leaves in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The package's online items there.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub online: BTreeMap<String, ExtToolsOnlineStatus>,
    /// Commands that wait for online items, each with the items it waits for.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub waiting: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtToolsNodeStatus {
    /// The version the node works toward.
    pub version: String,
    pub stage: ExtToolsStage,
    #[serde(default)]
    pub targets: BTreeMap<String, ExtToolsTargetStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Each online item across the node's roots, the one furthest from ready.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub online: BTreeMap<String, ExtToolsOnlineStatus>,
    pub at_ms: u64,
}

/// `<os>-<arch>` of a device as `DeviceInfo` reports it (`os`: `linux | windows | apple`, `arch`: `amd64 | aarch64 | ...`).
pub fn ext_tools_platform_of_device(os: &str, arch: &str) -> Option<&'static ExtToolsPlatform> {
    let os = match os.to_ascii_lowercase().as_str() {
        "linux" => "linux",
        "windows" => "windows",
        "apple" | "macos" | "darwin" => "macos",
        _ => return None,
    };
    let arch = match arch.to_ascii_lowercase().as_str() {
        "amd64" | "x86_64" | "x64" => "x86_64",
        "aarch64" | "arm64" => "aarch64",
        _ => return None,
    };
    EXT_TOOLS_PLATFORMS.iter().find(|p| p.os == os && p.arch == arch)
}

/// The platform of a device's Linux containers.
pub fn ext_tools_container_platform(arch: &str) -> Option<&'static ExtToolsPlatform> {
    ext_tools_platform_of_device("linux", arch)
}

/// The platform this program runs on.
pub fn ext_tools_current_platform() -> Option<&'static ExtToolsPlatform> {
    ext_tools_platform_of_device(std::env::consts::OS, std::env::consts::ARCH)
}

/// A version of a package that can be enabled: published in the Repo, or carried by the release's seed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtToolsCatalogEntry {
    pub manifest: ExtToolsManifest,
    pub pikg_digest: String,
    /// The FileObject the Repo pins; empty for the seed.
    #[serde(default)]
    pub content_id: String,
    /// Whose package it is (design/pikg/types.md §3.4).
    pub app_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_doc_object_id: String,
    /// Not in the Repo: the seed this release ships, which every node has its own copy of.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seed: bool,
    /// Rule 3 as it was imported: security and risk level, signer, who imported it and from where.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<PikgInstallRecord>,
}

impl ExtToolsCatalogEntry {
    pub fn version_ref(&self) -> ExtToolsVersionRef {
        ExtToolsVersionRef {
            version: self.manifest.version.clone(),
            pikg_digest: self.pikg_digest.clone(),
            content_id: self.content_id.clone(),
            app_doc_object_id: self.app_doc_object_id.clone(),
            seed: self.seed,
        }
    }
}

/// An enabled package of one publisher that enabling another publisher's package of the same id takes the place of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtToolsReplacement {
    pub id: String,
    /// The AppId enabled now.
    pub app_id: String,
    /// The AppId that would take its place.
    pub by_app_id: String,
}

/// What enabling, upgrading or disabling a package comes to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtToolsPlan {
    /// Packages to enable or move to another version, dependencies first.
    pub enable: Vec<ExtToolsCatalogEntry>,
    /// Packages to disable.
    pub disable: Vec<String>,
    /// Why it cannot be done; an empty list means it can.
    pub errors: Vec<String>,
    /// By id, what each package of `enable` is against what the Zone has enabled (rule 4).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub decisions: BTreeMap<String, PikgVersionDecision>,
    /// Another publisher's package of the same id that this replaces: done only when asked to (`replace`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<ExtToolsReplacement>,
    /// Worth knowing, not in the way: a package that is not in the Repo comes from each node's own seed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Enabling one package: `ext_tools.plan` and `ext_tools.set_desired`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtToolsEnableRequest {
    pub id: String,
    /// A version that can be enabled; the newest without it.
    pub version: Option<String>,
    /// Whose package of that id; without it the one the Zone has, or the only publisher there is.
    pub app_id: Option<String>,
    /// Back to the version the enabled one replaced: the only way down (rule 4).
    pub rollback: bool,
    /// Take the place of another publisher's package of the same id.
    pub replace: bool,
}

fn version_of(value: &str) -> Option<semver::Version> {
    let value = value.trim().trim_start_matches('v');
    semver::Version::parse(value).ok().or_else(|| {
        let parts = value.split('.').count();
        (parts < 3).then(|| semver::Version::parse(&format!("{value}{}", ".0".repeat(3 - parts))).ok()).flatten()
    })
}

/// `true`: `version` satisfies a package's `requires` version, e.g. `>=1.0`.
pub fn ext_tools_version_matches(version: &str, requirement: &str) -> bool {
    let requirement = requirement.trim();
    if requirement.is_empty() || requirement == "*" {
        return true;
    }
    match (version_of(version), semver::VersionReq::parse(requirement)) {
        (Some(version), Ok(requirement)) => requirement.matches(&version),
        _ => false,
    }
}

/// Newest first; of one version, the Repo's before the seed's.
pub fn ext_tools_sort_versions(entries: &mut [ExtToolsCatalogEntry]) {
    entries.sort_by(|a, b| version_of(&b.manifest.version).cmp(&version_of(&a.manifest.version)).then(a.seed.cmp(&b.seed)));
}

/// `true`: `a` is newer than `b`.
pub fn ext_tools_version_newer(a: &str, b: &str) -> bool {
    match (version_of(a), version_of(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// A package's commands that are not its to provide.
pub fn ext_tools_reserved_provides(manifest: &ExtToolsManifest) -> Vec<String> {
    manifest.provides.iter().filter(|p| EXT_TOOLS_RESERVED_COMMANDS.contains(&p.command.as_str())).map(|p| p.command.clone()).collect()
}

/// What is wrong between a manifest's `platforms` and the sub package keys of its PIKG: one `ext_tools_<os>_<arch>`
/// per listed platform, and no other. `app.publish` and `ext_tools.import` both check with this.
pub fn ext_tools_sub_pkg_errors<'a>(manifest: &ExtToolsManifest, keys: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut errors = Vec::new();
    let mut platforms = Vec::new();
    for key in keys {
        match ext_tools_platform_of_key(key) {
            Some(platform) => platforms.push(platform.name),
            None => errors.push(format!("`{key}` is not an extension package's sub package")),
        }
    }
    for listed in &manifest.platforms {
        if !platforms.contains(&listed.as_str()) {
            errors.push(format!("the manifest lists platform `{listed}` with no sub package"));
        }
    }
    for platform in &platforms {
        if !manifest.platforms.iter().any(|listed| listed == platform) {
            errors.push(format!("the manifest does not list platform `{platform}`"));
        }
    }
    errors
}

/// Whose package of `id` is meant: the one asked for, the one the Zone has (enabled or not), or the only publisher.
fn app_of(catalog: &[ExtToolsCatalogEntry], desired: &BTreeMap<String, ExtToolsDesired>, id: &str, asked: Option<&str>) -> Result<String, String> {
    if let Some(app_id) = asked {
        return Ok(app_id.to_string());
    }
    if let Some(app_id) = desired.get(id).map(|d| d.app_id.as_str()).filter(|a| !a.is_empty()) {
        return Ok(app_id.to_string());
    }
    let publishers: BTreeSet<&str> = catalog.iter().filter(|e| e.manifest.id == id && !e.app_id.is_empty()).map(|e| e.app_id.as_str()).collect();
    if publishers.len() > 1 {
        return Err(format!("{id} is published by more than one publisher ({}): say which one (app_id)", publishers.into_iter().collect::<Vec<_>>().join(", ")));
    }
    Ok(publishers.into_iter().next().unwrap_or_default().to_string())
}

fn pick_version<'a>(catalog: &'a [ExtToolsCatalogEntry], id: &str, app_id: &str, accepts: impl Fn(&ExtToolsCatalogEntry) -> bool) -> Option<&'a ExtToolsCatalogEntry> {
    let mut found: Vec<&ExtToolsCatalogEntry> = catalog.iter().filter(|e| e.manifest.id == id && e.app_id == app_id && accepts(e)).collect();
    found.sort_by(|a, b| version_of(&b.manifest.version).cmp(&version_of(&a.manifest.version)).then(a.seed.cmp(&b.seed)));
    found.first().copied()
}

/// The version of `id` the release's seed carries, for telling why something is not in the Repo.
fn seed_hint(catalog: &[ExtToolsCatalogEntry], id: &str) -> String {
    match catalog.iter().find(|e| e.seed && e.manifest.id == id) {
        Some(seed) => format!("; this BuckyOS came with {id} {}", seed.manifest.version),
        None => String::new(),
    }
}

/// Rule 4 for `entry` against what the Zone has enabled under the same id. Another publisher's package is no version of
/// this one: that is a replacement, which the caller handles.
fn decide(entry: &ExtToolsCatalogEntry, desired: Option<&ExtToolsDesired>, rollback: bool) -> Result<PikgVersionDecision, String> {
    let Some(current) = desired.filter(|d| d.enabled && d.app_id == entry.app_id) else {
        return Ok(PikgVersionDecision::Install);
    };
    let (installed, offered) = if !current.app_doc_object_id.is_empty() && !entry.app_doc_object_id.is_empty() {
        (current.app_doc_object_id.as_str(), entry.app_doc_object_id.as_str())
    } else {
        (current.pikg_digest.as_str(), entry.pikg_digest.as_str())
    };
    let back = rollback && current.previous.as_ref().is_some_and(|p| p.version == entry.manifest.version);
    decide_version(Some((current.version.as_str(), installed)), &entry.manifest.version, offered, PikgVersionRuleOptions { allow_dev_overwrite: false, rollback_to_previous: back })
        .map_err(|rejection| format!("{}: {rejection}", entry.manifest.id))
}

fn entry_conflicts(a: &ExtToolsManifest, b: &ExtToolsManifest) -> Option<String> {
    if a.conflicts.contains(&b.id) || b.conflicts.contains(&a.id) {
        return Some(format!("{} and {} declare a conflict", a.id, b.id));
    }
    let shared: Vec<&str> = a.provides.iter().filter(|p| b.provides.iter().any(|q| q.command == p.command)).map(|p| p.command.as_str()).collect();
    (!shared.is_empty()).then(|| format!("{} and {} both provide {}", a.id, b.id, shared.join(", ")))
}

/// Enabling a package (at a version, or the newest of its publisher): its `requires` chain comes along, dependencies
/// first. Whatever stays enabled must still be satisfied afterward, nothing goes to a lower version but the explicit way
/// back, and another publisher's package of the same id is only replaced when asked to. Pure, so the same answer goes to
/// the confirmation page and the commit.
pub fn ext_tools_plan_enable(catalog: &[ExtToolsCatalogEntry], desired: &BTreeMap<String, ExtToolsDesired>, request: &ExtToolsEnableRequest) -> ExtToolsPlan {
    fn visit<'a>(
        catalog: &'a [ExtToolsCatalogEntry],
        desired: &BTreeMap<String, ExtToolsDesired>,
        entry: &'a ExtToolsCatalogEntry,
        visiting: &mut Vec<String>,
        plan: &mut ExtToolsPlan,
    ) {
        if visiting.contains(&entry.manifest.id) {
            plan.errors.push(format!("dependency cycle: {} -> {}", visiting.join(" -> "), entry.manifest.id));
            return;
        }
        if plan.enable.iter().any(|e| e.manifest.id == entry.manifest.id) {
            return;
        }
        visiting.push(entry.manifest.id.clone());
        for required in &entry.manifest.requires {
            let enabled = desired.get(&required.id).filter(|d| d.enabled);
            if enabled.is_some_and(|d| ext_tools_version_matches(&d.version, &required.version)) {
                continue;
            }
            let app_id = match app_of(catalog, desired, &required.id, None) {
                Ok(app_id) => app_id,
                Err(error) => {
                    plan.errors.push(format!("{} requires {}: {error}", entry.manifest.id, required.id));
                    continue;
                }
            };
            match pick_version(catalog, &required.id, &app_id, |e| ext_tools_version_matches(&e.manifest.version, &required.version)) {
                Some(found) => {
                    match decide(found, desired.get(&required.id), false) {
                        Ok(decision) => {
                            plan.decisions.insert(required.id.clone(), decision);
                        }
                        Err(error) => plan.errors.push(format!("{} requires {} {}: {error}", entry.manifest.id, required.id, required.version)),
                    }
                    visit(catalog, desired, found, visiting, plan);
                }
                None => plan.errors.push(format!(
                    "{} requires {} {}, which is not in the Repo{}",
                    entry.manifest.id,
                    required.id,
                    required.version,
                    seed_hint(catalog, &required.id)
                )),
            }
        }
        visiting.pop();
        plan.enable.push(entry.clone());
    }

    let mut plan = ExtToolsPlan::default();
    let id = request.id.as_str();
    let app_id = match app_of(catalog, desired, id, request.app_id.as_deref()) {
        Ok(app_id) => app_id,
        Err(error) => {
            plan.errors.push(error);
            return plan;
        }
    };
    let current = desired.get(id).filter(|d| d.enabled);
    let target = if request.rollback {
        let Some(previous) = current.and_then(|d| d.previous.as_ref()) else {
            plan.errors.push(format!("{id} has no previous version to go back to"));
            return plan;
        };
        if request.version.as_deref().is_some_and(|v| v != previous.version) {
            plan.errors.push(format!("only the previous version of {id} ({}) can be gone back to", previous.version));
            return plan;
        }
        pick_version(catalog, id, &app_id, |e| e.pikg_digest == previous.pikg_digest)
            .or_else(|| pick_version(catalog, id, &app_id, |e| e.manifest.version == previous.version))
    } else {
        match request.version.as_deref() {
            Some(version) => pick_version(catalog, id, &app_id, |e| e.manifest.version == version),
            None => pick_version(catalog, id, &app_id, |_| true),
        }
    };
    let Some(target) = target else {
        let version = if request.rollback { current.and_then(|d| d.previous.as_ref()).map(|p| p.version.clone()) } else { request.version.clone() };
        plan.errors.push(match version {
            Some(version) => format!("{id} {version} is not in the Repo{}", seed_hint(catalog, id)),
            None => format!("{id} is not in the Repo{}", seed_hint(catalog, id)),
        });
        return plan;
    };
    if let Some(current) = current.filter(|d| d.app_id != target.app_id) {
        let replacement = ExtToolsReplacement { id: id.to_string(), app_id: current.app_id.clone(), by_app_id: target.app_id.clone() };
        if !request.replace {
            plan.errors.push(format!(
                "{id} of {} is enabled: enabling the one of {} replaces it, which has to be confirmed",
                replacement.app_id, replacement.by_app_id
            ));
        }
        plan.replaces.push(replacement);
    }
    match decide(target, current, request.rollback) {
        Ok(decision) => {
            plan.decisions.insert(id.to_string(), decision);
        }
        Err(error) => plan.errors.push(error),
    }
    visit(catalog, desired, target, &mut Vec::new(), &mut plan);
    for entry in &plan.enable {
        let reserved = ext_tools_reserved_provides(&entry.manifest);
        if !reserved.is_empty() {
            plan.errors.push(format!("{} provides standard commands: {}", entry.manifest.id, reserved.join(", ")));
        }
        if entry.seed {
            plan.notes.push(format!(
                "{} {} is not in the Repo: it came with BuckyOS, and each node installs it from the seed of its own release",
                entry.manifest.id, entry.manifest.version
            ));
        }
    }
    for (i, a) in plan.enable.iter().enumerate() {
        for b in &plan.enable[i + 1..] {
            plan.errors.extend(entry_conflicts(&a.manifest, &b.manifest));
        }
    }
    let manifest_of = |id: &str, state: &ExtToolsDesired| {
        catalog.iter().find(|e| e.manifest.id == id && e.manifest.version == state.version && e.app_id == state.app_id).map(|e| &e.manifest)
    };
    for (other, state) in desired.iter().filter(|(_, d)| d.enabled) {
        if plan.enable.iter().any(|e| &e.manifest.id == other) {
            continue;
        }
        let Some(other_manifest) = manifest_of(other, state) else { continue };
        for entry in &plan.enable {
            plan.errors.extend(entry_conflicts(&entry.manifest, other_manifest));
            if let Some(required) = other_manifest.requires.iter().find(|r| r.id == entry.manifest.id) {
                if !ext_tools_version_matches(&entry.manifest.version, &required.version) {
                    plan.errors.push(format!("{other} needs {} {}, not {}", required.id, required.version, entry.manifest.version));
                }
            }
        }
    }
    plan.errors.sort();
    plan.errors.dedup();
    plan
}

/// Disabling `id`: refused while an enabled package needs it.
pub fn ext_tools_plan_disable(catalog: &[ExtToolsCatalogEntry], desired: &BTreeMap<String, ExtToolsDesired>, id: &str) -> ExtToolsPlan {
    let mut plan = ExtToolsPlan { disable: vec![id.to_string()], ..Default::default() };
    for (other, state) in desired.iter().filter(|(other, d)| d.enabled && other.as_str() != id) {
        let requires = if state.requires.is_empty() {
            catalog
                .iter()
                .find(|e| &e.manifest.id == other && e.manifest.version == state.version && e.app_id == state.app_id)
                .is_some_and(|e| e.manifest.requires.iter().any(|r| r.id == id))
        } else {
            state.requires.iter().any(|r| r == id)
        };
        if requires {
            plan.errors.push(format!("{other} requires {id}: disable it first"));
        }
    }
    plan
}

/// The ids of `requires` in the order a node installs them: what a package requires before it, by name otherwise. A
/// cycle (which a plan refuses) ends up by name.
pub fn ext_tools_install_order(requires: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    fn visit(id: &str, requires: &BTreeMap<String, Vec<String>>, seen: &mut BTreeSet<String>, order: &mut Vec<String>) {
        if !seen.insert(id.to_string()) {
            return;
        }
        for required in requires.get(id).into_iter().flatten() {
            if requires.contains_key(required) {
                visit(required, requires, seen, order);
            }
        }
        order.push(id.to_string());
    }
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    for id in requires.keys() {
        visit(id, requires, &mut seen, &mut order);
    }
    order
}

/// A node's target state from the Zone's desired state: `native`, `arch` and whether it runs containers come from the device.
pub fn ext_tools_for_node(desired: &BTreeMap<String, ExtToolsDesired>, os: &str, arch: &str, containers: bool) -> BTreeMap<String, NodeExtTools> {
    let native = ext_tools_platform_of_device(os, arch);
    let container = containers.then(|| ext_tools_container_platform(arch)).flatten();
    desired
        .iter()
        .map(|(id, d)| {
            let offered = |platform: Option<&'static ExtToolsPlatform>| platform.filter(|p| d.platforms.iter().any(|name| name == p.name)).map(|p| p.name.to_string());
            (
                id.clone(),
                NodeExtTools {
                    version: d.version.clone(),
                    pikg_digest: d.pikg_digest.clone(),
                    content_id: d.content_id.clone(),
                    app_doc_object_id: d.app_doc_object_id.clone(),
                    seed: d.seed,
                    enabled: d.enabled,
                    payload: offered(native),
                    container_payload: offered(container),
                    requires: d.requires.clone(),
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> ExtToolsManifest {
        ExtToolsManifest {
            object_extensions: None,
            schema: EXT_TOOLS_MANIFEST_SCHEMA.to_string(),
            id: "ext-media".to_string(),
            version: "1.2.0".to_string(),
            requires: vec![ExtToolsRequire { id: "ext-core".to_string(), version: ">=1.0".to_string() }],
            conflicts: vec![],
            provides: vec![ExtToolsCommand { command: "ffmpeg".to_string(), version_probe: "ffmpeg -version".to_string(), smoke: Some("smoke/ffmpeg.sh".to_string()), needs: vec![] }],
            platforms: vec!["linux-x86_64".to_string()],
            size_bytes: BTreeMap::new(),
            license: "LGPL-2.1".to_string(),
            desc: String::new(),
            online: vec![],
        }
    }

    fn entry(id: &str, version: &str, commands: &[&str], requires: &[(&str, &str)]) -> ExtToolsCatalogEntry {
        ExtToolsCatalogEntry {
            manifest: ExtToolsManifest {
                object_extensions: None,
                schema: EXT_TOOLS_MANIFEST_SCHEMA.to_string(),
                id: id.to_string(),
                version: version.to_string(),
                requires: requires.iter().map(|(id, version)| ExtToolsRequire { id: id.to_string(), version: version.to_string() }).collect(),
                conflicts: vec![],
                provides: commands.iter().map(|c| ExtToolsCommand { command: c.to_string(), version_probe: format!("{c} --version"), smoke: None, needs: vec![] }).collect(),
                platforms: vec!["linux-x86_64".to_string()],
                size_bytes: BTreeMap::new(),
                license: String::new(),
                desc: String::new(),
                online: vec![],
            },
            pikg_digest: format!("sha256:{id}-{version}"),
            content_id: format!("file:{id}-{version}"),
            app_id: format!("{id}.buckyos.bns.did"),
            app_doc_object_id: format!("appdoc:{id}-{version}"),
            seed: false,
            record: None,
        }
    }

    fn desired_of(e: &ExtToolsCatalogEntry) -> ExtToolsDesired {
        ExtToolsDesired {
            schema: EXT_TOOLS_DESIRED_SCHEMA.to_string(),
            app_id: e.app_id.clone(),
            version: e.manifest.version.clone(),
            pikg_digest: e.pikg_digest.clone(),
            content_id: e.content_id.clone(),
            app_doc_object_id: e.app_doc_object_id.clone(),
            seed: e.seed,
            enabled: true,
            platforms: e.manifest.platforms.clone(),
            requires: e.manifest.requires.iter().map(|r| r.id.clone()).collect(),
            by: "root".to_string(),
            at_ms: 1,
            previous: None,
            record: None,
        }
    }

    fn enabled(entries: &[&ExtToolsCatalogEntry]) -> BTreeMap<String, ExtToolsDesired> {
        entries.iter().map(|e| (e.manifest.id.clone(), desired_of(e))).collect()
    }

    fn enable(id: &str, version: Option<&str>) -> ExtToolsEnableRequest {
        ExtToolsEnableRequest { id: id.to_string(), version: version.map(str::to_string), ..Default::default() }
    }

    #[test]
    fn enabling_a_package_brings_its_chain_dependencies_first() {
        let core = entry("ext-core", "1.2.0", &["python3"], &[]);
        let old_core = entry("ext-core", "0.9.0", &["python3"], &[]);
        let media = entry("ext-media", "1.0.0", &["ffmpeg"], &[("ext-core", ">=1.0")]);
        let studio = entry("ext-studio", "2.0.0", &["blender"], &[("ext-media", "*")]);
        let catalog = vec![old_core.clone(), core.clone(), media.clone(), studio.clone()];
        let plan = ext_tools_plan_enable(&catalog, &BTreeMap::new(), &enable("ext-studio", None));
        assert!(plan.errors.is_empty(), "{:?}", plan.errors);
        let order: Vec<(&str, &str)> = plan.enable.iter().map(|e| (e.manifest.id.as_str(), e.manifest.version.as_str())).collect();
        assert_eq!(order, vec![("ext-core", "1.2.0"), ("ext-media", "1.0.0"), ("ext-studio", "2.0.0")]);

        let already = ext_tools_plan_enable(&catalog, &enabled(&[&core]), &enable("ext-media", None));
        assert_eq!(already.enable.len(), 1, "what is enabled and satisfies stays out of the plan");

        let too_old = ext_tools_plan_enable(&catalog, &enabled(&[&old_core]), &enable("ext-media", None));
        assert_eq!(too_old.enable[0].manifest.version, "1.2.0", "an enabled version that does not satisfy moves up");

        let missing = ext_tools_plan_enable(&[media.clone()], &BTreeMap::new(), &enable("ext-media", None));
        assert_eq!(missing.errors, vec!["ext-media requires ext-core >=1.0, which is not in the Repo".to_string()]);
        assert_eq!(ext_tools_plan_enable(&catalog, &BTreeMap::new(), &enable("ext-none", None)).errors, vec!["ext-none is not in the Repo".to_string()]);
        assert_eq!(ext_tools_plan_enable(&catalog, &BTreeMap::new(), &enable("ext-core", Some("3.0.0"))).errors, vec!["ext-core 3.0.0 is not in the Repo".to_string()]);
    }

    #[test]
    fn plans_refuse_cycles_conflicts_shadowing_and_broken_dependents() {
        let a = entry("ext-a", "1.0.0", &["a"], &[("ext-b", "*")]);
        let b = entry("ext-b", "1.0.0", &["b"], &[("ext-a", "*")]);
        assert!(ext_tools_plan_enable(&[a, b], &BTreeMap::new(), &enable("ext-a", None)).errors.iter().any(|e| e.contains("cycle")));

        let core = entry("ext-core", "1.0.0", &["python3", "ffmpeg"], &[]);
        let media = entry("ext-media", "1.0.0", &["ffmpeg"], &[]);
        let errors = ext_tools_plan_enable(&[core.clone(), media.clone()], &enabled(&[&core]), &enable("ext-media", None)).errors;
        assert_eq!(errors, vec!["ext-media and ext-core both provide ffmpeg".to_string()]);

        let mut declared = entry("ext-other", "1.0.0", &["other"], &[]);
        declared.manifest.conflicts = vec!["ext-core".to_string()];
        let errors = ext_tools_plan_enable(&[core.clone(), declared], &enabled(&[&core]), &enable("ext-other", None)).errors;
        assert_eq!(errors, vec!["ext-other and ext-core declare a conflict".to_string()]);

        let shadow = entry("ext-shadow", "1.0.0", &["xagent", "buckyos"], &[]);
        assert_eq!(ext_tools_plan_enable(&[shadow], &BTreeMap::new(), &enable("ext-shadow", None)).errors, vec!["ext-shadow provides standard commands: xagent, buckyos".to_string()]);

        let dependent = entry("ext-dep", "1.0.0", &["dep"], &[("ext-core", "^1.0")]);
        let next_core = entry("ext-core", "2.0.0", &["python3", "ffmpeg"], &[]);
        let catalog = vec![core.clone(), next_core, dependent.clone()];
        let errors = ext_tools_plan_enable(&catalog, &enabled(&[&core, &dependent]), &enable("ext-core", Some("2.0.0"))).errors;
        assert_eq!(errors, vec!["ext-dep needs ext-core ^1.0, not 2.0.0".to_string()]);

        let refused = ext_tools_plan_disable(&catalog, &enabled(&[&core, &dependent]), "ext-core");
        assert_eq!(refused.errors, vec!["ext-dep requires ext-core: disable it first".to_string()]);
        assert!(ext_tools_plan_disable(&catalog, &enabled(&[&core, &dependent]), "ext-dep").errors.is_empty());
    }

    #[test]
    fn the_sub_packages_of_a_pikg_are_its_manifest_platforms() {
        let mut manifest = manifest();
        manifest.platforms = vec!["linux-x86_64".to_string(), "darwin-arm64".to_string()];
        assert!(ext_tools_sub_pkg_errors(&manifest, ["ext_tools_linux_x86_64", "ext_tools_darwin_arm64"]).is_empty());
        assert_eq!(ext_tools_sub_pkg_errors(&manifest, ["ext_tools_linux_x86_64"]), vec!["the manifest lists platform `darwin-arm64` with no sub package".to_string()]);
        assert_eq!(
            ext_tools_sub_pkg_errors(&manifest, ["ext_tools_linux_x86_64", "ext_tools_darwin_arm64", "ext_tools_windows_x86_64", "agent"]),
            vec!["`agent` is not an extension package's sub package".to_string(), "the manifest does not list platform `windows-x86_64`".to_string()]
        );
    }

    #[test]
    fn versions_are_chosen_within_one_publisher_and_go_down_only_back() {
        let ours = |version: &str| entry("ext-x", version, &["x"], &[]);
        let theirs = |version: &str| {
            let mut other = entry("ext-x", version, &["x"], &[]);
            other.app_id = "ext-x.someone.bns.did".to_string();
            other.pikg_digest = format!("sha256:other-{version}");
            other.app_doc_object_id = format!("appdoc:other-{version}");
            other
        };
        let catalog = vec![ours("1.0.0"), ours("2.0.0"), theirs("3.0.0")];
        let ambiguous = ext_tools_plan_enable(&catalog, &BTreeMap::new(), &enable("ext-x", None));
        assert!(ambiguous.errors[0].contains("more than one publisher"), "{:?}", ambiguous.errors);

        let one = enabled(&[&ours("1.0.0")]);
        let upgrade = ext_tools_plan_enable(&catalog, &one, &enable("ext-x", None));
        assert!(upgrade.errors.is_empty(), "{:?}", upgrade.errors);
        assert_eq!(upgrade.enable[0].manifest.version, "2.0.0", "the newest of the enabled publisher, not of anyone");
        assert_eq!(upgrade.decisions["ext-x"], PikgVersionDecision::Upgrade);
        assert_eq!(ext_tools_plan_enable(&catalog, &one, &enable("ext-x", Some("1.0.0"))).decisions["ext-x"], PikgVersionDecision::Satisfied);

        let mut other_publisher = ExtToolsEnableRequest { app_id: Some("ext-x.someone.bns.did".to_string()), ..enable("ext-x", None) };
        let refused = ext_tools_plan_enable(&catalog, &one, &other_publisher);
        assert_eq!(refused.errors.len(), 1, "{:?}", refused.errors);
        assert!(refused.errors[0].contains("replaces it"));
        other_publisher.replace = true;
        let replaced = ext_tools_plan_enable(&catalog, &one, &other_publisher);
        assert!(replaced.errors.is_empty(), "{:?}", replaced.errors);
        assert_eq!(replaced.replaces, vec![ExtToolsReplacement { id: "ext-x".to_string(), app_id: "ext-x.buckyos.bns.did".to_string(), by_app_id: "ext-x.someone.bns.did".to_string() }]);
        assert_eq!(replaced.decisions["ext-x"], PikgVersionDecision::Install);

        let mut two = enabled(&[&ours("2.0.0")]);
        two.get_mut("ext-x").unwrap().previous = Some(ours("1.0.0").version_ref());
        let down = ext_tools_plan_enable(&catalog, &two, &enable("ext-x", Some("1.0.0")));
        assert!(down.errors[0].contains("lower than the installed"), "{:?}", down.errors);
        let back = ext_tools_plan_enable(&catalog, &two, &ExtToolsEnableRequest { rollback: true, ..enable("ext-x", None) });
        assert!(back.errors.is_empty(), "{:?}", back.errors);
        assert_eq!(back.enable[0].manifest.version, "1.0.0");
        assert_eq!(back.decisions["ext-x"], PikgVersionDecision::RollbackToPrevious);
        assert!(ext_tools_plan_enable(&catalog, &one, &ExtToolsEnableRequest { rollback: true, ..enable("ext-x", None) }).errors[0].contains("no previous version"));

        let mut rebuilt = ours("2.0.0");
        rebuilt.app_doc_object_id = "appdoc:rebuilt".to_string();
        rebuilt.pikg_digest = "sha256:rebuilt".to_string();
        let same_version = ext_tools_plan_enable(&[rebuilt.clone()], &enabled(&[&ours("2.0.0")]), &enable("ext-x", None));
        assert!(same_version.errors[0].contains("different content"), "{:?}", same_version.errors);
        let mut resigned = ours("2.0.0");
        resigned.pikg_digest = "sha256:signed".to_string();
        assert_eq!(
            ext_tools_plan_enable(&[resigned], &enabled(&[&ours("2.0.0")]), &enable("ext-x", None)).decisions["ext-x"],
            PikgVersionDecision::Satisfied,
            "another file around the same AppDoc is the same package"
        );
    }

    #[test]
    fn a_package_only_the_seed_has_says_so() {
        let mut fonts = entry("ext-fonts", "1.0.0", &[], &[]);
        fonts.seed = true;
        fonts.content_id = String::new();
        let plan = ext_tools_plan_enable(std::slice::from_ref(&fonts), &BTreeMap::new(), &enable("ext-fonts", None));
        assert!(plan.errors.is_empty(), "{:?}", plan.errors);
        assert!(plan.enable[0].seed);
        assert_eq!(plan.notes, vec!["ext-fonts 1.0.0 is not in the Repo: it came with BuckyOS, and each node installs it from the seed of its own release".to_string()]);
        let missing = ext_tools_plan_enable(std::slice::from_ref(&fonts), &BTreeMap::new(), &enable("ext-fonts", Some("2.0.0")));
        assert_eq!(missing.errors, vec!["ext-fonts 2.0.0 is not in the Repo; this BuckyOS came with ext-fonts 1.0.0".to_string()]);
        let repo = entry("ext-fonts", "1.0.0", &[], &[]);
        assert!(!ext_tools_plan_enable(&[fonts, repo], &BTreeMap::new(), &enable("ext-fonts", None)).enable[0].seed, "the Repo's copy of a version first");
    }

    #[test]
    fn a_node_installs_what_a_package_requires_first() {
        let requires = BTreeMap::from([
            ("a-tool".to_string(), vec!["z-core".to_string()]),
            ("m-media".to_string(), vec!["z-core".to_string(), "gone".to_string()]),
            ("z-core".to_string(), vec![]),
            ("b-loop".to_string(), vec!["c-loop".to_string()]),
            ("c-loop".to_string(), vec!["b-loop".to_string()]),
        ]);
        assert_eq!(ext_tools_install_order(&requires), vec!["z-core", "a-tool", "c-loop", "b-loop", "m-media"]);
    }

    #[test]
    fn a_desired_record_from_before_app_ids_does_not_read() {
        let mut record = serde_json::json!({"schema": EXT_TOOLS_DESIRED_SCHEMA, "version": "1.0.0", "pikg_digest": "sha256:a", "content_id": "file:a", "enabled": true, "platforms": ["linux-x86_64"], "by": "root", "at_ms": 1});
        assert!(ExtToolsDesired::parse("ext-core", &record.to_string()).is_err());
        record["app_id"] = serde_json::json!("ext-core.buckyos.bns.did");
        let desired = ExtToolsDesired::parse("ext-core", &record.to_string()).unwrap();
        assert!(desired.previous.is_none() && desired.record.is_none());
        let node = &ext_tools_for_node(&BTreeMap::from([("ext-core".to_string(), desired)]), "linux", "amd64", false)["ext-core"];
        assert!(node.is_same_package(Some("sha256:a"), None));
        assert!(!node.is_same_package(Some("sha256:b"), Some("")), "no AppDoc id to go by");
    }

    #[test]
    fn a_desired_record_without_its_schema_does_not_read() {
        let mut record = serde_json::to_value(desired_of(&entry("ext-core", "1.0.0", &[], &[]))).unwrap();
        ExtToolsDesired::parse("ext-core", &record.to_string()).unwrap();
        record.as_object_mut().unwrap().remove("schema");
        let error = ExtToolsDesired::parse("ext-core", &record.to_string()).unwrap_err();
        assert!(error.contains(&ext_tools_desired_key("ext-core")) && error.contains(crate::completed_install::PRE_RELEASE_DATA_HINT), "{error}");
        record["schema"] = serde_json::json!(EXT_TOOLS_DESIRED_SCHEMA);
        record["note"] = serde_json::json!("unknown");
        assert!(ExtToolsDesired::parse("ext-core", &record.to_string()).is_err());
    }

    #[test]
    fn a_package_without_an_app_id_is_no_version_of_another_publishers() {
        let mut nameless = entry("ext-x", "2.0.0", &[], &[]);
        nameless.app_id = String::new();
        let enabled = enabled(&[&entry("ext-x", "1.0.0", &[], &[])]);
        let plan = ext_tools_plan_enable(&[nameless], &enabled, &enable("ext-x", None));
        assert!(!plan.errors.is_empty() && plan.enable.is_empty(), "{plan:?}");
    }

    #[test]
    fn a_node_gets_the_payloads_of_its_platforms() {
        let mut package = entry("ext-core", "1.0.0", &["python3"], &[]);
        package.manifest.platforms = vec!["linux-x86_64".to_string(), "darwin-arm64".to_string()];
        let desired = enabled(&[&package]);
        let linux = &ext_tools_for_node(&desired, "linux", "amd64", true)["ext-core"];
        assert_eq!(linux.payload.as_deref(), Some("linux-x86_64"));
        assert_eq!(linux.container_payload.as_deref(), Some("linux-x86_64"));
        let mac = &ext_tools_for_node(&desired, "apple", "aarch64", false)["ext-core"];
        assert_eq!(mac.payload.as_deref(), Some("darwin-arm64"));
        assert_eq!(mac.container_payload, None);
        let mac_with_docker = &ext_tools_for_node(&desired, "apple", "aarch64", true)["ext-core"];
        assert_eq!(mac_with_docker.container_payload, None, "no linux-aarch64 payload");
        let windows = &ext_tools_for_node(&desired, "windows", "amd64", true)["ext-core"];
        assert_eq!(windows.payload, None, "unsupported");
        assert_eq!(windows.container_payload.as_deref(), Some("linux-x86_64"));
    }

    #[test]
    fn versions_compare_as_versions() {
        assert!(ext_tools_version_matches("1.2.0", ">=1.0"));
        assert!(!ext_tools_version_matches("0.9.0", ">=1.0"));
        assert!(ext_tools_version_matches("1.2", ">=1.0"));
        assert!(ext_tools_version_matches("anything", "*"));
        assert!(!ext_tools_version_matches("anything", ">=1.0"));
        let mut entries = vec![entry("x", "1.9.0", &["x"], &[]), entry("x", "1.10.0", &["x"], &[])];
        ext_tools_sort_versions(&mut entries);
        assert_eq!(entries[0].manifest.version, "1.10.0");
    }

    #[test]
    fn keys_and_platforms_name_each_other() {
        for platform in EXT_TOOLS_PLATFORMS {
            assert_eq!(platform.key, format!("{EXT_TOOLS_SUB_PKG_PREFIX}{}", platform.name.replace('-', "_")));
            assert_eq!(ext_tools_platform_of_key(platform.key), Some(&platform));
            assert_eq!(ext_tools_platform(platform.name), Some(&platform));
        }
        assert!(ext_tools_platform_of_key("ext_tools_windows_aarch64").is_none(), "Windows arm64 is not a platform");
    }

    #[test]
    fn a_manifest_says_what_it_provides_and_nothing_else() {
        assert!(manifest().validate().is_ok());
        let raw = serde_json::to_string(&manifest()).unwrap();
        assert_eq!(ExtToolsManifest::parse(&raw).unwrap(), manifest());
        let mut value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        value["writes"] = serde_json::json!(["/usr/bin"]);
        assert!(ExtToolsManifest::parse(&value.to_string()).is_err(), "a package does not declare what it writes");
        for change in [
            (|m: &mut ExtToolsManifest| m.schema = "other".to_string()) as fn(&mut ExtToolsManifest),
            |m| m.id = "Ext Media".to_string(),
            |m| m.provides.clear(),
            |m| m.provides.push(m.provides[0].clone()),
            |m| m.provides[0].command = "../sh".to_string(),
            |m| m.provides[0].smoke = Some("../escape.sh".to_string()),
            |m| m.platforms = vec!["windows-aarch64".to_string()],
            |m| m.requires[0].id = "ext-media".to_string(),
            |m| m.conflicts = vec!["ext-media".to_string()],
        ] {
            let mut bad = manifest();
            change(&mut bad);
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    fn online_manifest() -> ExtToolsManifest {
        let mut manifest = manifest();
        manifest.online = vec![ExtToolsOnlineItem {
            id: "chromium".to_string(),
            version: "159.0.8154.6".to_string(),
            desc: "A browser".to_string(),
            license: "Upstream's, from the upstream".to_string(),
            auto: true,
            platforms: BTreeMap::from([(
                "linux-x86_64".to_string(),
                ExtToolsOnlineSource {
                    url: "https://storage.googleapis.com/chrome-for-testing-public/159.0.8154.6/linux64/chrome-linux64.zip".to_string(),
                    sha256: "ab".repeat(32),
                    size_bytes: 170_000_000,
                    format: "zip".to_string(),
                    into: Some("chromium-1255".to_string()),
                    rename: vec![("chromium-1255/chrome-linux64/chrome".to_string(), "chromium-1255/chrome-linux64/chrome-bin".to_string())],
                    overlay: Some("online/chromium".to_string()),
                },
            )]),
        }];
        manifest.provides[0].needs = vec!["chromium".to_string()];
        manifest
    }

    #[test]
    fn an_online_item_names_an_https_archive_and_stays_inside_its_directory() {
        let manifest = online_manifest();
        manifest.validate().unwrap();
        let mut fonts = manifest.clone();
        fonts.provides.clear();
        fonts.validate().expect("a package may only declare online items");
        let raw = serde_json::to_string(&manifest).unwrap();
        assert_eq!(ExtToolsManifest::parse(&raw).unwrap(), manifest);
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["online"][0]["platforms"]["linux-x86_64"]["rename"][0], serde_json::json!(["chromium-1255/chrome-linux64/chrome", "chromium-1255/chrome-linux64/chrome-bin"]));
        assert_eq!(value["provides"][0]["needs"], serde_json::json!(["chromium"]));
        assert!(serde_json::to_value(self::manifest()).unwrap().get("online").is_none(), "a package without online items says nothing about them");

        fn source(m: &mut ExtToolsManifest) -> &mut ExtToolsOnlineSource {
            m.online[0].platforms.get_mut("linux-x86_64").unwrap()
        }
        for change in [
            (|m: &mut ExtToolsManifest| m.online[0].id = "Chromium".to_string()) as fn(&mut ExtToolsManifest),
            |m| m.online.push(m.online[0].clone()),
            |m| m.online[0].version = "1 2".to_string(),
            |m| m.online[0].platforms.clear(),
            |m| {
                let entry = m.online[0].platforms["linux-x86_64"].clone();
                m.online[0].platforms.insert("darwin-arm64".to_string(), entry);
            },
            |m| source(m).url = "http://storage.googleapis.com/chrome.zip".to_string(),
            |m| source(m).url = "https://".to_string(),
            |m| source(m).url = "file:///etc/passwd".to_string(),
            |m| source(m).sha256 = "abc".to_string(),
            |m| source(m).sha256 = "zz".repeat(32),
            |m| source(m).size_bytes = 0,
            |m| source(m).format = "7z".to_string(),
            |m| source(m).into = Some("../outside".to_string()),
            |m| source(m).into = Some("/abs".to_string()),
            |m| source(m).rename = vec![("a".to_string(), "../b".to_string())],
            |m| source(m).rename = vec![("a".to_string(), "a".to_string())],
            |m| source(m).overlay = Some("store/ext-media/overlay".to_string()),
            |m| source(m).overlay = Some("online/chromium/../other".to_string()),
            |m| source(m).overlay = Some("online/chromium-other".to_string()),
            |m| m.provides[0].needs = vec!["firefox".to_string()],
            |m| m.provides[0].needs = vec!["chromium".to_string(), "chromium".to_string()],
        ] {
            let mut bad = online_manifest();
            change(&mut bad);
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        let mut unknown: serde_json::Value = serde_json::from_str(&raw).unwrap();
        unknown["online"][0]["platforms"]["linux-x86_64"]["mirror"] = serde_json::json!("https://mirror.example/chrome.zip");
        assert!(ExtToolsManifest::parse(&unknown.to_string()).is_err(), "the upstream's address is the only one");
        assert!(online_url_allowed("http://127.0.0.1:1/x"), "this crate's own tests serve from the loopback address");
        assert!(!online_url_allowed("http://localhost:1/x"));
    }

    /// publish/exttool/ext-fonts: online items only, none downloaded without being asked, and its payload passes.
    #[test]
    fn the_font_package_declares_its_fonts_and_provides_no_command() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../publish/exttool/ext-fonts");
        let raw = std::fs::read_to_string(source.join(EXT_TOOLS_MANIFEST_FILE)).unwrap();
        let manifest = ExtToolsManifest::parse(&raw).unwrap();
        assert!(manifest.provides.is_empty());
        assert!(!manifest.online.is_empty() && manifest.online.iter().all(|item| !item.auto));
        let dir = std::env::temp_dir().join(format!("ext-tools-payload-fonts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("store/ext-fonts")).unwrap();
        std::fs::write(dir.join(EXT_TOOLS_MANIFEST_FILE), &raw).unwrap();
        std::fs::copy(source.join("fonts.conf"), dir.join("store/ext-fonts/fonts.conf")).unwrap();
        for platform in &manifest.platforms {
            assert!(ext_tools_payload_errors(&manifest, ext_tools_platform(platform).unwrap(), &dir).is_empty(), "{platform}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_payload_holds_the_overlays_of_its_online_items_and_of_no_others() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ext-tools-payload-online-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.as_path();
        let manifest = online_manifest();
        let linux = ext_tools_platform("linux-x86_64").unwrap();
        for sub in ["bin", "smoke", "store/ext-media"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        std::fs::write(root.join(EXT_TOOLS_MANIFEST_FILE), serde_json::to_string(&manifest).unwrap()).unwrap();
        std::fs::write(root.join("smoke/ffmpeg.sh"), "#!/bin/sh\n").unwrap();
        std::fs::write(root.join("bin/ffmpeg"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(root.join("bin/ffmpeg"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(ext_tools_payload_errors(&manifest, linux, root), vec!["online/chromium: the overlay of online item `chromium` is missing".to_string()]);

        std::fs::create_dir_all(root.join("online/chromium/chromium-1255")).unwrap();
        assert!(ext_tools_payload_errors(&manifest, linux, root).is_empty());

        std::fs::create_dir_all(root.join("online/firefox")).unwrap();
        assert_eq!(ext_tools_payload_errors(&manifest, linux, root), vec!["online/firefox: not an online item of the package".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_payload_has_its_launchers_and_only_its_own_tree() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ext-tools-payload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.as_path();
        let manifest = manifest();
        let linux = ext_tools_platform("linux-x86_64").unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("smoke")).unwrap();
        std::fs::create_dir_all(root.join("store/ext-media")).unwrap();
        std::fs::write(root.join(EXT_TOOLS_MANIFEST_FILE), serde_json::to_string(&manifest).unwrap()).unwrap();
        std::fs::write(root.join("smoke/ffmpeg.sh"), "#!/bin/sh\n").unwrap();
        let errors = ext_tools_payload_errors(&manifest, linux, root);
        assert_eq!(errors, vec!["bin/ffmpeg: no executable launcher".to_string()]);

        std::fs::write(root.join("bin/ffmpeg"), "#!/bin/sh\n").unwrap();
        assert_eq!(ext_tools_payload_errors(&manifest, linux, root).len(), 1, "not executable yet");
        std::fs::set_permissions(root.join("bin/ffmpeg"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(ext_tools_payload_errors(&manifest, linux, root).is_empty());

        std::fs::create_dir_all(root.join("store/pandoc")).unwrap();
        std::fs::write(root.join("uv-cache"), "").unwrap();
        std::fs::remove_file(root.join("smoke/ffmpeg.sh")).unwrap();
        let errors = ext_tools_payload_errors(&manifest, linux, root);
        assert_eq!(errors.len(), 3, "{errors:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
