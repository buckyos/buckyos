use std::path::{Component, Path, PathBuf};

use crate::AgentToolError;

pub const MAX_SESSION_ID_LEN: usize = 180;

/// Expand a leading `~` / `~/...` into `$HOME`. Returns the input unchanged
/// for anything else (including `~user/...`, which would require a passwd
/// lookup and is intentionally out of scope). When `$HOME` is unset the
/// input is also returned unchanged so the caller surfaces a normal
/// "not found" error rather than a confusing one.
pub fn expand_home(raw: &str) -> String {
    if raw != "~" && !raw.starts_with("~/") {
        return raw.to_string();
    }
    let Some(home) = std::env::var_os("HOME") else {
        return raw.to_string();
    };
    if raw == "~" {
        return home.to_string_lossy().into_owned();
    }
    let home = Path::new(&home);
    home.join(&raw[2..]).to_string_lossy().into_owned()
}

pub fn normalize_abs_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = normalized.pop();
            }
            Component::Normal(seg) => normalized.push(seg),
        }
    }
    normalized
}

/// Resolve a CLI-provided raw path against the shell's working
/// directory, canonicalizing if possible. Used by `write_file` /
/// `edit_file` CLI parsers to expand relative paths the user typed.
pub fn rewrite_path_with_shell_cwd(raw_path: String, current_dir: &Path) -> String {
    let path = Path::new(raw_path.trim());
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        current_dir.join(path)
    };
    std::fs::canonicalize(&absolute)
        .unwrap_or_else(|_| normalize_abs_path(&absolute))
        .to_string_lossy()
        .to_string()
}

pub fn to_abs_path(path: &Path) -> Result<PathBuf, AgentToolError> {
    if path.is_absolute() {
        Ok(normalize_abs_path(path))
    } else {
        std::env::current_dir()
            .map(|cwd| normalize_abs_path(&cwd.join(path)))
            .map_err(|err| AgentToolError::ExecFailed(format!("read current_dir failed: {err}")))
    }
}

pub fn resolve_path_from_root(root: &Path, raw_path: &str) -> Result<PathBuf, AgentToolError> {
    if raw_path.trim().is_empty() {
        return Err(AgentToolError::InvalidArgs(
            "path cannot be empty".to_string(),
        ));
    }
    let user_path = Path::new(raw_path);
    let candidate = if user_path.is_absolute() {
        user_path.to_path_buf()
    } else {
        root.join(user_path)
    };
    Ok(normalize_abs_path(&candidate))
}

/// The names in `path` that break the file name rules (R1-R6 of
/// `buckyos_api::portable_name`, design/path_usage.md "文件名规则"), each with the
/// path up to and including it. The caller checks which of them a write would
/// create: names that already exist stay usable.
pub fn unportable_names(
    path: &Path,
) -> Vec<(PathBuf, String, Vec<buckyos_api::portable_name::Rule>)> {
    let mut prefix = PathBuf::new();
    let mut found = Vec::new();
    for component in path.components() {
        prefix.push(component.as_os_str());
        let Component::Normal(name) = component else {
            continue;
        };
        let name = name.to_string_lossy();
        let rules = buckyos_api::portable_name::check(&name);
        if !rules.is_empty() {
            found.push((prefix.clone(), name.into_owned(), rules));
        }
    }
    found
}

/// What a tool tells the model when a name it chose for a new file or folder
/// breaks the file name rules.
pub fn unportable_name_error(
    raw_path: &str,
    name: &str,
    rules: &[buckyos_api::portable_name::Rule],
) -> AgentToolError {
    let reasons: Vec<String> = rules
        .iter()
        .map(|rule| format!("{}: {}", rule.code(), rule.describe()))
        .collect();
    AgentToolError::InvalidArgs(format!(
        "cannot create `{raw_path}`: the name `{name}` breaks the file name rules ({}). Files in BuckyOS must keep their names on Windows, macOS and Linux; choose another name",
        reasons.join("; ")
    ))
}

pub fn sanitize_session_id_for_path(session_id: &str) -> Result<String, AgentToolError> {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return Err(AgentToolError::InvalidArgs(
            "session_id cannot be empty".to_string(),
        ));
    }
    if session_id.len() > MAX_SESSION_ID_LEN {
        return Err(AgentToolError::InvalidArgs(format!(
            "session_id too long (>{MAX_SESSION_ID_LEN})"
        )));
    }
    if session_id == "." || session_id == ".." {
        return Err(AgentToolError::InvalidArgs(
            "session_id cannot be `.` or `..`".to_string(),
        ));
    }
    if session_id.contains('/') || session_id.contains('\\') {
        return Err(AgentToolError::InvalidArgs(
            "session_id cannot contain path separators".to_string(),
        ));
    }
    if session_id.chars().any(|ch| ch.is_control()) {
        return Err(AgentToolError::InvalidArgs(
            "session_id cannot contain control characters".to_string(),
        ));
    }
    Ok(session_id.to_string())
}

pub fn session_record_path(
    sessions_root: &Path,
    session_id: &str,
    file_name: &str,
) -> Result<PathBuf, AgentToolError> {
    let session_id = sanitize_session_id_for_path(session_id)?;
    Ok(sessions_root.join(session_id).join(file_name))
}
