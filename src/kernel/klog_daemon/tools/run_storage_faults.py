import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import time

from run_validation import write_json

MODULE = Path(__file__).resolve().parents[1]
REPO = MODULE.parents[2]
IMAGE_BYTES = 128 * 1024 * 1024
TOOLS = ["sudo", "unshare", "mount", "umount", "mkfs.ext4", "losetup", "ip", "findmnt", "timeout"]


def namespaces():
    return {name: os.readlink(f"/proc/self/ns/{name}") for name in ["mnt", "net", "pid"]}


def preflight():
    blockers = []
    if platform.system() != "Linux":
        blockers.append("Linux mount/PID/network namespaces are required")
    if getattr(os, "geteuid", lambda: None)() == 0:
        blockers.append("Run the entrypoint as an ordinary user; only the isolated worker uses sudo")
    missing = [name for name in TOOLS if shutil.which(name) is None]
    if missing:
        blockers.append(f"Missing tools: {', '.join(missing)}")
    artifact_root = REPO / "src/target"
    if not artifact_root.exists():
        artifact_root = REPO / "src"
    available = shutil.disk_usage(artifact_root).free
    if available < 2 * 1024 * 1024 * 1024:
        blockers.append("At least 2 GiB free space is required on the artifact filesystem")
    namespace_check = None
    if not blockers:
        try:
            probe = subprocess.run(["sudo", "-n", "unshare", "--mount", "--net", "--pid", "--fork", "--kill-child", "--mount-proc", "--propagation", "private", "/bin/true"], capture_output=True, text=True, timeout=15)
            namespace_check = probe.returncode
            if probe.returncode:
                blockers.append(f"Namespace/sudo preflight failed: {probe.stderr.strip()}")
        except (OSError, subprocess.SubprocessError) as error:
            blockers.append(f"Namespace/sudo preflight unavailable: {error}")
    return {"schema_version": 1, "hostname": platform.node(), "platform": platform.system(), "uid": getattr(os, "geteuid", lambda: None)(), "image_bytes": IMAGE_BYTES, "artifact_free_bytes": available, "namespace_probe_exit": namespace_check, "status": "ready" if not blockers else "not_run", "blockers": blockers}


def check_worker_isolation(manifest, current):
    if any(manifest["namespaces"][name] == current[name] for name in ["mnt", "net", "pid"]):
        raise ValueError("Worker did not enter all three private namespaces")
    if manifest["uid"] == 0 or manifest["image_bytes"] != IMAGE_BYTES:
        raise ValueError("Invalid worker owner or bounded image size")


def worker(output):
    import pwd

    manifest = json.loads((output / "manifest.json").read_text())
    check_worker_isolation(manifest, namespaces())
    image = output / "volume.img"
    volume = output / "volume"
    owner = pwd.getpwuid(manifest["uid"])
    if image.is_symlink() or not image.is_file() or image.stat().st_size != IMAGE_BYTES or image.stat().st_uid != owner.pw_uid:
        raise ValueError("Refusing to format anything other than this run's bounded image")
    result = {"schema_version": 1, "status": "failed", "mounted": False, "unmounted": False, "namespaces": namespaces()}
    mounted = False
    code = 1
    try:
        with (output / "mkfs.log").open("w") as log:
            subprocess.run(["mkfs.ext4", "-q", "-F", "-m", "0", "-E", "lazy_itable_init=0,lazy_journal_init=0", str(image)], stdout=log, stderr=subprocess.STDOUT, check=True, timeout=30)
        subprocess.run(["mount", "-o", "loop,nodev,nosuid,noexec", str(image), str(volume)], check=True, timeout=30)
        mounted = True
        result["mounted"] = True
        subprocess.run(["ip", "link", "set", "lo", "up"], check=True, timeout=10)
        os.chown(volume, owner.pw_uid, owner.pw_gid)
        stat = os.statvfs(volume)
        mount = json.loads(subprocess.check_output(["findmnt", "--json", "--target", str(volume), "--output", "TARGET,SOURCE,FSTYPE,OPTIONS"], text=True))["filesystems"][0]
        if mount["target"] != str(volume) or mount["fstype"] != "ext4" or os.stat(volume).st_dev == os.stat(output).st_dev or stat.f_blocks * stat.f_frsize > IMAGE_BYTES:
            raise ValueError("Isolated ext4 volume verification failed")
        result["filesystem"] = {**mount, "total_bytes": stat.f_blocks * stat.f_frsize, "device_id": os.stat(volume).st_dev}
        proof = {"schema_version": 1, "volume": str(volume), "image_bytes": IMAGE_BYTES, "device_id": os.stat(volume).st_dev, "namespaces": namespaces()}
        write_json(output / "volume-proof.json", proof)
        os.chown(output / "volume-proof.json", owner.pw_uid, owner.pw_gid)
        env_args = [f"PATH={owner.pw_dir}/.cargo/bin:/usr/local/bin:/usr/bin:/bin", f"KLOG_FAULT_PROOF={output / 'volume-proof.json'}", f"CXXFLAGS={manifest['cxxflags']}", f"CARGO_BUILD_JOBS={manifest['build_jobs']}"]
        command = ["sudo", "-n", "-u", owner.pw_name, "-H", "env", *env_args, sys.executable, str(MODULE / "tools/run_validation.py"), "--scenario", "storage-enospc", "--output", str(output / "validation"), "--timeout", "180", "--build-timeout", "120"]
        completed = subprocess.run(command, cwd=REPO, timeout=320)
        result["validation_exit_code"] = completed.returncode
        validation = json.loads((output / "validation/result.json").read_text())
        if completed.returncode == 0 and validation["status"] == "passed" and validation["counts"] == {"passed": 1, "failed": 0, "not_run": 0}:
            result["status"] = "passed"
            code = 0
        elif validation["status"] == "not_run":
            result["status"] = "not_run"
            code = 2
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        result["error"] = str(error)
    finally:
        if mounted:
            try:
                subprocess.run(["umount", str(volume)], check=True, timeout=20)
                result["unmounted"] = True
            except subprocess.SubprocessError as error:
                result["status"] = "failed"
                result["cleanup_error"] = str(error)
                code = 1
        write_json(output / "worker-result.json", result)
        for name in ["mkfs.log", "worker-result.json", "volume-proof.json"]:
            path = output / name
            if path.exists():
                os.chown(path, owner.pw_uid, owner.pw_gid, follow_symlinks=False)
    return code


def finish(output, exit_code):
    try:
        result = json.loads((output / "worker-result.json").read_text())
        if not isinstance(result, dict):
            raise ValueError("worker report must be an object")
    except (OSError, ValueError) as error:
        result = {"status": "failed", "error": f"worker report missing/invalid: {error}"}
    result["worker_exit_code"] = exit_code
    result["loop_detached"] = False
    try:
        attached = subprocess.run(["sudo", "-n", "losetup", "--associated", str(output / "volume.img")], capture_output=True, text=True, timeout=10)
        result["loop_detached"] = attached.returncode == 0 and not attached.stdout.strip()
    except (OSError, subprocess.SubprocessError) as error:
        result["cleanup_error"] = str(error)
    complete = result.get("mounted") and result.get("unmounted") and result["loop_detached"]
    passed = exit_code == 0 and result.get("status") == "passed" and complete
    not_run = exit_code == 2 and result.get("status") == "not_run" and complete
    result["status"] = "passed" if passed else "not_run" if not_run else "failed"
    result["image_retained"] = True
    if passed:
        try:
            (output / "volume.img").unlink()
            result["image_retained"] = False
        except OSError as error:
            result.update(status="failed", cleanup_error=str(error))
    write_json(output / "result.json", result)
    return result


def main():
    parser = argparse.ArgumentParser(description="Check or run a bounded ext4 ENOSPC drill in private mount/PID/network namespaces")
    parser.add_argument("--run", action="store_true", help="run the isolated daemon drill; otherwise only inspect prerequisites")
    parser.add_argument("--output", type=Path, help="new directory below src/target/klog-validation")
    parser.add_argument("--worker", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.worker:
        if os.geteuid() != 0:
            parser.error("isolated worker requires sudo")
        return worker(args.worker.resolve())
    os.umask(0o077)
    readiness = preflight()
    print(json.dumps(readiness, ensure_ascii=False, indent=2), flush=True)
    if not args.run or readiness["status"] != "ready":
        return 0 if readiness["status"] == "ready" else 2
    base = (REPO / "src/target/klog-validation").resolve()
    output = (args.output or base / f"storage-fault-{time.time_ns()}").resolve()
    if output == base or not output.is_relative_to(base) or output.exists():
        parser.error("output must be a new directory below src/target/klog-validation")
    output.mkdir(parents=True, mode=0o700)
    (output / "volume").mkdir()
    write_json(output / "environment.json", readiness)
    write_json(output / "manifest.json", {"uid": os.geteuid(), "image_bytes": IMAGE_BYTES, "namespaces": namespaces(), "cxxflags": os.environ.get("CXXFLAGS", "-include cstdint"), "build_jobs": os.environ.get("CARGO_BUILD_JOBS", "4")})
    with (output / "volume.img").open("xb") as image:
        os.posix_fallocate(image.fileno(), 0, IMAGE_BYTES)
    command = ["sudo", "-n", "unshare", "--mount", "--net", "--pid", "--fork", "--kill-child", "--mount-proc", "--propagation", "private", "timeout", "--signal=TERM", "--kill-after=10", "360", sys.executable, str(Path(__file__).resolve()), "--worker", str(output)]
    with (output / "worker.log").open("w") as log:
        completed = subprocess.run(command, cwd=REPO, stdout=log, stderr=subprocess.STDOUT)
    result = finish(output, completed.returncode)
    print(f"Result: {result['status']}; {output / 'result.json'}", flush=True)
    return {"passed": 0, "failed": 1, "not_run": 2}[result["status"]]


if __name__ == "__main__":
    raise SystemExit(main())
