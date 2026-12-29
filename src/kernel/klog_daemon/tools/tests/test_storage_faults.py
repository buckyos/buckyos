import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
try:
    SPEC = importlib.util.spec_from_file_location("storage_faults", TOOLS / "run_storage_faults.py")
    faults = importlib.util.module_from_spec(SPEC)
    SPEC.loader.exec_module(faults)
finally:
    sys.path.pop(0)


class StorageFaultTests(unittest.TestCase):
    def preflight(self, uid=1000, missing=False, free=4 * 1024**3, error=None):
        with patch.object(faults.platform, "system", return_value="Linux"), \
             patch.object(faults.os, "geteuid", return_value=uid), \
             patch.object(faults.shutil, "which", return_value=None if missing else "/bin/tool"), \
             patch.object(faults.shutil, "disk_usage", return_value=SimpleNamespace(free=free)), \
             patch.object(faults.subprocess, "run", side_effect=error, return_value=SimpleNamespace(returncode=0)) as run:
            return faults.preflight(), run.call_count

    def test_unsuitable_environment_does_not_attempt_privileged_worker(self):
        for args in [{"uid": 0}, {"missing": True}, {"free": 1024}]:
            with self.subTest(args=args):
                result, calls = self.preflight(**args)
                self.assertEqual(result["status"], "not_run")
                self.assertTrue(result["blockers"])
                self.assertEqual(calls, 0)

    def test_namespace_timeout_is_not_run(self):
        result, calls = self.preflight(error=subprocess.TimeoutExpired("unshare", 15))
        self.assertEqual(result["status"], "not_run")
        self.assertEqual(calls, 1)
        self.assertTrue(result["blockers"])

    def test_worker_refuses_partial_namespace_isolation(self):
        original = {name: f"host-{name}" for name in ["mnt", "net", "pid"]}
        isolated = {name: f"private-{name}" for name in original}
        manifest = {"uid": 1000, "image_bytes": faults.IMAGE_BYTES, "namespaces": original}
        faults.check_worker_isolation(manifest, isolated)
        for shared in original:
            with self.subTest(shared=shared), self.assertRaises(ValueError):
                faults.check_worker_isolation(manifest, dict(isolated, **{shared: original[shared]}))
        for field, value in [("uid", 0), ("image_bytes", faults.IMAGE_BYTES * 2)]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                faults.check_worker_isolation(dict(manifest, **{field: value}), isolated)

    def finish(self, root, status="passed", code=0, mounted=True, unmounted=True, attached="", query_code=0):
        image = root / "volume.img"
        image.write_bytes(b"failed disk evidence")
        (root / "worker-result.json").write_text(json.dumps({"status": status, "mounted": mounted, "unmounted": unmounted}))
        with patch.object(faults.subprocess, "run", return_value=SimpleNamespace(returncode=query_code, stdout=attached)):
            result = faults.finish(root, code)
        self.assertEqual(json.loads((root / "result.json").read_text()), result)
        return result, image.exists()

    def test_incomplete_execution_or_cleanup_retains_image_and_cannot_pass(self):
        cases = [{"code": 124}, {"code": 2}, {"mounted": False}, {"unmounted": False},
                 {"attached": "/dev/loop5"}, {"query_code": 1}, {"status": "failed"}]
        with tempfile.TemporaryDirectory() as tmp:
            for args in cases:
                with self.subTest(args=args):
                    result, exists = self.finish(Path(tmp), **args)
                    self.assertEqual(result["status"], "failed")
                    self.assertTrue(exists)
                    self.assertTrue(result["image_retained"])

    def test_not_run_and_passed_have_different_cleanup_outcomes(self):
        with tempfile.TemporaryDirectory() as tmp:
            result, exists = self.finish(Path(tmp), status="not_run", code=2)
            self.assertEqual(result["status"], "not_run")
            self.assertTrue(exists)
            result, exists = self.finish(Path(tmp))
            self.assertEqual(result["status"], "passed")
            self.assertFalse(exists)
            self.assertFalse(result["image_retained"])

    def test_missing_worker_report_and_unverifiable_loop_cleanup_preserve_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "volume.img").write_bytes(b"interrupted disk evidence")
            for payload in [None, "{broken", "[]"]:
                if payload is not None:
                    (root / "worker-result.json").write_text(payload)
                with patch.object(faults.subprocess, "run", side_effect=subprocess.TimeoutExpired("losetup", 10)):
                    result = faults.finish(root, 124)
                self.assertEqual(result["status"], "failed")
                self.assertIn("report missing/invalid", result["error"])
                self.assertIn("timed out", result["cleanup_error"])
                self.assertTrue((root / "volume.img").exists())


if __name__ == "__main__":
    unittest.main()
