import contextlib
import os
import platform
import shutil
import subprocess
import time

system = platform.system()
ext = ""
if system == "Windows":
    ext = ".exe"

BUCKYOS_CONTAINER_FILTER = "label=buckyos.app_instance_id"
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

def _installation_root():
    return os.environ.get("BUCKYOS_ROOT") or os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def _product_runs_containers():
    """etc/product.json of this installation (the full edition when absent):
    BuckyOS Desktop Lite never calls docker, not even to clean up."""
    import json

    path = os.path.join(_installation_root(), "etc", "product.json")
    try:
        with open(path, encoding="utf-8") as file:
            return bool(json.load(file).get("capabilities", {}).get("container", False))
    except FileNotFoundError:
        return True
    except (OSError, ValueError):
        return False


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

def _wait_for_removals(container_ids):
    """States of these containers once Docker is no longer removing any of
    them, or once REMOVAL_WAIT_SECONDS is up: {id: state} of those still
    there (removed ones are absent), None when docker cannot list them."""
    deadline = time.monotonic() + REMOVAL_WAIT_SECONDS
    while True:
        result = subprocess.run(
            ["docker", "ps", "-a", "--filter", BUCKYOS_CONTAINER_FILTER, "--format", "{{.ID}} {{.State}}"],
            capture_output=True,
            text=True,
        )
        if result.returncode != 0:
            return None
        listed = {}
        for line in result.stdout.splitlines():
            fields = line.split()
            if fields:
                listed[fields[0]] = fields[1] if len(fields) > 1 else "unknown"
        left = {container_id: listed[container_id] for container_id in container_ids if container_id in listed}
        if "removing" not in left.values() or time.monotonic() >= deadline:
            return left
        time.sleep(0.5)


def kill_buckyos_containers():
    if system == "Windows" or not _product_runs_containers() or not shutil.which("docker"):
        return

    result_list = subprocess.run(
        ["docker", "ps", "-aq", "--filter", BUCKYOS_CONTAINER_FILTER],
        capture_output=True,
        text=True,
    )
    if result_list.returncode != 0:
        stderr = result_list.stderr.strip()
        print(f"Failed to list buckyos docker containers: {stderr or 'unknown error'}")
        return

    container_ids = [
        container_id.strip()
        for container_id in result_list.stdout.splitlines()
        if container_id.strip()
    ]
    if not container_ids:
        print("No buckyos docker containers found")
        return

    result_rm = subprocess.run(
        ["docker", "rm", "-f", *container_ids],
        capture_output=True,
        text=True,
    )
    if result_rm.returncode == 0:
        # A container already gone is not echoed, but rm -f still succeeds.
        for container_id in container_ids:
            print(f"{container_id} container removed")
        return

    # rm echoes each container it removed; judge the others by what is left,
    # not by its exit code.
    echoed = {line.strip() for line in result_rm.stdout.splitlines()}
    pending = []
    for container_id in container_ids:
        if container_id in echoed:
            print(f"{container_id} container removed")
        else:
            pending.append(container_id)
    stderr = result_rm.stderr.strip() or "unknown error"
    left = _wait_for_removals(pending)
    if left is None:
        print(f"Failed to remove buckyos docker containers: {stderr}")
        return
    failures = []
    for container_id in pending:
        state = left.get(container_id)
        if state is None:
            print(f"{container_id} container removed (Docker was already removing it)")
        elif state == "removing":
            failures.append(f"{container_id} is still being removed after {REMOVAL_WAIT_SECONDS}s")
        else:
            failures.append(f"{container_id} is still there ({state})")
    if failures:
        print(f"Failed to remove buckyos docker containers: {stderr}")
        for failure in failures:
            print(f"  {failure}")

def kill_process(name):
    if system == "Windows":
        result = subprocess.run(
            ["taskkill", "/F", "/IM", f"{name}{ext}"],
            capture_output=True,
            text=True,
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

def _kill_recorded(directory, suffix, programs, what):
    """Stops the process (and its process group) each `*<suffix>` JSON record in
    `directory` names by `pid`, when that pid still runs one of `programs`."""
    import json
    import signal
    import time

    if not os.path.isdir(directory):
        return
    for name in sorted(os.listdir(directory)):
        if not name.endswith(suffix) or name.endswith(".failure.json"):
            continue
        try:
            with open(os.path.join(directory, name), encoding="utf-8") as file:
                pid = int(json.load(file)["pid"])
        except (OSError, ValueError, KeyError, TypeError):
            continue
        if system == "Windows":
            command = subprocess.run(["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"],
                                     capture_output=True, text=True, errors="replace",
                                     **_windows_subprocess_kwargs()).stdout.lower()
        else:
            command = subprocess.run(["ps", "-o", "comm=", "-p", str(pid)], capture_output=True, text=True).stdout.lower()
        if not any(program in command for program in programs):
            continue
        label = name[: -len(suffix)]
        if system == "Windows":
            subprocess.run(["taskkill", "/F", "/T", "/PID", str(pid)], capture_output=True, **_windows_subprocess_kwargs())
        else:
            try:
                os.killpg(pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            except PermissionError as error:
                print(f"{what} {label} (pid {pid}) not stopped: {error}")
                continue
            time.sleep(2)
            # Whatever is left of the group. A group already gone answers ESRCH, or on
            # macOS EPERM while its exited leader waits to be reaped.
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.killpg(pid, signal.SIGKILL)
        print(f"{what} {label} (pid {pid}) stopped")


def kill_native_apps():
    """App processes node_daemon runs natively, from its records under
    local/app_native (a Desktop Lite script app on the node's Deno, a native
    Agent Service)."""
    _kill_recorded(os.path.join(_installation_root(), "local", "app_native"), ".json",
                   ("deno", "opendan"), "native app")


def kill_model_engines():
    """Model engines node_daemon runs (llama-server, mlx-serve), from its records
    under local/model_runtime/engines. On Linux and Windows an engine goes with
    node_daemon; on macOS it outlives it (the next node_daemon stops it), so it
    is stopped here, or it keeps the model's memory."""
    _kill_recorded(os.path.join(_installation_root(), "local", "model_runtime", "engines"), ".engine.json",
                   ("llama-server", "mlx-serve"), "model engine")


def kill_all():
    kill_process("node-daemon")
    kill_process("node_daemon")
    kill_process("scheduler")
    kill_process("verify-hub")
    kill_process("verify_hub")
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
    kill_process("workflow")
    kill_native_apps()
    kill_model_engines()
    kill_buckyos_containers()
    kill_devtest_containers()


def main():
    kill_all()


if __name__ == "__main__":
    main()
