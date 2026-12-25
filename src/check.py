#!/usr/bin/env python3

# BuckyOS runtime check script.
# This script is read-only: it only reports status and diagnosis suggestions.
#
# It is a quick look at the running system that points out obvious errors, not
# a full diagnosis. Warn only about what is known to be wrong: something that
# cannot be determined (e.g. a process this user may not see) is not a warning.
#
# Check logic:
# 1. Resolve BUCKYOS_ROOT, then use BUCKYOS_ROOT/etc, BUCKYOS_ROOT/bin, BUCKYOS_ROOT/logs.
# 2. Detect activation state:
#    - If etc/node_identity.json does not exist, treat the system as not activated yet.
#    - In not-activated mode:
#      a. Check whether node_daemon is running.
#      b. Check whether port 3182 is listening.
#      c. Probe HTTP on 3182. If it responds, the system is in activation-ready state.
# 3. If etc/node_identity.json exists, treat the system as activated.
#    - Check core processes:
#      node_daemon, cyfs_gateway, system_config, scheduler, verify_hub, control_panel.
#    - Check key ports:
#      80, 3180, 3200, 3300, 4020, 4070.
#      A reachable port is a warning only when another program is seen listening on it.
#    - If gateway-related processes or ports are missing, verify whether the cyfs_gateway binary exists.
# 4. Scan the end of the newest logs under BUCKYOS_ROOT/logs. Apart from the churn check, only
#    WARN and ERROR lines count: INFO lines may quote anything, AICC even logs whole prompts.
#    - scheduler/node_daemon churn: more than two PIDs wrote logs within the last hour
#    - permission errors in system_config/control_panel logs
#    - AICC/provider failures in aicc logs
#    - Message Center / Telegram failures in msg_center logs
#    - services that cannot log in to the system
#    - services whose recent log is full of ERROR lines
# 5. Print one-shot summary, itemized checks, common error analysis, and return non-zero on hard failures.

from __future__ import annotations

import argparse
import csv
import glob
import http.client
import io
import os
import platform
import re
import shutil
import socket
import subprocess
import sys
import time
from contextlib import redirect_stdout
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path
from typing import Iterable


DEFAULT_BUCKYOS_ROOT = Path("/opt/buckyos")
TCP_TIMEOUT_SECS = 1.5
HTTP_TIMEOUT_SECS = 2.0
LOG_SCAN_LINE_LIMIT = 200
LOG_MANY_ERRORS = 20
LOG_QUOTE_MAX_CHARS = 300
LOG_CHURN_WINDOW_SECS = 60 * 60
LOG_CHURN_MAX_PIDS = 2

# buckyos-kit log_util names a service log <app>.<pid>.log. Past the size limit
# it renames the file to <app>.<pid>.r<YYYYmmdd_HHMMSS_ffffff>.log, adding
# .restart-NNNN on a name collision. Older builds wrote <app>_<pid>.log or
# <app>-<pid>.log.
LOG_NAME_PID_PATTERNS = (
    re.compile(r"^.+?\.(\d{1,10})(?:\.r\d{8}_\d{6}_\d{6}(?:\.restart-\d{4})?)?\.log$"),
    re.compile(r"^[^.]+[_-](\d{1,10})\.log$"),
)

# buckyos-kit log_util writes "12-25 04:31:43.528 WARN  [lib.rs:328] message".
LOG_PROBLEM_LINE = re.compile(r"^\d\d-\d\d \d\d:\d\d:\d\d\.\d+ +(WARN|ERROR) ")


PROCESS_ALIASES = {
    "node_daemon": ("node-daemon", "node_daemon"),
    "cyfs_gateway": ("cyfs-gateway", "cyfs_gateway"),
    "system_config": ("system-config", "system_config"),
    "scheduler": ("scheduler",),
    "verify_hub": ("verify-hub", "verify_hub"),
    "control_panel": ("control-panel", "control_panel"),
    "msg_center": ("msg-center", "msg_center"),
    "aicc": ("aicc",),
    "repo_service": ("repo-service", "repo_service"),
    "task_manager": ("task-manager", "task_manager"),
    "workflow": ("workflow",),
    "opendan": ("opendan",),
}


ACTIVE_PORTS = {
    "zone_gateway_http": 80,
    "node_gateway_http": 3180,
    "system_config": 3200,
    "verify_hub": 3300,
    "control_panel": 4020,
    "workflow": 4070,
}


LOG_DIR_CANDIDATES = {
    "node_daemon": ("node_daemon", "node-daemon"),
    "scheduler": ("scheduler",),
    "cyfs_gateway": ("cyfs_gateway", "cyfs-gateway"),
    "system_config": ("system_config_service", "system-config", "system_config"),
    "verify_hub": ("verify_hub", "verify-hub"),
    "control_panel": ("control-panel", "control_panel"),
    "msg_center": ("msg_center", "msg-center"),
    "aicc": ("aicc",),
    "repo_service": ("repo_service", "repo-service"),
    "task_manager": ("task_manager", "task-manager"),
    "workflow": ("workflow",),
    "opendan": ("opendan",),
}


CYFS_GATEWAY_BIN_CANDIDATES = (
    ("cyfs-gateway", "cyfs_gateway"),
    ("cyfs_gateway", "cyfs_gateway"),
    ("cyfs-gateway", "cyfs-gateway"),
    ("cyfs_gateway", "cyfs-gateway"),
)


@dataclass
class ProcessInfo:
    pid: int
    command: str
    args: str


@dataclass
class CheckItem:
    name: str
    status: str
    summary: str
    details: list[str] = field(default_factory=list)


@dataclass
class Diagnostic:
    severity: str
    title: str
    detail: str


def normalize_name(value: str) -> str:
    normalized = value.strip().lower().replace("_", "-")
    for suffix in (".exe", ".cmd", ".bat"):
        if normalized.endswith(suffix):
            normalized = normalized[: -len(suffix)]
            break
    return normalized


def resolve_buckyos_root() -> Path:
    with io.StringIO() as buffer, redirect_stdout(buffer):
        try:
            from buckyos_devkit.buckyos_kit import get_buckyos_root as devkit_get_buckyos_root
        except ImportError:
            devkit_get_buckyos_root = None
        if devkit_get_buckyos_root is not None:
            raw = str(devkit_get_buckyos_root()).strip()
            if raw:
                return Path(raw).expanduser()

    raw = os.environ.get("BUCKYOS_ROOT", "").strip()
    if raw:
        return Path(raw).expanduser()

    if platform.system() == "Windows":
        return Path(r"C:\buckyos")

    return DEFAULT_BUCKYOS_ROOT


def run_command(args: list[str]) -> subprocess.CompletedProcess[str] | None:
    try:
        return subprocess.run(
            args,
            capture_output=True,
            text=True,
            errors="replace",
            check=False,
            creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
        )
    except Exception:
        return None


def run_powershell(script: str) -> subprocess.CompletedProcess[str] | None:
    executable = shutil.which("powershell") or shutil.which("pwsh")
    if executable is None:
        return None
    encoded_script = (
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; "
        "$OutputEncoding = [System.Text.Encoding]::UTF8; "
        f"{script}"
    )
    return run_command([executable, "-NoProfile", "-Command", encoded_script])


def collect_processes() -> list[ProcessInfo]:
    if platform.system() == "Windows":
        result = run_powershell(
            "Get-CimInstance Win32_Process | "
            "Select-Object ProcessId, Name, CommandLine | "
            "ConvertTo-Csv -NoTypeInformation"
        )
        if result is None or result.returncode != 0 or not result.stdout.strip():
            return []

        processes: list[ProcessInfo] = []
        reader = csv.DictReader(io.StringIO(result.stdout))
        for row in reader:
            raw_pid = (row.get("ProcessId") or "").strip()
            raw_name = (row.get("Name") or "").strip()
            raw_command_line = (row.get("CommandLine") or "").strip()
            if not raw_pid or not raw_name:
                continue
            try:
                pid = int(raw_pid)
            except ValueError:
                continue
            processes.append(ProcessInfo(pid=pid, command=raw_name, args=raw_command_line or raw_name))
        return processes

    # One trailing free-text column per ps call: macOS executable paths may
    # contain spaces (bin/node-daemon/BuckyOS Runtime.app/...).
    result = run_command(["ps", "-axo", "pid=,stat=,comm="])
    if result is None or result.returncode != 0:
        return []
    args_result = run_command(["ps", "-axo", "pid=,args="])
    args_by_pid: dict[int, str] = {}
    if args_result is not None and args_result.returncode == 0:
        for raw_line in args_result.stdout.splitlines():
            parts = raw_line.strip().split(None, 1)
            if len(parts) == 2 and parts[0].isdigit():
                args_by_pid[int(parts[0])] = parts[1]

    processes: list[ProcessInfo] = []
    for raw_line in result.stdout.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        parts = line.split(None, 2)
        if len(parts) < 3 or parts[1].startswith("Z"):
            continue
        try:
            pid = int(parts[0])
        except ValueError:
            continue
        command = parts[2]
        args = args_by_pid.get(pid) or command
        processes.append(ProcessInfo(pid=pid, command=command, args=args))
    return processes


def process_matches(proc: ProcessInfo, aliases: Iterable[str]) -> bool:
    normalized_aliases = {normalize_name(alias) for alias in aliases}
    base_command = normalize_name(Path(proc.command).name)
    args0 = normalize_name(Path(proc.args.split()[0]).name) if proc.args.strip() else base_command

    return base_command in normalized_aliases or args0 in normalized_aliases


def find_processes(processes: list[ProcessInfo], aliases: Iterable[str]) -> list[ProcessInfo]:
    return [proc for proc in processes if process_matches(proc, aliases)]


def probe_tcp(host: str, port: int) -> bool:
    try:
        with socket.create_connection((host, port), timeout=TCP_TIMEOUT_SECS):
            return True
    except OSError:
        return False


def probe_http(host: str, port: int, path: str = "/") -> tuple[bool, str]:
    try:
        conn = http.client.HTTPConnection(host, port, timeout=HTTP_TIMEOUT_SECS)
        conn.request("GET", path)
        response = conn.getresponse()
        body = response.read(80)
        preview = body.decode("utf-8", errors="replace").strip().replace("\n", " ")
        return True, f"HTTP {response.status}" + (f", body={preview[:60]}" if preview else "")
    except Exception as error:
        return False, str(error)
    finally:
        try:
            conn.close()  # type: ignore[name-defined]
        except Exception:
            pass


def get_port_listener(port: int, processes: list[ProcessInfo] | None = None) -> str | None:
    """Describe the process listening on a port, or None if it cannot be determined.

    Without administrator rights the system often hides other users' processes.
    """
    if platform.system() == "Windows":
        result = run_powershell(
            f"$conn = Get-NetTCPConnection -State Listen -LocalPort {port} -ErrorAction SilentlyContinue | "
            "Select-Object -First 1; "
            "if ($null -ne $conn) { "
            "$proc = Get-Process -Id $conn.OwningProcess -ErrorAction SilentlyContinue; "
            "[pscustomobject]@{ "
            "LocalAddress = $conn.LocalAddress; "
            "LocalPort = $conn.LocalPort; "
            "OwningProcess = $conn.OwningProcess; "
            "ProcessName = if ($null -ne $proc) { $proc.ProcessName } else { '' } "
            "} | ConvertTo-Csv -NoTypeInformation }"
        )
        if result and result.returncode == 0 and result.stdout.strip():
            rows = list(csv.DictReader(io.StringIO(result.stdout)))
            if rows:
                row = rows[0]
                process_name = (row.get("ProcessName") or "").strip()
                owning_process = (row.get("OwningProcess") or "").strip()
                local_address = (row.get("LocalAddress") or "").strip()
                local_port = (row.get("LocalPort") or "").strip()
                if process_name:
                    return f"{process_name} pid={owning_process} {local_address}:{local_port}"

        result = run_command(["netstat", "-ano", "-p", "tcp"])
        if result and result.returncode == 0:
            process_map = {proc.pid: proc for proc in (processes or collect_processes())}
            for line in result.stdout.splitlines():
                match = re.search(rf"^\s*TCP\s+\S+:{port}\s+\S+\s+LISTENING\s+(\d+)\s*$", line, re.IGNORECASE)
                if not match:
                    continue
                pid = int(match.group(1))
                proc = process_map.get(pid)
                if proc:
                    return f"{normalize_name(proc.command)} pid={pid}"
        return None

    lsof = shutil.which("lsof")
    if lsof:
        result = run_command([lsof, "-nP", f"-iTCP:{port}", "-sTCP:LISTEN"])
        if result and result.returncode == 0:
            lines = [line.strip() for line in result.stdout.splitlines() if line.strip()]
            if len(lines) >= 2:
                return lines[1]

    ss = shutil.which("ss")
    if ss:
        result = run_command([ss, "-lntp"])
        if result and result.returncode == 0:
            for line in result.stdout.splitlines():
                # ss leaves out users:(("name",pid=...)) for processes this user may not see.
                if f":{port} " in line and "users:((" in line:
                    return line.strip()

    return None


def port_owned_by(listener: str | None, aliases: Iterable[str]) -> bool:
    if not listener:
        return False
    normalized_listener = normalize_name(listener)
    compact_listener = re.sub(r"[^a-z0-9]", "", normalized_listener)
    listener_head = normalized_listener.split()[0] if normalized_listener.split() else normalized_listener
    compact_head = re.sub(r"[^a-z0-9]", "", listener_head)

    for alias in aliases:
        normalized_alias = normalize_name(alias)
        compact_alias = re.sub(r"[^a-z0-9]", "", normalized_alias)
        if normalized_alias in normalized_listener or compact_alias in compact_listener:
            return True
        if compact_alias.startswith(compact_head) or compact_head.startswith(compact_alias):
            return True
    return False


def check_open_port(name: str, port: int, service: str, aliases: Iterable[str], processes: list[ProcessInfo]) -> CheckItem:
    listener = get_port_listener(port, processes)
    if not listener:
        return build_check(name, "ok", f"{service} is reachable (listening process not visible)")
    if port_owned_by(listener, aliases):
        return build_check(name, "ok", f"{service} is reachable", f"Listener: {listener}")
    return build_check(name, "warn", f"{service} is reachable, but another program is listening on it", f"Listener: {listener}")


def find_log_dir(log_root: Path, service_key: str) -> Path | None:
    for name in LOG_DIR_CANDIDATES.get(service_key, (service_key,)):
        candidate = log_root / name
        if candidate.is_dir():
            return candidate
    return None


def list_log_files(log_dir: Path) -> list[Path]:
    if not log_dir.is_dir():
        return []
    files = [Path(p) for p in glob.glob(str(log_dir / "*.log"))]
    files.sort(key=lambda item: item.stat().st_mtime if item.exists() else 0, reverse=True)
    return files


def tail_lines(path: Path, max_lines: int = LOG_SCAN_LINE_LIMIT) -> list[str]:
    try:
        with path.open("r", encoding="utf-8", errors="replace") as handle:
            lines = handle.readlines()
        return [line.rstrip("\n") for line in lines[-max_lines:]]
    except Exception:
        return []


def extract_pid_from_log_name(path: Path) -> str | None:
    for pattern in LOG_NAME_PID_PATTERNS:
        match = pattern.match(path.name)
        if match:
            return match.group(1)
    return None


def recent_problem_lines(log_root: Path, service_key: str) -> list[str]:
    """WARN and ERROR lines at the end of a service's newest log."""
    log_dir = find_log_dir(log_root, service_key)
    files = list_log_files(log_dir) if log_dir else []
    if not files:
        return []
    return [line for line in tail_lines(files[0]) if LOG_PROBLEM_LINE.match(line)]


def error_lines(lines: list[str]) -> list[str]:
    return [line for line in lines if (match := LOG_PROBLEM_LINE.match(line)) and match.group(1) == "ERROR"]


def quote_line(line: str) -> str:
    line = line.strip()
    return line if len(line) <= LOG_QUOTE_MAX_CHARS else line[:LOG_QUOTE_MAX_CHARS] + "..."


def find_first_matching_line(lines: list[str], patterns: Iterable[str]) -> str | None:
    compiled = [re.compile(pattern, re.IGNORECASE) for pattern in patterns]
    for line in reversed(lines):
        for regex in compiled:
            if regex.search(line):
                return quote_line(line)
    return None


def build_check(name: str, status: str, summary: str, *details: str) -> CheckItem:
    return CheckItem(name=name, status=status, summary=summary, details=[detail for detail in details if detail])


def add_churn_diagnostic(diags: list[Diagnostic], log_dir: Path, service_label: str) -> None:
    # A process's log files keep their PID across rotations, and old processes'
    # files are never cleaned up, so count only PIDs that wrote logs recently.
    cutoff = time.time() - LOG_CHURN_WINDOW_SECS
    pids: set[str] = set()
    for path in list_log_files(log_dir):
        try:
            if path.stat().st_mtime < cutoff:
                continue
        except OSError:
            continue
        pid = extract_pid_from_log_name(path)
        if pid:
            pids.add(pid)

    if len(pids) > LOG_CHURN_MAX_PIDS:
        diags.append(
            Diagnostic(
                severity="warn",
                title=f"{service_label} may be restarting repeatedly",
                detail=(
                    f"Log files under {log_dir} written in the last hour belong to {len(pids)} different PIDs. "
                    "According to the check.py flow, the PID should be stable after boot, so check config and startup errors first."
                ),
            )
        )


def analyze_logs(log_root: Path) -> list[Diagnostic]:
    diagnostics: list[Diagnostic] = []

    for service_key, service_label in (
        ("scheduler", "scheduler"),
        ("node_daemon", "node_daemon"),
    ):
        log_dir = find_log_dir(log_root, service_key)
        if log_dir:
            add_churn_diagnostic(diagnostics, log_dir, service_label)

    for service_key, label in (
        ("system_config", "system_config"),
        ("control_panel", "control_panel"),
    ):
        lines = recent_problem_lines(log_root, service_key)
        hit = find_first_matching_line(lines, [r"no permission", r"permission denied"])
        if hit:
            diagnostics.append(
                Diagnostic(
                    severity="warn",
                    title=f"{label} has permission-related errors",
                    detail=(
                        f"Recent logs contain `{hit}`. This usually means system config or file access permissions are wrong, "
                        "which can directly break config writes, Files, and related features."
                    ),
                )
            )

    hit = find_first_matching_line(
        recent_problem_lines(log_root, "aicc"),
        [r"\bprovider_(start_failed|error|balance_exhausted)\b"],
    )
    if hit:
        diagnostics.append(
            Diagnostic(
                severity="warn",
                title="AICC/provider may be unhealthy",
                detail=(
                    f"Recent logs contain `{hit}`. This usually means the API key or the provider config is wrong, "
                    "the provider account has no balance left, or requests to the provider are failing."
                ),
            )
        )

    hit = find_first_matching_line(
        recent_problem_lines(log_root, "msg_center"),
        [r"telegram.*failed", r"\bgetme\b", r"\bbot\b.*failed"],
    )
    if hit:
        diagnostics.append(
            Diagnostic(
                severity="warn",
                title="Message Center / Telegram may be unhealthy",
                detail=(
                    f"Recent logs contain `{hit}`. This usually means the Bot Token or AccountId is wrong, "
                    "or Telegram is unreachable, which often shows up as messages not being received."
                ),
            )
        )

    for service_key, label in (
        ("verify_hub", "verify_hub"),
        ("control_panel", "control_panel"),
        ("msg_center", "msg_center"),
        ("aicc", "aicc"),
        ("repo_service", "repo_service"),
        ("task_manager", "task_manager"),
        ("workflow", "workflow"),
        ("opendan", "opendan"),
    ):
        lines = recent_problem_lines(log_root, service_key)
        hit = find_first_matching_line(lines, [r"login to system failed", r"login assertion failed"])
        if hit:
            diagnostics.append(
                Diagnostic(
                    severity="warn",
                    title=f"{label} cannot finish system login",
                    detail=(
                        f"Recent logs contain `{hit}`. This type of problem is usually related to system_config, verify_hub, "
                        "trust keys, or the zone config chain."
                    ),
                )
            )

        errors = error_lines(lines)
        if len(errors) >= LOG_MANY_ERRORS:
            diagnostics.append(
                Diagnostic(
                    severity="warn",
                    title=f"{label} keeps logging errors",
                    detail=(
                        f"{len(errors)} of the latest {LOG_SCAN_LINE_LIMIT} log lines are ERROR, most recently `{quote_line(errors[-1])}`. "
                        "Review this service log first."
                    ),
                )
            )

    return diagnostics


def cyfs_gateway_binary_exists(bin_root: Path) -> tuple[bool, list[Path]]:
    candidates: list[Path] = []
    suffixes = [".exe", ""] if platform.system() == "Windows" else [""]
    for parent, binary in CYFS_GATEWAY_BIN_CANDIDATES:
        for suffix in suffixes:
            path = bin_root / parent / f"{binary}{suffix}"
            candidates.append(path)
            if path.exists():
                return True, candidates
    return False, candidates


def summarize_status(checks: list[CheckItem], activated: bool, activation_ready: bool, runtime_ready: bool, core_ready: bool) -> tuple[str, str]:
    if not activated:
        if activation_ready:
            return "Activation Ready", "node_active is serving on this machine and the system is waiting for activation"
        return "Not Running", "the system is not activated and node_active is not serving normally"

    has_fail = any(item.status == "fail" for item in checks)
    has_warn = any(item.status == "warn" for item in checks)
    if runtime_ready and not has_fail:
        if has_warn:
            return "Running With Warnings", "core services are reachable but there are warnings that need attention"
        return "Running", "core services and key ports are ready"
    if core_ready:
        return "Booting", "the system is activated and core processes exist, but runtime is not stable yet"
    return "Abnormal", "the system is activated, but core processes or key ports are missing"


def print_section(title: str) -> None:
    print()
    print(title)


def print_checks(checks: list[CheckItem]) -> None:
    status_prefix = {
        "ok": "[OK]",
        "warn": "[WARN]",
        "fail": "[FAIL]",
        "info": "[INFO]",
    }
    for item in checks:
        print(f"{status_prefix.get(item.status, '[INFO]')} {item.name}: {item.summary}")
        for detail in item.details:
            print(f"  - {detail}")


def main() -> int:
    root = resolve_buckyos_root()
    etc_dir = root / "etc"
    bin_dir = root / "bin"
    log_root = root / "logs"
    node_identity = etc_dir / "node_identity.json"

    now = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
    processes = collect_processes()

    checks: list[CheckItem] = []
    diagnostics: list[Diagnostic] = []

    activated = node_identity.exists()
    if activated:
        checks.append(
            build_check(
                "Activation State",
                "ok",
                f"Activated: found {node_identity}",
            )
        )
    else:
        checks.append(
            build_check(
                "Activation State",
                "warn",
                f"Not found: {node_identity}",
                "According to the runtime flow, this means the system is still in the not-activated / activation-pending stage.",
            )
        )

    node_daemon_procs = find_processes(processes, PROCESS_ALIASES["node_daemon"])
    if node_daemon_procs:
        pids = ", ".join(str(proc.pid) for proc in node_daemon_procs[:5])
        checks.append(build_check("node_daemon Process", "ok", f"Found {len(node_daemon_procs)} process(es)", f"PID: {pids}"))
    else:
        checks.append(build_check("node_daemon Process", "fail", "No node_daemon/node-daemon process found"))

    if not activated:
        port_3182_open = probe_tcp("127.0.0.1", 3182)
        http_ok, http_detail = probe_http("127.0.0.1", 3182)

        if port_3182_open:
            item = check_open_port("3182 Activation Port", 3182, "3182", PROCESS_ALIASES["node_daemon"], processes)
            item.details.append(f"HTTP Probe: {http_detail}")
            checks.append(item)
        else:
            checks.append(build_check("3182 Activation Port", "fail", "3182 is not reachable"))

        activation_ready = bool(node_daemon_procs) and port_3182_open and http_ok
        summary_title, summary_detail = summarize_status(checks, activated, activation_ready, False, False)
    else:
        core_proc_specs = (
            ("cyfs_gateway Process", "cyfs_gateway"),
            ("system_config Process", "system_config"),
            ("scheduler Process", "scheduler"),
            ("verify_hub Process", "verify_hub"),
            ("control_panel Process", "control_panel"),
            ("workflow Process", "workflow"),
        )
        process_presence: dict[str, bool] = {"node_daemon": bool(node_daemon_procs)}
        for label, key in core_proc_specs:
            procs = find_processes(processes, PROCESS_ALIASES[key])
            process_presence[key] = bool(procs)
            if procs:
                pids = ", ".join(str(proc.pid) for proc in procs[:5])
                checks.append(build_check(label, "ok", f"Found {len(procs)} process(es)", f"PID: {pids}"))
            else:
                severity = "warn" if key in ("control_panel", "workflow") else "fail"
                checks.append(build_check(label, severity, f"No {key} process found"))

        port_results: dict[int, bool] = {}
        for port_name, port in ACTIVE_PORTS.items():
            is_open = probe_tcp("127.0.0.1", port)
            port_results[port] = is_open
            if is_open:
                aliases = PROCESS_ALIASES.get(port_name, PROCESS_ALIASES["cyfs_gateway"])
                checks.append(check_open_port(f"Port {port}", port, port_name, aliases, processes))
            else:
                listener = get_port_listener(port, processes)
                severity = "warn" if port_name in ("control_panel", "workflow") else "fail"
                details = [f"Listener: {listener}"] if listener else []
                checks.append(build_check(f"Port {port}", severity, f"{port_name} is not reachable", *details))

        cyfs_bin_exists, cyfs_bin_candidates = cyfs_gateway_binary_exists(bin_dir)
        if not process_presence["cyfs_gateway"] or not port_results[80] or not port_results[3180]:
            if cyfs_bin_exists:
                checks.append(
                    build_check(
                        "cyfs_gateway Binary",
                        "ok",
                        "cyfs_gateway executable exists",
                    )
                )
            else:
                candidates = ", ".join(str(path) for path in cyfs_bin_candidates)
                checks.append(
                    build_check(
                        "cyfs_gateway Binary",
                        "fail",
                        "cyfs_gateway executable was not found",
                        f"Checked paths: {candidates}",
                        "If 80/3180 are not listening, this usually means cyfs-gateway has not been built or installed successfully yet.",
                    )
                )

        diagnostics = analyze_logs(log_root)
        core_ready = (
            process_presence["node_daemon"]
            and process_presence["cyfs_gateway"]
            and process_presence["system_config"]
        )
        runtime_ready = (
            core_ready
            and process_presence["scheduler"]
            and process_presence["verify_hub"]
            and port_results[80]
            and port_results[3180]
            and port_results[3200]
            and port_results[3300]
        )
        summary_title, summary_detail = summarize_status(checks, activated, False, runtime_ready, core_ready)

    print("BuckyOS Local Runtime Check")
    print(f"- Time: {now}")
    print(f"- Platform: {platform.system()} {platform.release()}")
    print(f"- BUCKYOS_ROOT: {root}")
    print(f"- Overall Status: {summary_title}")
    print(f"- Status Detail: {summary_detail}")

    print_section("Checks")
    print_checks(checks)

    if diagnostics:
        print_section("Common Error Analysis")
        for item in diagnostics:
            prefix = "[WARN]" if item.severity == "warn" else "[INFO]"
            print(f"{prefix} {item.title}: {item.detail}")

    if log_root.exists():
        print_section("Extra Info")
        print(f"- Log Root: {log_root}")
        print(f"- Log Root Exists: Yes")
    else:
        print_section("Extra Info")
        print(f"- Log Root: {log_root}")
        print(f"- Log Root Exists: No")

    has_fail = any(item.status == "fail" for item in checks)
    return 1 if has_fail else 0


def run(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Report the state of the local BuckyOS runtime.")
    parser.add_argument(
        "--wait",
        type=float,
        default=0,
        metavar="SECONDS",
        help="Check again for up to SECONDS until nothing fails. A system that was just started needs a while to bring its services up.",
    )
    args = parser.parse_args(argv)

    deadline = time.monotonic() + args.wait
    announced = False
    while True:
        report = io.StringIO()
        with redirect_stdout(report):
            code = main()
        if code == 0 or time.monotonic() >= deadline:
            print(report.getvalue(), end="")
            return code
        if not announced:
            print(f"Services are not all up yet; checking again for up to {args.wait:g}s ...", flush=True)
            announced = True
        time.sleep(2)


if __name__ == "__main__":
    sys.exit(run())
