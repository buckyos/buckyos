import hashlib
import json
from pathlib import Path
import re
import sys
import tarfile
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(HERE))
import build

PLATFORMS = ["linux-x86_64", "linux-aarch64", "darwin-arm64", "darwin-x86_64", "windows-x86_64"]
LOCAL_MODELS_RS = ROOT / "src" / "kernel" / "buckyos-api" / "src" / "local_models.rs"


def llama_builds():
    """(platform, [online items]) of every llama.cpp build in the engine table."""
    text = LOCAL_MODELS_RS.read_text(encoding="utf-8")
    block = text[text.index("const LLAMA_BUILDS"):]
    block = block[: block.index("];")]
    return [(platform, re.findall(r'"([a-z0-9-]+)"', items)) for platform, items in re.findall(r'platform: "([^"]+)",[^}]*online_items: &\[([^\]]*)\]', block)]


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.manifest = build.manifest()

    def test_a_package_of_online_items_that_are_engine_builds(self):
        m = self.manifest
        self.assertEqual(m["schema"], "buckyos.ext_tools/1")
        self.assertEqual(m["id"], "ext-llm")
        self.assertEqual(m["provides"], [], "no command: what it gives is engine builds")
        self.assertEqual(m["platforms"], PLATFORMS)
        app = json.loads((HERE / "dapp_meta" / "app.json").read_text())
        pikg = json.loads((HERE / "dapp_meta" / "pikg.json").read_text())
        self.assertEqual(app["version"], m["version"])
        self.assertEqual(app["name"], m["id"])
        self.assertEqual(pikg["pikg_file"], f"ext-llm-{m['version']}.pikg")

    def test_every_build_comes_from_the_pinned_llama_cpp_release_and_lands_in_bin(self):
        for item in self.manifest["online"]:
            with self.subTest(item=item["id"]):
                self.assertFalse(item["auto"], "nothing is downloaded without a model or an administrator asking")
                self.assertEqual(item["version"], "b12774")
                for platform, source in item["platforms"].items():
                    self.assertIn(platform, PLATFORMS)
                    self.assertRegex(source["url"], r"^https://github\.com/ggml-org/llama\.cpp/releases/download/b12774/[^/]+\.(zip|tar\.gz)$")
                    self.assertEqual(source["format"], "zip" if source["url"].endswith(".zip") else "tar.gz")
                    self.assertRegex(source["sha256"], r"^[0-9a-f]{64}$")
                    self.assertGreater(source["size_bytes"], 0)
                    if source["format"] == "zip":
                        self.assertEqual(source.get("into"), "bin")
                        self.assertNotIn("rename", source)
                    else:
                        self.assertEqual([to for _, to in source["rename"]], ["bin"])
                self.assertIn("neither carries nor redistributes", item["license"])

    def test_the_engine_table_and_the_package_name_the_same_items(self):
        items = {item["id"]: item for item in self.manifest["online"]}
        used = set()
        for platform, needed in llama_builds():
            for item in needed:
                used.add(item)
                self.assertIn(item, items, f"{platform}: the engine table needs {item}")
                self.assertIn(platform, items[item]["platforms"], f"{item} has nothing for {platform}")
        self.assertEqual(used, set(items), "every item is one some build needs")


class PayloadTests(unittest.TestCase):
    def test_a_payload_is_the_manifest_and_a_notice_the_same_bytes_every_time(self):
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            digests = []
            for run in ("a", "b"):
                build.main(["--out", str(temp / run / "payload"), "--dist", str(temp / run / "dist"), "--archive"])
                tar = temp / run / "dist" / build.tar_name(build.manifest()["version"], "linux-x86_64")
                digests.append(hashlib.sha256(tar.read_bytes()).hexdigest())
            self.assertEqual(digests[0], digests[1])
            with tarfile.open(tar) as archive:
                self.assertEqual(sorted(archive.getnames()), ["ext-manifest.json", "store", "store/ext-llm", "store/ext-llm/NOTICE.md"])
            notice = (temp / "a" / "payload" / "darwin-arm64" / "store" / "ext-llm" / "NOTICE.md").read_text()
            self.assertIn("llama-metal", notice)
            self.assertNotIn("llama-cuda13", notice, "a platform's notice lists only its own builds")


if __name__ == "__main__":
    unittest.main()
