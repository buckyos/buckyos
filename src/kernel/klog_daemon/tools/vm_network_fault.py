import argparse
import json
import os
from pathlib import Path
import re
import socket
import statistics
import subprocess
import time

ROOT_HANDLE = "7a10:"
NETEM_HANDLE = "7a11:"
PROFILES = {"blackhole": ["loss", "100%"], "delay": ["delay", "30ms", "5ms"], "loss": ["loss", "random", "10%"]}


def execute(args):
    result = subprocess.run(args, capture_output=True, text=True, timeout=15)
    if result.returncode:
        raise RuntimeError(f"{args[0]} failed: {result.stderr.strip()}")
    return result.stdout


def qdiscs():
    return json.loads(execute(["tc", "-s", "-j", "qdisc", "show", "dev", "lo"]))


def original_root(items):
    roots = [item for item in items if item.get("root")]
    return len(items) == 1 and len(roots) == 1 and roots[0]["kind"] == "noqueue" and roots[0]["handle"] == "0:"


def validate_owner(run, node, vmid, disk_uuid, marker, owner):
    if not re.fullmatch(r"/var/lib/klog-lab/runs/run-[0-9a-f]{16}(?:[0-9a-f]{16})?", str(run)):
        raise ValueError("invalid owned run path")
    if node not in [1, 2, 3] or marker.get("vmid") != vmid or marker.get("data_uuid") != disk_uuid or marker.get("name") != f"klog-lab-{node}":
        raise ValueError("dedicated guest identity mismatch")
    if owner.strip() != str(run):
        raise ValueError("refusing to alter another run's networking")


def validate_targets(node, peers):
    if not peers or len(set(peers)) != len(peers) or any(peer not in [1, 2, 3] or peer == node for peer in peers):
        raise ValueError("only other lab nodes' Raft forwarding ports are allowed")


def commands(profile, peers):
    if profile not in PROFILES:
        raise ValueError("unsupported fault profile")
    plan = [["tc", "qdisc", "add", "dev", "lo", "root", "handle", ROOT_HANDLE, "prio", "bands", "3", "priomap", *["2"] * 16],
            ["tc", "qdisc", "add", "dev", "lo", "parent", ROOT_HANDLE + "1", "handle", NETEM_HANDLE, "netem", "limit", "1000", *PROFILES[profile]]]
    for peer in peers:
        for direction in (["dst_port"] if profile == "blackhole" else ["dst_port", "src_port"]):
            pref = 7100 + len(plan)
            plan.append(["tc", "filter", "add", "dev", "lo", "parent", ROOT_HANDLE, "protocol", "ip", "pref", str(pref), "flower", "ip_proto", "tcp", "src_ip", "127.0.0.1/32", "dst_ip", "127.0.0.1/32", direction, str(41000 + peer), "skip_hw", "classid", ROOT_HANDLE + "1"])
    return plan


def save(path, data):
    pending = path.with_suffix(".pending")
    with pending.open("w") as file:
        json.dump(data, file, indent=2)
        file.flush()
        os.fsync(file.fileno())
    pending.replace(path)


def uplink():
    routes = json.loads(execute(["ip", "-j", "-4", "route", "show", "default"]))
    devices = sorted({route["dev"] for route in routes})
    result = {}
    for device in devices:
        entries = json.loads(execute(["tc", "-j", "qdisc", "show", "dev", device]))
        for entry in entries:
            entry.pop("refcnt", None)
        result[device] = entries
    return result


def snapshot(run):
    state = run / "netem-state.json"
    current = qdiscs()
    filters = json.loads(execute(["tc", "-j", "filter", "show", "dev", "lo", "parent", ROOT_HANDLE])) if any(item["handle"] == ROOT_HANDLE for item in current) else []
    return {"active": state.exists(), "state": json.loads(state.read_text()) if state.exists() else None, "qdiscs": current, "filters": filters, "uplink": uplink(), "last_restore": json.loads((run / "netem-last.json").read_text()) if not state.exists() and (run / "netem-last.json").exists() else None}


def clear(args):
    path = args.run / "netem-state.json"
    before = qdiscs()
    if not path.exists():
        if not original_root(before):
            raise ValueError("unowned loopback qdisc; refusing cleanup")
        return {"restored": True, "changed": False, "qdiscs": before, "uplink": uplink()}
    state = json.loads(path.read_text())
    if state["run"] != str(args.run) or state.get("profile") not in PROFILES or state.get("timer") != f"klog-netem-{args.run.name[4:]}-{state['profile']}":
        raise ValueError("fault state belongs to another run")
    roots = [item for item in before if item.get("root")]
    owned = len(roots) == 1 and roots[0]["kind"] == "prio" and roots[0]["handle"] == ROOT_HANDLE
    if not original_root(before) and not owned:
        raise ValueError("loopback qdisc no longer matches this run; refusing removal")
    evidence = snapshot(args.run)
    if owned:
        execute(["tc", "qdisc", "del", "dev", "lo", "root", "handle", ROOT_HANDLE])
    after = qdiscs()
    if not original_root(after):
        raise RuntimeError("loopback did not return to noqueue")
    stopped = subprocess.run(["systemctl", "stop", state["timer"] + ".timer"], capture_output=True, text=True, timeout=15)
    if stopped.returncode and "not loaded" not in stopped.stderr:
        raise RuntimeError(f"watchdog cleanup failed: {stopped.stderr}")
    result = {"restored": True, "changed": owned, "restored_by": "watchdog" if args.watchdog else "controller", "before": evidence, "qdiscs": after, "uplink": uplink()}
    save(args.run / "netem-last.json", result)
    path.unlink()
    return result


def apply(args):
    validate_targets(args.node, args.peers)
    path = args.run / "netem-state.json"
    if path.exists() or not original_root(qdiscs()):
        raise ValueError("existing fault or non-default loopback qdisc; refusing replacement")
    timer = f"klog-netem-{args.run.name[4:]}-{args.profile}"
    state = {"run": str(args.run), "profile": args.profile, "peers": args.peers, "timer": timer, "max_seconds": 120}
    save(path, state)
    watchdog = ["systemd-run", "--quiet", "--collect", "--on-active=120", "--timer-property=AccuracySec=1s", "--unit=" + timer, "python3", str(Path(__file__).resolve()), "clear", "--run", str(args.run), "--node", str(args.node), "--vmid", str(args.vmid), "--data-uuid", args.data_uuid, "--watchdog"]
    try:
        execute(watchdog)
        for item in commands(args.profile, args.peers):
            execute(item)
    except Exception:
        clear(args)
        raise
    return snapshot(args.run)


def probe(args):
    validate_targets(args.node, args.peers)
    rows = []
    for peer in args.peers:
        samples = []
        for _ in range(args.samples):
            started = time.monotonic()
            try:
                with socket.create_connection(("127.0.0.1", 41000 + peer), timeout=2) as stream:
                    stream.sendall(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                    response = stream.recv(128)
                    success = response.startswith(b"HTTP/")
                    detail = response.split(b"\r\n", 1)[0].decode(errors="replace")
            except OSError as error:
                success, detail = False, str(error)
            samples.append({"success": success, "elapsed_ms": (time.monotonic() - started) * 1000, "detail": detail})
        successful = [s["elapsed_ms"] for s in samples if s["success"]]
        rows.append({"peer": peer, "samples": samples, "median_ms": statistics.median(successful) if successful else None})
    return {"probes": rows}


def preflight(args):
    if not original_root(qdiscs()) or (args.run / "netem-state.json").exists():
        raise ValueError("loopback already has a fault or unrelated qdisc")
    plan = commands("delay", [2 if args.node == 1 else 1])
    script = "import subprocess,json; commands=json.loads(__import__('sys').argv[1]); [subprocess.run(c,check=True) for c in commands]"
    execute(["unshare", "--net", "python3", "-c", script, json.dumps(plan)])
    return {"kernel_netem": True, "scope": "loopback Raft forwarding TCP ports only", "qdiscs": qdiscs()}


def main():
    parser = argparse.ArgumentParser(description="Owned bounded netem faults on dedicated klog VMs' loopback Raft forwarding connections")
    parser.add_argument("action", choices=["preflight", "apply", "status", "clear", "probe"])
    parser.add_argument("--run", type=Path, required=True)
    parser.add_argument("--node", type=int, required=True)
    parser.add_argument("--vmid", type=int, required=True)
    parser.add_argument("--data-uuid", required=True)
    parser.add_argument("--profile", choices=PROFILES, default="blackhole")
    parser.add_argument("--peers", type=int, nargs="+", default=[])
    parser.add_argument("--samples", type=int, choices=range(1, 17), default=1)
    parser.add_argument("--watchdog", action="store_true")
    args = parser.parse_args()
    if os.geteuid() != 0:
        raise ValueError("owned network worker requires sudo")
    os.umask(0o077)
    marker = json.loads(Path("/etc/klog-lab.json").read_text())
    owner = Path("/var/lib/klog-lab/active-run/owner").read_text()
    validate_owner(args.run, args.node, args.vmid, args.data_uuid, marker, owner)
    result = {"preflight": preflight, "apply": apply, "status": lambda a: snapshot(a.run), "clear": clear, "probe": probe}[args.action](args)
    print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
