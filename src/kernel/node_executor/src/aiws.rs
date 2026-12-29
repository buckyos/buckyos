use crate::{store::OpIdentity, ExecutorAdmission, ExecutorInner};
use buckyos_api::{ExecutorError, ExecutorErrorCode, ExecutorProfile};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

#[derive(Deserialize)]
struct Distribution {
    schema_version: u32,
    deno_sha256: String,
    npm_files: Vec<PackageFile>,
}

#[derive(Deserialize)]
struct PackageFile {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(PartialEq)]
struct FileStamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    inode_change: (u64, u64, i64, i64),
}

impl FileStamp {
    fn read(path: &Path) -> Option<Self> {
        if path.canonicalize().ok()? != path {
            return None;
        }
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        Some(Self {
            size: meta.len(),
            modified: meta.modified().ok()?,
            #[cfg(unix)]
            inode_change: {
                use std::os::unix::fs::MetadataExt;
                (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
            },
        })
    }
}

/// The installation directory and its release manifest are provided by the
/// host. Neither the request nor the profile can supply a loader or manifest.
pub(crate) struct InstalledProvider {
    pub root: PathBuf,
    files: Vec<(PathBuf, FileStamp)>,
}

impl InstalledProvider {
    pub fn load(root: &Path) -> Option<Self> {
        if !root.is_absolute() {
            return None;
        }
        let root = root.canonicalize().ok()?.join("libexec/buckyos-tool");
        let manifest = root.join("distribution.json");
        let stamp = FileStamp::read(&manifest)?;
        let release: Distribution = serde_json::from_slice(&std::fs::read(&manifest).ok()?).ok()?;
        let required = [
            "cli/deno.json",
            "cli/runtime/aiws_job.ts",
            "cli/runtime/aiws_device.ts",
        ];
        let deno = crate::spawn::aiws_runtime(&root);
        if release.schema_version != 1
            || !crate::spawn::executable_available(&deno)
            || required
                .iter()
                .any(|name| !release.npm_files.iter().any(|entry| entry.path == *name))
        {
            return None;
        }
        let mut files = vec![(manifest, stamp)];
        for entry in release.npm_files {
            let path = Path::new(&entry.path);
            if !path.components().all(|c| matches!(c, Component::Normal(_))) {
                return None;
            }
            let path = root.join(path);
            let stamp = FileStamp::read(&path)?;
            if stamp.size != entry.size || !verified(&path, &entry.sha256)? {
                return None;
            }
            files.push((path, stamp));
        }
        files.push((deno.clone(), FileStamp::read(&deno)?));
        if !verified(&deno, &release.deno_sha256)? {
            return None;
        }
        Some(Self { root, files })
    }

    pub fn unchanged(&self) -> bool {
        self.files
            .iter()
            .all(|(path, stamp)| FileStamp::read(path).as_ref() == Some(stamp))
    }
}

fn verified(path: &Path, expected: &str) -> Option<bool> {
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path).ok()?, &mut hash).ok()?;
    Some(format!("{:x}", hash.finalize()) == expected)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job<'a> {
    id: &'a str,
    version: u32,
    binding: Binding<'a>,
    args: Value,
    trigger: &'a str,
    workspace_id: &'a str,
    run_id: &'a str,
    operation_id: &'a str,
    identity: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding<'a> {
    runtime_id: &'a str,
    profile_id: &'a str,
    executor_id: Option<&'a str>,
    node_did: Option<&'a str>,
    account: &'a str,
    repos: Vec<&'a str>,
    isolated: bool,
    os: Option<&'a str>,
    #[serde(rename = "name")]
    _name: Option<&'a str>,
}

fn denied(why: &str) -> ExecutorError {
    ExecutorError::new(ExecutorErrorCode::Forbidden, why)
}

fn permitted(profile: &ExecutorProfile, list: &str, value: &str) -> bool {
    !value.is_empty()
        && !value.contains('*')
        && profile.env.get(list).is_some_and(|csv| {
            csv.split(',').any(|entry| {
                if list == "AIWS_REPOS" {
                    entry.trim().eq_ignore_ascii_case(value)
                } else {
                    entry.trim() == value
                }
            })
        })
}

fn forbidden_arg(value: &Value, repos: &[&str]) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|v| forbidden_arg(v, repos)),
        Value::Object(args) => args.iter().any(|(key, v)| {
            matches!(
                key.as_str(),
                "argv"
                    | "cmd"
                    | "command"
                    | "executable"
                    | "shell"
                    | "script"
                    | "env"
                    | "cwd"
                    | "endpoint"
                    | "identity"
                    | "zone"
                    | "token"
                    | "session_token"
                    | "profile"
                    | "profile_id"
                    | "confirm"
                    | "confirmed"
            ) || (key == "repo"
                && !v
                    .as_str()
                    .is_some_and(|name| repos.iter().any(|repo| repo.eq_ignore_ascii_case(name))))
                || forbidden_arg(v, repos)
        }),
        _ => false,
    }
}

pub(crate) fn authorize(
    inner: &ExecutorInner,
    profile: &ExecutorProfile,
    actor: &OpIdentity,
    value: &Value,
) -> Result<(), ExecutorError> {
    let job = Job::deserialize(value)
        .map_err(|_| ExecutorError::new(ExecutorErrorCode::InvalidArgument, "invalid AIWS job"))?;
    let b = job.binding;
    if job.version != 1 || !job.args.is_object() || forbidden_arg(&job.args, &b.repos) {
        return Err(denied("unsupported AIWS job contract"));
    }
    if job.identity != actor.actor.agent_did
        || job.operation_id != actor.op_id
        || job.run_id != actor.run_id
        || b.profile_id != actor.profile_id
        || b.runtime_id != actor.runtime_id
        || !permitted(profile, "AIWS_WORKSPACES", job.workspace_id)
    {
        return Err(denied(
            "AIWS job is outside the authorized execution context",
        ));
    }
    let standalone = inner.admission == ExecutorAdmission::Wss && inner.buckyos_root.is_none();
    let coding_host = inner.admission == ExecutorAdmission::Node || standalone;
    let (node, executor) = match inner.admission {
        ExecutorAdmission::Node => (Some(inner.node_did.as_str()), None),
        ExecutorAdmission::Wss => (None, Some(inner.node_id.as_str())),
    };
    if b.node_did != node
        || b.executor_id != executor
        || b.os.is_some_and(|os| os != std::env::consts::OS)
    {
        return Err(denied("AIWS device identity changed"));
    }
    if !b
        .repos
        .iter()
        .all(|repo| permitted(profile, "AIWS_REPOS", repo))
        || b.repos.is_empty()
    {
        return Err(denied("repository is outside the device grant"));
    }
    let isolated = profile.env.get("AIWS_ISOLATED").is_some_and(|v| v == "1");
    if !matches!(job.trigger, "manual" | "schedule") || b.isolated != isolated {
        return Err(denied("AIWS device policy mismatch"));
    }
    match job.id {
        "github.status" | "github.issues" | "github.pulls" if !isolated => {}
        "github.pull" if !isolated && job.args["detail"] != true => {}
        "github.pull" | "github.snapshot" | "github.prepare" | "github.bundle"
        | "github.accept" | "github.push" | "github.issue" | "github.propose" | "github.review"
        | "github.candidate"
            if !isolated && job.trigger == "manual" => {}
        "coding.analyze" | "coding.develop" | "coding.verify" | "coding.test"
            if coding_host && isolated && job.trigger == "manual" => {}
        _ => return Err(denied("AIWS operation is not allowed on this device")),
    }
    #[cfg(unix)]
    {
        let uid = profile
            .run_as
            .as_ref()
            .map(|r| r.uid)
            .unwrap_or(inner.identity.uid);
        if uid == 0 || !crate::ops::passwd_entry(uid).is_some_and(|(_, name)| name == b.account) {
            return Err(denied("AIWS jobs require the bound non-root account"));
        }
    }
    #[cfg(windows)]
    if b.account.is_empty() || !std::env::var("USERNAME").is_ok_and(|name| name == b.account) {
        return Err(denied("AIWS job account changed"));
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn installation_requires_a_matching_runtime_and_provider_in_the_trusted_directory() {
        let root = tempfile::tempdir().unwrap();
        let tool = root.path().join("libexec/buckyos-tool");
        let deno = crate::spawn::aiws_runtime(&tool);
        std::fs::create_dir_all(tool.join("runtime")).unwrap();
        std::fs::create_dir_all(tool.join("cli/runtime")).unwrap();
        std::fs::write(&deno, "runtime").unwrap();
        std::fs::set_permissions(&deno, std::fs::Permissions::from_mode(0o755)).unwrap();
        let files = [
            "cli/deno.json",
            "cli/runtime/aiws_job.ts",
            "cli/runtime/aiws_device.ts",
        ]
        .map(|file| {
            std::fs::write(tool.join(file), "{}").unwrap();
            json!({"path":file, "size":2, "sha256":format!("{:x}", Sha256::digest(b"{}"))})
        });
        let load = || InstalledProvider::load(root.path());
        assert!(load().is_none());
        let release = json!({"schema_version":1,"npm_files":files,"deno_sha256":format!("{:x}", Sha256::digest(b"runtime"))});
        std::fs::write(tool.join("distribution.json"), release.to_string()).unwrap();
        let installed = load().unwrap();
        assert!(installed.unchanged());
        std::fs::write(&deno, "altered").unwrap();
        assert!(load().is_none() && !installed.unchanged());
        std::fs::write(&deno, "runtime").unwrap();
        let script = tool.join("cli/runtime/aiws_job.ts");
        std::fs::write(&script, "[]").unwrap();
        assert!(load().is_none());
        std::fs::remove_file(&script).unwrap();
        symlink(tool.join("cli/runtime/aiws_device.ts"), &script).unwrap();
        assert!(load().is_none());
    }
}
