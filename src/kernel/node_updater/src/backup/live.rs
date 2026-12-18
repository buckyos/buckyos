//! Whether this installation is running, and stopping / starting it through
//! `buckyos_api::node_control`. Only processes whose executable lives under the
//! root, and containers that mount it, count: another installation on the same
//! computer does not, and neither does the BuckyOS App, which on Windows lives
//! under the root but is a client that stays open.
use super::refuse;
use anyhow::Result;
use buckyos_api::node_control::{self, NodeStartRequest, NodeStopRequest};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn prefixes(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for p in [Some(root.to_path_buf()), root.canonicalize().ok()]
        .into_iter()
        .flatten()
    {
        let mut s = super::scope::native(&p);
        if !s.ends_with(std::path::MAIN_SEPARATOR) {
            s.push(std::path::MAIN_SEPARATOR);
        }
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn under(prefixes: &[String], path: &str) -> bool {
    prefixes.iter().any(|p| {
        if cfg!(windows) {
            path.len() >= p.len() && path[..p.len()].eq_ignore_ascii_case(p)
        } else {
            path.starts_with(p.as_str())
        }
    })
}

#[cfg(target_os = "linux")]
fn executables() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return out;
    };
    for entry in dir.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        let exe = std::fs::read_link(entry.path().join("exe"))
            .ok()
            .map(|p| p.to_string_lossy().to_string());
        let argv0 = std::fs::read(entry.path().join("cmdline"))
            .ok()
            .and_then(|b| b.split(|c| *c == 0).next().map(|s| String::from_utf8_lossy(s).to_string()));
        for path in [exe, argv0].into_iter().flatten() {
            if path.starts_with('/') {
                out.push((pid, path));
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn executables() -> Vec<(u32, String)> {
    let Ok(out) = Command::new("ps").args(["-axo", "pid=,comm="]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (pid, comm) = l.split_once(' ')?;
            let pid = pid.parse::<u32>().ok()?;
            (pid != std::process::id()).then(|| (pid, comm.trim().to_string()))
        })
        .collect()
}

#[cfg(windows)]
fn executables() -> Vec<(u32, String)> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId)`t$($_.ExecutablePath)\" }",
    ])
    .stdin(Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (pid, path) = l.split_once('\t')?;
            let pid = pid.trim().parse::<u32>().ok()?;
            let path = path.trim();
            (pid != std::process::id() && !path.is_empty()).then(|| (pid, path.to_string()))
        })
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn executables() -> Vec<(u32, String)> {
    Vec::new()
}

fn containers(prefixes: &[String]) -> Vec<String> {
    let docker = |args: &[&str]| -> Option<String> {
        let out = Command::new("docker")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
    };
    let Some(ids) = docker(&["ps", "-q"]) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for id in ids.split_whitespace() {
        let Some(info) = docker(&[
            "inspect",
            "-f",
            "{{.Name}}\t{{range .Mounts}}{{.Source}}\t{{end}}",
            id,
        ]) else {
            continue;
        };
        let mut fields = info.trim().split('\t');
        let name = fields.next().unwrap_or(id).trim_start_matches('/').to_string();
        if fields.any(|source| under(prefixes, source)) {
            out.push(format!("container {name}"));
        }
    }
    out
}

/// Processes and containers of the installation at `root` that are running.
pub fn running(root: &Path) -> Vec<String> {
    let prefixes = prefixes(root);
    let mut found: Vec<String> = executables()
        .into_iter()
        .filter(|(_, path)| under(&prefixes, path) && !node_control::is_desktop_client(path))
        .map(|(pid, path)| format!("pid={pid} {path}"))
        .collect();
    found.sort();
    found.dedup_by(|a, b| a.split(' ').next() == b.split(' ').next());
    found.extend(containers(&prefixes));
    found
}

pub fn ensure_stopped(root: &Path) -> Result<()> {
    let left = running(root);
    if !left.is_empty() {
        return Err(super::refuse_with(
            "not_stopped",
            format!("BuckyOS is still running: {}", left.join(", ")),
            serde_json::json!({ "running_processes": left }),
        ));
    }
    Ok(())
}

pub fn stop(root: &Path) -> Result<()> {
    let report = node_control::node_stop(NodeStopRequest {
        buckyos_root: Some(PathBuf::from(root)),
        reason: Some("node_updater backup".into()),
        ..Default::default()
    })
    .map_err(|e| refuse("not_stopped", format!("stop BuckyOS: {e}")))?;
    if let Some(why) = report.autostart_left_on {
        // It would be started again in the middle of the operation.
        return Err(super::refuse_with(
            "not_stopped",
            format!("BuckyOS's automatic start cannot be turned off, so it would start again: {why}"),
            serde_json::json!({ "autostart_left_on": why }),
        ));
    }
    for _ in 0..20 {
        if running(root).is_empty() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    ensure_stopped(root).map_err(|e| {
        refuse(
            "not_stopped",
            format!("{e}; stop actions: {}", report.actions.join("; ")),
        )
    })
}

pub fn start(root: &Path) -> Result<()> {
    node_control::node_start(NodeStartRequest {
        buckyos_root: Some(PathBuf::from(root)),
        reason: Some("node_updater backup".into()),
        ..Default::default()
    })
    .map(drop)
    .map_err(|e| anyhow::anyhow!("start BuckyOS: {e}"))
}
