import argparse
import hashlib
import importlib.util
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SPEC = importlib.util.spec_from_file_location("feed_compat_gate", Path(__file__).resolve().parent.parent / "feed_compat_gate.py")
gate = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = gate
SPEC.loader.exec_module(gate)

BASELINE = "e" * 40
PUBLISHED = "a" * 40

# Stands in for `config-feed`: an item per models/*.json, no hashing.
CONFIG_FEED_STUB = r'''
import json, pathlib, sys
command, args = sys.argv[1], sys.argv[2:]
if command == "check-lock":
    sys.exit(1 if (pathlib.Path(args[0]) / "stale").exists() else 0)
if command == "verify":
    sys.exit(0)
source, out = pathlib.Path(args[0]), pathlib.Path(args[args.index("--out") + 1])
layout = json.loads((source / "feed.layout.json").read_text())
version = layout.get("compat_version", 1)
channel = args[args.index("--channel") + 1]
items = []
for path in sorted((source / "models").glob("*.json")):
    name = path.stem
    target = out / layout["namespace"] / "items" / (name + ".json")
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(path.read_text())
    items.append({"kind": "model_driver", "id": name, "path": "items/" + name + ".json", "content": path.read_text()})
stream = channel if version == 1 else "v%d/%s" % (version, channel)
unsigned = out / layout["namespace"] / stream / "snapshot.unsigned.json"
unsigned.parent.mkdir(parents=True, exist_ok=True)
unsigned.write_text(json.dumps({"namespace": layout["namespace"], "channel": channel, "items": items}))
'''

# Stands in for `aicc check-feed`: rejects a snapshot that lists an item whose content has its marker,
# and writes down that it was asked.
CLIENT_STUB = r'''
import json, pathlib, sys
marker, log = sys.argv[1], pathlib.Path(sys.argv[2])
assert sys.argv[3] == "check-feed"
with open(log, "a") as handle:
    handle.write(marker + " " + sys.argv[4] + "\n")
items = json.loads(pathlib.Path(sys.argv[4]).read_text())["items"]
bad = [item["id"] for item in items if marker in item["content"]]
for name in bad:
    print("error: model_driver/" + name + ": rejected")
sys.exit(1 if bad else 0)
'''


class FeedCompatGateTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.cache = self.root / "cache"
        self.log = self.root / "calls.log"
        (self.root / "config_feed.py").write_text(CONFIG_FEED_STUB)
        (self.root / "client.py").write_text(CLIENT_STUB)
        self.namespace = gate.Namespace("aicc", self.root / "driver_metadata", self.root / "driver_metadata_compat", "aicc", "aicc")
        self.published = self.root / "published"
        self.checker = self.root / "checker"
        # The pinned checker is a script here; it rejects content marked `too-new`.
        self.checker.write_text(f"#!/bin/sh\nexec {sys.executable} {self.root / 'client.py'} too-new {self.log} \"$@\"\n")
        self.source(self.namespace.current, None, {"openai": "ok"})
        self.source(self.published, None, {"openai": "ok"})
        self.manifest(self.namespace.current, 1, "frozen")
        self.record(self.namespace.current, 1)
        for patcher in (
            mock.patch.object(gate, "NAMESPACES", (self.namespace,)),
            mock.patch.object(gate, "current_platform", return_value="linux-x86_64"),
            mock.patch.object(gate, "export_source", side_effect=self.export),
            mock.patch.object(gate, "download", side_effect=self.fetch),
        ):
            patcher.start()
            self.addCleanup(patcher.stop)
        self.fetched = 0

    def source(self, directory, compat_version, models):
        (directory / "models").mkdir(parents=True, exist_ok=True)
        layout = {"namespace": "aicc", "kinds": []}
        if compat_version is not None:
            layout["compat_version"] = compat_version
        (directory / "feed.layout.json").write_text(json.dumps(layout))
        for name, content in models.items():
            (directory / "models" / f"{name}.json").write_text(content)

    def manifest(self, directory, compat_version, status, sha256=None):
        manifest = {"namespace": "aicc", "compat_version": compat_version, "status": status}
        if status != "development":
            manifest["baseline"] = BASELINE
            manifest["binaries"] = {
                "linux-x86_64": {
                    "url": "https://example.invalid/aicc-linux-x86_64",
                    "sha256": sha256 or hashlib.sha256(self.checker.read_bytes()).hexdigest(),
                }
            }
        (directory / "feed.checker.json").write_text(json.dumps(manifest))

    def record(self, directory, compat_version):
        record = {"namespace": "aicc", "compat_version": compat_version, "channel": "stable", "commit": PUBLISHED, "source": "published"}
        (directory / "feed.published.json").write_text(json.dumps(record))

    def export(self, commit, path, target):
        self.assertEqual((commit, path), (PUBLISHED, "published"))
        shutil.copytree(self.published, target / path)
        return target / path

    def fetch(self, url, target):
        self.fetched += 1
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(self.checker, target)

    def args(self, *argv):
        return gate.parse_args(["--checker-cache", str(self.cache), *argv])

    def run_gate(self, *argv):
        tools = gate.Tools(
            config_feed=[sys.executable, str(self.root / "config_feed.py")],
            aicc={"aicc": [sys.executable, str(self.root / "client.py"), "too-old", str(self.log)]},
        )
        return gate.run_gate(self.args(*argv), tools)

    def calls(self):
        return self.log.read_text().split("\n")[:-1] if self.log.exists() else []

    def stream(self, directory=None, compat_version=1):
        return gate.Stream(self.namespace, directory or self.namespace.current, compat_version, directory is None)

    def test_candidate_and_published_are_checked_by_both_clients(self):
        report = self.run_gate()
        self.assertEqual(report.failed, [])
        self.assertEqual(len(report.passed), 4)
        self.assertEqual(sorted(call.split()[0] for call in self.calls()), ["too-new", "too-new", "too-old", "too-old"])
        self.assertEqual(self.fetched, 1)

    def test_a_candidate_the_baseline_client_rejects_fails(self):
        (self.namespace.current / "models" / "openai.json").write_text("too-new")
        report = self.run_gate()
        self.assertEqual(report.failed, ["aicc compat version 1: candidate accepted by baseline client eeeeeeeee (frozen)"])

    def test_this_tree_rejecting_what_is_published_fails_with_the_source_unchanged(self):
        # The published configuration has what a tightened validation no longer accepts; the source moved on.
        (self.published / "models" / "openai.json").write_text("too-old")
        report = self.run_gate()
        self.assertEqual(report.failed, ["aicc compat version 1: published configuration (aaaaaaaaa) accepted by the AICC of this tree"])
        self.assertEqual(len(report.passed), 3)

    def test_a_stale_lock_fails(self):
        (self.namespace.current / "stale").write_text("")
        report = self.run_gate()
        self.assertEqual(report.failed, ["aicc compat version 1: candidate"])

    def test_a_released_version_without_its_checker_never_falls_back_to_this_tree(self):
        frozen = self.namespace.frozen / "v1"
        self.source(frozen, None, {"openai": "ok"})
        self.source(self.namespace.current, 2, {"openai": "ok"})
        self.manifest(self.namespace.current, 2, "development")
        (self.namespace.current / "feed.published.json").unlink()
        self.record(frozen, 1)
        broken = {
            "manifest missing": lambda: None,
            "manifest in development": lambda: self.manifest(frozen, 1, "development"),
            "no checker for this platform": lambda: (frozen / "feed.checker.json").write_text(json.dumps({
                "namespace": "aicc", "compat_version": 1, "status": "frozen", "baseline": BASELINE,
                "binaries": {"macos-aarch64": {"url": "https://example.invalid/aicc", "sha256": "0" * 64}}})),
            "another sha256": lambda: self.manifest(frozen, 1, "frozen", sha256="1" * 64),
        }
        for name, arrange in broken.items():
            with self.subTest(name):
                (frozen / "feed.checker.json").unlink(missing_ok=True)
                self.log.unlink(missing_ok=True)
                arrange()
                report = self.run_gate()
                self.assertEqual(report.failed, ["aicc compat version 1: baseline checker"])
                # Only the version in development was checked, and nothing of version 1.
                self.assertEqual(report.passed, [
                    "aicc compat version 2: candidate accepted by the AICC of this tree (version in development)",
                    "aicc compat version 2: nothing published yet",
                ])
                self.assertTrue(all("/v2/" in call for call in self.calls()), self.calls())

        with mock.patch.object(gate, "download", side_effect=OSError("HTTP Error 404")):
            self.manifest(frozen, 1, "frozen")
            shutil.rmtree(self.cache, ignore_errors=True)
            report = self.run_gate()
        self.assertEqual(report.failed, ["aicc compat version 1: baseline checker"])

        self.manifest(frozen, 1, "frozen")
        report = self.run_gate()
        self.assertEqual(report.failed, [])
        self.assertEqual(len(report.passed), 4)

    def test_the_cached_checker_is_hashed_every_time(self):
        stream = self.stream()
        checker = gate.resolve_checker(stream, self.cache)
        self.assertEqual((checker.status, checker.baseline, self.fetched), ("frozen", BASELINE, 1))
        gate.resolve_checker(stream, self.cache)
        self.assertEqual(self.fetched, 1)
        checker.binary.write_text("#!/bin/sh\nexit 0\n")
        with self.assertRaisesRegex(gate.GateError, "sha256"):
            gate.resolve_checker(stream, self.cache)
        self.assertFalse(checker.binary.exists())

    def test_a_local_checker_is_used_only_with_the_pinned_sha256(self):
        other = self.root / "other"
        other.write_text("#!/bin/sh\nexit 0\n")
        gate.resolve_checker(self.stream(), self.cache, [other])
        self.assertEqual(self.fetched, 1)
        shutil.rmtree(self.cache)
        gate.resolve_checker(self.stream(), self.cache, [other, self.checker])
        self.assertEqual(self.fetched, 1)

    def test_a_manifest_has_to_be_the_one_of_its_version(self):
        for change in ({"compat_version": 2}, {"namespace": "other"}, {"status": "released"}, {"baseline": "e331d8d18"}, {"binaries": {}}):
            with self.subTest(change):
                self.manifest(self.namespace.current, 1, "frozen")
                path = self.namespace.current / "feed.checker.json"
                path.write_text(json.dumps({**json.loads(path.read_text()), **change}))
                with self.assertRaises(gate.GateError):
                    gate.load_checker_manifest(self.stream())

    def test_a_released_version_needs_its_publish_record(self):
        (self.namespace.current / "feed.published.json").unlink()
        report = self.run_gate()
        self.assertEqual(len(report.failed), 1)
        self.assertIn("feed.published.json is missing", report.failed[0])

    def test_frozen_directories_are_older_versions_named_after_them(self):
        self.source(self.namespace.current, 3, {"openai": "ok"})
        self.source(self.namespace.frozen / "v2", 2, {"openai": "ok"})
        self.source(self.namespace.frozen / "v1", None, {"openai": "ok"})
        self.assertEqual([s.compat_version for s in gate.streams_of(self.namespace)], [3, 1, 2])
        self.source(self.namespace.frozen / "v4", 4, {"openai": "ok"})
        with self.assertRaisesRegex(gate.GateError, "not older"):
            gate.streams_of(self.namespace)
        shutil.rmtree(self.namespace.frozen / "v4")
        self.source(self.namespace.frozen / "v2", 1, {"openai": "ok"})
        with self.assertRaisesRegex(gate.GateError, "must be named"):
            gate.streams_of(self.namespace)

    def test_the_snapshot_to_sign_has_to_be_what_this_tree_builds(self):
        folder = self.root / "stage"
        gate.Tools(config_feed=[sys.executable, str(self.root / "config_feed.py")]).config_feed(
            "build", str(self.namespace.current), "--channel", "stable", "--out", str(folder))
        report = self.run_gate("--candidate", str(folder))
        self.assertEqual(report.failed, [])
        self.assertEqual(len(report.passed), 7)

        (self.namespace.current / "models" / "claude.json").write_text("ok")
        report = self.run_gate("--candidate", str(folder))
        self.assertEqual(len(report.failed), 1)
        self.assertIn("is what this tree builds", report.failed[0])

        report = self.run_gate("--candidate", str(self.root / "empty"))
        self.assertEqual(len(report.failed), 1)
        self.assertIn("no snapshot to sign", report.failed[0])

    def test_freeze_copies_the_published_state_next_to_the_current_directory(self):
        self.manifest(self.namespace.current, 1, "provisional")
        tools = gate.Tools(config_feed=[sys.executable, str(self.root / "config_feed.py")])
        with self.assertRaisesRegex(gate.GateError, "provisional"):
            gate.freeze(self.args("freeze", "--skip-live"), tools)
        self.manifest(self.namespace.current, 1, "frozen")
        (self.namespace.current / "models" / "unpublished.json").write_text("ok")
        self.assertEqual(gate.freeze(self.args("freeze", "--skip-live"), tools), 0)
        frozen = self.namespace.frozen / "v1"
        self.assertEqual(sorted(path.name for path in frozen.iterdir()), ["feed.checker.json", "feed.layout.json", "feed.published.json", "models"])
        self.assertEqual([path.name for path in (frozen / "models").iterdir()], ["openai.json"])
        with self.assertRaises(gate.GateError):
            gate.freeze(self.args("freeze", "--skip-live"), tools)


if __name__ == "__main__":
    unittest.main()
