import argparse
import json
import os
from pathlib import Path
import shlex
import signal
import sys
import uuid

from vm_resource_probe import admission_values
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



def execution_plan(scenario, duration_seconds=None, rate_per_second=None, seed_entries=None):
    env = {}
    if scenario == "vm-soak":
        duration = 3600 if duration_seconds is None else duration_seconds
        rate = 10 if rate_per_second is None else rate_per_second
        seed = 500000 if seed_entries is None else seed_entries
        if not 60 <= duration <= 86400 or not 1 <= rate <= 50 or seed not in [20000, 100000, 500000] or seed + 131200 + duration * rate + 2 > 1000000:
            raise ValueError("soak requires 60..86400 seconds, rate 1..50, seed 20000/100000/500000 and total <= 1M including catchup allowance")
        env = {"KLOG_VM_SOAK_SECONDS": str(duration), "KLOG_VM_SOAK_RATE": str(rate), "KLOG_VM_SOAK_SEED": str(seed)}
        timeout = 9000 + duration
        entries = 500000
    else:
        if any(value is not None for value in [duration_seconds, rate_per_second, seed_entries]):
            raise ValueError("duration/rate/seed options require --scenario vm-soak")
        timeout = 9000 if scenario == "vm-large-state-500k" else 900
        entries = 500000 if scenario == "vm-large-state-500k" else (100000 if scenario in ["vm-large-state-100k", "vm-offline-cycles", "vm-install-interrupt-cycles"] else (20000 if scenario == "vm-large-state-20k" else None))
    return {"case_timeout_seconds":timeout,"outer_timeout_seconds":timeout+150,"resource_entries":entries,"environment":env}


def timer_command(config, node, action, states=None):
    script = '''import json,subprocess,sys
from pathlib import Path
node=json.loads(sys.argv[1]);action=sys.argv[2];states=json.loads(sys.argv[3])
marker=json.loads(Path('/etc/klog-lab.json').read_text())
assert marker['vmid']==node['vmid'] and marker['data_uuid']==node['data_uuid']
timers=['apt-daily.timer','apt-daily-upgrade.timer']
def state(unit):return subprocess.check_output(['systemctl','show',unit,'-p','ActiveState','--value'],text=True).strip()
if action=='inspect':
 observed={t:state(t) for t in timers};assert all(s in ['active','inactive'] for s in observed.values());print(json.dumps(observed))
elif action=='pause':
 assert not Path('/var/lib/klog-lab/active-run').exists()
 subprocess.run(['sudo','-n','systemctl','stop',*timers],check=True)
 assert all(state(s)=='inactive' for s in ['apt-daily.service','apt-daily-upgrade.service']), 'package update started; wait without stopping it'
 print(json.dumps({t:state(t) for t in timers}))
elif action=='restore':
 assert set(states)==set(timers) and all(s in ['active','inactive'] for s in states.values())
 for t,s in states.items():
  if s=='active':subprocess.run(['sudo','-n','systemctl','start',t],check=True)
 observed={t:state(t) for t in timers};assert observed==states;print(json.dumps(observed))
else:raise ValueError(action)
'''
    return json.loads(execute(["ssh", "-F", str(config), f"klog-vm-{node['node_id']}", shlex.join(['python3','-c',script,json.dumps(node),action,json.dumps(states)])]))


def collect_measurements(output):
    measurements = {}
    for name in ['large-state.json', 'large-state-progress.json', 'soak.json', 'node-1-resources.json', 'node-2-resources.json', 'node-3-resources.json']:
        paths = list((output / 'validation/cases').glob(f'*/*/state/*/{name}'))
        if len(paths) > 1:
            raise ValueError('ambiguous measurement reports')
        if paths:
            if paths[0].stat().st_size > 64 * 1024 * 1024:
                raise ValueError('measurement report exceeds 64 MiB')
            measurements[name] = json.loads(paths[0].read_text())
    if measurements:
        write_json(output / 'measurements.json', measurements)
    return sorted(measurements)

def run(inventory_path, output, scenario="cross-vm-recovery", *, duration_seconds=None, rate_per_second=None, seed_entries=None, preflight_only=False, pause_updates=False):
    plan = execution_plan(scenario, duration_seconds, rate_per_second, seed_entries)
    inventory = json.loads(inventory_path.read_text())
    nodes = validate_inventory(inventory)
    config = Path(inventory["ssh_config"])
    run_id = uuid.uuid4().hex
    remote = f"/var/lib/klog-lab/runs/run-{run_id}"
    output.mkdir(parents=True, exist_ok=False, mode=0o700)
    result = {"schema_version": 1, "status": "running", "run_id": run_id, "remote_run": remote, "scenario": scenario, "plan": plan, "validation_executed": False, "cleanup": []}
    write_json(output / "result.json", result)
    try:
        evidence = []
        for node in nodes:
            found = inspect(config, node)
            validate_guest(node, found)
            if plan["resource_entries"] is not None:
                found["resource_admission"] = admission_values(found["memory"], found["disk_free_bytes"], plan["resource_entries"])
            evidence.append(found)
        write_json(output / "environment.json", evidence)
    except (OSError, ValueError, RuntimeError, KeyError) as error:
        result.update(status="not_run", error=f"guest prerequisites: {error}")
        write_json(output / "result.json", result)
        return 2
    if preflight_only:
        result.update(status="preflight_passed", environment="environment.json",
                      binary_verification="not_checked; checked against the current build at test startup")
        write_json(output / "result.json", result)
        print(f"Preflight only: passed; binary consistency not checked; validation not executed; {output / 'result.json'}", flush=True)
        return 0
    inherited = {k:v for k,v in os.environ.items() if not k.startswith('KLOG_VM_SOAK_')}
    env = dict(inherited, **plan['environment'], KLOG_VM_INVENTORY=str(inventory_path.resolve()), KLOG_VM_RUN_ID=run_id)
    command = [sys.executable, str(MODULE / "tools/run_validation.py"), "--scenario", scenario, "--timeout", str(plan["case_timeout_seconds"]), "--build-timeout", "120", "--output", str(output / "validation")]
    if scenario in ["vm-large-state-20k", "vm-large-state-100k", "vm-offline-cycles", "vm-install-interrupt-cycles", "vm-large-state-500k", "vm-soak"]:
        command.append("--keep-passed")
    timer_states = []
    try:
        if pause_updates:
            for node in nodes:
                timer_states.append({"node":node,"before":timer_command(config,node,"inspect")})
            result["update_timers"] = timer_states
            write_json(output / "result.json", result)
            for entry in timer_states:
                entry["paused"] = timer_command(config,entry["node"],"pause")
                write_json(output / "result.json", result)
        result["validation_executed"] = True
        write_json(output / "result.json", result)
        executed = tracked_execute(command, REPO, env, output / "runner.log", plan["outer_timeout_seconds"], graceful=True)
        result["execution"] = executed
        report = json.loads((output / "validation/result.json").read_text())
        result["validation_checks"] = [
            {"name": item.get("name", "validation"), "status": item["status"], "reason": str(item.get("reason", ""))[:1000]}
            for item in report.get("cases", [])
        ]
        result["validation_issues"] = [
            {"name": item.get("name", item.get("scenario", "validation")),
             "status": item["status"],
             "reason": str(item.get("reason") or item.get("termination") or "inspect validation/build.log")[:1000]}
            for item in [*report.get("phases", []), *report.get("cases", [])]
            if item.get("status") in {"failed", "not_run"}
        ]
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
        for entry in timer_states:
            try:
                entry["restored"] = timer_command(config,entry["node"],"restore",entry["before"])
            except Exception as error:
                result["status"] = "failed"
                entry["restore_error"] = str(error)
        try:
            result["measurements"] = collect_measurements(output)
        except Exception as error:
            result.update(status="failed", measurement_error=str(error))
        write_json(output / "result.json", result)
    for check in result.get("validation_checks", []):
        if check["status"] == "passed":
            print(f"passed: {check['name']}: {check['reason']}", flush=True)
    for issue in result.get("validation_issues", []):
        print(f"{issue['status']}: {issue['name']}: {issue['reason']}", flush=True)
    print(f"Result: {result['status']}; {output / 'result.json'}", flush=True)
    return {"passed": 0, "failed": 1, "not_run": 2}[result["status"]]


def stop_requested(signum, _frame):
    raise KeyboardInterrupt(f"received signal {signum}; stop workload and clean owned run")


def main():
    parser = argparse.ArgumentParser(description="Run bounded cross-VM klog faults with owned guest cleanup and retained evidence")
    parser.add_argument("--inventory", type=Path, required=True)
    parser.add_argument("--scenario", choices=[s["id"] for s in load_catalog(MODULE / "validation.toml") if s["suite"] == "vm"], default="cross-vm-recovery")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--duration-seconds", type=int, help="vm-soak only; measured after seed/recovery, default 3600")
    parser.add_argument("--rate-per-second", type=int, help="vm-soak only; upper request rate, default 10")
    parser.add_argument("--seed-entries", type=int, choices=[20000,100000,500000], help="vm-soak only, default 500000")
    parser.add_argument("--preflight-only", action="store_true", help="inspect prerequisites without starting or cleaning a run")
    parser.add_argument("--pause-updates", action="store_true", help="pause dedicated guest APT timers and restore their previous states in finally")
    args = parser.parse_args()
    try:
        execution_plan(args.scenario,args.duration_seconds,args.rate_per_second,args.seed_entries)
    except ValueError as error:
        parser.error(str(error))
    for signum in [signal.SIGINT, signal.SIGTERM]:
        signal.signal(signum, stop_requested)
    os.umask(0o077)
    output = (args.output or REPO / "src/target/klog-validation" / f"vm-{uuid.uuid4().hex[:12]}").resolve()
    return run(args.inventory, output, args.scenario, duration_seconds=args.duration_seconds, rate_per_second=args.rate_per_second, seed_entries=args.seed_entries, preflight_only=args.preflight_only, pause_updates=args.pause_updates)


if __name__ == "__main__":
    raise SystemExit(main())
