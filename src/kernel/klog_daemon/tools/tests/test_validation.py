import importlib.util
import json
import os
import signal
import subprocess
import time
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location("validation", Path(__file__).resolve().parents[1] / "run_validation.py")
validation = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(validation)


class ValidationTests(unittest.TestCase):
    def result(self, code=0, termination=None):
        return {"exit_code": code, "termination": termination}

    def test_zero_ignored_and_missing_harness_results_cannot_pass(self):
        for text in ["test result: ok. 0 passed; 0 failed; 0 ignored;",
                     "test result: ok. 0 passed; 0 failed; 1 ignored;"]:
            self.assertEqual(validation.rust_verdict(self.result(), text)[0], "not_run")
        self.assertEqual(validation.rust_verdict(self.result(), "process exited successfully")[0], "failed")
        self.assertEqual(validation.rust_verdict(self.result(), "test result: ok. 2 passed; 0 failed; 0 ignored;")[0], "failed")
        self.assertEqual(validation.rust_verdict(self.result(), "test result: ok. 1 passed; 0 failed; 0 ignored;")[0], "passed")

    def test_environment_marker_and_timeout_have_distinct_outcomes(self):
        self.assertEqual(validation.rust_verdict(self.result(1), 'Error: "KLOG_TEST_NOT_RUN: no socket"')[0], "not_run")
        self.assertEqual(validation.rust_verdict(self.result(-9, "timeout"), "")[0], "failed")
        self.assertEqual(validation.rust_verdict(self.result(101), "test result: FAILED. 0 passed; 1 failed; 0 ignored;")[0], "failed")

    def test_vm_not_run_preserves_actionable_error_before_truncating_events(self):
        reason = "KLOG_TEST_NOT_RUN: VM 1 binary differs (expected new, actual old); rerun prepare_vm_drills.py"
        text = "test soak ... KLOG_VM_RESULT: " + json.dumps({"events":["x"*4000],"error":reason})
        self.assertEqual(validation.rust_verdict(self.result(101), text), ("not_run", reason))
        malformed = "KLOG_VM_RESULT: " + reason + "x"*4000
        status, detail = validation.rust_verdict(self.result(101), malformed)
        self.assertEqual(status, "not_run")
        self.assertIn("binary differs", detail)
        self.assertLessEqual(len(detail), 1000)

    def test_vm_failure_exposes_error_without_trusting_embedded_status(self):
        summary = "\ntest result: FAILED. 0 passed; 1 failed; 0 ignored;"
        reason = "append retry deadline expired: phase=offline_write, sequence=352631; outcome=unconfirmed"
        report = {"events": ["x" * 4000], "status": "passed", "error": reason}
        text = "test soak ... KLOG_VM_RESULT: " + json.dumps(report) + summary
        self.assertEqual(validation.rust_verdict(self.result(101), text), ("failed", reason))
        for report in [{"status": "passed"}, {"error": None}, {"error": {"wrong": "type"}}, []]:
            text = "KLOG_VM_RESULT: " + json.dumps(report) + summary
            self.assertEqual(validation.rust_verdict(self.result(101), text),
                             ("failed", "test assertion or process failure"))
        text = "KLOG_VM_RESULT: malformed" + summary
        self.assertEqual(validation.rust_verdict(self.result(101), text)[0], "failed")
        text = "KLOG_VM_RESULT: " + json.dumps({"error": reason * 100}) + summary
        self.assertEqual(len(validation.rust_verdict(self.result(101), text)[1]), 1000)

    def test_python_empty_or_skipped_suite_is_not_success(self):
        self.assertEqual(validation.python_verdict(self.result(), "Ran 0 tests in 0.0s\nOK\n")[0], "not_run")
        self.assertEqual(validation.python_verdict(self.result(), "Ran 2 tests in 0.0s\nOK (skipped=1)\n")[0], "not_run")
        self.assertEqual(validation.python_verdict(self.result(), "Ran 2 tests in 0.0s\nOK\n")[0], "passed")

    def test_preflight_reports_unavailable_loopback(self):
        with patch.object(validation.socket, "socket", side_effect=PermissionError("fixture denied")):
            self.assertIn("fixture denied", validation.loopback_error())

    def test_failure_retains_data_logs_and_success_cleans_credentials(self):
        with tempfile.TemporaryDirectory() as tmp:
            case = Path(tmp)
            state = case / "state"
            state.mkdir()
            (state / "node_data").mkdir()
            (state / "node_data" / "WAL").write_bytes(b"committed state")
            (state / "node.pem").write_text("synthetic secret")
            (state / "credentials.json").write_text('{"private":"synthetic secret"}')
            for name in ("cleanup-report.json", "cleanup-history.jsonl", "cleanup-model-trace.json", "membership-report.json", "membership-events.jsonl", "large-state.json", "large-state-progress.json"):
                (state / name).write_text('{"synthetic":"evidence"}')
            (state / "node.toml").write_text('node_id=1')
            (state / "node.daemon.log").write_text("failure evidence")
            for outcome in ["failed", "not_run"]:
                validation.retain_or_clean(state, case, outcome)
                self.assertTrue((state / "node_data" / "WAL").exists())
                self.assertTrue((state / "node.pem").exists())
            validation.retain_or_clean(state, case, "passed")
            self.assertFalse(state.exists())
            self.assertEqual((case / "diagnostics/node.daemon.log").read_text(), "failure evidence")
            self.assertFalse((case / "diagnostics/node.pem").exists())
            self.assertFalse((case / "diagnostics/credentials.json").exists())
            for name in ("cleanup-report.json", "cleanup-history.jsonl", "cleanup-model-trace.json", "membership-report.json", "membership-events.jsonl", "large-state.json", "large-state-progress.json"):
                self.assertEqual((case / "diagnostics" / name).read_text(), '{"synthetic":"evidence"}')

    def test_large_state_dedup_scope_and_history_are_required(self):
        report = {"schema_version":2,"status":"passed","history_verified":True,"resources_verified":True,
                  "base_entries":500000,"verified_logs":519000,"dedup":{"ttl_us":300000000,"safe_window_us":270000000,
                  "coverage":"fresh_only_snapshot_window_unverified",
                  "snapshot":{"status":"outside_safe_window","sequence":490000,"expected_id":490708,
                              "age_us":727508694,"replayed_id":None,"completed_age_us":None},
                  "fresh":{"status":"verified","sequence":519000,"id":520000,
                           "retries":[{"endpoint":0,"id":520000,"age_us":5000},{"endpoint":1,"id":520000,"age_us":9000}]}}}
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "large-state.json"
            self.assertEqual(validation.large_state_verdict(root)[0], "failed")
            (root / "large-state-progress.json").write_text(json.dumps(report))
            self.assertEqual(validation.large_state_verdict(root)[0], "failed")
            path.write_text(json.dumps(report))
            status, reason = validation.large_state_verdict(root)
            self.assertEqual(status, "passed")
            self.assertIn("NOT VERIFIED", reason)
            mutations = [(("history_verified",), False), (("resources_verified",), False), (("status",), "incomplete"),
                         (("dedup", "fresh", "status"), "not_run"), (("dedup", "fresh", "retries"), []),
                         (("dedup", "fresh", "sequence"),490000), (("dedup", "fresh", "id"),490708),
                         (("dedup", "fresh", "retries", 1, "id"),520001),
                         (("dedup", "fresh", "retries", 1, "age_us"),20000000),
                         (("dedup", "fresh", "retries", 1, "age_us"),4999),
                         (("dedup", "fresh", "retries", 1, "endpoint"),0),
                         (("dedup", "snapshot", "age_us"),269999999),
                         (("dedup", "snapshot", "replayed_id"),490708),
                         (("dedup", "snapshot", "status"),"verified"),
                         (("dedup", "coverage"),"snapshot_and_fresh")]
            for keys, value in mutations:
                with self.subTest(keys=keys):
                    changed = json.loads(json.dumps(report))
                    target = changed
                    for key in keys[:-1]:
                        target = target[key]
                    target[keys[-1]] = value
                    path.write_text(json.dumps(changed))
                    self.assertEqual(validation.large_state_verdict(root)[0], "failed")
            report["base_entries"] = 20000
            snapshot = report["dedup"]["snapshot"]
            snapshot["sequence"] = 1
            path.write_text(json.dumps(report))
            self.assertEqual(validation.large_state_verdict(root)[0], "failed")
            report["dedup"]["coverage"] = "snapshot_and_fresh"
            snapshot.update(status="verified",age_us=269000000,replayed_id=490708,completed_age_us=269999999)
            path.write_text(json.dumps(report))
            self.assertEqual(validation.large_state_verdict(root)[0], "passed")
            for key, value in [("age_us",270000000),("completed_age_us",270000000),("completed_age_us",268000000),("replayed_id",490709)]:
                changed = json.loads(json.dumps(report))
                changed["dedup"]["snapshot"][key] = value
                path.write_text(json.dumps(changed))
                self.assertEqual(validation.large_state_verdict(root)[0], "failed")

    def test_large_state_scenarios_require_final_evidence(self):
        scenarios = {s["id"]: s for s in validation.load_catalog(validation.MODULE / "validation.toml")}
        for name in ["vm-large-state-20k", "vm-large-state-100k", "vm-large-state-500k", "vm-soak"]:
            self.assertTrue(scenarios[name]["large_state_report"])
        local = scenarios["cluster-recovered-client-dedup"]
        self.assertTrue(local["loopback"])
        self.assertEqual(validation.scenario_names(scenarios["unit-vm-large-state"], [local["case"]]), [])

    def test_cleanup_report_rejects_missing_cycles_gc_scope_and_final_state(self):
        node = lambda n: {"node":n,"clean_shutdown":True,"scratch_entries":0,"generations":1,"reopened_live_count":64,"dedup_count":100,"dedup_limit":500}
        window = {"total":364,"retired":300,"verified_live":64,"nodes":[{"node":n} for n in range(1,4)]}
        report = {"schema_version":1,"status":"passed","config":{"require_gc":True,"seconds":660,"keep":64},
                  "cycles":3,"elapsed_seconds":665,"gc_removed":50,"windows":[window]*3,"final":window,
                  "overlap_retired":{"recovery":20,"restart":10},"overlap_writes":{"recovery":4,"restart":3},"shutdown":[node(n) for n in range(1,4)],
                  "resource_trends":[{"node":n} for n in range(1,4)]}
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertEqual(validation.cleanup_verdict(root, True)[0], "failed")
            (root / "cleanup-report.json").write_text(json.dumps(report))
            self.assertEqual(validation.cleanup_verdict(root, True)[0], "failed")
            (root / "cleanup-history.jsonl").write_text('{"event":"fixture"}\n')
            self.assertEqual(validation.cleanup_verdict(root, True)[0], "passed")
            self.assertEqual(validation.cleanup_verdict(root, False)[0], "failed")
            for key, value in [("gc_removed",0),("cycles",2),("elapsed_seconds",659),("elapsed_seconds",float("nan")),("shutdown",[node(1)]),
                               ("overlap_retired",{"recovery":0,"restart":10}),("overlap_writes",{"recovery":0,"restart":3}),("final",{**window,"verified_live":63}),
                               ("resource_trends",[]),("windows",[window,window,{**window,"nodes":[{"node":1}]*3}])]:
                with self.subTest(key=key):
                    (root / "cleanup-report.json").write_text(json.dumps({**report,key:value}))
                    self.assertEqual(validation.cleanup_verdict(root, True)[0], "failed")

    def test_privileged_storage_is_explicit_and_matrix_is_not_duplicated_by_default(self):
        scenarios = {item["id"]: item for item in validation.load_catalog(validation.MODULE / "validation.toml")}
        case = scenarios["storage-eio-state"]["case"]
        self.assertTrue(scenarios["storage-eio-state"]["manual"])
        self.assertTrue(scenarios["storage-eio-state"]["run_ignored"])
        self.assertTrue(any(validation.fnmatch.fnmatchcase(case, pattern) for pattern in scenarios["unit-library"]["exclude_cases"]))
        self.assertTrue(scenarios["storage-midflight"]["manual"])
        self.assertEqual(scenarios["storage-midflight"]["target"], "klog")

    def test_cleanup_soak_is_manual_and_outside_default_cluster_suite(self):
        catalog = validation.load_catalog(validation.MODULE / "validation.toml")
        scenario = next(s for s in catalog if s["id"] == "local-cleanup-soak")
        self.assertTrue(scenario["manual"])
        self.assertTrue(scenario["run_ignored"])
        self.assertNotIn(scenario["suite"], ["unit", "cluster", "all"])
        self.assertTrue(scenario["cleanup_report"])

    def test_real_process_failure_evidence_is_preserved(self):
        with tempfile.TemporaryDirectory() as tmp:
            case = Path(tmp)
            state = case / "state"
            state.mkdir()
            code = "from pathlib import Path; import os; Path(os.environ['TMPDIR'], 'state.bin').write_bytes(b'failed-state'); print('test result: FAILED. 0 passed; 1 failed; 0 ignored;'); raise SystemExit(101)"
            execution = validation.execute([sys.executable, "-c", code], case, dict(os.environ, TMPDIR=str(state)), case / "command.log", 5)
            status, _ = validation.rust_verdict(execution, (case / "command.log").read_text())
            self.assertEqual(status, "failed")
            validation.retain_or_clean(state, case, status)
            self.assertEqual((state / "state.bin").read_bytes(), b"failed-state")

    def test_timeout_kills_owned_process_and_keeps_partial_log(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            code = "import time; print('fault injected', flush=True); time.sleep(60)"
            execution = validation.execute([sys.executable, "-c", code], root, os.environ.copy(), root / "command.log", 0.2)
            self.assertEqual(execution["termination"], "timeout")
            self.assertLess(execution["elapsed_seconds"], 5)
            self.assertIn("fault injected", (root / "command.log").read_text())

    def test_graceful_outer_timeout_allows_nested_runner_to_reap_its_session(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            code = """import os,signal,subprocess,sys,time
from pathlib import Path
child=subprocess.Popen([sys.executable,'-c','import time; time.sleep(60)'],start_new_session=True)
Path('child.pid').write_text(str(child.pid))
try:
 time.sleep(60)
finally:
 os.killpg(child.pid,signal.SIGKILL)
 child.wait()
 Path('reaped').write_text('yes')
"""
            try:
                result = validation.execute([sys.executable, "-c", code], root, os.environ.copy(), root / "command.log", 0.5, graceful=True)
                self.assertEqual(result["termination"], "timeout")
                self.assertEqual((root / "reaped").read_text(), "yes")
                with self.assertRaises(ProcessLookupError):
                    os.kill(int((root / "child.pid").read_text()), 0)
            finally:
                if (root / "child.pid").exists():
                    try:
                        os.kill(int((root / "child.pid").read_text()), validation.signal.SIGKILL)
                    except ProcessLookupError:
                        pass

    def test_log_budget_cannot_pass_even_after_exit_zero(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            result = validation.execute([sys.executable, "-c", "print('x' * 10000)"], root, os.environ.copy(), root / "command.log", 5, limit=100)
            self.assertEqual(result["termination"], "log_limit")

    def test_sigterm_reaps_only_the_runner_owned_process_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            child = root / "child.pid"
            code = f"import os,time; from pathlib import Path; Path({str(child)!r}).write_text(str(os.getpid())); time.sleep(30)"
            script = f"import sys,signal; from pathlib import Path; sys.path.insert(0, {str(Path(validation.__file__).parent)!r}); import run_validation as v; signal.signal(signal.SIGTERM, v.interrupt_runner); v.execute([sys.executable, '-c', {code!r}], Path({tmp!r}), dict(v.os.environ), Path({str(root / 'command.log')!r}), 30)"
            runner = subprocess.Popen([sys.executable, "-c", script], stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
            try:
                deadline = time.monotonic() + 5
                while not child.exists() and time.monotonic() < deadline:
                    time.sleep(0.02)
                self.assertTrue(child.exists())
                pid = int(child.read_text())
                runner.send_signal(signal.SIGTERM)
                _, stderr = runner.communicate(timeout=5)
                self.assertNotEqual(runner.returncode, 0)
                self.assertIn(b"KeyboardInterrupt", stderr)
                with self.assertRaises(ProcessLookupError):
                    os.kill(pid, 0)
            finally:
                if runner.poll() is None:
                    runner.send_signal(signal.SIGTERM)
                    runner.communicate(timeout=5)

    def test_catalog_rejects_duplicate_and_unknown_versions(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "catalog.toml"
            path.write_text('schema_version=7\nscenario=[]\n')
            with self.assertRaises(ValueError):
                validation.load_catalog(path)
            entry = '[[scenario]]\nid="same"\nkind="planned"\nsuite="planned"\nassertions="pending"\n'
            path.write_text('schema_version=1\n'+entry+entry)
            with self.assertRaises(ValueError):
                validation.load_catalog(path)

    def test_catalog_case_isolation_and_empty_intersections(self):
        catalog = [{"id": "vm-a", "kind": "rust", "suite": "vm", "target": "cross_vm", "case": "case_a", "run_ignored": True, "assertions": "fixture"},
                   {"id": "vm-b", "kind": "rust", "suite": "vm", "target": "cross_vm", "case": "case_*", "exclude_cases": ["case_a"], "run_ignored": True, "assertions": "fixture"}]
        for scenario, pattern, listing, expected in [
                ("vm-a", None, "case_a: test\ncase_b: test\n", "case_a"),
                ("vm-b", None, "case_a: test\ncase_b: test\n", "case_b"),
                ("vm-a", "case_b", "case_a: test\ncase_b: test\n", None),
                ("vm-b", None, "case_a: test\n", None)]:
            with self.subTest(scenario=scenario, pattern=pattern, listing=listing), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                args = SimpleNamespace(list=False, scenario=[scenario], suite="all", output=root / "result", online=False,
                                       build_timeout=10, timeout=10, case=pattern, keep_passed=False)
                commands = []
                def execute(command, cwd, env, output, *extra):
                    if "--list" in command:
                        output.write_text(listing if "--ignored" not in command else "")
                    elif command[0] == "/fixture/tests":
                        commands.append(command)
                        output.write_text("test result: ok. 1 passed; 0 failed; 0 ignored;\n")
                    return self.result()
                with patch.object(validation, "load_catalog", return_value=catalog), patch.object(validation, "source_identity", return_value={}), patch.object(validation, "load_exclusions", return_value=[]), patch.object(validation, "execution_identity", return_value={}), patch.object(validation, "loopback_error", return_value=None), patch.object(validation, "execute", side_effect=execute), patch.object(validation, "artifacts_from_build", return_value=({"cross_vm": "/fixture/tests"}, {"klog_daemon": "/fixture/daemon", "klog_bench": "/fixture/bench"})):
                    code = validation.run(args)
                report = json.loads((args.output / "result.json").read_text())
                if expected:
                    self.assertEqual(code, 0)
                    self.assertEqual(len(commands), 1)
                    self.assertIn(expected, commands[0])
                    self.assertIn("--exact", commands[0])
                    self.assertIn("--include-ignored", commands[0])
                    self.assertEqual(report["counts"], {"passed": 1, "failed": 0, "not_run": 0})
                else:
                    self.assertEqual(code, 1 if listing == "case_a: test\n" else 2)
                    self.assertEqual(commands, [])
                    self.assertEqual(report["counts"], {"passed": 0, "failed": 0, "not_run": 1})

    def benchmark_report(self):
        return {"schema_version":1, "total_requests":10,"success_requests":10,"failed_requests":0,
                "failed_latency":{"count":0},"latency_scope":"all completed attempts",
                "latency_avg_ms":1,"latency_p50_ms":1,"latency_p95_ms":2,"latency_p99_ms":2,"latency_max_ms":2,
                "append_sample_duplicate_id_count":0,"append_sample_count":10,"append_observed":10,"append_max_observed_id":10,"append_sample_truncated":False,
                "node_rpc_ports":{"1":1001,"2":1002,"3":1003},"node_max_log_ids":{"1":10,"2":10,"3":10},
                "fault":{"enabled":False},"error_code_counts":{}}

    def test_local_maxima_require_all_expected_nodes_and_do_not_claim_full_history(self):
        report = self.benchmark_report()
        status, reason = validation.bench_verdict(report, {"nodes":3})
        self.assertEqual(status, "passed")
        self.assertIn("do not prove full-history", reason)
        del report["node_max_log_ids"]["2"]
        self.assertEqual(validation.bench_verdict(report, {"nodes":3})[0], "failed")

    def test_equal_stale_maxima_and_incomplete_counts_do_not_pass(self):
        report = self.benchmark_report()
        report["node_max_log_ids"] = {"1":0,"2":0,"3":0}
        self.assertEqual(validation.bench_verdict(report, {"nodes":3})[0], "failed")
        report = self.benchmark_report()
        report["error_code_counts"] = {"Internal":1}
        self.assertEqual(validation.bench_verdict(report, {"nodes":3})[0], "failed")

    def test_required_fault_recovery_and_error_codes_are_checked(self):
        report = self.benchmark_report()
        scenario = {"nodes":3,"fault":True,"allowed_errors":["Timeout"]}
        self.assertEqual(validation.bench_verdict(report, scenario)[0], "failed")
        report["fault"] = {"enabled":True,"injected":True,"error":None,"first_success_recovery_ms":200,
                           "old_leader_node_id":1,"new_leader_node_id":2}
        report["node_max_log_ids"].pop("1")
        self.assertEqual(validation.bench_verdict(report, scenario)[0], "passed")
        report["error_code_counts"] = {"Forbidden":1}
        self.assertEqual(validation.bench_verdict(report, scenario)[0], "failed")

    def test_not_run_makes_the_overall_exit_nonzero(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = {"cases":[{"status":"passed"},{"status":"not_run"}],"phases":[]}
            path = Path(tmp) / "result.json"
            self.assertEqual(validation.finish(report, path), 2)
            self.assertEqual(json.loads(path.read_text())["status"], "not_run")

    def test_interruption_preserves_active_and_unstarted_cases(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = {"cases":[{"status":"passed"},{"status":"running"},
                               {"status":"not_run","reason":"case not started"}],"phases":[]}
            path = Path(tmp) / "result.json"
            self.assertEqual(validation.finish(report, path), 1)
            self.assertEqual(report["counts"], {"passed":1,"failed":1,"not_run":1})
            self.assertIn("interrupted", report["cases"][1]["reason"])

    def test_resource_baseline_requires_complete_restore_and_real_samples(self):
        phases = ["seed", "query_page", "query_sparse", "query_source_sparse", "query_level_sparse", "snapshot_build", "snapshot_restore", "verify_restore"]
        report = {"schema_version":1,"kind":"resource_baseline","status":"passed",
                  "config":{"entries":20000,"meta_entries":1000,"iterations":1},
                  "verified_logs":20000,"verified_meta":1000,"restored_next_log_id":20001,
                  "snapshot_bytes":100000,"process_vm_hwm_bytes":100000,
                  "snapshot_budget":{"source_peak_reserved_bytes":1000,"target_peak_reserved_bytes":1000,"source_remaining_bytes":0,"target_remaining_bytes":0,"limits":{"max_temporary_bytes":2000}},
                  "query_limits":{"max_scan_rows":10000,"max_scan_bytes":1000000},
                  "resources":{name:{"samples":1,"sample_errors":0,"rss_peak_bytes":1000} for name in phases}}
        for name in ["query_page", "query_sparse", "query_source_sparse", "query_level_sparse"]:
            report[name] = {"latency":{"count":1},"observations":[{
                "rows":1 if name == "query_page" else 0,
                "error":None if name == "query_page" else "Query budget exceeded",
                "usage":{"scanned_rows":1,"scanned_bytes":128}}]}
        scenario = {"entries":20000}
        self.assertEqual(validation.resource_verdict(report, scenario)[0], "passed")
        report["snapshot_budget"]["source_remaining_bytes"] = 1
        self.assertEqual(validation.resource_verdict(report, scenario)[0], "failed")
        report["snapshot_budget"]["source_remaining_bytes"] = 0
        report["snapshot_budget"]["target_peak_reserved_bytes"] = 3000
        self.assertEqual(validation.resource_verdict(report, scenario)[0], "failed")
        report["snapshot_budget"]["target_peak_reserved_bytes"] = 1000
        report["resources"]["snapshot_restore"]["sample_errors"] = 1
        self.assertEqual(validation.resource_verdict(report, scenario)[0], "failed")
        report["resources"]["snapshot_restore"]["sample_errors"] = 0
        report["verified_meta"] -= 1
        self.assertEqual(validation.resource_verdict(report, scenario)[0], "failed")
        report["verified_meta"] += 1
        del report["query_sparse"]["observations"]
        self.assertEqual(validation.resource_verdict(report, scenario)[0], "failed")


if __name__ == "__main__":
    unittest.main()
