import argparse
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import shlex
import subprocess
import time
import uuid


def execute(command, **kwargs):
    result = subprocess.run(command, capture_output=True, text=True, timeout=60, **kwargs)
    if result.returncode:
        raise RuntimeError(f"command failed ({result.returncode}): {result.stderr[-4000:]}")
    return result.stdout


def inspect(config, node):
    script = '''import json,subprocess,os,socket,time
from pathlib import Path
marker=json.loads(Path("/etc/klog-lab.json").read_text())
memory={line.split(':')[0]:int(line.split()[1])*1024 for line in Path('/proc/meminfo').read_text().splitlines() if line.startswith(('MemTotal:','MemAvailable:'))}
disk=os.statvfs('/var/lib/klog-lab')
volume=json.loads(subprocess.check_output(["findmnt","-J","-T","/var/lib/klog-lab","-o","TARGET,UUID,FSTYPE"],text=True))["filesystems"][0]
print(json.dumps({"marker":marker,"memory":memory,"disk_free_bytes":disk.f_bavail*disk.f_frsize,"volume":volume,"hostname":socket.gethostname(),"uid":os.geteuid(),"time":time.time(),"boot_id":Path("/proc/sys/kernel/random/boot_id").read_text().strip(),"active_run":Path("/var/lib/klog-lab/active-run").exists(),"package_updates":[subprocess.check_output(["systemctl","show",unit,"-p","ActiveState","--value"],text=True).strip() for unit in ["apt-daily.service","apt-daily-upgrade.service"]],"ntp":subprocess.check_output(["timedatectl","show","-p","NTPSynchronized","--value"],text=True).strip()}))
'''
    before = time.time()
    evidence = json.loads(execute(["ssh", "-F", str(config), f"klog-vm-{node['node_id']}", "python3 -c " + shlex.quote(script)]))
    after = time.time()
    evidence["clock_offset_seconds"] = evidence["time"] - (before + after) / 2
    evidence["clock_uncertainty_seconds"] = (after - before) / 2
    return evidence


def validate_guest(node, evidence):
    if evidence["marker"]["vmid"] != node["vmid"] or evidence["hostname"] != f"klog-lab-{node['node_id']}":
        raise ValueError("guest identity does not match the dedicated lab inventory")
    if evidence["volume"] != {"target": "/var/lib/klog-lab", "uuid": node["data_uuid"], "fstype": "ext4"}:
        raise ValueError("lab data volume is missing or differs from the allocated disk")
    if evidence["marker"]["data_uuid"] != node["data_uuid"] or evidence["uid"] == 0:
        raise ValueError("unexpected guest data identity or privileged test user")
    if evidence["package_updates"] != ["inactive", "inactive"]:
        raise ValueError("guest package update is active or failed; wait for a clean maintenance window")
    if evidence["active_run"]:
        raise ValueError("another lab run still owns this guest")
    if abs(evidence["clock_offset_seconds"]) + evidence["clock_uncertainty_seconds"] > 2:
        raise ValueError("guest clock offset cannot be bounded within two seconds")
    if evidence["ntp"] != "yes":
        raise ValueError("guest clock synchronization is not ready")


WORKER = '''import json,os,pwd,subprocess,sys
from pathlib import Path
p=json.load(sys.stdin)
marker=json.loads(Path("/etc/klog-lab.json").read_text())
assert marker["vmid"]==p["node"]["vmid"] and marker["data_uuid"]==p["node"]["data_uuid"]
user=pwd.getpwnam("bucky")
base=Path("/home/bucky/klog-lab/infra")
base.mkdir(parents=True,exist_ok=True,mode=0o700)
for directory in [base.parent,base]: os.chown(directory,user.pw_uid,user.pw_gid)
for name,content in [("peer_key",p["peer_private"]),("known_hosts",p["known_hosts"])]:
 f=base/name
 f.write_text(content)
 f.chmod(0o600)
 os.chown(f,user.pw_uid,user.pw_gid)
if subprocess.run(["id","klog-peer"],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode:
 subprocess.run(["useradd","--system","--create-home","--shell","/usr/sbin/nologin","klog-peer"],check=True)
settings=Path("/etc/klog-lab")
settings.mkdir(exist_ok=True)
(settings/"peer_authorized_keys").write_text(p["authorized_keys"])
(settings/"peer_authorized_keys").chmod(0o644)
(settings/"sshd_config").write_text(p["sshd_config"])
for name,content in p["units"].items():
 assert name.startswith("klog-lab-") and name.endswith(".service") and "/" not in name
 Path("/etc/systemd/system",name).write_text(content)
subprocess.run(["/usr/sbin/sshd","-t","-f",str(settings/"sshd_config")],check=True)
subprocess.run(["systemctl","daemon-reload"],check=True)
subprocess.run(["systemctl","enable","--now","klog-lab-sshd.service"],check=True)
print(json.dumps({"vmid":marker["vmid"],"prepared":True}))
'''


def validate_inventory(inventory):
    nodes = inventory["nodes"]
    if sorted(n["node_id"] for n in nodes) != [1, 2, 3] or len({n["vmid"] for n in nodes}) != 3 or len({n["host"] for n in nodes}) != 3:
        raise ValueError("exactly three distinct dedicated guests are required")
    for node in nodes:
        ipaddress.ip_address(node["host"])
        if str(uuid.UUID(node["data_uuid"])) != node["data_uuid"] or not isinstance(node["vmid"], int) or node["vmid"] < 100:
            raise ValueError("invalid allocated guest or data UUID")
    return nodes


def prepare(inventory, root, binary):
    config = Path(inventory["ssh_config"])
    nodes = validate_inventory(inventory)
    evidence = []
    for node in nodes:
        found = inspect(config, node)
        validate_guest(node, found)
        evidence.append(found)
    if len({e["boot_id"] for e in evidence}) != 3 or len({n["data_uuid"] for n in nodes}) != 3:
        raise ValueError("guests or data volumes are not distinct")
    (root / "guest-preflight.json").write_text(json.dumps(evidence, indent=2))
    staging = root / "klog_daemon"
    execute(["strip", "-o", str(staging), str(binary)])
    staging.chmod(0o700)
    digest = hashlib.file_digest(staging.open("rb"), "sha256").hexdigest()
    for node in nodes:
        key = root / f"peer-{node['node_id']}"
        if not key.exists():
            execute(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", f"klog-peer-{node['node_id']}", "-f", str(key)])
    known = (root / "known_hosts").read_text()
    for node in nodes:
        n = node["node_id"]
        targets = [f"127.0.0.1:{base+n}" for base in [41000, 42000, 43000]]
        restrictions = ','.join(['restrict', 'port-forwarding', 'command="/bin/false"', *[f'permitopen="{target}"' for target in targets]])
        authorized = '\n'.join(restrictions + ' ' + (root / f"peer-{other['node_id']}.pub").read_text().strip() for other in nodes if other != node) + '\n'
        sshd = "\n".join(["Port 2222", "ListenAddress 0.0.0.0", "HostKey /etc/ssh/ssh_host_ed25519_key", "PidFile /run/klog-lab-sshd.pid", "UsePAM yes", "PasswordAuthentication no", "KbdInteractiveAuthentication no", "PermitRootLogin no", "PubkeyAuthentication yes", "AllowUsers klog-peer", "AuthorizedKeysFile /etc/klog-lab/peer_authorized_keys", "AllowTcpForwarding local", "PermitOpen " + ' '.join(targets), "AllowAgentForwarding no", "X11Forwarding no", "PermitTTY no", "LogLevel VERBOSE", ""])
        units = {"klog-lab-sshd.service": "[Unit]\nDescription=Klog lab authenticated peer forwarding\nAfter=network.target\n[Service]\nExecStart=/usr/sbin/sshd -D -e -f /etc/klog-lab/sshd_config\nRestart=on-failure\n[Install]\nWantedBy=multi-user.target\n"}
        for other in nodes:
            if node == other:
                continue
            peer = other["node_id"]
            forwards = ' '.join(f"-L 127.0.0.1:{base+peer}:127.0.0.1:{base+peer}" for base in [41000, 42000, 43000])
            units[f"klog-lab-peer-{peer}.service"] = f"[Unit]\nDescription=Klog lab directed peer {n} to {peer}\nAfter=network-online.target\nWants=network-online.target\nStartLimitIntervalSec=0\n[Service]\nUser=bucky\nUMask=0077\nNoNewPrivileges=true\nExecStart=/usr/bin/ssh -F /dev/null -N -T -p 2222 -i /home/bucky/klog-lab/infra/peer_key -o UserKnownHostsFile=/home/bucky/klog-lab/infra/known_hosts -o StrictHostKeyChecking=yes -o IdentitiesOnly=yes -o BatchMode=yes -o ExitOnForwardFailure=yes -o ConnectTimeout=5 -o ServerAliveInterval=2 -o ServerAliveCountMax=2 {forwards} klog-peer@{other['host']}\nRestart=always\nRestartSec=1\n[Install]\nWantedBy=multi-user.target\n"
        payload = {"node": node, "peer_private": (root / f"peer-{n}").read_text(), "known_hosts": known, "authorized_keys": authorized, "sshd_config": sshd, "units": units}
        execute(["ssh", "-F", str(config), f"klog-vm-{n}", "sudo -n python3 -c " + shlex.quote(WORKER)], input=json.dumps(payload))
        execute(["scp", "-F", str(config), str(staging), f"klog-vm-{n}:/home/bucky/klog-lab/klog_daemon"])
        observed = execute(["ssh", "-F", str(config), f"klog-vm-{n}", "sha256sum /home/bucky/klog-lab/klog_daemon"]).split()[0]
        if observed != digest:
            raise ValueError("deployed binary digest mismatch")
        print(f"prepared VM {node['vmid']} ({node['host']}); binary {digest}", flush=True)
    (root / "prepared.json").write_text(json.dumps({"schema_version": 1, "status": "prepared", "binary_sha256": digest, "nodes": nodes}, indent=2))


def main():
    parser = argparse.ArgumentParser(description="Prepare authenticated forwarding and binaries on three already allocated klog lab guests")
    parser.add_argument("--inventory", type=Path, required=True)
    parser.add_argument("--daemon-bin", type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    inventory = json.loads(args.inventory.read_text())
    prepare(inventory, args.inventory.resolve().parent, args.daemon_bin.resolve())


if __name__ == "__main__":
    main()
