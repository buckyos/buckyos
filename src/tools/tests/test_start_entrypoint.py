import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


SCRIPT_PATH = Path(__file__).parents[2] / "start.py"
sys.path.insert(0, str(SCRIPT_PATH.parent))

import stop


def _load_start_script():
    spec = importlib.util.spec_from_file_location("buckyos_start_script", SCRIPT_PATH)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class BuckyosStartInstallTreeTests(unittest.TestCase):
    def test_non_linux_start_does_not_import_pwd(self) -> None:
        module = _load_start_script()
        with (
            patch.object(stop, "needs_root", return_value=False),
            patch.dict(sys.modules, {"pwd": None}),
            patch.object(subprocess, "run") as run,
        ):
            module.take_back_install_tree(Path("."), install_all=True)
        run.assert_not_called()


@unittest.skipIf(os.name == "nt", "Linux node_daemon identity")
class BuckyosStartLinuxRootTests(unittest.TestCase):
    def _run_as_linux_developer(self, args, root, sudo_returncode=0):
        module = _load_start_script()
        calls = []

        def run(command, **kwargs):
            calls.append(command)
            return subprocess.CompletedProcess(command, sudo_returncode)

        def run_update(command, update_args):
            calls.append([command, *update_args])
            return 0

        def run_make_config(group, target, edition):
            calls.append(["make_config", group])

        with (
            patch.object(stop, "system", "Linux"),
            patch.object(stop, "_buckyos_root", return_value=root),
            patch.object(Path, "home", return_value=root),
            patch.object(os, "geteuid", return_value=1000),
            patch.object(module, "resolve_buckyos_root", return_value=root),
            patch.object(module, "_prepare_ext_tools"),
            patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
            patch.object(module, "_run_command", side_effect=run_update),
            patch.object(module, "_run_make_config", side_effect=run_make_config),
            patch.object(subprocess, "run", side_effect=run),
            contextlib.redirect_stdout(io.StringIO()) as stdout,
        ):
            result = module.main(args)
        return result, calls, stdout.getvalue()

    def test_update_runs_as_the_developer_between_root_stop_and_root_start(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in ("bin", "libexec", "etc", "data/cache", "local"):
                (root / name).mkdir(parents=True)
            result, calls, _ = self._run_as_linux_developer([], root)

            self.assertEqual(result, 0)
            self.assertEqual(calls[0], ["sudo", "true"])
            self.assertEqual(calls[1][:2], ["sudo", "env"])
            self.assertEqual(calls[1][-1], str(Path(stop.__file__).resolve()))
            self.assertEqual(calls[2][:3], ["sudo", "chown", "-R"])
            self.assertEqual(calls[2][4:], [str(root / name) for name in ("bin", "libexec", "etc", "data/cache")])
            self.assertEqual(calls[3], ["buckyos-update", "--app=buckyos"])
            self.assertEqual(calls[4][:2], ["sudo", "env"])
            self.assertEqual(calls[4][-1], "import start; start.start_system()")
            self.assertEqual(len(calls), 5)

    def test_fresh_install_does_not_chown_migration_state_or_backups(self) -> None:
        for args, group in (
            (["--all"], "dev"),
            (["--reinstall", "release"], "release"),
        ):
            with self.subTest(args=args), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                installed = ("bin", "libexec", "licenses", "etc", "local", "security", "logs", "data", "storage")
                for name in (*installed, ".node-updater", "migrate-backups", "tools"):
                    (root / name).mkdir()
                result, calls, _ = self._run_as_linux_developer(args, root)

                self.assertEqual(result, 0)
                self.assertEqual(calls[2][:3], ["sudo", "chown", "-R"])
                self.assertCountEqual(calls[2][4:], [str(root / name) for name in installed])
                self.assertEqual(calls[3], ["buckyos-update", "--app=buckyos", "--all"])
                self.assertEqual(calls[4], ["make_config", group])
                self.assertEqual(calls[5][-1], "import start; start.start_system()")

    def test_wipe_runs_as_root_after_stop_and_skips_migration(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "etc").mkdir()
            (root / "etc/node_identity.json").touch()
            result, calls, _ = self._run_as_linux_developer(["--all", "--wipe-data"], root)

            self.assertEqual(result, 0)
            self.assertEqual(calls[1][-1], str(Path(stop.__file__).resolve()))
            self.assertEqual(calls[2][:2], ["sudo", "env"])
            self.assertIn("wipe_zone_data", calls[2][-2])
            self.assertEqual(calls[2][-1], str(root.resolve()))
            self.assertEqual(calls[3][4:], [str(root / "etc")])
            self.assertEqual(calls[4], ["buckyos-update", "--app=buckyos", "--all"])
            self.assertEqual(calls[5], ["make_config", "dev"])
            self.assertEqual(calls[6][-1], "import start; start.start_system(migrate=False)")

    def test_fresh_install_takes_back_the_root_nonrecursively(self) -> None:
        import pwd

        module = _load_start_script()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / ".node-updater").mkdir()
            with (
                patch.object(stop, "needs_root", return_value=True),
                patch.object(pwd, "getpwuid") as user,
                patch.object(subprocess, "run") as run,
            ):
                user.return_value.pw_uid = os.getuid() + 1
                user.return_value.pw_gid = os.getgid()
                module.take_back_install_tree(root, install_all=True)
            owner = f"{os.getuid() + 1}:{os.getgid()}"
            run.assert_called_once_with(["sudo", "chown", "-h", owner, str(root)], check=True)

    def test_skip_update_only_restarts_as_root(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            result, calls, _ = self._run_as_linux_developer(["--skip-update"], Path(temporary))

            self.assertEqual(result, 0)
            self.assertEqual([call[1] for call in calls], ["true", "env", "env"])

    def test_refused_sudo_stops_before_any_side_effects(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            result, calls, stdout = self._run_as_linux_developer(["--all"], Path(temporary), sudo_returncode=1)

            self.assertEqual(result, 2)
            self.assertEqual(calls, [["sudo", "true"]])
            self.assertIn("needs sudo", stdout)


class BuckyosStartEntrypointTests(unittest.TestCase):
    def setUp(self) -> None:
        euid = patch.object(os, "geteuid", return_value=0, create=True)
        euid.start()
        self.addCleanup(euid.stop)
        self.home = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.object(Path, "home", return_value=self.home))
        # A test that gets as far as start_system must not find this machine's BuckyOS.
        self.enterContext(patch.dict(os.environ, {"BUCKYOS_ROOT": str(self.home / "buckyos")}))

    def test_invalid_dev_override_stops_before_stopping_existing_services(self) -> None:
        module = _load_start_script()
        path = self.home / ".buckycli" / "buckyos_boot.toml"
        path.parent.mkdir()
        key = "services/aicc/settings"
        for args in (["--all"], ["--reinstall", "devtest_ood1"]):
            for marker in (None, "buckyos.aicc.settings.v0", 1):
                with self.subTest(args=args, marker=marker):
                    settings = {"providers": [], "test_secret": "secret-never-log"}
                    if marker is not None:
                        settings["schema"] = marker
                    path.write_text(f'"{key}" = """\n{json.dumps(settings)}\n"""\n', encoding="utf-8", newline="\n")
                    with (
                        patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
                        patch.object(module, "kill_all_processes") as stop_services,
                        patch.object(module, "update_files") as update_files,
                        contextlib.redirect_stderr(io.StringIO()) as errors,
                    ):
                        self.assertEqual(module.main(args), 2)
                    stop_services.assert_not_called()
                    update_files.assert_not_called()
                    message = errors.getvalue()
                    for detail in (str(path), key, "buckyos.aicc.settings.v1"):
                        self.assertIn(detail, message)
                    self.assertNotIn("secret-never-log", message)

    def test_dev_override_checks_the_effective_static_value(self) -> None:
        module = _load_start_script()
        path = self.home / ".buckycli" / "buckyos_boot.toml"
        path.parent.mkdir()
        key = "services/aicc/settings"
        module._check_dev_boot_override("dev")
        path.write_text(f'"{key}" = """\n{{}}\n"""\n', encoding="utf-8")
        for group in ("release", None):
            module._check_dev_boot_override(group)
        with path.open("a", encoding="utf-8") as stream:
            stream.write(f'"{key}" = """\n{{"schema":"buckyos.aicc.settings.v1","providers":[]}}\n"""\n')
        module._check_dev_boot_override("dev")
        path.write_text(f'"{key}" = """\n{{{{ generated_settings }}}}\n"""\n', encoding="utf-8")
        module._check_dev_boot_override("dev")

    def test_invalid_arguments_stop_before_any_side_effects(self) -> None:
        for args in (
            ["--release"],
            ["release"],
            ["--reinstal", "release"],
            ["--reinstall", "release", "--skip-update"],
            ["--all", "--reinstall", "release"],
        ):
            with self.subTest(args=args):
                module = _load_start_script()
                with (
                    patch.object(module, "_sdk_tool_distribution_ready") as ready,
                    patch.object(module, "kill_all_processes") as kill_all,
                    patch.object(module, "update_files") as update_files,
                    patch.object(module, "start_system") as start_system,
                    contextlib.redirect_stderr(io.StringIO()) as stderr,
                ):
                    result = module.main(args)

                self.assertEqual(result, 2)
                self.assertIn("error:", stderr.getvalue())
                ready.assert_not_called()
                kill_all.assert_not_called()
                update_files.assert_not_called()
                start_system.assert_not_called()

    def test_startup_modes_select_expected_configuration(self) -> None:
        for args, expected_update in (
            ([], (False, None, None)),
            (["--all"], (True, "dev", None)),
            (["--reinstall"], (True, None, None)),
            (["--reinstall", "release"], (True, "release", None)),
            (["--all", "--edition", "lite"], (True, "dev", "lite")),
            (["--skip-update"], None),
        ):
            with self.subTest(args=args):
                module = _load_start_script()
                with (
                    tempfile.TemporaryDirectory() as temporary,
                    patch.object(module, "resolve_buckyos_root", return_value=Path(temporary)),
                    patch.object(module, "_prepare_ext_tools"),
                    patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
                    patch.object(module, "kill_all_processes") as kill_all,
                    patch.object(module, "update_files") as update_files,
                    patch.object(module, "start_system") as start_system,
                ):
                    result = module.main(args)

                self.assertEqual(result, 0)
                kill_all.assert_called_once_with()
                start_system.assert_called_once_with()
                if expected_update is None:
                    update_files.assert_not_called()
                else:
                    update_files.assert_called_once_with(*expected_update)

    def test_wipe_data_needs_a_fresh_install(self) -> None:
        for args in (["--wipe-data"], ["--skip-update", "--wipe-data"]):
            with self.subTest(args=args):
                module = _load_start_script()
                with (
                    patch.object(module, "_sdk_tool_distribution_ready") as ready,
                    patch.object(module, "kill_all_processes") as kill_all,
                    patch.object(module, "wipe_zone_data") as wipe,
                    patch.object(module, "start_system") as start_system,
                    contextlib.redirect_stdout(io.StringIO()) as stdout,
                ):
                    result = module.main(args)
                self.assertEqual(result, 2)
                self.assertIn("--wipe-data needs", stdout.getvalue())
                for call in (ready, kill_all, wipe, start_system):
                    call.assert_not_called()

    def test_only_wipe_data_removes_zone_data_and_named_store_copies_before_install(self) -> None:
        module = _load_start_script()
        for mode in (["--all"], ["--reinstall", "dev"]):
            for wipe in (True, False):
                with self.subTest(mode=mode, wipe=wipe), tempfile.TemporaryDirectory() as temporary:
                    root = Path(temporary)
                    removed = (
                        "data/homestation/homestation-main.db", "data/home/devtest/a.txt",
                        "storage/named_store.json", "storage/named_store1/named_store.db",
                        "storage/named_store1/named_store.db-wal", "storage/named_store2/objects/old",
                        "storage/named_store3/chunks/old", "storage/apps/test/data",
                        "var/named_store1/named_store.db", "bin/applist.json", "cache/old", "tmp/old",
                        "migrate-backups/20261216-113910/storage/named_store1/named_store.db",
                        "migrate-backups/formats.json", ".node-updater/transaction.json",
                        ".node-updater/prepare-123/old.db", ".node-updater/lock",
                    )
                    kept = ("etc/devenv.json", "bin/cyfs-gateway/cyfs_gateway", "tools/installs/ext-core.json")
                    for path in (*removed, *kept):
                        (root / path).parent.mkdir(parents=True, exist_ok=True)
                        (root / path).write_text("old", encoding="utf-8")

                    def update(install_all, group, edition):
                        for path in removed:
                            self.assertEqual((root / path).exists(), not wipe, path)
                        for path in kept:
                            self.assertTrue((root / path).exists(), path)

                    with (
                        patch.object(module, "resolve_buckyos_root", return_value=root),
                        patch.object(module, "_prepare_ext_tools"),
                        patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
                        patch.object(module, "kill_all_processes"),
                        patch.object(module, "update_files", side_effect=update) as update_files,
                        patch.object(module, "start_system") as start_system,
                        contextlib.redirect_stdout(io.StringIO()),
                    ):
                        result = module.main(mode + (["--wipe-data"] if wipe else []))

                    self.assertEqual(result, 0)
                    update_files.assert_called_once()
                    start_system.assert_called_once_with(**({"migrate": False} if wipe else {}))

    @unittest.skipUnless(os.name == "posix", "Unix migration lock")
    def test_wipe_does_not_interrupt_a_running_updater(self) -> None:
        import fcntl

        module = _load_start_script()
        root = self.home / "buckyos"
        (root / ".node-updater").mkdir(parents=True)
        (root / "storage").mkdir()
        with (
            (root / ".node-updater/lock").open("wb") as lock,
            patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
            patch.object(module, "kill_all_processes"),
            patch.object(module, "update_files") as update,
            patch.object(module, "start_system") as start,
            contextlib.redirect_stderr(io.StringIO()) as errors,
        ):
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.assertEqual(module.main(["--reinstall", "--wipe-data"]), 1)
        self.assertIn("node_updater", errors.getvalue())
        self.assertTrue((root / "storage").is_dir())
        update.assert_not_called()
        start.assert_not_called()

    def test_wipe_removes_only_this_installations_instance_volumes(self) -> None:
        module = _load_start_script()
        root = self.home / "buckyos"
        key = "a" * 64
        (root / "bin/node-daemon").mkdir(parents=True)
        (root / "storage/apps" / key).mkdir(parents=True)
        (root / "storage/named_store.json").touch()
        volume = "buckyos-instance-" + key
        volumes = [volume, volume + "-safe-12", "buckyos-tools", "buckyos-instance-" + "b" * 64, volume + "-extra"]
        with (
            patch.object(stop, "_container_program", return_value=("docker", False)),
            patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "\n".join(volumes))) as run,
        ):
            module.wipe_zone_data(root)
        self.assertEqual([c.args[0] for c in run.call_args_list[1:]], [["docker", "volume", "rm", v] for v in volumes[:2]])

    def test_volume_cleanup_failure_preserves_the_store_and_instance_keys_for_retry(self) -> None:
        module = _load_start_script()
        root = self.home / "buckyos"
        (root / "bin/node-daemon").mkdir(parents=True)
        instance = root / "storage/apps" / ("a" * 64)
        instance.mkdir(parents=True)
        store = root / "storage/named_store1/named_store.db"
        store.parent.mkdir()
        store.touch()
        with (
            patch.object(stop, "_container_program", return_value=("docker", False)),
            patch.object(subprocess, "run", side_effect=subprocess.CalledProcessError(1, "docker")),
            self.assertRaises(subprocess.CalledProcessError),
        ):
            module.wipe_zone_data(root)
        self.assertTrue(instance.is_dir())
        self.assertTrue(store.is_file())

    @unittest.skipIf(os.name == "nt", "symlinks require a Windows developer environment")
    def test_wipe_does_not_follow_links_outside_the_zone(self) -> None:
        module = _load_start_script()
        root = self.home / "buckyos"
        (root / "storage").mkdir(parents=True)
        (root / "storage/named_store.json").touch()
        external = self.home / "external"
        external.mkdir()
        (external / "named_store.db").touch()
        (root / "storage/named_store1").symlink_to(external, target_is_directory=True)
        (root / "migrate-backups").symlink_to(external, target_is_directory=True)
        module.wipe_zone_data(root)
        self.assertTrue((external / "named_store.db").exists())
        self.assertFalse((root / "storage").exists())
        self.assertFalse((root / "migrate-backups").is_symlink())

    def test_wipe_rejects_an_unrelated_directory_before_stopping_and_aborts_if_stop_fails(self) -> None:
        module = _load_start_script()
        root = self.home / "buckyos"
        (root / "tmp").mkdir(parents=True)
        with (
            patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
            patch.object(stop, "stop_all", side_effect=OSError("cannot stop")) as stop_all,
            patch.object(module, "wipe_zone_data") as wipe,
            patch.object(module, "update_files") as update,
            patch.object(module, "start_system") as start,
            contextlib.redirect_stderr(io.StringIO()),
        ):
            self.assertEqual(module.main(["--reinstall", "--wipe-data"]), 2)
            stop_all.assert_not_called()
            (root / "bin/node-daemon").mkdir(parents=True)
            self.assertEqual(module.main(["--reinstall", "--wipe-data"]), 1)
            stop_all.assert_called_once()
        wipe.assert_not_called()
        update.assert_not_called()
        start.assert_not_called()

    def test_all_restores_devenv_before_start_and_reports_it_last(self) -> None:
        module = _load_start_script()
        original = (
            b'{\n  "aios": "local/aios-test",\n'
            b'  "exttool": "local/exttool-test", "other": {"enabled": true}\n}\n'
        )

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            config = root / "etc" / "devenv.json"
            config.parent.mkdir()
            config.write_bytes(original)
            config.chmod(0o640)
            original_mode = stat.S_IMODE(config.stat().st_mode)

            def install(command, args):
                self.assertEqual(command, "buckyos-update")
                self.assertEqual(args, ["--app=buckyos", "--all"])
                shutil.rmtree(config.parent)
                return 0

            def make_config(group, target, edition):
                self.assertEqual((group, target), ("dev", root))
                config.parent.mkdir()
                config.write_text('{"aios": "paios/aios"}', encoding="utf-8")

            def start():
                self.assertEqual(config.read_bytes(), original)
                self.assertEqual(stat.S_IMODE(config.stat().st_mode), original_mode)

            with (
                patch.object(module, "resolve_buckyos_root", return_value=root),
                patch.object(module, "_prepare_ext_tools"),
                patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
                patch.object(module, "kill_all_processes"),
                patch.object(module, "_run_command", side_effect=install) as run_command,
                patch.object(module, "_run_make_config", side_effect=make_config) as run_make_config,
                patch.object(module, "start_system", side_effect=start) as start_system,
                contextlib.redirect_stdout(io.StringIO()) as stdout,
            ):
                result = module.main(["--all"])

            self.assertEqual(result, 0)
            run_command.assert_called_once()
            run_make_config.assert_called_once()
            start_system.assert_called_once()
            reminder = stdout.getvalue().split("=== BuckyOS Startup Complete ===", 1)[1]
            self.assertIn(str(config), reminder)
            self.assertIn("aios", reminder)
            self.assertIn("exttool", reminder)
            self.assertIn("default", reminder.lower())

    def test_all_restores_devenv_when_install_or_config_generation_fails(self) -> None:
        for failure in ("install_returncode", "install_system_exit", "make_config"):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as temporary:
                module = _load_start_script()
                root = Path(temporary)
                config = root / "etc" / "devenv.json"
                config.parent.mkdir()
                original = b'{"aios": "local/aios-test"}\n'
                config.write_bytes(original)
                config.chmod(0o600)
                original_mode = stat.S_IMODE(config.stat().st_mode)

                def install(command, args):
                    shutil.rmtree(config.parent)
                    if failure == "install_system_exit":
                        raise SystemExit(7)
                    return 1 if failure == "install_returncode" else 0

                def make_config(group, target, edition):
                    config.parent.mkdir()
                    config.write_text("{}", encoding="utf-8")
                    raise RuntimeError("configuration generation failed")

                with (
                    patch.object(module, "resolve_buckyos_root", return_value=root),
                    patch.object(module, "_prepare_ext_tools"),
                    patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
                    patch.object(module, "kill_all_processes"),
                    patch.object(module, "_run_command", side_effect=install),
                    patch.object(module, "_run_make_config", side_effect=make_config),
                    patch.object(module, "start_system") as start_system,
                    contextlib.redirect_stdout(io.StringIO()),
                    self.assertRaises(SystemExit) as exit_error,
                ):
                    module.main(["--all"])

                self.assertEqual(exit_error.exception.code, 7 if failure == "install_system_exit" else 1)
                self.assertEqual(config.read_bytes(), original)
                self.assertEqual(stat.S_IMODE(config.stat().st_mode), original_mode)
                start_system.assert_not_called()

    def test_all_without_devenv_does_not_create_it_or_print_a_reminder(self) -> None:
        module = _load_start_script()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            config = root / "etc" / "devenv.json"

            with (
                patch.object(module, "resolve_buckyos_root", return_value=root),
                patch.object(module, "_prepare_ext_tools"),
                patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
                patch.object(module, "kill_all_processes"),
                patch.object(module, "_run_command", return_value=0),
                patch.object(module, "_run_make_config"),
                patch.object(module, "start_system"),
                contextlib.redirect_stdout(io.StringIO()) as stdout,
            ):
                result = module.main(["--all"])

            self.assertEqual(result, 0)
            self.assertFalse(config.exists())
            self.assertNotIn("devenv.json", stdout.getvalue())

    def test_reinstall_keeps_replacing_devenv(self) -> None:
        module = _load_start_script()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            config = root / "etc" / "devenv.json"
            config.parent.mkdir()
            config.write_text('{"aios": "local/aios-test"}', encoding="utf-8")
            generated = b'{"aios": "paios/aios"}\n'

            def install(command, args):
                self.assertEqual(args, ["--app=buckyos", "--all"])
                shutil.rmtree(config.parent)
                return 0

            def make_config(group, target, edition):
                self.assertEqual((group, target), ("release", root))
                config.parent.mkdir()
                config.write_bytes(generated)

            with (
                patch.object(module, "resolve_buckyos_root", return_value=root),
                patch.object(module, "_prepare_ext_tools"),
                patch.object(module, "_sdk_tool_distribution_ready", return_value=True),
                patch.object(module, "kill_all_processes"),
                patch.object(module, "_run_command", side_effect=install),
                patch.object(module, "_run_make_config", side_effect=make_config),
                patch.object(module, "start_system") as start_system,
                contextlib.redirect_stdout(io.StringIO()) as stdout,
            ):
                result = module.main(["--reinstall", "release"])

            self.assertEqual(result, 0)
            self.assertEqual(config.read_bytes(), generated)
            start_system.assert_called_once()
            self.assertNotIn("devenv.json", stdout.getvalue())

    def test_main_stops_before_install_when_sdk_tool_is_missing(self) -> None:
        module = _load_start_script()

        with (
            patch.object(module, "_sdk_tool_distribution_ready", return_value=False),
            patch.object(module, "kill_all_processes") as kill_all,
            patch.object(module, "update_files") as update_files,
            patch.object(module, "start_system") as start_system,
        ):
            result = module.main([])

        self.assertEqual(result, 2)
        kill_all.assert_not_called()
        update_files.assert_not_called()
        start_system.assert_not_called()

    def test_sdk_tool_distribution_requires_runtime_and_metadata(self) -> None:
        module = _load_start_script()
        runtime_name = "deno.exe" if module.os.name == "nt" else "deno"

        with tempfile.TemporaryDirectory() as temporary:
            tool_dir = Path(temporary) / "buckyos-tool"
            (tool_dir / "cli").mkdir(parents=True)
            (tool_dir / "runtime").mkdir()
            (tool_dir / "distribution.json").write_text("{}", encoding="utf-8")
            (tool_dir / "cli" / "system_bootstrap.ts").write_text("", encoding="utf-8")
            (tool_dir / "runtime" / runtime_name).write_bytes(b"runtime")

            with patch.object(module, "SDK_TOOL_DIR", tool_dir):
                self.assertTrue(module._sdk_tool_distribution_ready())


    def test_missing_paios_images_checks_local_mode_images_only(self) -> None:
        module = _load_start_script()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "etc").mkdir()
            (root / "etc" / "devenv.json").write_text('{"aios": "local/aios-test"}', encoding="utf-8")
            inspected = []

            def fake_run(args, **kwargs):
                inspected.append(args[-1])
                return subprocess.CompletedProcess(args, 0 if args[-1].startswith("local/") else 1)

            with (
                patch.object(module, "_find_command", return_value="docker"),
                patch.object(module.platform, "machine", return_value="x86_64"),
                patch.object(module.platform, "system", return_value="Linux"),
                patch.dict(module.os.environ, {}, clear=False),
                patch.object(module.subprocess, "run", side_effect=fake_run),
            ):
                module.os.environ.pop("BUCKYOS_TOOLS_VOLUME", None)
                self.assertEqual(module._missing_paios_images(root), {"exttool": "paios/exttool:latest-amd64"})
                self.assertEqual(inspected, ["local/aios-test:latest-amd64", "paios/exttool:latest-amd64"])

                # The seed image only matters while the tools volume is new.
                (root / "tools").mkdir()
                (root / "tools" / ".buckyos-seeded").touch()
                inspected.clear()
                self.assertEqual(module._missing_paios_images(root), {})
                self.assertEqual(inspected, ["local/aios-test:latest-amd64"])

                (root / "bin" / "paios-images").mkdir(parents=True)
                (root / "bin" / "paios-images" / "paios_images.json").write_text("{}", encoding="utf-8")
                inspected.clear()
                self.assertEqual(module._missing_paios_images(root), {})
                self.assertEqual(inspected, [])

            with patch.object(module, "_find_command", return_value=None):
                self.assertEqual(module._missing_paios_images(Path(temporary) / "missing"), {})

    def test_tools_volume_seeded_asks_docker_where_the_volume_is_not_this_root(self) -> None:
        module = _load_start_script()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "tools").mkdir()
            (root / "tools" / ".buckyos-seeded").touch()
            calls = []

            def fake_run(args, **kwargs):
                calls.append(args)
                return subprocess.CompletedProcess(args, 1)

            with patch.object(module.subprocess, "run", side_effect=fake_run):
                with patch.object(module.platform, "system", return_value="Darwin"):
                    self.assertFalse(module._tools_volume_seeded("docker", root))
                with (
                    patch.object(module.platform, "system", return_value="Linux"),
                    patch.dict(module.os.environ, {"BUCKYOS_TOOLS_VOLUME": "plain"}),
                ):
                    self.assertFalse(module._tools_volume_seeded("docker", root))
            self.assertEqual(calls, [["docker", "volume", "inspect", "buckyos-tools"]] * 2)

    def test_missing_seed_image_is_a_note_not_a_deploy_warning(self) -> None:
        module = _load_start_script()
        cases = {
            "seed only": {"exttool": "paios/exttool:latest-amd64"},
            "worker": {"aios": "local/aios-test:latest-amd64"},
        }
        for name, missing in cases.items():
            with self.subTest(name), patch.object(module, "_missing_paios_images", return_value=missing):
                output = io.StringIO()
                with contextlib.redirect_stdout(output):
                    module._warn_missing_paios_images(Path("/nonexistent"))
                text = output.getvalue()
                if "aios" in missing:
                    self.assertIn("fail to deploy", text)
                    # A local override is built, not pulled.
                    self.assertNotIn("docker pull", text)
                    self.assertIn("./build_aios --local-test", text)
                else:
                    self.assertNotIn("fail to deploy", text)
                    self.assertIn("Note: seed image paios/exttool:latest-amd64 missing", text)
                    self.assertIn("docker pull paios/exttool:latest-amd64", text)


class BuckyosStartMigrateTests(unittest.TestCase):
    """migrate_data around a node_updater that is replaced by `convert`."""

    def setUp(self) -> None:
        self.module = _load_start_script()
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.formats = {"aiworkspace": "format 1.4 (from 1.2)"}
        self.migrations = 0
        self.updater = self.root / "bin" / "node-updater" / f"node_updater{'.exe' if os.name == 'nt' else ''}"
        for name, content in {
            self.updater.relative_to(self.root): "",
            "local/system_config/db": "config",
            "local/system_config/blobs/1": "blob",
            "data/aicc/aicc-usage-log.db": "usage 11",
            "data/aicc/aicc-usage-log.db-wal": "usage wal",
            "data/aiworkspace/workspaces/ws_1/doc.sqlite": "doc 1.2",
            "data/aiworkspace/workspaces/ws_1/local.sqlite": "local",
            "data/home/alice/agents/jarvis/.cache/browser.db": "not a service's",
            "storage/named_store1/named_store.db": "objects",
        }.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")

    def _migrate(self, convert=lambda root: None, **report):
        report = {"status": "success", "recovery": "committed", "changed_areas": 1, "reason": "", **report}

        def run_migrate(updater, root, target_build):
            self.assertEqual((updater, root, target_build), (self.updater, self.root, "0.7.0+build1"))
            self.migrations += 1
            convert(root)
            return report

        def run(command, **_kwargs):
            self.assertEqual(command, [str(self.updater), "--identity"])
            identity = {"target_build": "0.7.0+build1", "schemas": self.formats}
            return subprocess.CompletedProcess(command, 0, stdout=json.dumps(identity).encode())

        with (
            patch.object(subprocess, "run", side_effect=run),
            patch.object(self.module, "_run_migrate", side_effect=run_migrate),
            contextlib.redirect_stdout(io.StringIO()) as stdout,
        ):
            self.module.migrate_data(self.root)
        return stdout.getvalue()

    def _kept(self):
        """The kept backups: time -> {file: content}."""
        backups = self.root / self.module.MIGRATE_DIR
        return [
            {
                path.relative_to(folder).as_posix(): path.read_text(encoding="utf-8")
                for path in folder.rglob("*")
                if path.is_file()
            }
            for folder in sorted(backups.glob("*/"))
            if folder.is_dir()
        ]

    def test_only_what_was_converted_is_kept(self) -> None:
        def convert(root):
            (root / "data/aiworkspace/workspaces/ws_1/doc.sqlite").write_text("doc 1.4", encoding="utf-8")
            (root / "data/aicc/aicc-usage-log.db").write_text("usage 12", encoding="utf-8")
            (root / "data/aicc/aicc-usage-log.db-wal").unlink()
            (root / "local/system_config/db").write_text("settings 2", encoding="utf-8")

        stdout = self._migrate(convert)
        self.assertEqual(
            self._kept(),
            [
                {
                    "data/aiworkspace/workspaces/ws_1/doc.sqlite": "doc 1.2",
                    "data/aicc/aicc-usage-log.db": "usage 11",
                    "data/aicc/aicc-usage-log.db-wal": "usage wal",
                    "local/system_config/db": "config",
                    "local/system_config/blobs/1": "blob",
                }
            ],
        )
        self.assertIn("data/aiworkspace/workspaces/ws_1/doc.sqlite", stdout)
        self.assertNotIn("local.sqlite", stdout)

    def test_runs_once_for_the_same_formats(self) -> None:
        self._migrate(changed_areas=0)
        self.assertEqual(self._kept(), [])
        self.assertEqual(self._migrate(), "")
        self.assertEqual(self.migrations, 1)
        self.formats = {"aiworkspace": "format 1.5 (from 1.2, 1.4)"}
        self._migrate(changed_areas=0)
        self.assertEqual(self.migrations, 2)

    def test_refused_data_stops_the_start_and_is_tried_again(self) -> None:
        refused = {
            "status": "unsupported_schema",
            "recovery": "unchanged",
            "changed_areas": 0,
            "module": "named-store",
            "area": "named_store.db",
            "reason": "unrecognized layout",
        }
        for _ in range(2):
            with self.assertRaises(SystemExit) as stopped:
                self._migrate(**refused)
            self.assertEqual(stopped.exception.code, 1)
            self.assertEqual(self._kept(), [])
        self.assertEqual(self.migrations, 2)

    def test_an_interrupted_conversion_keeps_the_whole_backup(self) -> None:
        def convert(root):
            (root / "data/aiworkspace/workspaces/ws_1/doc.sqlite").write_text("half", encoding="utf-8")

        with self.assertRaises(SystemExit):
            self._migrate(convert, status="migration_failed", recovery="incomplete", reason="disk full")
        (kept,) = self._kept()
        self.assertEqual(kept["data/aiworkspace/workspaces/ws_1/doc.sqlite"], "doc 1.2")
        self.assertIn("storage/named_store1/named_store.db", kept)
        self.assertNotIn("data/home/alice/agents/jarvis/.cache/browser.db", kept)

    def test_a_store_in_use_stops_before_the_conversion(self) -> None:
        with patch.object(shutil, "copy2", side_effect=PermissionError("in use")), self.assertRaises(SystemExit):
            self._migrate()
        self.assertEqual((self.migrations, self._kept()), (0, []))

    def test_a_root_without_node_updater_only_warns(self) -> None:
        self.updater.unlink()
        self.assertIn("is missing", self._migrate())
        self.assertEqual(self.migrations, 0)

    def test_skip_migrate_starts_without_it(self) -> None:
        for args, expected in ((["--skip-update"], {}), (["--skip-update", "--skip-migrate"], {"migrate": False})):
            with (
                self.subTest(args=args),
                patch.object(self.module, "kill_all_processes"),
                patch.object(self.module, "_check_dev_boot_override"),
                patch.object(self.module, "_root_access_ready", return_value=True),
                patch.object(self.module, "resolve_buckyos_root", return_value=self.root),
                patch.object(self.module, "start_system") as start_system,
                contextlib.redirect_stdout(io.StringIO()),
            ):
                self.assertEqual(self.module.main(args), 0)
            start_system.assert_called_once_with(**expected)


class BuckyosStartExtToolsSeedTests(unittest.TestCase):
    """A dev root keeps tools/ across start.py runs; node_daemon seeds only a package it has no record of."""

    def _root(self, temporary, *, record=None, seed_digest="sha256:new", with_tar=True) -> Path:
        root = Path(temporary)
        pin_dir = root / "bin" / "ext-tools"
        pin_dir.mkdir(parents=True)
        tar = "ext-core-1.3.1-darwin-arm64.tar.gz"
        if with_tar:
            (pin_dir / tar).write_bytes(b"payload")
        pin = {"schema": "buckyos.ext-tools/v1", "packages": {"ext-core": {
            "version": "1.3.1", "platforms": {"darwin-arm64": {"file": tar, "sha256": seed_digest, "size": 7}},
        }}}
        (pin_dir / "ext_tools.json").write_text(json.dumps(pin), encoding="utf-8")
        if record is not None:
            (root / "tools" / "installs").mkdir(parents=True)
            base = {"id": "ext-core", "version": "1.1.0", "payload_digest": "sha256:old", "platform": "darwin-arm64", "origin": "seed"}
            (root / "tools" / "installs" / "ext-core.json").write_text(json.dumps({**base, **record}), encoding="utf-8")
        return root

    def _drop(self, root: Path) -> list[str]:
        with contextlib.redirect_stdout(io.StringIO()):
            return _load_start_script().drop_stale_ext_tools_seed(root)

    def test_an_older_seed_loses_its_record(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = self._root(temporary, record={})
            self.assertEqual(self._drop(root), ["ext-core"])
            self.assertFalse((root / "tools" / "installs" / "ext-core.json").exists())

    def test_the_same_seed_rebuilt_under_its_version_loses_its_record(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = self._root(temporary, record={"version": "1.3.1"})
            self.assertEqual(self._drop(root), ["ext-core"])

    def test_what_stays(self) -> None:
        cases = {
            "the deployed seed is installed": ({"payload_digest": "sha256:new"}, {}),
            "the Zone asked for it": ({"origin": "desired"}, {}),
            "the seed has no tar": ({}, {"with_tar": False}),
            "the seed is of another platform": ({"platform": "linux-x86_64"}, {}),
        }
        for name, (record, root_args) in cases.items():
            with self.subTest(name), tempfile.TemporaryDirectory() as temporary:
                root = self._root(temporary, record=record, **root_args)
                self.assertEqual(self._drop(root), [])
                self.assertTrue((root / "tools" / "installs" / "ext-core.json").is_file())

    def test_nothing_to_compare(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            self.assertEqual(self._drop(Path(temporary)), [], "no seed deployed")
            root = self._root(Path(temporary) / "fresh", record=None)
            self.assertEqual(self._drop(root), [], "never installed: node_daemon seeds it anyway")
            (root / "bin" / "ext-tools" / "ext_tools.json").write_text("{not json", encoding="utf-8")
            self.assertEqual(self._drop(root), [])

    @unittest.skipIf(os.name == "nt", "start_win.py starts Windows")
    def test_start_system_drops_it_before_node_daemon_starts(self) -> None:
        module = _load_start_script()
        with tempfile.TemporaryDirectory() as temporary:
            root = self._root(temporary, record={})
            executable = module.node_daemon_path(root)
            executable.parent.mkdir(parents=True)
            executable.write_text("", encoding="utf-8")
            record = root / "tools" / "installs" / "ext-core.json"
            seen = []

            def spawn(args, env):
                seen.append(record.exists())
                return 1

            with (
                patch.object(stop, "needs_root", return_value=False),
                patch.object(module, "resolve_buckyos_root", return_value=root),
                patch.object(module, "_macos_gui_session", return_value=False),
                patch.object(module, "_spawn_background", side_effect=spawn),
                patch.object(module, "_warn_missing_paios_images"),
                contextlib.redirect_stdout(io.StringIO()),
            ):
                module.start_system()
            self.assertEqual(seen, [False])


if __name__ == "__main__":
    unittest.main()
