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


def engine_builds(text=None):
    """(platform, [online items], min_package) of every build of every engine in `ENGINES` that is shipped (a
    `test_only` engine's builds are not)."""
    text = text if text is not None else LOCAL_MODELS_RS.read_text(encoding="utf-8")
    engines = text[text.index("pub const ENGINES: &[EngineDesc] = &["):]
    engines = engines[: engines.index("\n];")]
    descs = re.findall(r"EngineDesc \{(.*?)\n    \},", engines, re.S)
    tables = []
    for desc in descs:
        table = re.search(r"builds: ([A-Z0-9_]+),", desc)
        test_only = re.search(r"test_only: (true|false),", desc)
        if table is None or test_only is None:
            raise ValueError(f"an engine without a build table or test_only: {desc[:80]}")
        if test_only.group(1) == "false":
            tables.append(table.group(1))
    consts = dict(re.findall(r'pub const ([A-Z0-9_]+): &str = "([^"]*)";', text))
    builds = []
    for table in tables:
        block = text[text.index(f"const {table}: &[EngineBuild] = &["):]
        block = block[: block.index("];")]
        for platform, items, min_package in re.findall(r'platform: "([^"]+)",[^}]*online_items: &\[([^\]]*)\],[^}]*min_package: ("[^"]*"|[A-Z0-9_]+)', block):
            builds.append((platform, re.findall(r'"([a-z0-9-]+)"', items), min_package.strip('"') if min_package.startswith('"') else consts[min_package]))
    if not builds:
        raise ValueError("no build in the engine table")
    return builds


def version_at_least(version, minimum):
    parts = lambda v: [int(p) for p in v.split(".")]
    have, want = parts(version), parts(minimum)
    width = max(len(have), len(want))
    return have + [0] * (width - len(have)) >= want + [0] * (width - len(want))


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
        for words in ("libgomp", "GCC Runtime Library Exception", "LICENSES/libgomp", "corresponding source"):
            self.assertIn(words, m["license"], "the license names what the Linux payloads carry besides the manifest")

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
        for platform, needed, min_package in engine_builds():
            self.assertTrue(version_at_least(self.manifest["version"], min_package),
                            f"{platform}: a build needs ext-model-loader {min_package}, the package is {self.manifest['version']}")
            for item in needed:
                used.add(item)
                self.assertIn(item, items, f"{platform}: the engine table needs {item}")
                self.assertIn(platform, items[item]["platforms"], f"{item} has nothing for {platform}")
        self.assertEqual(used, set(items), "every item is one some build needs")

    def test_every_shipped_engine_of_the_table_is_read(self):
        text = LOCAL_MODELS_RS.read_text(encoding="utf-8")
        builds = engine_builds(text)
        self.assertIn(("darwin-arm64", ["mlx-serve"], builds[0][2]), builds)
        self.assertFalse([b for b in builds if b[0] == "*"], "the test engine's builds are not shipped")
        # A third engine is read from ENGINES, whatever its table is called.
        anchor = "pub const ENGINES: &[EngineDesc] = &[\n"
        extra = text.replace(anchor, anchor + (
            "    EngineDesc {\n        id: \"x\",\n        builds: X_ENGINE_BUILDS,\n        test_only: false,\n    },\n"))
        extra = extra.replace("pub const ENGINES", (
            "const X_ENGINE_BUILDS: &[EngineBuild] = &[\n"
            "    EngineBuild { id: \"linux-x86_64-cpu\", platform: \"linux-x86_64\", backend: BACKEND_CPU, online_items: &[\"x-cpu\"], "
            "min_driver: None, min_os: None, min_package: \"9.0.0\" },\n];\n\npub const ENGINES"))
        self.assertIn(("linux-x86_64", ["x-cpu"], "9.0.0"), engine_builds(extra))
        self.assertFalse(version_at_least("1.0.0", "9.0.0"))
        self.assertTrue(version_at_least("1.10", "1.9.3"))


class FeedItemTests(unittest.TestCase):
    """The local-models feed item of a published version: how installed Zones get it (O12)."""

    def release(self, version="1.0.1"):
        digest = "sha256:" + "a" * 64
        return {"schema": build.SCHEMA, "packages": {"ext-model-loader": {
            "version": version, "manifest": build.manifest(), "pikg_digest": digest,
            "pikg": {"file": f"ext-model-loader-{version}.pikg", "sha256": digest, "size": 10, "path": f"ext-tools/ext-model-loader/{version}/ext-model-loader-{version}.pikg"},
            "platforms": {p: {} for p in PLATFORMS}, "sources": [],
        }}}

    def test_the_item_names_the_published_pikg(self):
        item = build.feed_item(self.release(), "1.0.1", "https://r2.example/")
        self.assertEqual(item, {
            "schema_version": 1, "id": "ext-model-loader", "app_id": "ext-model-loader.buckyos.bns.did", "version": "1.0.1",
            "url": "https://r2.example/ext-tools/ext-model-loader/1.0.1/ext-model-loader-1.0.1.pikg",
            "pikg_digest": "sha256:" + "a" * 64, "platforms": PLATFORMS,
        })
        with self.assertRaisesRegex(SystemExit, "of 1.0.1, not 1.0.2"):
            build.feed_item(self.release(), "1.0.2", "https://r2.example")
        broken = self.release()
        broken["packages"]["ext-model-loader"]["pikg_digest"] = "sha256:" + "b" * 64
        with self.assertRaisesRegex(SystemExit, "no .pikg with its digest"):
            build.feed_item(broken, "1.0.1", "https://r2.example")

    def test_the_command_writes_the_item_from_r2(self):
        seen = []

        def fetch_release(version, base_url):
            seen.append((version, base_url))
            return self.release(version)

        with tempfile.TemporaryDirectory() as temp, mock.patch.object(build, "fetch_release", fetch_release):
            out = Path(temp) / "engine_packages" / "ext-model-loader.engine_package.json"
            self.assertEqual(build.main(["feed-item", "--version", "1.0.1", "--out", str(out)]), 0)
            text = out.read_text()
        self.assertTrue(text.endswith("}\n"))
        self.assertEqual(json.loads(text)["version"], "1.0.1")
        self.assertEqual(seen, [("1.0.1", build.BASE_URL)])
        self.assertEqual(build.FEED_ITEM, ROOT / "src/frame/local_models/model_apps/engine_packages/ext-model-loader.engine_package.json")


class WorkflowTests(unittest.TestCase):
    def test_a_change_to_the_engine_code_runs_the_checks(self):
        text = (ROOT / ".github" / "workflows" / "ext-model-loader.yml").read_text(encoding="utf-8")
        trigger = text[text.index("  pull_request:"):text.index("\npermissions:")]
        for path in ("publish/exttool/ext-model-loader/**", "src/kernel/buckyos-api/src/local_models.rs",
                     "src/kernel/node_daemon/src/model_runtime/**"):
            self.assertIn(f"'{path}'", trigger)

    def test_a_version_is_packed_the_same_way_every_time(self):
        text = (ROOT / ".github" / "workflows" / "ext-model-loader.yml").read_text(encoding="utf-8")
        self.assertRegex(text, r"\n  BUCKYOS_CLI: buckyos@\d+\.\d+\.\d+\n")
        self.assertNotIn("buckyos@latest", text)
        pack = text[text.index("\n  pikg:\n"):text.index("\n  publish:\n")]
        self.assertIn('export SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"', pack)
        self.assertEqual(pack.count('npx --yes "$BUCKYOS_CLI"'), 3)

    def test_a_pushed_tag_is_released_as_it_is(self):
        text = (ROOT / ".github" / "workflows" / "ext-model-loader.yml").read_text(encoding="utf-8")
        self.assertIn('if [[ "$GITHUB_REF" == refs/tags/* ]]; then where=(--verify-tag); else where=(--target "$GITHUB_SHA"); fi', text)
        self.assertIn('gh release create "ext-model-loader-v$VERSION" "${where[@]}"', text)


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
