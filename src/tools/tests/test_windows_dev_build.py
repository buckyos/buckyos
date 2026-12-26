import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile


TOOLS = Path(__file__).resolve().parents[1]
with patch.object(sys, "path", [str(TOOLS), *sys.path]):
    from windows_dev import build


def pe(stack_mib):
    header = b"MZ".ljust(60, b"\0") + (64).to_bytes(4, "little")
    coff = b"PE\0\0\x64\x86".ljust(24, b"\0")
    optional = b"\x0b\x02".ljust(72, b"\0") + (stack_mib << 20).to_bytes(8, "little")
    return header + coff + optional


class WindowsDevBuildTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.work = self.tmp / "work"
        self.root = self.work / "root"
        self.root.mkdir(parents=True)
        self.zip = self.tmp / "node.zip"

    def test_unsigned_debug_stack_and_checksum(self):
        binary = self.root / "scheduler.exe"
        binary.write_bytes(pe(16))
        build.write_archive(self.root, self.zip)
        checksum = self.tmp / "node.zip.sha256"
        digest = hashlib.sha256(self.zip.read_bytes()).hexdigest()
        self.assertEqual(checksum.read_text(), f"{digest}  node.zip\n")
        with zipfile.ZipFile(self.zip) as z:
            self.assertEqual(z.read("scheduler.exe"), pe(16))
        binary.write_bytes(pe(1))
        with self.assertRaisesRegex(ValueError, "stack"):
            build.write_archive(self.root, self.zip)
        self.assertEqual(hashlib.sha256(self.zip.read_bytes()).hexdigest(), digest)

    def test_windows_case_collisions(self):
        (self.root / "Readme").touch()
        if (self.root / "README").exists():
            self.skipTest("case-insensitive filesystem")
        (self.root / "README").touch()
        with self.assertRaisesRegex(ValueError, "duplicate"):
            build.write_archive(self.root, self.zip)
        self.assertFalse(self.zip.exists())

    def test_module_aliases_follow_manifest(self):
        services = build.modules(build.REPO, "buckyos")
        self.assertEqual(services["node_daemon"], ("node_daemon", "bin/node-daemon/node_daemon.exe"))
        self.assertEqual(services["xagent"], ("libopendan", "bin/opendan/xagent.exe"))
        self.assertNotIn("desktop", services)

    def test_pinned_deno_offline_and_override(self):
        self.enterContext(patch.dict(os.environ, {"BUCKYOS_WINDEV_DENO": ""}))
        self.enterContext(patch.object(build.stage, "DEFAULT_DENO", self.tmp / "missing.exe"))
        self.enterContext(patch.object(build, "CACHE", self.tmp))
        archive = self.tmp / "runtime.zip"
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("deno.exe", pe(1))
        entry = {"url": "https://example.invalid/deno", "sha256": hashlib.sha256(archive.read_bytes()).hexdigest(),
                 "archive_member": "deno.exe"}
        spec = {"components": [{"name": "deno", "binaries": {"windows-x86_64": entry}}]}
        ext = self.tmp / "publish/exttool/ext-core"
        ext.mkdir(parents=True)
        (ext / "compliance.py").write_bytes((build.EXT / "compliance.py").read_bytes())
        with patch.object(build, "EXT", ext):
            (ext / "official-sources.json").write_text(json.dumps(spec))
            cache = self.tmp / "cache/downloads"
            cache.mkdir(parents=True)
            archive.rename(cache / entry["sha256"])
            self.assertEqual(build.windows_deno(self.work).read_bytes(), pe(1))
            (cache / entry["sha256"]).write_bytes(b"bad checksum")
            with self.assertRaisesRegex(RuntimeError, "missing cached source"):
                build.windows_deno(self.work)
            override = self.tmp / "deno.exe"
            override.write_bytes(pe(2))
            os.environ["BUCKYOS_WINDEV_DENO"] = str(override)
            self.assertEqual(build.windows_deno(self.work), override)

    @unittest.skipUnless(sys.platform == "linux", "Linux toolchain")
    def test_missing_sdk_requires_explicit_license_acceptance(self):
        directory = self.tmp / "new-cache"
        result = subprocess.run([build.TOOLS / "bootstrap.sh"], capture_output=True, text=True,
                                env={**os.environ, "BUCKYOS_WINDEV_DIR": str(directory)})
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("--accept-ms-license", result.stderr)
        self.assertFalse(directory.exists())
