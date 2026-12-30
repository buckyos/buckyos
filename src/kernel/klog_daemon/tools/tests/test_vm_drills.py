import copy
import contextlib
import io
import json
from pathlib import Path
import sys
import subprocess
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
try:
    import prepare_vm_drills as prepare
    import run_vm_drills as runner
finally:
    sys.path.pop(0)


class VmDrillTests(unittest.TestCase):
    def inventory(self):
        return {"ssh_config": "/unused/config", "nodes": [{"node_id": n, "vmid": 103+n, "host": f"192.0.2.{n}", "data_uuid": f"00000000-0000-0000-0000-{n:012d}"} for n in [1, 2, 3]]}

    def evidence(self, node):
        return {"marker": {"vmid": node["vmid"], "data_uuid": node["data_uuid"]}, "volume": {"target": "/var/lib/klog-lab", "uuid": node["data_uuid"], "fstype": "ext4"}, "hostname": f"klog-lab-{node['node_id']}", "uid": 1000, "ntp": "yes", "active_run": False, "package_updates": ["inactive", "inactive"], "clock_offset_seconds": 0.1, "clock_uncertainty_seconds": 0.05}

    def test_wrong_guest_volume_privilege_clock_or_owner_cannot_pass_preflight(self):
        node = self.inventory()["nodes"][0]
        healthy = self.evidence(node)
        prepare.validate_guest(node, healthy)
        cases = [("hostname", "production"), ("uid", 0), ("ntp", "no"), ("active_run", True), ("package_updates", ["inactive", "activating"]), ("package_updates", ["active", "inactive"]), ("package_updates", ["inactive", "failed"]), ("clock_offset_seconds", 6), ("clock_uncertainty_seconds", 5), ("volume", {"target": "/", "uuid": node["data_uuid"], "fstype": "ext4"}), ("marker", {"vmid": 100, "data_uuid": node["data_uuid"]})]
        for field, value in cases:
            with self.subTest(field=field), self.assertRaises(ValueError):
                prepare.validate_guest(node, dict(healthy, **{field: value}))

    def test_inventory_refuses_duplicate_guests_and_unsafe_addresses(self):
        healthy = self.inventory()
        prepare.validate_inventory(healthy)
        for field in ["node_id", "vmid", "host"]:
            broken = copy.deepcopy(healthy)
            broken["nodes"][1][field] = broken["nodes"][0][field]
            with self.subTest(field=field), self.assertRaises(ValueError):
                prepare.validate_inventory(broken)
        for field, value in [("host", "example; reboot"), ("data_uuid", "bad'uuid")]:
            broken = copy.deepcopy(healthy)
            broken["nodes"][0][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                prepare.validate_inventory(broken)

    def test_preflight_failure_does_not_start_or_clean_any_remote_run(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "inventory.json"
            path.write_text(json.dumps(self.inventory()))
            with patch.object(runner, "inspect", side_effect=RuntimeError("wrong guest")), patch.object(runner, "tracked_execute") as execution, patch.object(runner, "execute") as remote:
                self.assertEqual(runner.run(path, root / "output"), 2)
                execution.assert_not_called()
                remote.assert_not_called()
            self.assertEqual(json.loads((root / "output/result.json").read_text())["status"], "not_run")

    def test_interruption_attempts_owned_cleanup_on_every_guest(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "inventory.json"
            path.write_text(json.dumps(self.inventory()))
            with patch.object(runner, "inspect", side_effect=lambda _, n: self.evidence(n)), patch.object(runner, "tracked_execute", side_effect=KeyboardInterrupt()), patch.object(runner, "execute", side_effect=[RuntimeError("first guest offline"), '{"status":"released"}', '{"status":"released"}']) as remote:
                self.assertEqual(runner.run(path, root / "output"), 1)
                self.assertEqual(remote.call_count, 3)
            report = json.loads((root / "output/result.json").read_text())
            self.assertEqual(report["status"], "failed")
            self.assertEqual(len(report["cleanup"]), 3)
            self.assertIn("offline", report["cleanup"][0]["error"])

    def test_passed_result_keeps_unverified_dedup_scope_visible(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "inventory.json"
            path.write_text(json.dumps(self.inventory()))
            output = root / "output"
            reason = "full history/resources and fresh idempotency verified; snapshot dedup NOT VERIFIED: anchor outside safe TTL window"
            def execute(*args, **kwargs):
                nested = output / "validation"
                nested.mkdir()
                (nested / "result.json").write_text(json.dumps({"status":"passed","counts":{"passed":1,"failed":0,"not_run":0},
                    "phases":[],"cases":[{"name":"large_state","status":"passed","reason":reason}]}))
                return {"exit_code":0,"termination":None}
            console = io.StringIO()
            with patch.object(runner, "inspect", side_effect=lambda _, n: self.evidence(n)), patch.object(runner, "tracked_execute", side_effect=execute), patch.object(runner, "execute", return_value='{"status":"already_released"}'), contextlib.redirect_stdout(console):
                self.assertEqual(runner.run(path, output), 0)
            report = json.loads((output / "result.json").read_text())
            self.assertEqual(report["validation_checks"][0]["reason"], reason)
            self.assertIn(reason, console.getvalue())

    def test_nested_not_run_reason_reaches_outer_report_and_console(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "inventory.json"
            path.write_text(json.dumps(self.inventory()))
            output = root / "output"
            reason = "KLOG_TEST_NOT_RUN: VM 1 binary differs; rerun prepare_vm_drills.py"
            def execute(*args, **kwargs):
                nested = output / "validation"
                nested.mkdir()
                (nested / "result.json").write_text(json.dumps({"status":"not_run", "counts":{"passed":0,"failed":0,"not_run":1},
                    "phases":[{"name":"build","status":"passed"}],"cases":[{"name":"soak","status":"not_run","reason":reason}]}))
                return {"exit_code":2,"termination":None}
            console = io.StringIO()
            with patch.object(runner, "inspect", side_effect=lambda _, n: self.evidence(n)), patch.object(runner, "tracked_execute", side_effect=execute), patch.object(runner, "execute", return_value='{"status":"already_released"}'), contextlib.redirect_stdout(console):
                self.assertEqual(runner.run(path, output), 2)
            report = json.loads((output / "result.json").read_text())
            self.assertEqual(report["validation_issues"], [{"name":"soak","status":"not_run","reason":reason}])
            self.assertEqual(report["status"], "not_run")
            self.assertIn(reason, console.getvalue())

    def test_long_task_bounds_reject_overflow_and_wrong_scenario_options(self):
        self.assertEqual(runner.execution_plan('vm-soak',40418,21,20000)['environment']['KLOG_VM_SOAK_RATE'],'21')
        plan=runner.execution_plan('vm-soak',86400,4,500000)
        self.assertEqual(plan['case_timeout_seconds'],95400)
        self.assertGreater(plan['outer_timeout_seconds'],plan['case_timeout_seconds'])
        self.assertEqual(runner.execution_plan('vm-large-state-500k')['resource_entries'],500000)
        for args in [('vm-soak',40419,21,20000),('vm-soak',59,1,20000),('vm-soak',86401,1,20000),('vm-soak',3600,51,20000),('vm-soak',86400,10,500000),('vm-soak',3600,1,0),('cross-vm-recovery',3600,None,None)]:
            with self.subTest(args=args),self.assertRaises(ValueError):runner.execution_plan(*args)

    def test_resource_preflight_only_cannot_run_cleanup_or_pause_timers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);inventory=self.inventory();path=root/'inventory.json';path.write_text(json.dumps(inventory))
            def evidence(_,node):return dict(self.evidence(node),memory={'MemAvailable':2*1024**3},disk_free_bytes=20*1024**3)
            with patch.object(runner,'inspect',side_effect=evidence),patch.object(runner,'tracked_execute') as execution,patch.object(runner,'execute') as remote,patch.object(runner,'timer_command') as timers:
                self.assertEqual(runner.run(path,root/'out','vm-soak',duration_seconds=60,rate_per_second=1,seed_entries=20000,preflight_only=True,pause_updates=True),0)
                execution.assert_not_called();remote.assert_not_called();timers.assert_not_called()
            result=json.loads((root/'out/result.json').read_text())
            self.assertEqual(result['status'],'preflight_passed');self.assertFalse(result['validation_executed'])
            self.assertIn('not_checked', result['binary_verification'])

    def test_failed_long_task_restores_original_timer_states(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);path=root/'inventory.json';path.write_text(json.dumps(self.inventory()))
            active={'apt-daily.timer':'active','apt-daily-upgrade.timer':'inactive'}
            def timer(_config,_node,action,states=None):
                return dict(active) if action in ['inspect','restore'] else {k:'inactive' for k in active}
            def evidence(_,node):return dict(self.evidence(node),memory={'MemAvailable':2*1024**3},disk_free_bytes=20*1024**3)
            with patch.object(runner,'inspect',side_effect=evidence),patch.object(runner,'tracked_execute',side_effect=KeyboardInterrupt()),patch.object(runner,'execute',return_value='{"status":"released"}'),patch.object(runner,'timer_command',side_effect=timer) as timers:
                self.assertEqual(runner.run(path,root/'out','vm-large-state-500k',pause_updates=True),1)
                self.assertEqual([c.args[2] for c in timers.call_args_list].count('restore'),3)
                self.assertTrue(all(c.args[3]==active for c in timers.call_args_list if c.args[2]=='restore'))
            result=json.loads((root/'out/result.json').read_text());self.assertTrue(all(e['restored']==active for e in result['update_timers']))

    def test_handoff_collects_resource_summaries_without_private_configuration(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            state = root / 'validation/cases/soak/case/state/run'
            state.mkdir(parents=True)
            for name in ['large-state-progress.json', 'soak.json', 'node-1-resources.json', 'node-2-resources.json', 'node-3-resources.json']:
                (state / name).write_text('{"status":"complete"}')
            (state / 'node-1.toml').write_text('private fixture configuration')
            (state / 'key.pem').write_text('private fixture key')
            collected = runner.collect_measurements(root)
            self.assertEqual(len(collected), 5)
            report = (root / 'measurements.json').read_text()
            self.assertNotIn('private', report)
            self.assertIn('node-3-resources.json', json.loads(report))
            other = state.with_name('other')
            other.mkdir()
            (other / 'soak.json').write_text('{}')
            with self.assertRaises(ValueError):
                runner.collect_measurements(root)

    def assert_cleanup_failure_preserves_owner(self, worker, state_file, action):
        node = self.inventory()["nodes"][0]
        remote = "/var/lib/klog-lab/runs/run-" + "a" * 32
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            marker = root / "marker.json"
            marker.write_text(json.dumps({"vmid": node["vmid"], "data_uuid": node["data_uuid"]}))
            owner = root / "active-run/owner"
            owner.parent.mkdir()
            owner.write_text(remote)
            run = root / "run"
            run.mkdir()
            (run / worker).write_text("")
            (run / state_file).write_text("{}")
            paths = {"/etc/klog-lab.json": marker, "/var/lib/klog-lab/active-run/owner": owner, remote: run}
            with patch("pathlib.Path", side_effect=lambda value: paths[value]), patch.object(sys, "argv", ["cleanup", json.dumps(node), remote]), patch.object(subprocess, "run", side_effect=subprocess.CalledProcessError(1, "fault cleanup")) as execute:
                with self.assertRaises(subprocess.CalledProcessError):
                    exec(runner.CLEANUP, {})
                self.assertEqual(execute.call_count, 1)
                self.assertIn(action, execute.call_args.args[0])
            self.assertTrue(owner.exists())
            self.assertTrue((run / state_file).exists())

    def test_stalled_resource_monitor_prevents_owner_release(self):
        node = self.inventory()["nodes"][0]
        remote = "/var/lib/klog-lab/runs/run-" + "a" * 32
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            marker = root / "marker.json"
            marker.write_text(json.dumps({"vmid": node["vmid"], "data_uuid": node["data_uuid"]}))
            owner = root / "active-run/owner"
            owner.parent.mkdir()
            owner.write_text(remote)
            run = root / "run"
            run.mkdir()
            (run / "resources.json").write_text(json.dumps({"status": "running"}))
            paths = {"/etc/klog-lab.json": marker, "/var/lib/klog-lab/active-run/owner": owner, remote: run}
            with patch("pathlib.Path", side_effect=lambda value: paths[value]), patch.object(sys, "argv", ["cleanup", json.dumps(node), remote]), patch("time.monotonic", side_effect=[0, 6]), patch.object(subprocess, "run") as execute:
                with self.assertRaisesRegex(RuntimeError, "resource monitor did not stop"):
                    exec(runner.CLEANUP, {})
                execute.assert_not_called()
            self.assertTrue(owner.exists())
            self.assertEqual((run / "resource-phase").read_text(), "stop")

    def test_network_cleanup_failure_preserves_run_ownership(self):
        self.assert_cleanup_failure_preserves_owner("vm_network_fault.py", "netem-state.json", "clear")

    def test_storage_cleanup_failure_preserves_run_ownership(self):
        self.assert_cleanup_failure_preserves_owner("vm_storage_fault.py", "storage-state.json", "cleanup")


if __name__ == "__main__":
    unittest.main()
