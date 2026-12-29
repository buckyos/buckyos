import argparse
import json
import os
from pathlib import Path
import shlex
import sys
import uuid

from prepare_vm_drills import execute, inspect, validate_guest, validate_inventory
from run_validation import REPO, MODULE, execute as tracked_execute, write_json, load_catalog


CLEANUP = '''import json,subprocess,sys,time
from pathlib import Path
node=json.loads(sys.argv[1])
remote=sys.argv[2]
marker=json.loads(Path("/etc/klog-lab.json").read_text())
assert marker["vmid"]==node["vmid"] and marker["data_uuid"]==node["data_uuid"]
owner=Path("/var/lib/klog-lab/active-run/owner")
if not owner.exists():
 print(json.dumps({"vmid":node["vmid"],"status":"already_released"}))
 raise SystemExit(0)
assert owner.read_text().strip()==remote, "refusing to clean another run"
interrupt=Path(remote)/"vm_snapshot_interrupt.py"
if interrupt.is_file():
 subprocess.run(["python3",str(interrupt),"cleanup","--run",remote,"--node",str(node["node_id"]),"--vmid",str(node["vmid"]),"--data-uuid",node["data_uuid"]],check=True,stdout=subprocess.PIPE)
resources=Path(remote)/"resources.json"
if resources.exists():
 phase=Path(remote)/"resource-phase.next"
 phase.write_text("stop")
 phase.replace(Path(remote)/"resource-phase")
 deadline=time.monotonic()+5
 while json.loads(resources.read_text())["status"]=="running" and time.monotonic()<deadline:
  time.sleep(0.1)
 if json.loads(resources.read_text())["status"]=="running":
  raise RuntimeError("resource monitor did not stop; retain owner")
storage=Path(remote)/"vm_storage_fault.py"
if (Path(remote)/"storage-state.json").exists() and not storage.is_file():
 raise RuntimeError("storage state exists without its cleanup worker")
if storage.is_file():
 subprocess.run(["sudo","-n","python3",str(storage),"cleanup","--run",remote,"--node",str(node["node_id"]),"--vmid",str(node["vmid"]),"--data-uuid",node["data_uuid"]],check=True,stdout=subprocess.PIPE)
network=Path(remote)/"vm_network_fault.py"
if (Path(remote)/"netem-state.json").exists() and not network.is_file():
 raise RuntimeError("fault state exists without its cleanup worker")
if network.is_file():
 subprocess.run(["sudo","-n","python3",str(network),"clear","--run",remote,"--node",str(node["node_id"]),"--vmid",str(node["vmid"]),"--data-uuid",node["data_uuid"]],check=True,stdout=subprocess.PIPE)
units=["klog-lab.service"]+[f"klog-lab-peer-{n}.service" for n in [1,2,3] if n!=node["node_id"]]
subprocess.run(["sudo","-n","systemctl","disable","--now",*units],check=True)
for unit in units:
 state=subprocess.check_output(["systemctl","show",unit,"-p","ActiveState","--value"],text=True).strip()
 assert state in ["inactive","failed"], f"unit still active: {unit} {state}"
owner.unlink()
owner.parent.rmdir()
print(json.dumps({"vmid":node["vmid"],"status":"released"}))
'''


def run(inventory_path, output, scenario="cross-vm-recovery"):
    inventory = json.loads(inventory_path.read_text())
    nodes = validate_inventory(inventory)
    config = Path(inventory["ssh_config"])
    run_id = uuid.uuid4().hex
    remote = f"/var/lib/klog-lab/runs/run-{run_id}"
    output.mkdir(parents=True, exist_ok=False, mode=0o700)
    result = {"schema_version": 1, "status": "running", "run_id": run_id, "remote_run": remote, "scenario": scenario, "cleanup": []}
    write_json(output / "result.json", result)
    try:
        evidence = []
        for node in nodes:
            found = inspect(config, node)
            validate_guest(node, found)
            evidence.append(found)
        write_json(output / "environment.json", evidence)
    except (OSError, ValueError, RuntimeError, KeyError) as error:
        result.update(status="not_run", error=f"guest prerequisites: {error}")
        write_json(output / "result.json", result)
        return 2
    env = dict(os.environ, KLOG_VM_INVENTORY=str(inventory_path.resolve()), KLOG_VM_RUN_ID=run_id)
    command = [sys.executable, str(MODULE / "tools/run_validation.py"), "--scenario", scenario, "--timeout", "900", "--build-timeout", "120", "--output", str(output / "validation")]
    if scenario in ["vm-large-state-20k", "vm-large-state-100k", "vm-offline-cycles", "vm-install-interrupt-cycles"]:
        command.append("--keep-passed")
    try:
        executed = tracked_execute(command, REPO, env, output / "runner.log", 1050)
        result["execution"] = executed
        report = json.loads((output / "validation/result.json").read_text())
        if executed["exit_code"] == 0 and not executed["termination"] and report["counts"] == {"passed": 1, "failed": 0, "not_run": 0} and report["status"] == "passed":
            result["status"] = "passed"
        elif executed["exit_code"] == 2 and report["status"] == "not_run":
            result["status"] = "not_run"
        else:
            result["status"] = "failed"
    except (Exception, KeyboardInterrupt) as error:
        result.update(status="failed", error=str(error))
    finally:
        for node in nodes:
            try:
                args = ['python3', '-c', CLEANUP, json.dumps(node), remote]
                cleaned = execute(["ssh", "-F", str(config), f"klog-vm-{node['node_id']}", shlex.join(args)])
                result["cleanup"].append(json.loads(cleaned))
            except Exception as error:
                result["status"] = "failed"
                result["cleanup"].append({"vmid": node["vmid"], "error": str(error)})
        write_json(output / "result.json", result)
    print(f"Result: {result['status']}; {output / 'result.json'}", flush=True)
    return {"passed": 0, "failed": 1, "not_run": 2}[result["status"]]


def main():
    parser = argparse.ArgumentParser(description="Run bounded cross-VM klog faults with owned guest cleanup and retained evidence")
    parser.add_argument("--inventory", type=Path, required=True)
    parser.add_argument("--scenario", choices=[s["id"] for s in load_catalog(MODULE / "validation.toml") if s["suite"] == "vm"], default="cross-vm-recovery")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    output = (args.output or REPO / "src/target/klog-validation" / f"vm-{uuid.uuid4().hex[:12]}").resolve()
    return run(args.inventory, output, args.scenario)


if __name__ == "__main__":
    raise SystemExit(main())
