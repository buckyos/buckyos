import base64
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[1] / "windows_dev/stage.py"
SPEC = importlib.util.spec_from_file_location("windows_dev_stage", SCRIPT)
stage = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(stage)
PE = b"MZ".ljust(60, b"\0") + (64).to_bytes(4, "little") + b"PE\0\0\x64\x86"


def archive(files, mode="w"):
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode=mode) as tar:
        for name, content in files.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(content)
            tar.addfile(entry, io.BytesIO(content))
    return stream.getvalue()


class WindowsDevStageTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.source = self.base / "buckyos/src"
        self.gateway = self.base / "gateway/src"
        self.assets = self.base / "assets"
        self.out = self.base / "Windows Lite"
        self.deno = self.base / "deno.exe"
        self.deno.write_bytes(PE + "FileVersion\0\0".encode("utf-16le") + "2.9.2\0".encode("utf-16le"))
        self.args = [
            "--source", self.source, "--gateway-src", self.gateway, "--websdk", self.base / "websdk",
            "--assets", self.assets, "--out", self.out, "--bin-dir", self.base,
        ]
        modules = {
            "node_daemon": "bin/node-daemon/", "agent_tool": "bin/opendan/", "xagent": "bin/opendan/xagent",
            "desktop": "bin/control-panel/web/", "jarvis_agent": "data/cache/jarvis.pikg",
            "buckyos-agent": "libexec/buckyos-agent/", "buckyos-tool-bin": "bin/buckyos",
        }
        self.make_project(self.source, "buckyos", modules)
        self.make_project(self.gateway, "cyfs-gateway", {"cyfs_gateway": "bin/cyfs-gateway/"})
        for name in ("LICENSE", "NOTICE", "doc/licensing.md", "src/VERSION", "src/make_config.ts",
                     "src/devenv_config.ts", "src/product/lite.json"):
            self.write(self.source.parent / name)
        for name in ("bin/control-panel/web/index.html", "data/cache/jarvis.pikg", "libexec/buckyos-agent/deno.json"):
            self.write(self.assets / name)
        self.enterContext(patch.dict(os.environ, BUCKYOS_WINDEV_DENO=str(self.deno)))
        self.enterContext(patch.object(stage.subprocess, "check_output", side_effect=self.fake_output))

    def write(self, path, content=b"fixture"):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)

    def make_project(self, src, name, modules):
        specs = {}
        for key in modules:
            if key in {"node_daemon", "agent_tool", "xagent", "cyfs_gateway"}:
                specs[key] = {"type": "rust"}
                self.write(self.base / f"{key}.exe", PE)
        specs.update(desktop={"type": "web"}, jarvis_agent={"format": "pikg"})
        app = dict(rootfs="rootfs/", modules=modules, data_paths=["data/", "security/", "logs/", "local/", "storage/"])
        project = {"modules": specs, "apps": {name: app}}
        self.write(src / "bucky_project.yaml", json.dumps(project).encode())

    def fake_output(self, cmd, **kwargs):
        if cmd[:2] == ["git", "archive"]:
            self.assertIn("HEAD", cmd)
            if kwargs["cwd"] == self.gateway / "rootfs":
                return archive({})
            return archive({
                "bin/buckyos": b'--allow-env="HOME"', "bin/buckyos.cmd": b'--allow-env="HOME"',
                "bin/xcall.cmd": b"launcher", "data/srv/publish/readme": b"readme",
                "data/home/personal.txt": b"personal", "storage/named_store.json": b"{}",
                "storage/old.db": b"state", "security/key.pem": b"private", "logs/run.log": b"log",
                "local/identity.json": b"local",
            })
        if cmd[:2] == ["git", "rev-parse"]:
            return "abc"
        if cmd[:2] == ["git", "status"]:
            return ""
        self.assertEqual(cmd[:2], ["npm", "pack"])
        self.assertIn("--offline", cmd)
        self.assertIn("--ignore-scripts", cmd)
        package = archive({
            "package/package.json": b'{"name":"buckyos","version":"1.2.3"}',
            "package/LICENSE": b"license", "package/dist/provision.mjs": b"", "package/dist/node.mjs": b"",
            "package/dist/owner-extensions/object_extensions.toml": b"objects = []",
            "package/cli/main.ts": b"", "package/cli/system_bootstrap.ts": b"", "package/cli/system_launcher.ts": b"",
            "package/cli/runtime/host.ts": b"export const TOOL_ENVIRONMENT_NAMES = ['HOME'] as const",
        }, "w:gz")
        path = cmd[cmd.index("--pack-destination") + 1] / "sdk.tgz"
        path.write_bytes(package)
        integrity = "sha512-" + base64.b64encode(hashlib.sha512(package).digest()).decode()
        return json.dumps([{"filename": path.name, "integrity": integrity}])

    def test_lite_tree_uses_only_selected_inputs_and_target_runtime(self):
        self.write(self.source / "rootfs/etc/node_identity.json")
        self.write(self.assets / "security/secret.pem")
        self.write(self.assets / "bin/node-daemon/node_daemon", b"\x7fELF")
        stage.main(self.args)
        for name in ("bin/node-daemon/node_daemon.exe", "bin/opendan/agent_tool.exe", "bin/opendan/xagent.exe",
                     "bin/cyfs-gateway/cyfs_gateway.exe", "bin/buckyos.cmd", "bin/xcall.cmd",
                     "bin/control-panel/web/index.html", "data/cache/jarvis.pikg", "data/srv/publish/readme",
                     "storage/named_store.json", "libexec/buckyos-agent/deno.json", "dev/product/lite.json"):
            self.assertTrue((self.out / name).is_file(), name)
        for name in ("bin/buckyos", "bin/node-daemon/node_daemon", "etc/node_identity.json",
                     "data/home/personal.txt", "storage/old.db"):
            self.assertFalse((self.out / name).exists(), name)
        for name in ("security", "local", "logs"):
            self.assertFalse(list((self.out / name).iterdir()))
        runtime = self.out / "libexec/buckyos-tool"
        self.assertEqual((runtime / "runtime/deno.exe").read_bytes(), self.deno.read_bytes())
        self.assertEqual(json.loads((runtime / "distribution.json").read_text())["deno_version"], "2.9.2")
        script = (self.out / "start-dev.cmd").read_bytes()
        self.assertIn(b"RUST_MIN_STACK=8388608", script)
        self.assertIn(b"make_config.ts dev --edition lite", script)
        self.assertIn(b"--cached-only", script)

    def test_rejects_wrong_target_and_bad_deno_version(self):
        for content in (b"\x7fELF", PE[:-2] + b"\x64\xaa"):
            self.write(self.base / "node_daemon.exe", content)
            with self.assertRaisesRegex(ValueError, "Windows x64"):
                stage.main(self.args)
        with self.assertRaisesRegex(ValueError, "mismatch"):
            stage.deno_version(self.deno, "2.8.1")
        self.assertFalse(self.out.exists())

    def test_rejects_sensitive_and_linux_files_in_selected_assets(self):
        web = self.assets / "bin/control-panel/web"
        for name in (".env.test", "local.PEM", "node_identity.json"):
            self.write(web / name)
            with self.assertRaisesRegex(ValueError, "static assets"):
                stage.main(self.args)
            (web / name).unlink()
        self.write(web / "unexpected", b"\x7fELF")
        with self.assertRaisesRegex(ValueError, "Linux binary"):
            stage.main(self.args)
        self.assertFalse(self.out.exists())

    @unittest.skipUnless(os.name == "posix", "Staging runs on Linux")
    def test_rejects_links_in_asset_paths(self):
        private = self.base / "private"
        self.write(private / "web/index.html")
        linked = self.assets / "bin/control-panel"
        linked.rename(self.base / "original")
        linked.symlink_to(private, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "link in static assets"):
            stage.main(self.args)
        self.assertFalse(self.out.exists())

    def test_rejects_existing_destination_and_escaping_paths(self):
        self.write(self.out / "keep")
        with self.assertRaises(SystemExit), patch("sys.stderr", io.StringIO()):
            stage.main(self.args)
        self.assertEqual((self.out / "keep").read_bytes(), b"fixture")
        self.make_project(self.source, "buckyos", {"node_daemon": "../outside/"})
        with self.assertRaisesRegex(ValueError, "Unsafe install path"):
            stage.component(self.source, self.base, "buckyos", self.out)


if __name__ == "__main__":
    unittest.main()
