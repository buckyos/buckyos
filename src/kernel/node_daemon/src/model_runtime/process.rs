//! Engine processes. An engine never outlives the node_daemon that started it: on Linux it gets its own process group
//! and SIGKILL when its parent goes (`PR_SET_PDEATHSIG`); on Windows it joins a Job Object that kills it when the
//! node_daemon's handle closes. The parent-death signal follows the thread that forked, so every engine is forked by
//! one thread that lives as long as the process.
//!
//! A record (`engines/<key>.engine.json`) names the process and the node_daemon that owns it. A record from another
//! node_daemon is an engine that should have died with it (it can live on macOS): it is stopped and forgotten, and the
//! instance starts afresh, bound to this node_daemon.

use super::engine::EngineCommand;
use crate::service_pkg::{process_identity_is_current, read_process_identity, ProcessIdentity};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{mpsc, Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EngineRecord {
    pub pid: i32,
    pub start_time: u64,
    pub owner_pid: i32,
    pub owner_start: u64,
    pub app_id: String,
    pub engine: String,
    pub backend: String,
    pub port: u16,
    pub started_at: u64,
    #[serde(default)]
    pub ready_at: u64,
    pub log: PathBuf,
}

impl EngineRecord {
    pub(crate) fn identity(&self) -> ProcessIdentity {
        ProcessIdentity { pid: self.pid, start_time: self.start_time }
    }

    pub(crate) fn alive(&self) -> bool {
        process_identity_is_current(&self.identity())
    }

    pub(crate) fn owned(&self) -> bool {
        let me = owner();
        self.owner_pid == me.pid && self.owner_start == me.start_time
    }
}

/// This node_daemon.
pub(crate) fn owner() -> ProcessIdentity {
    static OWNER: OnceLock<(i32, u64)> = OnceLock::new();
    let (pid, start_time) = *OWNER.get_or_init(|| {
        let pid = std::process::id() as i32;
        (pid, read_process_identity(pid).map(|i| i.start_time).unwrap_or(0))
    });
    ProcessIdentity { pid, start_time }
}

pub(crate) fn record_path(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.engine.json"))
}

pub(crate) fn load_record(dir: &Path, key: &str) -> Option<EngineRecord> {
    serde_json::from_str(&fs::read_to_string(record_path(dir, key)).ok()?).ok()
}

pub(crate) fn save_record(dir: &Path, key: &str, record: &EngineRecord) -> Result<(), String> {
    super::write_json(&record_path(dir, key), record)
}

pub(crate) fn remove_record(dir: &Path, key: &str) {
    let _ = fs::remove_file(record_path(dir, key));
}

type Job = (EngineCommand, PathBuf, mpsc::Sender<Result<u32, String>>);

fn spawner() -> &'static Mutex<mpsc::Sender<Job>> {
    static SPAWNER: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("model-engine-spawner".to_string())
            .spawn(move || {
                for (command, log, reply) in rx {
                    let _ = reply.send(spawn_here(&command, &log));
                }
            })
            .expect("start the model engine spawner thread");
        Mutex::new(tx)
    })
}

/// Starts `command` with stdout and stderr appended to `log`, bound to this node_daemon's life.
pub(crate) fn spawn_bound(command: &EngineCommand, log: &Path) -> Result<ProcessIdentity, String> {
    let (reply, answer) = mpsc::channel();
    spawner()
        .lock()
        .unwrap()
        .send((command.clone(), log.to_path_buf(), reply))
        .map_err(|_| "the engine spawner is gone".to_string())?;
    let pid = answer.recv().map_err(|_| "the engine spawner is gone".to_string())??;
    crate::service_pkg::track_detached_child(pid);
    read_process_identity(pid as i32)
        .ok_or_else(|| format!("{} exited right after it started (pid {pid})", command.program.display()))
}

fn spawn_here(command: &EngineCommand, log: &Path) -> Result<u32, String> {
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let open = || {
        fs::OpenOptions::new().create(true).append(true).open(log).map_err(|e| format!("open log {}: {e}", log.display()))
    };
    let mut cmd = std::process::Command::new(&command.program);
    cmd.args(&command.args)
        .envs(command.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::from(open()?))
        .stderr(Stdio::from(open()?));
    buckyos_api::hide_background_child_console(&mut cmd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let parent = std::process::id() as libc::pid_t;
        unsafe {
            cmd.pre_exec(move || {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                #[cfg(target_os = "linux")]
                {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong, 0, 0, 0) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::getppid() != parent {
                        return Err(std::io::Error::other("node_daemon went away while the engine started"));
                    }
                }
                let _ = parent;
                Ok(())
            });
        }
    }
    let child = cmd.spawn().map_err(|e| format!("spawn {}: {e}", command.program.display()))?;
    #[cfg(windows)]
    windows_job::assign(&child)?;
    Ok(child.id())
}

/// Runs `command` to the end (`--list-devices`), with a deadline. Its output, or why it did not run.
pub(crate) async fn run_to_end(command: &EngineCommand, timeout: std::time::Duration) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(&command.program);
    cmd.args(&command.args)
        .envs(command.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    buckyos_api::hide_child_console_async(&mut cmd);
    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| format!("{} did not finish in {}s", command.program.display(), timeout.as_secs()))?
        .map_err(|e| format!("{}: {e}", command.program.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let tail: Vec<&str> = stderr.lines().chain(stdout.lines()).filter(|l| !l.trim().is_empty()).collect();
        let tail = tail[tail.len().saturating_sub(4)..].join(" | ");
        return Err(format!("{} exited with {}: {tail}", command.program.display(), output.status));
    }
    Ok(format!("{stdout}\n{stderr}"))
}

#[cfg(windows)]
mod windows_job {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// One job for every engine. Its only handle is this process's, so the engines go when node_daemon goes.
    fn job() -> Result<isize, String> {
        static JOB: OnceLock<Result<isize, String>> = OnceLock::new();
        JOB.get_or_init(|| unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(format!("CreateJobObject: {}", std::io::Error::last_os_error()));
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                return Err(format!("SetInformationJobObject: {}", std::io::Error::last_os_error()));
            }
            Ok(job as isize)
        })
        .clone()
    }

    pub(super) fn assign(child: &std::process::Child) -> Result<(), String> {
        let job = job()?;
        let ok = unsafe { AssignProcessToJobObject(job as _, child.as_raw_handle() as _) };
        if ok == 0 {
            let error = std::io::Error::last_os_error();
            let _ = std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &child.id().to_string()]).status();
            return Err(format!("put the engine in node_daemon's job: {error}"));
        }
        Ok(())
    }
}
