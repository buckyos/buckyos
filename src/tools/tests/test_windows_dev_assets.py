import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


class WindowsDevAssetsTests(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        script = Path(__file__).parents[1] / "windows_dev/assets.py"
        spec = importlib.util.spec_from_file_location("windows_dev_assets", script)
        self.assets = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.assets)
        self.assets.BASE = root / "cache-root"
        self.assets.SRC = root / "src"
        self.assets.SDK = root / "sdk"
        self.app = self.assets.SRC / "apps/sys_test"
        for path in ("src/apps/sys_test/package.json", "src/apps/sys_test/web/package.json",
                     "src/apps/sys_test/pnpm-workspace.yaml", "src/apps/sys_test/pnpm-lock.yaml",
                     "src/apps/shared/locale.ts", "src/tools/pnpm_local_sdk.cjs", "sdk/dist/node.mjs",
                     "sdk/cli/launcher.mjs", "sdk/package.json"):
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(path, encoding="utf-8")

    def test_clean_checkout_uses_isolated_dependency_tree(self):
        def install(cwd, *cmd):
            self.assertTrue(cwd.is_relative_to(self.assets.BASE))
            self.assertEqual(cmd, ("pnpm", "install", "--no-lockfile"))
            for name in ("package.json", "web/package.json", "pnpm-workspace.yaml", ".pnpmfile.cjs"):
                self.assertTrue((cwd / name).is_file())
            (cwd / "node_modules").mkdir()
            vite = cwd / "web/node_modules/vite/bin/vite.js"
            vite.parent.mkdir(parents=True)
            vite.touch()

        spec = self.assets.PROJECT["modules"]["buckyos_systest"]
        with patch.object(self.assets, "run", side_effect=install) as run:
            for name in ("first", "second"):
                app = self.assets.web_source(self.assets.BASE / name, spec, False)
                self.assertEqual((app / "node_modules/buckyos").resolve(), self.assets.SDK)
                self.assertTrue((app / "web/node_modules/vite/bin/vite.js").is_file())
            run.assert_called_once()
        self.assertFalse((self.app / "node_modules").exists())
        self.assertEqual((self.app / "pnpm-lock.yaml").read_text(), "src/apps/sys_test/pnpm-lock.yaml")

    def test_systest_cache_tracks_source_shared_files_and_sdk(self):
        def pack(app, name):
            package = self.assets.BASE / name
            package.write_bytes(b"package")
            return package

        self.assets.BASE.mkdir()
        with patch.object(self.assets, "run"), patch.object(self.assets, "pack", side_effect=pack) as built:
            def build(refresh=False):
                return self.assets.systest(self.app, "test.pikg", refresh)
            previous = build()
            self.assertEqual(build(), previous)
            built.assert_called_once()
            for path in (self.app / "main.ts", self.assets.SRC / "apps/shared/locale.ts", self.assets.SDK / "dist/node.mjs"):
                path.write_text("changed", encoding="utf-8")
                updated = build()
                self.assertNotEqual(previous, updated)
                previous = updated
            self.assertEqual(build(refresh=True), previous)
            self.assertEqual(built.call_count, 5)
