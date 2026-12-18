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
