import hashlib
import importlib.util
import json
import os
import tarfile
import tempfile
import unittest
import urllib.error
from pathlib import Path
from unittest import mock

SPEC = importlib.util.spec_from_file_location("prepare_ext_tools", Path(__file__).resolve().parent.parent / "prepare_ext_tools.py")
tool = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(tool)


class PrepareExtToolsTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.out = self.root / "out"

    def payload(self, version="1.2.3", platform="linux-x86_64"):
        payload = self.root / "payload"
        (payload / "bin").mkdir(parents=True)
        (payload / "bin" / "tool").write_text("#!/bin/sh\n")
        (payload / "ext-manifest.json").write_text(json.dumps({"version": version, "platforms": [platform]}))
        return payload

    def test_a_local_payload_becomes_what_node_daemon_seeds_from(self):
        tool.from_local(self.out, self.payload(), "linux-x86_64")
        pin = json.loads((self.out / "ext_tools.json").read_text())
        self.assertEqual(pin["schema"], "buckyos.ext-tools/v1")
        entry = pin["packages"]["ext-core"]["platforms"]["linux-x86_64"]
        tar = self.out / entry["file"]
        self.assertEqual(entry["sha256"], "sha256:" + hashlib.sha256(tar.read_bytes()).hexdigest())
        with tarfile.open(tar) as archive:
            self.assertEqual(sorted(archive.getnames()), ["bin", "bin/tool", "ext-manifest.json"])
        self.assertTrue(tool.ready(self.out, "1.2.3", "linux-x86_64"))

    def test_ready_means_the_right_version_and_the_whole_file(self):
        self.assertFalse(tool.ready(self.out, "1.2.3", "linux-x86_64"), "nothing there")
        tool.from_local(self.out, self.payload(), "linux-x86_64")
        self.assertFalse(tool.ready(self.out, "9.9.9", "linux-x86_64"), "another version is pinned")
        self.assertFalse(tool.ready(self.out, "1.2.3", "windows-x86_64"), "another platform")
        self.assertTrue(tool.ready(self.out, None, "linux-x86_64"))
        tar = next(self.out.glob("*.tar.gz"))
        tar.write_bytes(tar.read_bytes()[:10])
        self.assertFalse(tool.ready(self.out, "1.2.3", "linux-x86_64"), "cut short")

    def test_a_release_is_downloaded_once_and_checked(self):
        source = self.root / "ext-core-1.2.3-linux-x86_64.tar.gz"
        source.write_bytes(b"payload")
        sha = "sha256:" + hashlib.sha256(b"payload").hexdigest()
        release = {"schema": "buckyos.ext-tools/v1", "packages": {"ext-core": {"version": "1.2.3", "pikg_digest": "sha256:pikg", "platforms": {
            "linux-x86_64": {"file": source.name, "sha256": sha, "size": 7, "path": "x.tar.gz"},
            "darwin-arm64": {"file": "other", "sha256": "sha256:0", "size": 1, "path": "y"},
        }}}}
        tool.fetch_json = lambda url: release
        downloads = []

        def download(url, dest, size, sha256):
            downloads.append(url)
            dest.write_bytes(b"payload")

        tool.download = download
        tool.pinned_version = lambda: "1.2.3"
        self.assertEqual(tool.main(["--out", str(self.out), "--platform", "linux-x86_64"]), 0)
        self.assertEqual(tool.main(["--out", str(self.out), "--platform", "linux-x86_64"]), 0)
        self.assertEqual(len(downloads), 1, "no download when the file is there")
        self.assertEqual(tool.main(["--out", str(self.out), "--platform", "linux-x86_64", "--force"]), 0)
        self.assertEqual(len(downloads), 2)
        pin = json.loads((self.out / "ext_tools.json").read_text())["packages"]["ext-core"]
        self.assertEqual(list(pin["platforms"]), ["linux-x86_64"], "the pin only says what is in the directory")
        self.assertEqual(pin["pikg_digest"], "sha256:pikg")

    def test_the_font_package_is_seeded_next_to_ext_core_and_without_it(self):
        tool.add_fonts(self.out, "linux-x86_64")
        pin = json.loads((self.out / "ext_tools.json").read_text())
        self.assertEqual(list(pin["packages"]), ["ext-fonts"], "ext-core could not be had: the fonts are seeded all the same")
        tool.from_local(self.out, self.payload(), "linux-x86_64")
        tool.add_fonts(self.out, "linux-x86_64")
        pin = json.loads((self.out / "ext_tools.json").read_text())
        self.assertEqual(sorted(pin["packages"]), ["ext-core", "ext-fonts"])
        fonts = pin["packages"]["ext-fonts"]
        entry = fonts["platforms"]["linux-x86_64"]
        tar = self.out / entry["file"]
        self.assertEqual(entry["sha256"], "sha256:" + hashlib.sha256(tar.read_bytes()).hexdigest())
        with tarfile.open(tar) as archive:
            self.assertIn("store/ext-fonts/fonts.conf", archive.getnames())
        self.assertEqual(fonts["manifest"]["provides"], [])
        tool.add_fonts(self.out, "linux-x86_64")
        again = json.loads((self.out / "ext_tools.json").read_text())["packages"]["ext-fonts"]["platforms"]["linux-x86_64"]
        self.assertEqual(again, entry, "the same bytes every time: node_daemon has nothing new to seed")
        self.assertEqual(len(list(self.out.glob("ext-fonts-*.tar.gz"))), 1)
        self.assertTrue(tool.ready(self.out, "1.2.3", "linux-x86_64"))

    def test_the_engine_package_is_seeded_beside_the_others_and_downloads_no_engine(self):
        tool.from_local(self.out, self.payload(), "linux-x86_64")
        tool.add_fonts(self.out, "linux-x86_64")
        tool.add_model_loader(self.out, "linux-x86_64")
        pin = json.loads((self.out / "ext_tools.json").read_text())
        self.assertEqual(sorted(pin["packages"]), ["ext-core", "ext-fonts", "ext-model-loader"])
        llm = pin["packages"]["ext-model-loader"]
        self.assertEqual(llm["app_id"], "ext-model-loader.buckyos.bns.did")
        self.assertEqual(llm["manifest"]["provides"], [])
        self.assertTrue(llm["manifest"]["online"] and all(not item["auto"] for item in llm["manifest"]["online"]))
        entry = llm["platforms"]["linux-x86_64"]
        tar = self.out / entry["file"]
        self.assertEqual(entry["sha256"], "sha256:" + hashlib.sha256(tar.read_bytes()).hexdigest())
        with tarfile.open(tar) as archive:
            names = archive.getnames()
        self.assertIn("store/ext-model-loader/NOTICE.md", names)
        self.assertIn("store/ext-model-loader/lib/libgomp.so.1", names, "Linux builds of llama.cpp load it")
        self.assertFalse([n for n in names if n.startswith("online")], "no engine in the seed")
        tool.add_model_loader(self.out, "linux-x86_64")
        again = json.loads((self.out / "ext_tools.json").read_text())["packages"]["ext-model-loader"]["platforms"]["linux-x86_64"]
        self.assertEqual(again, entry, "the same bytes every time")
        self.assertEqual(len(list(self.out.glob("ext-model-loader-*.tar.gz"))), 1)

    def test_an_engine_package_that_cannot_be_built_leaves_the_seed_there_was(self):
        tool.add_model_loader(self.out, "linux-x86_64")
        before = (self.out / "ext_tools.json").read_text()
        with tempfile.TemporaryDirectory() as cache, mock.patch.dict(os.environ, {"EXT_MODEL_LOADER_CACHE": cache}), \
                mock.patch("urllib.request.urlopen", side_effect=urllib.error.URLError("offline")):
            with self.assertRaises(urllib.error.URLError):
                tool.add_model_loader(self.out, "linux-x86_64")
        self.assertEqual((self.out / "ext_tools.json").read_text(), before)
        self.assertEqual(len(list(self.out.glob("ext-model-loader-*.tar.gz"))), 1)

    def test_packages_this_script_does_not_produce_leave_the_seed(self):
        # Windows: the engine package is built without a download.
        tool.from_local(self.out, self.payload(platform="windows-x86_64"), "windows-x86_64")
        pin_path = self.out / "ext_tools.json"
        pin = json.loads(pin_path.read_text())
        stale = "ext-other-1.0.0-windows-x86_64.tar.gz"
        pin["packages"]["ext-other"] = {"version": "1.0.0", "platforms": {"windows-x86_64": {"file": stale, "sha256": "sha256:0", "size": 3}}}
        pin_path.write_text(json.dumps(pin))
        (self.out / stale).write_bytes(b"old")
        (self.out / "ext-gone-2.0.0-windows-x86_64.tar.gz").write_bytes(b"old")
        core = pin["packages"]["ext-core"]["platforms"]["windows-x86_64"]["file"]
        with mock.patch.object(tool, "pinned_version", lambda: "1.2.3"), \
                mock.patch.object(tool, "fetch_json", side_effect=AssertionError("ext-core is here")):
            self.assertEqual(tool.main(["--out", str(self.out), "--platform", "windows-x86_64"]), 0)
        pin = json.loads(pin_path.read_text())
        self.assertEqual(sorted(pin["packages"]), ["ext-core", "ext-fonts", "ext-model-loader"], "ext-core's pin was kept, ext-other was not")
        tars = sorted(path.name for path in self.out.glob("*.tar.gz"))
        self.assertEqual(tars, sorted(entry["file"] for package in pin["packages"].values() for entry in package["platforms"].values()))
        self.assertIn(core, tars)

    def test_no_request_carries_the_default_user_agent(self):
        seen = []

        def urlopen(request, timeout):
            seen.append(request)
            raise OSError("stop")

        fresh = importlib.util.module_from_spec(SPEC)
        SPEC.loader.exec_module(fresh)
        with tempfile.TemporaryDirectory() as temp, mock.patch("urllib.request.urlopen", urlopen):
            with self.assertRaises(OSError):
                fresh.fetch_json("https://r2/x")
            with self.assertRaises(OSError):
                fresh.download("https://r2/x", Path(temp) / "x.tar.gz", 1, "sha256:x")
        self.assertEqual([r.get_header("User-agent") for r in seen], ["buckyos-ext-tools/1"] * 2)


if __name__ == "__main__":
    unittest.main()
