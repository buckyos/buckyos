import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(HERE))
import build

PLATFORMS = ["linux-x86_64", "linux-aarch64", "darwin-arm64", "darwin-x86_64", "windows-x86_64"]
LOCAL_MODELS_RS = ROOT / "src" / "kernel" / "buckyos-api" / "src" / "local_models.rs"


def engine_builds():
    """(platform, [online items]) of every build in the engine table: llama.cpp's and mlx-serve's (the test engine's
    builds are not shipped)."""
    text = LOCAL_MODELS_RS.read_text(encoding="utf-8")
    builds = []
    for table in ("const LLAMA_BUILDS", "const MLX_BUILDS"):
        block = text[text.index(table):]
        block = block[: block.index("];")]
        builds += [(platform, re.findall(r'"([a-z0-9-]+)"', items)) for platform, items in re.findall(r'platform: "([^"]+)",[^}]*online_items: &\[([^\]]*)\]', block)]
    return builds


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.manifest = build.manifest()

    def test_a_package_of_online_items_that_are_engine_builds(self):
        m = self.manifest
        self.assertEqual(m["schema"], "buckyos.ext_tools/1")
        self.assertEqual(m["id"], "ext-model-loader")
        self.assertEqual(m["provides"], [], "no command: what it gives is engine builds")
        self.assertEqual(m["platforms"], PLATFORMS)
        app = json.loads((HERE / "dapp_meta" / "app.json").read_text())
        pikg = json.loads((HERE / "dapp_meta" / "pikg.json").read_text())
        self.assertEqual(app["version"], m["version"])
        self.assertEqual(app["name"], m["id"])
        self.assertEqual(pikg["pikg_file"], f"ext-model-loader-{m['version']}.pikg")

    def test_every_build_comes_from_its_pinned_upstream_release_and_lands_in_bin(self):
        # The engine, its pinned release and where that release is: mlx-serve is the MLX engine (Apple Silicon only),
        # every other item is a build of llama.cpp or a runtime a CUDA build needs.
        upstream = {"mlx-serve": ("v26.11.4", "ddalcu/mlx-serve")}
        for item in self.manifest["online"]:
            with self.subTest(item=item["id"]):
                self.assertFalse(item["auto"], "nothing is downloaded without a model or an administrator asking")
                version, repo = upstream.get(item["id"], ("b12774", "ggml-org/llama.cpp"))
                self.assertEqual(item["version"], version)
                if item["id"] == "mlx-serve":
                    self.assertEqual(list(item["platforms"]), ["darwin-arm64"], "MLX runs on Apple Silicon only")
                for platform, source in item["platforms"].items():
                    self.assertIn(platform, PLATFORMS)
                    self.assertRegex(source["url"], rf"^https://github\.com/{re.escape(repo)}/releases/download/{re.escape(version)}/[^/]+\.(zip|tar\.gz)$")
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
        for platform, needed in engine_builds():
            for item in needed:
                used.add(item)
                self.assertIn(item, items, f"{platform}: the engine table needs {item}")
                self.assertIn(platform, items[item]["platforms"], f"{item} has nothing for {platform}")
        self.assertEqual(used, set(items), "every item is one some build needs")


class EngineCheckTests(unittest.TestCase):
    """engine_check.py starts each engine as node_daemon does: every flag it passes is one the launcher passes."""

    def flags(self, engine):
        import engine_check

        class Args:
            binary, model, mmproj, ctx_size, cpu, device, lib_dir = "bin", "model", "mmproj", 4096, True, None, ["/t/store/ext-model-loader/lib"]

        with tempfile.TemporaryDirectory() as home:
            command, env = engine_check.engine_command(engine, Args, 1234, "key", Path(home))
        return {a for a in command if a.startswith("--")}, env

    def test_the_lib_dirs_go_in_front_of_the_library_path(self):
        for engine in ("llama", "mlx"):
            _, env = self.flags(engine)
            var = "PATH" if os.name == "nt" else "DYLD_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH"
            self.assertTrue(env[var].startswith("/t/store/ext-model-loader/lib"), env[var])

    def test_the_command_lines_are_node_daemons(self):
        runtime = ROOT / "src" / "kernel" / "node_daemon" / "src" / "model_runtime"
        sources = {"llama": (runtime / "engine.rs").read_text(encoding="utf-8"), "mlx": (runtime / "mlx.rs").read_text(encoding="utf-8")}
        for engine, source in sources.items():
            flags, env = self.flags(engine)
            launcher = set(re.findall(r'"(--[a-z-]+)"', source))
            with self.subTest(engine=engine):
                self.assertEqual(flags - launcher, set(), "flags node_daemon does not pass")
                if engine == "mlx":
                    # `--version` is the launcher's probe of the engine, not part of serving a model.
                    self.assertEqual(launcher - flags - {"--version"}, set(), "flags node_daemon passes and the check does not")
                    self.assertIn('pub(crate) const MLX_KEY_ENV: &str = "BUCKYOS_ENGINE_KEY"', source)
                    self.assertEqual(env["HF_HUB_OFFLINE"], "1")


class PayloadTests(unittest.TestCase):
    def test_a_payload_is_the_manifest_a_notice_and_on_linux_libgomp_the_same_bytes_every_time(self):
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            version = build.manifest()["version"]
            digests = []
            for run in ("a", "b"):
                build.main(["--out", str(temp / run / "payload"), "--dist", str(temp / run / "dist"), "--archive"])
                digests.append([hashlib.sha256((temp / run / "dist" / build.tar_name(version, p)).read_bytes()).hexdigest() for p in PLATFORMS])
            self.assertEqual(digests[0], digests[1])
            self.assertEqual(len(set(digests[0])), len(PLATFORMS), "no two platforms have one digest")
            with tarfile.open(temp / "a" / "dist" / build.tar_name(version, "darwin-arm64")) as archive:
                self.assertEqual(sorted(archive.getnames()), ["ext-manifest.json", "store", "store/ext-model-loader", "store/ext-model-loader/NOTICE.md"])
            with tarfile.open(temp / "a" / "dist" / build.tar_name(version, "linux-x86_64")) as archive:
                self.assertEqual(sorted(archive.getnames()), [
                    "ext-manifest.json", "store", "store/ext-model-loader", "store/ext-model-loader/LICENSES", "store/ext-model-loader/LICENSES/libgomp",
                    "store/ext-model-loader/LICENSES/libgomp/COPYING.RUNTIME", "store/ext-model-loader/LICENSES/libgomp/COPYING3",
                    "store/ext-model-loader/NOTICE.md", "store/ext-model-loader/lib", "store/ext-model-loader/lib/libgomp.so.1",
                ])
            payload = temp / "a" / "payload"
            for platform, machine in (("linux-x86_64", 62), ("linux-aarch64", 183)):
                lib = (payload / platform / "store" / "ext-model-loader" / "lib" / "libgomp.so.1").read_bytes()
                self.assertEqual(lib[:4], b"\x7fELF")
                self.assertEqual(int.from_bytes(lib[18:20], "little"), machine, f"{platform}: the ELF is for its CPU")
                self.assertIn(b"libgomp.so.1\x00", lib, "the soname llama.cpp's libraries ask for")
                notice = (payload / platform / "store" / "ext-model-loader" / "NOTICE.md").read_text()
                self.assertIn("GCC Runtime Library Exception", notice)
                self.assertIn(f"{build.R2}/{version}/source/gcc-10_10.5.0.orig.tar.gz", notice)
            notice = (payload / "darwin-arm64" / "store" / "ext-model-loader" / "NOTICE.md").read_text()
            self.assertIn("llama-metal", notice)
            self.assertNotIn("llama-cuda13", notice, "a platform's notice lists only its own builds")
            self.assertNotIn("libgomp", notice)

            # The source (84 MB) is not downloaded here: its pins are checked by the next test, the release by CI.
            def fetch(url, sha256):
                (temp / "source").mkdir(exist_ok=True)
                fake = temp / "source" / url.rsplit("/", 1)[-1]
                fake.write_bytes(b"source")
                return fake

            with mock.patch.object(build, "fetch", fetch):
                build.main(["release", "--dist", str(temp / "a" / "dist")])
            package = json.loads((temp / "a" / "dist" / "manifest.json").read_text())["packages"]["ext-model-loader"]
            self.assertEqual([s["file"] for s in package["sources"]], [s["url"].rsplit("/", 1)[-1] for s in build.GOMP_SOURCE])
            for source in package["sources"]:
                self.assertTrue((temp / "a" / "dist" / source["file"]).is_file())
                self.assertEqual(source["path"], f"ext-tools/ext-model-loader/{version}/source/{source['file']}")

    def test_the_published_source_is_what_the_source_package_names(self):
        dsc, *files = build.GOMP_SOURCE
        text = build.fetch(dsc["url"], dsc["sha256"]).read_text()
        block = text.split("Checksums-Sha256:")[1].split("\n\n")[0]
        listed = {name: sha for sha, _, name in re.findall(r"^ ([0-9a-f]{64}) (\d+) (\S+)$", block, re.M)}
        self.assertEqual(listed, {f["url"].rsplit("/", 1)[-1]: f["sha256"] for f in files})
        self.assertIn("Source: gcc-10", text)
        self.assertIn("Version: 10.5.0-1ubuntu1~20.04", text)
        for gomp in build.GOMP.values():
            self.assertIn("_10.5.0-1ubuntu1~20.04_", gomp["url"], "the binaries are of that source package")


if __name__ == "__main__":
    unittest.main()
