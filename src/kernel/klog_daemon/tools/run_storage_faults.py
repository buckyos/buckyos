import argparse
import errno
import json
import mmap
import os
from pathlib import Path
import platform
import shutil
import signal
import subprocess
import sys
import time
import uuid

from run_validation import write_json

MODULE = Path(__file__).resolve().parents[1]
REPO = MODULE.parents[2]
IMAGE_BYTES = 128 * 1024 * 1024
TOOLS = ["sudo", "unshare", "mount", "umount", "mkfs.ext4", "losetup", "ip", "findmnt", "timeout"]


def namespaces():
    return {name: os.readlink(f"/proc/self/ns/{name}") for name in ["mnt", "net", "pid"]}


def preflight(fault="enospc"):
    blockers = []
    if platform.system() != "Linux":
        blockers.append("Linux mount/PID/network namespaces are required")
    if getattr(os, "geteuid", lambda: None)() == 0:
        blockers.append("Run the entrypoint as an ordinary user; only the isolated worker uses sudo")
    required = TOOLS + (["dmsetup", "e2fsck"] if fault in {"eio", "enospc-race"} else [])
    missing = [name for name in required if shutil.which(name) is None]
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
    if not blockers and fault in {"eio", "enospc-race"}:
        try:
            targets = subprocess.run(["sudo", "-n", "dmsetup", "targets"], capture_output=True, text=True, timeout=10, check=True).stdout
            if not {"linear", "error"}.issubset({line.split()[0] for line in targets.splitlines() if line.split()}):
                blockers.append("device-mapper linear/error targets are required")
        except (OSError, subprocess.SubprocessError) as error:
            blockers.append(f"device-mapper preflight unavailable: {error}")
    return {"schema_version": 1, "fault": fault, "hostname": platform.node(), "platform": platform.system(), "uid": getattr(os, "geteuid", lambda: None)(), "image_bytes": IMAGE_BYTES, "artifact_free_bytes": available, "namespace_probe_exit": namespace_check, "status": "ready" if not blockers else "not_run", "blockers": blockers}


def check_worker_isolation(manifest, current):
    if any(manifest["namespaces"][name] == current[name] for name in ["mnt", "net", "pid"]):
        raise ValueError("Worker did not enter all three private namespaces")
    if manifest["uid"] == 0 or manifest["image_bytes"] != IMAGE_BYTES:
        raise ValueError("Invalid worker owner or bounded image size")


def command(args, accepted=(0,)):
    result = subprocess.run(args, capture_output=True, text=True, timeout=30)
    if result.returncode not in accepted:
        raise RuntimeError(f"{args[0]} exited {result.returncode}: {result.stderr.strip()}")
    return result.stdout.strip()


def validate_control(request, expected):
    action = "inject" if expected % 2 else "repair"
    if request != {"sequence": expected, "action": action}:
        raise ValueError(f"Expected control sequence {expected}/{action}")
    return action


def validate_gate(gate, location, fault):
    stages = {
        "eio": {"archive": "archive-sync", "receive": "receive-sync", "extract": "extract-sync", "generation": "generation-sync", "publish": "publish-sync", "stage": "stage-sync"},
        "enospc-race": {"archive": "archive-write", "receive": "receive-write", "extract": "extract-write", "generation": "pointer-create", "publish": "publish-write", "stage": "stage-write"},
    }
    stage = stages.get(fault, {}).get(location)
    if not stage or gate.get("stage") != stage or gate.get("hit") is not True or gate.get("errno") != 0:
        raise ValueError("Wrong device phase gate or synthesized fault")
    if not 0 < gate.get("reserved", 0) <= IMAGE_BYTES or not 0 < gate.get("completed", 0) <= IMAGE_BYTES or type(gate.get("pid")) is not int or gate["pid"] <= 0 or gate["pid"] == os.getpid():
        raise ValueError("Device gate must follow reservation and IO in another process")


class EioVolume:
    def __init__(self, output, location="state", fault="eio"):
        self.location = location
        self.fault = fault
        self.output = output
        self.image = output / "volume.img"
        self.volume = output / "volume"
        self.identity = "KLOG-LOCAL-" + uuid.uuid4().hex
        self.name = self.identity.lower()
        self.loop = None
        self.mapped = False
        self.mounted = False
        self.events = []

    @property
    def device(self):
        return "/dev/mapper/" + self.name

    def table(self, failed=False):
        return f"0 {IMAGE_BYTES // 512} error" if failed else f"0 {IMAGE_BYTES // 512} linear {self.loop} 0"

    def verify(self):
        if self.image.is_symlink() or self.image.stat().st_size != IMAGE_BYTES:
            raise ValueError("Bounded EIO image changed")
        backing = command(["losetup", "--noheadings", "--output", "BACK-FILE", self.loop])
        if Path(backing).resolve() != self.image.resolve():
            raise ValueError("Loop device no longer belongs to this run")
        if self.mapped:
            identity = command(["dmsetup", "info", "--noheadings", "--columns", "--options", "uuid", self.name])
            if identity != self.identity:
                raise ValueError("Device-mapper identity does not belong to this run")
            table = command(["dmsetup", "table", self.name]).split()
            stat = os.stat(self.loop)
            valid = [["0", str(IMAGE_BYTES // 512), "error"], ["0", str(IMAGE_BYTES // 512), "linear", f"{os.major(stat.st_rdev)}:{os.minor(stat.st_rdev)}", "0"]]
            if table not in valid:
                raise ValueError("Unexpected device-mapper table")

    def create(self):
        self.loop = command(["losetup", "--find", "--show", "--nooverlap", str(self.image)])
        self.verify()
        write_json(self.output / "device.json", {"loop": self.loop, "dm": self.name, "uuid": self.identity, "image": str(self.image)})
        command(["dmsetup", "create", self.name, "--uuid", self.identity, "--table", self.table()])
        self.mapped = True
        self.verify()
        return self.device

    def switch(self, failed):
        self.verify()
        command(["dmsetup", "suspend", "--noflush", "--nolockfs", self.name])
        try:
            command(["dmsetup", "reload", self.name, "--table", self.table(failed)])
        finally:
            command(["dmsetup", "resume", self.name])

    def inject(self):
        gate = None
        if self.location != "state":
            gate = json.loads((self.output / "io-gate.json").read_text())
            validate_gate(gate, self.location, self.fault)
        if self.fault == "enospc-race":
            before = shutil.disk_usage(self.volume).free
            filler = self.volume / "competitor.bin"
            total = 0
            observed = None
            with filler.open("xb") as stream:
                for chunk in [1024 * 1024, 4096]:
                    while total + chunk <= IMAGE_BYTES:
                        try:
                            os.posix_fallocate(stream.fileno(), total, chunk)
                            total += chunk
                        except OSError as error:
                            if error.errno != errno.ENOSPC:
                                raise
                            observed = error.errno
                            break
                os.fsync(stream.fileno())
            after = shutil.disk_usage(self.volume).free
            if observed != errno.ENOSPC or total == 0 or after > 4096:
                raise RuntimeError("Competitor did not exhaust the bounded filesystem")
            return {"errno": observed, "gate": gate, "writer_pid": os.getpid(), "allocated_bytes": total, "free_before": before, "free_after": after}
        files = sorted((self.volume / "db/generations").glob("*/*.sst"), key=lambda path: path.stat().st_size, reverse=True)
        if self.location != "state":
            files = [self.volume / "probe.bin"]
        if not files or any(path.is_symlink() or not path.resolve().is_relative_to(self.volume.resolve()) for path in files):
            raise ValueError("Expected owned state SST files before injection")
        fd = os.open(files[0], os.O_RDONLY | os.O_DIRECT)
        observed = None
        try:
            self.switch(True)
            with mmap.mmap(-1, 4096) as block:
                try:
                    os.preadv(fd, [block], 0)
                except OSError as error:
                    observed = error.errno
        finally:
            os.close(fd)
        if observed != errno.EIO:
            raise RuntimeError(f"Direct owned-file read did not observe EIO: {observed}")
        return {"errno": observed, "probe_file": str(files[0].relative_to(self.volume)), "probe": "O_DIRECT SST read" if self.location == "state" else "O_DIRECT owned-file read", "gate": gate, "dm_table": command(["dmsetup", "table", self.name])}

    def repair(self):
        if self.fault == "enospc-race":
            (self.volume / "competitor.bin").unlink()
        self.switch(False)
        command(["umount", str(self.volume)])
        self.mounted = False
        checked = command(["e2fsck", "-p", self.device], accepted=(0, 1))
        command(["mount", "-o", "nodev,nosuid,noexec", self.device, str(self.volume)])
        self.mounted = True
        return {"fsck": checked, "dm_table": command(["dmsetup", "table", self.name])}

    def run(self, args):
        process = subprocess.Popen(args, cwd=REPO, start_new_session=True)
        deadline = time.monotonic() + 300
        expected = 1
        try:
            while process.poll() is None:
                if time.monotonic() >= deadline:
                    raise subprocess.TimeoutExpired(args, 300)
                path = self.output / "control-request.json"
                if path.exists():
                    request = json.loads(path.read_text())
                    if request.get("sequence") != expected - 1:
                        action = validate_control(request, expected)
                        evidence = self.inject() if action == "inject" else self.repair()
                        reply = {**request, "status": "passed", **evidence}
                        self.events.append(reply)
                        write_json(self.output / "control-response.json", reply)
                        os.chown(self.output / "control-response.json", self.image.stat().st_uid, self.image.stat().st_gid)
                        expected += 1
                time.sleep(0.05)
            if process.returncode == 0 and expected != 3:
                raise ValueError("EIO test did not execute exactly one injection and repair")
            return process.returncode
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=5)

    def close(self):
        if self.mapped:
            self.switch(False)
            if self.mounted:
                command(["umount", str(self.volume)])
                self.mounted = False
            self.verify()
            command(["dmsetup", "remove", self.name])
            self.mapped = False
        if self.loop:
            self.verify()
            command(["losetup", "--detach", self.loop])
            self.loop = None


def interrupt_worker(signum, frame):
    raise TimeoutError(f"Isolated worker interrupted by signal {signum}")


def worker(output):
    import pwd

    manifest = json.loads((output / "manifest.json").read_text())
    check_worker_isolation(manifest, namespaces())
    signal.signal(signal.SIGTERM, interrupt_worker)
    image = output / "volume.img"
    volume = output / "volume"
    owner = pwd.getpwuid(manifest["uid"])
    if image.is_symlink() or not image.is_file() or image.stat().st_size != IMAGE_BYTES or image.stat().st_uid != owner.pw_uid:
        raise ValueError("Refusing to format anything other than this run's bounded image")
    result = {"schema_version": 1, "status": "failed", "mounted": False, "unmounted": False, "namespaces": namespaces()}
    mounted = False
    fault, location = manifest.get("fault", "enospc"), manifest.get("location", "state")
    eio = EioVolume(output, location, fault) if fault in {"eio", "enospc-race"} else None
    code = 1
    try:
        device = eio.create() if eio else str(image)
        with (output / "mkfs.log").open("w") as log:
            subprocess.run(["mkfs.ext4", "-q", "-F", "-m", "0", "-E", "lazy_itable_init=0,lazy_journal_init=0", device], stdout=log, stderr=subprocess.STDOUT, check=True, timeout=30)
        subprocess.run(["mount", "-o", "nodev,nosuid,noexec" if eio else "loop,nodev,nosuid,noexec", device, str(volume)], check=True, timeout=30)
        mounted = True
        if eio:
            eio.mounted = True
        result["mounted"] = True
        subprocess.run(["ip", "link", "set", "lo", "up"], check=True, timeout=10)
        os.chown(volume, owner.pw_uid, owner.pw_gid)
        stat = os.statvfs(volume)
        mount = json.loads(subprocess.check_output(["findmnt", "--json", "--target", str(volume), "--output", "TARGET,SOURCE,FSTYPE,OPTIONS"], text=True))["filesystems"][0]
        if mount["target"] != str(volume) or mount["fstype"] != "ext4" or os.stat(volume).st_dev == os.stat(output).st_dev or stat.f_blocks * stat.f_frsize > IMAGE_BYTES:
            raise ValueError("Isolated ext4 volume verification failed")
        result["filesystem"] = {**mount, "total_bytes": stat.f_blocks * stat.f_frsize, "device_id": os.stat(volume).st_dev}
        proof = {"schema_version": 1, "volume": str(volume), "image_bytes": IMAGE_BYTES, "device_id": os.stat(volume).st_dev, "namespaces": namespaces()}
        if eio:
            proof.update(fault=fault, location=location, control=str(output))
            if location != "state":
                with (volume / "probe.bin").open("xb") as probe:
                    probe.write(b"x" * 4096)
                    probe.flush()
                    os.fsync(probe.fileno())
        write_json(output / "volume-proof.json", proof)
        os.chown(output / "volume-proof.json", owner.pw_uid, owner.pw_gid)
        env_args = [f"PATH={owner.pw_dir}/.cargo/bin:/usr/local/bin:/usr/bin:/bin", f"KLOG_FAULT_PROOF={output / 'volume-proof.json'}", f"CXXFLAGS={manifest['cxxflags']}", f"CARGO_BUILD_JOBS={manifest['build_jobs']}", "CARGO_INCREMENTAL=0"]
        command = ["sudo", "-n", "-u", owner.pw_name, "-H", "env", *env_args, sys.executable, str(MODULE / "tools/run_validation.py"), "--scenario", f"storage-{fault}-{location}" if eio else "storage-enospc", "--output", str(output / "validation"), "--timeout", "180", "--build-timeout", "120"]
        exit_code = eio.run(command) if eio else subprocess.run(command, cwd=REPO, timeout=320).returncode
        result["validation_exit_code"] = exit_code
        validation = json.loads((output / "validation/result.json").read_text())
        if exit_code == 0 and validation["status"] == "passed" and validation["counts"] == {"passed": 1, "failed": 0, "not_run": 0}:
            result["status"] = "passed"
            code = 0
        elif validation["status"] == "not_run":
            result["status"] = "not_run"
            code = 2
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
        result["error"] = str(error)
    finally:
        if eio:
            result["eio_events"] = eio.events
            result["dm_removed"] = False
            try:
                eio.close()
                result["unmounted"] = mounted
                result["dm_removed"] = True
            except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
                result.update(status="failed", cleanup_error=str(error))
                code = 1
        elif mounted:
            try:
                subprocess.run(["umount", str(volume)], check=True, timeout=20)
                result["unmounted"] = True
            except subprocess.SubprocessError as error:
                result["status"] = "failed"
                result["cleanup_error"] = str(error)
                code = 1
        write_json(output / "worker-result.json", result)
        for name in ["mkfs.log", "worker-result.json", "volume-proof.json", "device.json"]:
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
    complete = result.get("mounted") and result.get("unmounted") and result["loop_detached"] and result.get("dm_removed", True)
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
    parser = argparse.ArgumentParser(description="Check or run a bounded ext4 ENOSPC/EIO drill in private mount/PID/network namespaces")
    parser.add_argument("--fault", choices=["enospc", "eio", "enospc-race"], default="enospc")
    parser.add_argument("--location", choices=["state", "archive", "receive", "extract", "generation", "publish", "stage"], default="state")
    parser.add_argument("--run", action="store_true", help="run the isolated daemon drill; otherwise only inspect prerequisites")
    parser.add_argument("--output", type=Path, help="new directory below src/target/klog-validation")
    parser.add_argument("--worker", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.worker:
        if os.geteuid() != 0:
            parser.error("isolated worker requires sudo")
        return worker(args.worker.resolve())
    if (args.fault == "enospc" and args.location != "state") or (args.fault == "enospc-race" and args.location == "state"):
        parser.error("plain ENOSPC uses state; enospc-race requires an explicit snapshot location")
    os.umask(0o077)
    readiness = preflight(args.fault)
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
    write_json(output / "manifest.json", {"uid": os.geteuid(), "fault": args.fault, "location": args.location, "image_bytes": IMAGE_BYTES, "namespaces": namespaces(), "cxxflags": os.environ.get("CXXFLAGS", "-include cstdint"), "build_jobs": os.environ.get("CARGO_BUILD_JOBS", "4")})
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
