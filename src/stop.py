#!/usr/bin/env -S uv run

import contextlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import time

system = platform.system()
KEVENT_RING_DIR = Path("/tmp")
ext = ""
if system == "Windows":
    ext = ".exe"
# Docker refuses `rm -f` on a container it is already removing (a --rm worker
# whose program exited once the services above were killed, or another rm):
# how long that removal may take before it counts as a failure.
REMOVAL_WAIT_SECONDS = 30


def _windows_subprocess_kwargs() -> dict[str, object]:
    if system != "Windows":
        return {}

    startupinfo = subprocess.STARTUPINFO()
    startupinfo.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startupinfo.wShowWindow = subprocess.SW_HIDE
    return {
        "startupinfo": startupinfo,
        "creationflags": subprocess.CREATE_NO_WINDOW,
    }

def _buckyos_root():
    if os.environ.get("BUCKYOS_ROOT"):
        return Path(os.environ["BUCKYOS_ROOT"])
    if system == "Windows":
        return Path(r"C:\buckyos")
    return Path("/opt/buckyos")


def _product_runs_containers():
    """etc/product.json of the installation (the full edition when absent):
    BuckyOS Desktop Lite never calls docker, not even to clean up."""
    try:
        profile = json.loads((_buckyos_root() / "etc" / "product.json").read_text(encoding="utf-8"))
        return bool(profile.get("capabilities", {}).get("container", False))
    except FileNotFoundError:
        return True
    except (OSError, ValueError):
        return False


def _process_command(pid):
    if system == "Windows":
        result = subprocess.run(
            ["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"],
            capture_output=True, text=True, errors="replace", **_windows_subprocess_kwargs(),
        )
        return result.stdout.split(",")[0].strip('"').lower() if result.returncode == 0 else ""
    result = subprocess.run(["ps", "-o", "comm=", "-p", str(pid)], capture_output=True, text=True)
    return os.path.basename(result.stdout.strip()).lower() if result.returncode == 0 else ""


def _kill_recorded(records, programs, what):
    """Stops the process (and its process group) each JSON record's `pid` names,
    when that pid still runs one of `programs`."""
    import signal
    import time

    for record in records:
        try:
            pid = int(json.loads(record.read_text(encoding="utf-8"))["pid"])
        except (OSError, ValueError, KeyError, TypeError):
            continue
        command = _process_command(pid)
        if not any(name in command for name in programs):
            continue
        if system == "Windows":
            subprocess.run(["taskkill", "/F", "/T", "/PID", str(pid)], capture_output=True,
                           **_windows_subprocess_kwargs())
        else:
            try:
                os.killpg(pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            except PermissionError as error:
                print(f"{what} {record.name} (pid {pid}) not stopped: {error}")
                continue
            time.sleep(2)
            # Whatever is left of the group. A group already gone answers ESRCH, or on
            # macOS EPERM while its exited leader waits to be reaped.
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.killpg(pid, signal.SIGKILL)
        print(f"{what} {record.name} (pid {pid}) stopped")


def kill_native_apps():
    """App processes node_daemon runs natively, from its records under
    local/app_native (a Desktop Lite script app on the node's Deno, a native
    Agent Service): a fresh install drops the records, so they go now."""
    records = [record for record in sorted((_buckyos_root() / "local" / "app_native").glob("*.json"))
               if not record.name.endswith(".failure.json")]
    _kill_recorded(records, ("deno", "opendan"), "native app")


def kill_model_engines():
    """Model engines node_daemon runs (llama-server, mlx-serve), from its records
    under local/model_runtime/engines. On Linux and Windows an engine goes with
    node_daemon; on macOS it outlives it (the next node_daemon stops it), so it
    is stopped here, or it keeps the model's memory."""
    records = sorted((_buckyos_root() / "local" / "model_runtime" / "engines").glob("*.engine.json"))
    _kill_recorded(records, ("llama-server", "mlx-serve"), "model engine")


def kill_devtest_containers():
    if system == "Windows" or not _product_runs_containers() or not shutil.which("docker"):
        return

    result_list = subprocess.run(
        ["docker", "ps", "-a", "--format", "{{.Names}}"],
        capture_output=True,
        text=True,
    )
    if result_list.returncode != 0:
        stderr = result_list.stderr.strip()
        print(f"Failed to list docker containers: {stderr or 'unknown error'}")
        return

    container_names = [
        name.strip()
        for name in result_list.stdout.splitlines()
        if name.strip().startswith("devtest-")
    ]
    if not container_names:
        print("No devtest-* docker containers found")
        return

    for container_name in container_names:
        result_kill = subprocess.run(
            ["docker", "kill", container_name],
            capture_output=True,
            text=True,
        )
        if result_kill.returncode != 0:
            stderr = result_kill.stderr.strip()
            print(f"Failed to kill {container_name}: {stderr or 'unknown error'}")
        else:
            print(f"{container_name} container killed")

def _container_program():
    runtime = os.environ.get("BUCKYOS_CONTAINER_RUNTIME")
    if runtime not in (None, "docker", "wslc"):
        raise ValueError(f"unknown BUCKYOS_CONTAINER_RUNTIME: {runtime}")
    if runtime == "docker" or (system != "Windows" and runtime is None):
        return "docker", False
    wslc = shutil.which("wslc.exe")
    if not wslc:
        candidate = Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "WSL" / "wslc.exe"
        if candidate.is_file():
            wslc = str(candidate)
    if wslc or runtime == "wslc":
        return wslc or "wslc.exe", True
    return "docker", False


def _list_buckyos_containers(program, is_wslc):
    """({name: state}, None) of the BuckyOS app containers, or (None, error)
    when the runtime cannot list them. The state is "" under WSLC, whose list
    is read for names only."""
    result = subprocess.run(
        [program, "container", "ls", "-a", "--format", "json" if is_wslc else "{{.Names}} {{.State}}"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        **_windows_subprocess_kwargs(),
    )
    if result.returncode != 0:
        return None, result.stderr.strip() or "unknown error"

    containers = {}
    if is_wslc:
        decoder = json.JSONDecoder()
        remaining = result.stdout.strip()
        while remaining:
            value, offset = decoder.raw_decode(remaining)
            rows = value if isinstance(value, list) else [value]
            containers.update((row["Names"].strip(), "") for row in rows)
            remaining = remaining[offset:].lstrip()
    else:
        for line in result.stdout.splitlines():
            fields = line.split()
            if fields:
                containers[fields[0]] = fields[1] if len(fields) > 1 else "unknown"
    return {name: state for name, state in containers.items() if name.startswith("buckyos-app-")}, None


def _wait_for_removals(program, is_wslc, names):
    """{name: state} of these containers still there once the runtime is no
    longer removing any of them, or once REMOVAL_WAIT_SECONDS is up; None when
    it cannot list them."""
    deadline = time.monotonic() + REMOVAL_WAIT_SECONDS
    while True:
        containers, _ = _list_buckyos_containers(program, is_wslc)
        if containers is None:
            return None
        left = {name: containers[name] for name in names if name in containers}
        if "removing" not in left.values() or time.monotonic() >= deadline:
            return left
        time.sleep(0.5)


def kill_buckyos_containers():
    if not _product_runs_containers():
        print("This product edition runs no containers")
        return
    program, is_wslc = _container_program()
    try:
        containers, error = _list_buckyos_containers(program, is_wslc)
    except FileNotFoundError:
        print(f"Container runtime {program} is not installed")
        return
    if containers is None:
        print(f"Failed to list buckyos containers: {error}")
        return
    container_names = list(containers)
    if not container_names:
        print("No buckyos containers found")
        return

    result_rm = subprocess.run(
        [program, "rm", "-f", *container_names],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        **_windows_subprocess_kwargs(),
    )
    if result_rm.returncode == 0:
        for name in container_names:
            print(f"{name} container removed")
        return

    # rm echoes each container it removed; judge the others by what is left,
    # not by its exit code.
    echoed = {line.strip() for line in result_rm.stdout.splitlines()}
    pending = []
    for name in container_names:
        if name in echoed:
            print(f"{name} container removed")
        else:
            pending.append(name)
    stderr = result_rm.stderr.strip() or "unknown error"
    left = _wait_for_removals(program, is_wslc, pending)
    if left is None:
        print(f"Failed to remove buckyos containers: {stderr}")
        return
    failures = []
    for name in pending:
        state = left.get(name)
        if state is None:
            print(f"{name} container removed (the runtime was already removing it)")
        elif state == "removing":
            failures.append(f"{name} is still being removed after {REMOVAL_WAIT_SECONDS}s")
        else:
            failures.append(f"{name} is still there" + (f" ({state})" if state else ""))
    if failures:
        print(f"Failed to remove buckyos containers: {stderr}")
        for failure in failures:
            print(f"  {failure}")

def kill_process(name):
    if system == "Windows":
        # /T also kills children such as leftover `docker pull` so the next
        # start is not blocked on a daemon-side image lock.
        result = subprocess.run(
            ["taskkill", "/F", "/T", "/IM", f"{name}{ext}"],
            capture_output=True,
            **_windows_subprocess_kwargs(),
        )
    else:
        result = subprocess.run(
            ["killall", f"{name}{ext}"],
            capture_output=True,
            text=True,
        )

    if result.returncode != 0:
        print(f"{name} not running")
    else:
        print(f"{name} killed")

MACOS_RUNTIME_LABEL = "com.buckyos.runtime"


def stop_macos_runtime_agent():
    """Unload the bound user's LaunchAgent first, or KeepAlive restarts
    node_daemon as soon as it is killed. The login item stays installed."""
    if system != "Darwin":
        return
    root = _buckyos_root()
    uid = os.getuid()
    try:
        binding = json.loads((root / "etc" / "desktop_runtime.json").read_text(encoding="utf-8"))
        uid = int(binding["uid"])
    except (OSError, ValueError, KeyError, TypeError):
        pass
    target = f"gui/{uid}/{MACOS_RUNTIME_LABEL}"
    result = subprocess.run(["launchctl", "bootout", target], capture_output=True, text=True)
    if result.returncode == 0:
        print(f"{target} booted out")
    else:
        print(f"{target} not loaded")


def kill_all():
    stop_macos_runtime_agent()
    kill_process("node-daemon")
    kill_process("node_daemon")
    kill_process("scheduler")
    kill_process("verify-hub")
    kill_process("verify_hub")
    kill_process("klog-daemon")
    kill_process("klog_daemon")
    kill_process("slog_daemon")
    kill_process("slog_server")
    kill_process("system-config")
    kill_process("system_config")
    kill_process("cyfs-gateway")
    kill_process("cyfs_gateway")
    kill_process("filebrowser")
    kill_process("smb-service")
    kill_process("smb_service")
    kill_process("nfs-server")
    kill_process("nfs_server")
    kill_process("aiworkspace")
    kill_process("homestation")
    kill_process("local_models")
    kill_process("repo-service")
    kill_process("repo_service")
    kill_process("control-panel")
    kill_process("control_panel")
    kill_process("aicc")
    kill_process("task_manager")
    kill_process("kmsg")
    kill_process("msg_center")
    kill_process("opendan")
    kill_process("xagent")
    kill_process("agent_tool")
    kill_process("workflow")
    kill_native_apps()
    kill_model_engines()
    kill_buckyos_containers()
    kill_devtest_containers()
    remove_foreign_kevent_ring()


def remove_foreign_kevent_ring():
    if system != "Linux":
        return
    for ring in KEVENT_RING_DIR.glob("buckyos_kevent_ringbuffer_v*.shm"):
        if ring.stat().st_uid != os.geteuid():
            ring.unlink()
            print(f"{ring} removed: another user's ring blocks this node's kevent bus")


def needs_root():
    return system == "Linux" and os.geteuid() != 0


def as_root(args):
    settings = {name: value for name, value in os.environ.items() if name.startswith("BUCKYOS_")}
    settings["BUCKYOS_ROOT"] = str(_buckyos_root())
    return ["sudo", "env", *(f"{name}={value}" for name, value in settings.items()), *args]


def stop_all():
    if needs_root():
        subprocess.run(as_root([sys.executable, "-B", os.path.abspath(__file__)]), check=True)
    else:
        kill_all()


def main():
    stop_all()


if __name__ == "__main__":
    main()
