import json
from pathlib import Path
import re
import sys
import tempfile
import unittest
from unittest import mock
import urllib.error

import ext_tools


class ScriptEncodingTest(unittest.TestCase):
    def test_related_scripts_are_ascii(self):
        paths = [ext_tools.ROOT / name for name in (
            "build_exttool",
            "src/tools/prepare_ext_tools.py",
            ".github/scripts/ext_tools.py",
            ".github/scripts/test_ext_tools.py",
            ".github/workflows/ext-core.yml",
            ".github/workflows/build-exttool.yml",
            "publish/exttool/ext-core/conda-env.yml",
        )]
        for directory in (ext_tools.EXT_CORE, *(ext_tools.EXT_CORE / name for name in (
            "smoke", "windows", "browser", "browser/test",
        ))):
            paths.extend(path for path in directory.iterdir()
                         if path.is_file() and path.suffix in (".py", ".sh", ".ps1", ".mjs", ".cmd", ".bat"))
        for path in paths:
            with self.subTest(path=str(path.relative_to(ext_tools.ROOT))):
                self.assertTrue(path.read_bytes().isascii(),
                                "Use ASCII script source and escapes for Unicode test data")


def manifest(*commands):
    return {"provides": [{"command": c} for c in commands]}


TABLE = """intro
**\u8868 B\uff1aext-core**

| \u547d\u4ee4 | \u5de5\u5177 | \u573a\u666f |
| --- | --- | --- |
| `ffmpeg`\u3001`ffprobe` | ffmpeg | x |
| `tesseract`\uff08\u542b `eng`\u3001`osd` \u6570\u636e\uff09 | tesseract | y |

**\u8868 C\uff1a\u5176\u5b83**
| `soffice` | z | z |
"""


class TableTest(unittest.TestCase):
    def test_the_real_files_agree(self):
        errors = ext_tools.check_table(
            ext_tools.TABLE_DOC.read_text(encoding="utf-8"),
            json.loads((ext_tools.EXT_CORE / "ext-manifest.json").read_text()),
            (ext_tools.EXT_CORE / "conda-env.yml").read_text(),
            (ext_tools.EXT_CORE / "sources.sha256").read_text(),
        )
        self.assertEqual(errors, [])

    def test_the_table_reads_the_command_column_of_table_b_only(self):
        self.assertEqual(ext_tools.table_commands(TABLE), {"ffmpeg", "ffprobe", "tesseract"})

    def test_a_difference_in_either_direction_is_reported(self):
        env = "\n".join(f"  - {tool}" for tool in ext_tools.CONDA_TOOLS)
        sources = "\n".join(f"abc  {prefix}1.0" for prefix in ext_tools.OFFICIAL_TOOLS.values())
        table = TABLE
        self.assertEqual(ext_tools.check_table(table, manifest("ffmpeg", "ffprobe", "tesseract"), env, sources), [])
        errors = ext_tools.check_table(table, manifest("ffmpeg", "tesseract", "magick"), env, sources)
        self.assertEqual(errors, ["table B lists `ffprobe`, ext-manifest.json does not provide it", "ext-manifest.json provides `magick`, table B does not list it"])
        errors = ext_tools.check_table(table, manifest("ffmpeg", "ffprobe", "tesseract"), "  - curl", sources)
        self.assertIn("conda-env.yml does not ask for ffmpeg", errors)
        errors = ext_tools.check_table(table, manifest("ffmpeg", "ffprobe", "tesseract"), env, "")
        self.assertIn("sources.sha256 pins nothing for pandoc", errors)


def online(version="1.2.3.4", into="chromium-77", sha="a" * 64, platforms=ext_tools.PLATFORMS):
    return {"provides": [], "online": [{"id": "chromium", "version": version, "platforms": {
        p: {"url": f"https://upstream.invalid/{version}/{p}.zip", "sha256": sha, "into": into} for p in platforms
    }}]}


class OnlineTest(unittest.TestCase):
    BUILD = "CHROMIUM_VERSION=1.2.3.4\nCHROMIUM_REVISION=77\n"
    SOURCES = "a" * 64 + "  chrome-for-testing-1.2.3.4-linux64.zip\n"

    def test_the_real_files_agree(self):
        errors = ext_tools.check_online(
            json.loads((ext_tools.EXT_CORE / "ext-manifest.json").read_text()),
            (ext_tools.EXT_CORE / "build.sh").read_text(encoding="utf-8"),
            (ext_tools.EXT_CORE / "sources.sha256").read_text(),
        )
        self.assertEqual(errors, [])

    def test_the_manifest_declares_what_the_build_checked(self):
        self.assertEqual(ext_tools.check_online(online(), self.BUILD, self.SOURCES), [])
        self.assertEqual(ext_tools.check_online({"provides": []}, self.BUILD, self.SOURCES), ["ext-manifest.json declares no online item `chromium`"])
        for manifest, message in (
            (online(version="1.2.3.5"), "online chromium is 1.2.3.5, build.sh checks 1.2.3.4"),
            (online(into="chromium-78"), "online chromium on linux-x86_64: not unpacked into chromium-77, where Playwright looks"),
            (online(sha="b" * 64), "online chromium on linux-x86_64: sources.sha256 does not pin the archive"),
            (online(platforms=ext_tools.PLATFORMS[:4]), "online chromium has nothing for windows-x86_64"),
        ):
            self.assertIn(message, ext_tools.check_online(manifest, self.BUILD, self.SOURCES))
        moved = online()
        moved["online"][0]["platforms"]["darwin-arm64"]["url"] = "https://upstream.invalid/1.2.3.3/darwin-arm64.zip"
        self.assertEqual(ext_tools.check_online(moved, self.BUILD, self.SOURCES), ["online chromium on darwin-arm64: the address is not of 1.2.3.4"])


PIKG = "sha256:" + "3" * 64


def release(version="1.1.0", platforms=ext_tools.PLATFORMS, name="ext-core"):
    """A release as the workflows publish it, of the tree's ext-manifest.json."""
    def entry(p):
        entry = {"file": f"{p}.tar.gz", "sha256": "sha256:" + "0" * 64, "size": 10, "path": f"ext-tools/{name}/{version}/{p}/0.tar.gz"}
        if ext_tools.WITH_SOURCES.get(name) == "platform":
            entry["corresponding_source"] = {
                "file": f"{p}-corresponding-source.tar.gz", "sha256": "sha256:" + "1" * 64,
                "size": 20, "path": f"ext-tools/{name}/{version}/{p}/1.source.tar.gz",
                "manifest_sha256": "sha256:" + "2" * 64,
            }
        return entry
    package = {"version": version, "manifest": ext_tools.repo_manifest(name), "pikg_digest": PIKG,
               "pikg": {"file": f"{name}-{version}.pikg", "sha256": PIKG, "size": 30, "path": f"ext-tools/{name}/{version}/{name}-{version}.pikg"},
               "platforms": {p: entry(p) for p in platforms}}
    if ext_tools.WITH_SOURCES.get(name) == "package":
        package["sources"] = [{"file": "gcc.tar.gz", "sha256": "sha256:" + "4" * 64, "size": 40,
                               "path": f"ext-tools/{name}/{version}/source/gcc.tar.gz", "for": "libgomp"}]
    return {"schema": ext_tools.SCHEMA, "packages": {name: package}}


def head_of(url):
    return 20 if url.endswith(".source.tar.gz") else 40 if "/source/" in url else 10


def engine_item(version="1.0.0", base_url="https://r2"):
    return {"schema_version": 1, "id": "ext-model-loader", "app_id": "ext-model-loader.buckyos.bns.did", "version": version,
            "url": f"{base_url}/ext-tools/ext-model-loader/{version}/ext-model-loader-{version}.pikg", "pikg_digest": PIKG,
            "platforms": list(ext_tools.PLATFORMS)}


class ResolveTest(unittest.TestCase):
    def test_a_release_gets_urls_and_every_tar_is_checked(self):
        heads = []

        def head(url):
            heads.append(url)
            return head_of(url)

        package = ext_tools.resolve_package("ext-core", "1.1.0", "https://r2", fetch=lambda url: release(), head=head)
        entry = package["platforms"]["darwin-arm64"]
        self.assertEqual(entry["url"], "https://r2/ext-tools/ext-core/1.1.0/darwin-arm64/0.tar.gz")
        self.assertEqual(entry["corresponding_source"]["url"], "https://r2/ext-tools/ext-core/1.1.0/darwin-arm64/1.source.tar.gz")
        self.assertEqual(len(heads), len(ext_tools.PLATFORMS) * 2)

    def test_a_release_that_is_not_all_there_fails_the_build(self):
        with self.assertRaisesRegex(ValueError, "no payload for windows-x86_64"):
            ext_tools.resolve_package("ext-core", "1.1.0", "https://r2", fetch=lambda url: release(platforms=ext_tools.PLATFORMS[:4]), head=head_of)
        with self.assertRaisesRegex(ValueError, "the release says"):
            ext_tools.resolve_package("ext-core", "1.1.0", "https://r2", fetch=lambda url: release(), head=lambda url: 9)
        with self.assertRaisesRegex(ValueError, "the release says 1.0.0"):
            ext_tools.resolve_package("ext-core", "1.1.0", "https://r2", fetch=lambda url: release(version="1.0.0"), head=head_of)
        elsewhere = release(version="1.0.0", name="ext-model-loader")
        elsewhere["packages"]["ext-model-loader"]["platforms"]["linux-x86_64"]["path"] = "ext-tools/ext-fonts/1.0.0/linux-x86_64/0.tar.gz"
        with self.assertRaisesRegex(ValueError, "linux-x86_64: invalid artifact path"):
            ext_tools.resolve_package("ext-model-loader", "1.0.0", "https://r2", fetch=lambda url: elsewhere, head=head_of)

    def test_sources_are_required_and_checked_before_accepting_a_release(self):
        for field, value, message in (
            ("corresponding_source", None, "no corresponding source archive"),
            ("manifest_sha256", "sha256:bad", "no valid source manifest checksum"),
            ("sha256", "", "invalid artifact checksum"),
            ("path", "../source.tar.gz", "invalid artifact path"),
            ("size", 0, "invalid artifact size"),
        ):
            with self.subTest(field=field):
                data = release()
                entry = data["packages"]["ext-core"]["platforms"][ext_tools.PLATFORMS[0]]
                if field == "corresponding_source":
                    entry[field] = value
                else:
                    entry["corresponding_source"][field] = value
                with self.assertRaisesRegex(ValueError, message):
                    ext_tools.resolve_package("ext-core", "1.1.0", "https://r2", fetch=lambda url: data, head=head_of)
        with self.assertRaisesRegex(ValueError, "10 bytes, the release says 20"):
            ext_tools.resolve_package("ext-core", "1.1.0", "https://r2", fetch=lambda url: release(), head=lambda url: 10)

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.item = Path(temp.name) / "ext-model-loader.engine_package.json"
        self.item.write_text(json.dumps(engine_item()))

    def test_every_seeded_package_is_pinned_in_one_file(self):
        versions = {"ext-core": "1.3.5", "ext-fonts": "1.0.0", "ext-model-loader": "1.0.0"}
        fetched, heads = [], []

        def fetch(url):
            fetched.append(url)
            name, version = url.split("/")[-3:-1]
            return release(version=version, name=name)

        def head(url):
            heads.append(url)
            return head_of(url)

        pin = ext_tools.resolve(versions, "https://r2", fetch=fetch, head=head, engine_package=self.item)
        self.assertEqual(pin["schema"], ext_tools.SCHEMA)
        self.assertEqual({name: package["version"] for name, package in pin["packages"].items()}, versions)
        self.assertEqual(fetched, [f"https://r2/ext-tools/{name}/{version}/manifest.json" for name, version in versions.items()])
        self.assertEqual(pin["packages"]["ext-model-loader"]["platforms"]["windows-x86_64"]["url"], "https://r2/ext-tools/ext-model-loader/1.0.0/windows-x86_64/0.tar.gz")
        self.assertNotIn("corresponding_source", pin["packages"]["ext-fonts"]["platforms"]["linux-x86_64"], "a package of online items has no third-party build")
        self.assertEqual(len(heads), len(ext_tools.PLATFORMS) * 4 + 1, "ext-core's tars and sources, one tar each for ext-fonts and ext-model-loader, and ext-model-loader's source")
        self.assertEqual(pin["packages"]["ext-model-loader"]["sources"][0]["url"], "https://r2/ext-tools/ext-model-loader/1.0.0/source/gcc.tar.gz")

    def test_a_package_without_its_release_fails_the_build_naming_it_and_its_workflow(self):
        versions = {"ext-core": "1.3.5", "ext-fonts": "1.0.0", "ext-model-loader": "1.0.0"}

        def fetch(url):
            name, version = url.split("/")[-3:-1]
            if name == "ext-model-loader":
                raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
            return release(version=version, name=name)

        with self.assertRaises(ext_tools.NotReleased) as raised:
            ext_tools.resolve(versions, "https://r2", fetch=fetch, head=head_of, engine_package=self.item)
        self.assertEqual(str(raised.exception), "ext-model-loader 1.0.0 is not released: HTTP Error 404: Not Found. Publish it (ext-model-loader.yml) before pinning this version.")

        def fetch_none(url):
            raise urllib.error.URLError("down")

        with self.assertRaises(ext_tools.NotReleased) as raised:
            ext_tools.resolve(versions, "https://r2", fetch=fetch_none, head=head_of, engine_package=self.item)
        self.assertEqual([line.split(" is not released")[0] for line in str(raised.exception).splitlines()], ["ext-core 1.3.5", "ext-fonts 1.0.0", "ext-model-loader 1.0.0"])

    def test_the_seeded_packages_are_in_the_tree_with_their_workflows(self):
        for name, workflow in ext_tools.SEEDED.items():
            with self.subTest(package=name):
                manifest = json.loads((ext_tools.EXTTOOL / name / "ext-manifest.json").read_text())
                self.assertEqual(manifest["id"], name)
                self.assertEqual(ext_tools.manifest_version(name), manifest["version"])
                self.assertEqual(manifest["platforms"], list(ext_tools.PLATFORMS))
                text = (ext_tools.ROOT / ".github" / "workflows" / workflow).read_text(encoding="utf-8")
                self.assertIn(f"ext-tools/{name}/", text, f"{workflow} mirrors {name} to R2")

    def test_the_command_line_pins_every_package_at_its_manifest_version(self):
        seen = []

        def resolve(versions, base_url, engine_package):
            seen.append(versions)
            return {"schema": ext_tools.SCHEMA, "packages": {}}

        with tempfile.TemporaryDirectory() as temp, mock.patch.object(ext_tools, "resolve", resolve):
            output = str(Path(temp) / "ext_tools.json")
            for argv in (["resolve", "--output", output], ["resolve", "--package", "ext-core", "--version", "1.3.5", "--output", output]):
                with mock.patch.object(sys, "argv", ["ext_tools.py", *argv]):
                    self.assertEqual(ext_tools.main(), 0)
            with mock.patch.object(sys, "argv", ["ext_tools.py", "resolve", "--version", "1.3.5", "--output", output]), \
                    mock.patch("sys.stderr"), self.assertRaises(SystemExit):
                ext_tools.main()
        self.assertEqual(seen, [{name: ext_tools.manifest_version(name) for name in ext_tools.SEEDED}, {"ext-core": "1.3.5"}])


class TreeTest(unittest.TestCase):
    """The release build-all pins is what the tree tests: the seed and DV use the tree's ext-manifest.json (O2)."""

    def test_a_release_of_another_manifest_fails_asking_for_a_new_version(self):
        for name in ("ext-core", "ext-fonts", "ext-model-loader"):
            item = ext_tools.repo_manifest(name)["online"][0]
            platform = sorted(item["platforms"])[0]
            for field, value in (("url", "https://elsewhere.invalid/x.zip"), ("sha256", "f" * 64), ("size_bytes", 1)):
                with self.subTest(package=name, field=field):
                    data = release(name=name)
                    data["packages"][name]["manifest"]["online"][0]["platforms"][platform][field] = value
                    with self.assertRaises(ext_tools.NotTheTree) as raised:
                        ext_tools.resolve_package(name, "1.1.0", "https://r2", fetch=lambda url: data, head=head_of)
                    self.assertIn(f"online {item['id']} on {platform}: {field} differs", str(raised.exception))
                    self.assertIn("A changed ext-manifest.json needs a new version", str(raised.exception))
        data = release(name="ext-model-loader")
        manifest = data["packages"]["ext-model-loader"]["manifest"]
        manifest["online"].pop()
        manifest["license"] = "other"
        with self.assertRaisesRegex(ext_tools.NotTheTree, r"online mlx-serve: only in the tree; license differs"):
            ext_tools.resolve_package("ext-model-loader", "1.1.0", "https://r2", fetch=lambda url: data, head=head_of)
        del data["packages"]["ext-model-loader"]["manifest"]
        with self.assertRaisesRegex(ext_tools.NotTheTree, "only in the tree"):
            ext_tools.resolve_package("ext-model-loader", "1.1.0", "https://r2", fetch=lambda url: data, head=head_of)

    def test_resolve_names_a_release_that_is_not_the_trees(self):
        def fetch(url):
            name, version = url.split("/")[-3:-1]
            data = release(version=version, name=name)
            if name == "ext-fonts":
                data["packages"][name]["manifest"]["version"] = "0.9.0"
            return data

        with tempfile.TemporaryDirectory() as temp:
            item = Path(temp) / "item.json"
            item.write_text(json.dumps(engine_item()))
            with self.assertRaises(ext_tools.NotReleased) as raised:
                ext_tools.resolve({"ext-fonts": "1.0.0"}, "https://r2", fetch=fetch, head=head_of, engine_package=item)
        self.assertEqual(str(raised.exception), "ext-fonts 1.0.0: the released ext-manifest.json is not the tree's (version differs). A changed ext-manifest.json needs a new version.")

    def test_the_trees_manifests_are_what_the_fake_releases_carry(self):
        for name in ext_tools.SEEDED:
            self.assertEqual(ext_tools.manifest_differences(ext_tools.repo_manifest(name), ext_tools.repo_manifest(name)), [])


class SourcesTest(unittest.TestCase):
    """ext-model-loader's Linux payloads carry libgomp: its release lists the corresponding source (O8)."""

    def test_ext_model_loader_needs_its_source_list(self):
        for change, message in (
            (lambda p: p.pop("sources"), "no corresponding source archives"),
            (lambda p: p.update(sources=[]), "no corresponding source archives"),
            (lambda p: p["sources"][0].pop("for"), "does not say what it is the source of"),
            (lambda p: p["sources"][0].update(path="ext-tools/ext-model-loader/1.1.0/linux-x86_64/gcc.tar.gz"), "invalid artifact path"),
            (lambda p: p["sources"][0].update(sha256="sha256:x"), "invalid artifact checksum"),
            (lambda p: p["sources"][0].update(size=41), "40 bytes, the release says 41"),
        ):
            with self.subTest(message=message):
                data = release(name="ext-model-loader")
                change(data["packages"]["ext-model-loader"])
                with self.assertRaisesRegex(ValueError, message):
                    ext_tools.resolve_package("ext-model-loader", "1.1.0", "https://r2", fetch=lambda url: data, head=head_of)

    def test_the_seeded_packages_with_third_party_builds(self):
        self.assertEqual(ext_tools.WITH_SOURCES, {"ext-core": "platform", "ext-model-loader": "package"})


class EnginePackageTest(unittest.TestCase):
    """The local-models feed item brings ext-model-loader to installed Zones: it names the release build-all pins (O12)."""

    def resolve(self, item):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "item.json"
            if item is not None:
                path.write_text(json.dumps(item))
            return ext_tools.resolve({"ext-model-loader": "1.0.0"}, "https://r2", head=head_of, engine_package=path,
                                     fetch=lambda url: release(version="1.0.0", name="ext-model-loader"))

    def test_the_item_names_the_release(self):
        self.assertEqual(self.resolve(engine_item())["packages"]["ext-model-loader"]["version"], "1.0.0")
        for change, message in (
            (lambda i: i.update(version="0.9.0"), "version is '0.9.0', the release has '1.0.0'"),
            (lambda i: i.update(pikg_digest="sha256:" + "5" * 64), "pikg_digest is"),
            (lambda i: i.update(url="https://elsewhere/x.pikg"), "url is"),
            (lambda i: i.update(platforms=["linux-x86_64"]), "platforms is"),
            (lambda i: i.update(id="ext-core"), "id is"),
        ):
            item = engine_item()
            change(item)
            with self.subTest(message=message), self.assertRaises(ext_tools.NotReleased) as raised:
                self.resolve(item)
            self.assertIn(message, str(raised.exception))
            self.assertIn("build.py feed-item", str(raised.exception))
        with self.assertRaisesRegex(ext_tools.NotReleased, "item.json is not ext-model-loader 1.0.0: there is none"):
            self.resolve(None)

    def test_the_trees_item_is_the_manifests_version(self):
        if ext_tools.ENGINE_PACKAGE_ITEM.is_file():
            item = json.loads(ext_tools.ENGINE_PACKAGE_ITEM.read_text())
            self.assertEqual(item["version"], ext_tools.manifest_version("ext-model-loader"))


class UnpublishedTest(unittest.TestCase):
    """A published version is never replaced: the publish job stops before R2 when the version is there (O7)."""

    def test_only_a_404_is_unpublished(self):
        def missing(url):
            raise urllib.error.HTTPError(url, 404, "Not Found", None, None)

        def broken(url):
            raise urllib.error.HTTPError(url, 500, "Server Error", None, None)

        self.assertFalse(ext_tools.on_r2("ext-model-loader", "1.0.1", "https://r2", fetch=missing))
        self.assertTrue(ext_tools.on_r2("ext-model-loader", "1.0.0", "https://r2", fetch=lambda url: {}))
        with self.assertRaises(urllib.error.HTTPError):
            ext_tools.on_r2("ext-model-loader", "1.0.0", "https://r2", fetch=broken)

    def test_the_command_fails_when_the_version_is_there(self):
        argv = ["ext_tools.py", "unpublished", "--package", "ext-model-loader", "--version", "1.0.0"]
        for there, code in ((True, 1), (False, 0)):
            with mock.patch.object(sys, "argv", argv), mock.patch.object(ext_tools, "on_r2", lambda *a: there), \
                    mock.patch("sys.stderr"):
                self.assertEqual(ext_tools.main(), code)

    def test_the_publish_job_checks_r2_before_it_uploads(self):
        text = (ext_tools.ROOT / ".github" / "workflows" / "ext-model-loader.yml").read_text(encoding="utf-8")
        self.assertLess(text.index("ext_tools.py unpublished --package ext-model-loader"), text.index("r2-upload-action"))
        self.assertLess(text.index("r2-upload-action"), text.index("build.py feed-item"))
        self.assertLess(text.index("build.py feed-item"), text.index("--engine-package"))

    def test_every_seeded_package_checks_r2_before_it_uploads(self):
        for name, text in release_workflows().items():
            with self.subTest(package=name):
                self.assertLess(text.index(f'ext_tools.py unpublished --package {name} --version "$VERSION"'),
                                text.index("r2-upload-action"))


def release_workflows():
    return {name: (ext_tools.ROOT / ".github" / "workflows" / workflow).read_text(encoding="utf-8")
            for name, workflow in ext_tools.SEEDED.items()}


class PackTest(unittest.TestCase):
    """Every seeded package is packed by one fixed buckyos CLI with the commit's time, so a version packs the same way."""

    def test_a_version_is_packed_the_same_way_every_time(self):
        pins = set()
        for name, text in release_workflows().items():
            with self.subTest(package=name):
                pin = re.search(r"\n  BUCKYOS_CLI: (buckyos@\d+\.\d+\.\d+)\n", text)
                self.assertIsNotNone(pin)
                pins.add(pin[1])
                self.assertNotIn("buckyos@latest", text)
                pack = text[text.index("\n  pikg:\n"):text.index("\n  publish:\n")]
                self.assertIn('export SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"', pack)
                self.assertEqual(pack.count('npx --yes "$BUCKYOS_CLI"'), 3)
        self.assertEqual(len(pins), 1, f"one buckyos CLI packs every package: {sorted(pins)}")


class RequestTest(unittest.TestCase):
    def test_no_request_carries_the_default_user_agent(self):
        seen = []

        def urlopen(request, timeout):
            seen.append(request)
            raise OSError("stop")

        with mock.patch("urllib.request.urlopen", urlopen):
            for call in (ext_tools.fetch_json, ext_tools.head_size):
                with self.assertRaises(OSError):
                    call("https://r2/x")
        self.assertEqual([r.get_header("User-agent") for r in seen], ["buckyos-ext-tools/1"] * 2)


if __name__ == "__main__":
    unittest.main()
