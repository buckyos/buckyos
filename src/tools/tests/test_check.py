import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch


SCRIPT_PATH = Path(__file__).parents[2] / "check.py"
SPEC = importlib.util.spec_from_file_location("buckyos_runtime_check", SCRIPT_PATH)
assert SPEC is not None and SPEC.loader is not None
check = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = check
SPEC.loader.exec_module(check)


class RuntimeProcessTests(unittest.TestCase):
    def test_scheduler_excludes_proxmox_and_unrelated_arguments(self):
        processes = [
            check.ProcessInfo(1, "pvescheduler", "pvescheduler"),
            check.ProcessInfo(2, "bash", "bash -c /opt/buckyos/bin/scheduler/scheduler"),
            check.ProcessInfo(3, "scheduler", "/opt/buckyos/bin/scheduler/scheduler --boot"),
        ]
        self.assertEqual(
            [p.pid for p in check.find_processes(processes, check.PROCESS_ALIASES["scheduler"])],
            [3],
        )

    def test_collect_unix_processes_excludes_zombies(self):
        comm = "\n".join([
            "185050 Zs cyfs_gateway",
            "185084 Ssl system_config",
            "185121 Sl scheduler",
        ])
        args = "\n".join([
            "185050 [cyfs_gateway] <defunct>",
            "185084 /opt/buckyos/bin/system-config/system_config",
            "185121 /opt/buckyos/bin/scheduler/scheduler --boot",
        ])
        with (
            patch.object(check.platform, "system", return_value="Linux"),
            patch.object(check, "run_command", side_effect=[
                subprocess.CompletedProcess([], 0, comm),
                subprocess.CompletedProcess([], 0, args),
            ]) as run,
        ):
            processes = check.collect_processes()
        self.assertEqual(run.call_args_list[0].args[0], ["ps", "-axo", "pid=,stat=,comm="])
        self.assertEqual(run.call_args_list[1].args[0], ["ps", "-axo", "pid=,args="])
        self.assertEqual([p.pid for p in processes], [185084, 185121])
        self.assertEqual(processes[0].command, "system_config")
        self.assertEqual(processes[1].args, "/opt/buckyos/bin/scheduler/scheduler --boot")

    def test_macos_runtime_path_with_spaces_is_one_command(self):
        runtime = "/opt/buckyos/bin/node-daemon/BuckyOS Runtime.app/Contents/MacOS/node_daemon"
        with (
            patch.object(check.platform, "system", return_value="Darwin"),
            patch.object(check, "run_command", side_effect=[
                subprocess.CompletedProcess([], 0, f"501 Ss {runtime}"),
                subprocess.CompletedProcess([], 0, f"501 {runtime} --enable_active --desktop_daemon"),
            ]),
        ):
            processes = check.collect_processes()
        self.assertEqual(processes[0].command, runtime)
        self.assertEqual(
            [p.pid for p in check.find_processes(processes, check.PROCESS_ALIASES["node_daemon"])],
            [501],
        )

    def test_aliases_match_executable_names(self):
        for executable in ["cyfs_gateway", "cyfs-gateway", "cyfs_gateway.exe"]:
            with self.subTest(executable=executable):
                proc = check.ProcessInfo(1, executable, executable)
                self.assertTrue(check.process_matches(proc, check.PROCESS_ALIASES["cyfs_gateway"]))

    def test_argv_executable_matches_when_process_name_is_truncated(self):
        proc = check.ProcessInfo(1, "long-service-na", "/opt/buckyos/bin/long-service-name --serve")
        self.assertTrue(check.process_matches(proc, ["long-service-name"]))


class WorkflowServiceTests(unittest.TestCase):
    def test_workflow_service_is_listed_for_processes_ports_and_logs(self):
        self.assertEqual(check.PROCESS_ALIASES["workflow"], ("workflow",))
        self.assertEqual(check.ACTIVE_PORTS["workflow"], 4070)
        self.assertEqual(check.LOG_DIR_CANDIDATES["workflow"], ("workflow",))
        processes = [
            check.ProcessInfo(1, "workflow", "/opt/buckyos/bin/workflow/workflow"),
            check.ProcessInfo(2, "node_daemon", "/opt/buckyos/bin/node-daemon/node_daemon"),
        ]
        self.assertEqual(
            [p.pid for p in check.find_processes(processes, check.PROCESS_ALIASES["workflow"])],
            [1],
        )


class LogChurnTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.log_root = Path(self._tmp.name)

    def tearDown(self):
        self._tmp.cleanup()

    def write_logs(self, service_dir: str, names: list[str], age_secs: float = 0) -> Path:
        log_dir = self.log_root / service_dir
        log_dir.mkdir(exist_ok=True)
        mtime = time.time() - age_secs
        for name in names:
            path = log_dir / name
            path.write_text("log\n")
            os.utime(path, (mtime, mtime))
        return log_dir

    def churn_titles(self) -> list[str]:
        return [d.title for d in check.analyze_logs(self.log_root) if "restarting" in d.title]

    def test_pid_comes_after_service_name(self):
        cases = {
            "scheduler.123.log": "123",
            "scheduler.123.r20261209_075744_406625.log": "123",
            "scheduler.123.r20261210_032428_559563.log": "123",
            "scheduler.123.r20261210_225021_450469.log": "123",
            "scheduler.123.r20261210_225021_450469.restart-0001.log": "123",
            "node_daemon.254979.log": "254979",
            "node_daemon.254979.r20261213_054235_567033.log": "254979",
            "system_config_service.42.log": "42",
            "my.app.77.log": "77",
            "scheduler_123.log": "123",
            "node-daemon-456.log": "456",
        }
        for name, pid in cases.items():
            with self.subTest(name=name):
                self.assertEqual(check.extract_pid_from_log_name(Path(name)), pid)

    def test_unknown_names_have_no_pid(self):
        for name in [
            "scheduler.log",
            "current.log",
            "scheduler.r20261209_075744_406625.log",
            "scheduler.123.r20261209.log",
            "scheduler.123.log.2026-12-10",
            "scheduler_panic_9f86d081884c7d659a2feaa0c55ad015.log",
            "scheduler_panic_12345678901234567890123456789012.log",
        ]:
            with self.subTest(name=name):
                self.assertIsNone(check.extract_pid_from_log_name(Path(name)))

    def test_rotations_of_one_process_are_not_restarts(self):
        self.write_logs("scheduler", [
            "scheduler.123.log",
            "scheduler.123.r20261209_075744_406625.log",
            "scheduler.123.r20261210_032428_559563.log",
            "scheduler.123.r20261210_225021_450469.log",
            "scheduler.123.r20261210_225021_450469.restart-0001.log",
        ])
        self.assertEqual(self.churn_titles(), [])

    def test_three_recent_processes_are_reported(self):
        self.write_logs("scheduler", ["scheduler.121.log", "scheduler.122.log", "scheduler.123.log"])
        self.write_logs("node_daemon", [
            "node_daemon.7.log",
            "node_daemon.8.r20261213_054235_567033.log",
            "node_daemon.9.log",
        ])
        self.assertEqual(self.churn_titles(), [
            "scheduler may be restarting repeatedly",
            "node_daemon may be restarting repeatedly",
        ])

    def test_legacy_names_are_still_counted(self):
        self.write_logs("node-daemon", ["node_daemon_1.log", "node_daemon_2.log", "node-daemon-3.log"])
        self.assertEqual(self.churn_titles(), ["node_daemon may be restarting repeatedly"])

    def test_processes_that_stopped_long_ago_are_not_restarts(self):
        self.write_logs("scheduler", ["scheduler.121.log", "scheduler.122.log"], age_secs=3 * 24 * 3600)
        self.write_logs("scheduler", [
            "scheduler.123.log",
            "scheduler.123.r20261213_054235_567033.log",
        ])
        self.assertEqual(self.churn_titles(), [])

    def test_two_recent_processes_are_not_reported(self):
        self.write_logs("scheduler", ["scheduler.122.log", "scheduler.123.log"])
        self.assertEqual(self.churn_titles(), [])


class PortOwnerTests(unittest.TestCase):
    SS_HIDDEN = "LISTEN 0      128          0.0.0.0:3300       0.0.0.0:*"

    def port_item(self, listing, tools=("ss",), port=3300, service="verify_hub"):
        """Check an open port on Linux where `listing` is what the lookup tool prints."""
        with (
            patch.object(check.platform, "system", return_value="Linux"),
            patch.object(check.shutil, "which", side_effect=lambda name: name if name in tools else None),
            patch.object(check, "run_command", return_value=subprocess.CompletedProcess([], 0, listing)),
        ):
            return check.check_open_port(f"Port {port}", port, service, check.PROCESS_ALIASES[service], [])

    def test_unknown_process_is_not_a_warning(self):
        cases = {
            "no lookup tool": ("", ()),
            "nothing found": ("State Recv-Q Send-Q Local Address:Port Peer Address:PortProcess", ("ss",)),
            "process hidden from this user": (self.SS_HIDDEN, ("ss",)),
        }
        for name, (listing, tools) in cases.items():
            with self.subTest(name):
                item = self.port_item(listing, tools)
                self.assertEqual(item.status, "ok")
                self.assertIn("listening process not visible", item.summary)

    def test_expected_process_is_ok(self):
        item = self.port_item(f'{self.SS_HIDDEN} users:(("verify_hub",pid=12,fd=9))')
        self.assertEqual((item.status, item.summary), ("ok", "verify_hub is reachable"))
        self.assertIn("pid=12", item.details[0])

    def test_another_process_is_a_warning(self):
        item = self.port_item(f'{self.SS_HIDDEN} users:(("nginx",pid=12,fd=9))')
        self.assertEqual(item.status, "warn")
        self.assertIn("another program", item.summary)
        self.assertIn("nginx", item.details[0])

    def test_lsof_names_the_process(self):
        header = "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\n"
        for command, status in {"verify_hu": "ok", "nginx": "warn"}.items():
            with self.subTest(command):
                item = self.port_item(f"{header}{command} 12 root 9u IPv4 1 0t0 TCP *:3300 (LISTEN)", ("lsof", "ss"))
                self.assertEqual(item.status, status)

    def test_windows_process_without_a_name_is_unknown(self):
        def run(args):
            if args[0] == "netstat":
                return subprocess.CompletedProcess(args, 0, "  TCP    0.0.0.0:3300    0.0.0.0:0    LISTENING    12\n")
            row = '"LocalAddress","LocalPort","OwningProcess","ProcessName"\n"0.0.0.0","3300","12",""\n'
            return subprocess.CompletedProcess(args, 0, row)

        with (
            patch.object(check.platform, "system", return_value="Windows"),
            patch.object(check.shutil, "which", return_value="powershell"),
            patch.object(check, "run_command", side_effect=run),
        ):
            other = [check.ProcessInfo(1, "nginx.exe", "nginx.exe")]
            self.assertIsNone(check.get_port_listener(3300, other))
            hub = [check.ProcessInfo(12, "verify_hub.exe", "verify_hub.exe")]
            self.assertEqual(check.get_port_listener(3300, hub), "verify-hub pid=12")


class ReportTests(unittest.TestCase):
    """The whole report on a Linux host where this user cannot see the services' sockets."""

    def report(self, activated: bool, open_ports) -> tuple[int, str]:
        names = ["node_daemon", "cyfs_gateway", "system_config", "scheduler", "verify_hub", "control_panel", "workflow"]
        processes = [check.ProcessInfo(pid, name, name) for pid, name in enumerate(names, 1)]
        listing = "\n".join(f"LISTEN 0 128 0.0.0.0:{port} 0.0.0.0:*" for port in open_ports)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "etc").mkdir()
            if activated:
                (root / "etc" / "node_identity.json").write_text("{}")
            with (
                patch.object(check, "resolve_buckyos_root", return_value=root),
                patch.object(check, "collect_processes", return_value=processes),
                patch.object(check, "probe_tcp", side_effect=lambda host, port: port in open_ports),
                patch.object(check, "probe_http", return_value=(True, "HTTP 200")),
                patch.object(check.platform, "system", return_value="Linux"),
                patch.object(check.shutil, "which", side_effect=lambda name: name if name == "ss" else None),
                patch.object(check, "run_command", return_value=subprocess.CompletedProcess([], 0, listing)),
                patch.object(check.sys, "stdout", new_callable=check.io.StringIO) as output,
            ):
                code = check.main()
            return code, output.getvalue()

    def test_healthy_system_has_no_warnings(self):
        code, output = self.report(True, set(check.ACTIVE_PORTS.values()))
        self.assertEqual(code, 0)
        self.assertIn("Overall Status: Running\n", output)
        self.assertNotIn("[WARN]", output)

    def test_unreachable_port_still_fails(self):
        code, output = self.report(True, set(check.ACTIVE_PORTS.values()) - {3300})
        self.assertEqual(code, 1)
        self.assertIn("[FAIL] Port 3300: verify_hub is not reachable", output)

    def test_activation_port_follows_the_same_rule(self):
        code, output = self.report(False, {3182})
        self.assertEqual(code, 0)
        self.assertIn("Overall Status: Activation Ready\n", output)
        self.assertIn("[OK] 3182 Activation Port", output)
        self.assertIn("HTTP Probe: HTTP 200", output)


class LogProblemTests(unittest.TestCase):
    INFO = "12-25 04:31:43.528 INFO  [main.rs:1] ok"
    REJECTED = "12-25 04:31:43.528 WARN  [lib.rs:328] Failed to handle rpc call: <test>"

    def diagnose(self, service_dir: str, lines: list[str]):
        with tempfile.TemporaryDirectory() as tmp:
            log_dir = Path(tmp) / service_dir
            log_dir.mkdir()
            (log_dir / f"{service_dir}.12.log").write_text("\n".join(lines) + "\n", encoding="utf-8")
            return check.analyze_logs(Path(tmp))

    def test_warnings_are_not_counted_as_errors(self):
        self.assertEqual(self.diagnose("verify_hub", [self.REJECTED] * 24 + [self.INFO] * 176), [])

    def test_errors_count_without_any_keyword(self):
        error = "12-25 04:31:43.528 ERROR [main.rs:7] database is locked"
        diagnostics = self.diagnose("verify_hub", [self.REJECTED] * 24 + [error] * 20 + [self.INFO] * 100)
        self.assertEqual([d.title for d in diagnostics], ["verify_hub keeps logging errors"])
        self.assertIn("20 of the latest 200 log lines are ERROR", diagnostics[0].detail)
        self.assertIn("database is locked", diagnostics[0].detail)
        self.assertEqual(self.diagnose("verify_hub", [error] * 19 + [self.INFO] * 100), [])

    def test_info_lines_that_quote_failures_are_ignored(self):
        prompt = (
            '12-25 04:31:43.528 INFO  [mod.rs:1063] aicc.llm.input {"text":"the call failed: provider_error, '
            'permission denied, service login to system failed"}'
        )
        for service_dir in ["aicc", "msg_center", "control-panel"]:
            with self.subTest(service_dir):
                self.assertEqual(self.diagnose(service_dir, [prompt] * 200), [])

    def test_known_failures_are_reported(self):
        cases = [
            ("aicc", 'WARN  [mod.rs:3045] aicc.llm.error {"error":{"code":"provider_error"}}', "AICC/provider may be unhealthy"),
            ("aicc", "WARN  [balance_notice.rs:162] aicc.provider_balance_exhausted provider=a", "AICC/provider may be unhealthy"),
            ("msg_center", "WARN  [tg_tunnel.rs:89] telegram task join failed (a): b", "Message Center / Telegram may be unhealthy"),
            ("msg_center", "ERROR [main.rs:1348] msg-center service login to system failed! err:x", "msg_center cannot finish system login"),
            ("control-panel", "ERROR [main.rs:1650] exchange control-panel login assertion failed: x", "control_panel cannot finish system login"),
            ("system_config_service", "WARN  [lib.rs:328] Failed to handle rpc call: No permission", "system_config has permission-related errors"),
        ]
        for service_dir, line, title in cases:
            with self.subTest(line):
                diagnostics = self.diagnose(service_dir, [f"12-25 04:31:43.528 {line}", self.INFO])
                self.assertEqual([d.title for d in diagnostics], [title])

    def test_long_lines_are_shortened(self):
        line = '12-25 04:31:43.528 WARN  [mod.rs:3045] aicc.llm.error {"error":{"code":"provider_error"}} ' + "x" * 5000
        self.assertLess(len(self.diagnose("aicc", [line])[0].detail), 700)


class WaitTests(unittest.TestCase):
    def run_check(self, argv, codes):
        results = iter(codes)

        def fake_main():
            code = next(results)
            print(f"report {code}")
            return code

        with (
            patch.object(check, "main", side_effect=fake_main) as main,
            patch.object(check.time, "sleep") as sleep,
            patch.object(check.time, "monotonic", side_effect=iter(range(0, 1000, 2))),
            patch.object(check.sys, "stdout", new_callable=check.io.StringIO) as output,
        ):
            code = check.run(argv)
        return code, main.call_count, sleep.call_count, output.getvalue()

    def test_without_wait_a_failing_check_is_reported_once(self):
        code, calls, sleeps, output = self.run_check([], [1])
        self.assertEqual((code, calls, sleeps), (1, 1, 0))
        self.assertEqual(output, "report 1\n")

    def test_wait_checks_again_until_nothing_fails_and_prints_the_last_report(self):
        code, calls, sleeps, output = self.run_check(["--wait", "60"], [1, 1, 0])
        self.assertEqual((code, calls, sleeps), (0, 3, 2))
        self.assertEqual(output.count("report"), 1)
        self.assertTrue(output.endswith("report 0\n"))
        self.assertIn("checking again for up to 60s", output)

    def test_wait_gives_up_after_the_given_time(self):
        code, calls, _, output = self.run_check(["--wait", "5"], [1] * 10)
        self.assertEqual(code, 1)
        self.assertLess(calls, 10)
        self.assertTrue(output.endswith("report 1\n"))
