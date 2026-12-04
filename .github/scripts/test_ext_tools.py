import json
from pathlib import Path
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


def release(version="1.1.0", platforms=ext_tools.PLATFORMS, name="ext-core"):
    def entry(p):
        entry = {"file": f"{p}.tar.gz", "sha256": "sha256:" + "0" * 64, "size": 10, "path": f"ext-tools/{name}/{version}/{p}/0.tar.gz"}
        if name in ext_tools.WITH_SOURCES:
            entry["corresponding_source"] = {
                "file": f"{p}-corresponding-source.tar.gz", "sha256": "sha256:" + "1" * 64,
                "size": 20, "path": f"ext-tools/{name}/{version}/{p}/1.source.tar.gz",
                "manifest_sha256": "sha256:" + "2" * 64,
            }
        return entry
    return {"schema": ext_tools.SCHEMA, "packages": {name: {"version": version, "pikg_digest": "sha256:p", "platforms": {p: entry(p) for p in platforms}}}}


def head_of(url):
    return 20 if url.endswith(".source.tar.gz") else 10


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

        pin = ext_tools.resolve(versions, "https://r2", fetch=fetch, head=head)
        self.assertEqual(pin["schema"], ext_tools.SCHEMA)
        self.assertEqual({name: package["version"] for name, package in pin["packages"].items()}, versions)
        self.assertEqual(fetched, [f"https://r2/ext-tools/{name}/{version}/manifest.json" for name, version in versions.items()])
        self.assertEqual(pin["packages"]["ext-model-loader"]["platforms"]["windows-x86_64"]["url"], "https://r2/ext-tools/ext-model-loader/1.0.0/windows-x86_64/0.tar.gz")
        self.assertNotIn("corresponding_source", pin["packages"]["ext-fonts"]["platforms"]["linux-x86_64"], "a package of online items has no third-party build")
        self.assertEqual(len(heads), len(ext_tools.PLATFORMS) * 4, "ext-core's tars and sources, one tar each for ext-fonts and ext-model-loader")

    def test_a_package_without_its_release_fails_the_build_naming_it_and_its_workflow(self):
        versions = {"ext-core": "1.3.5", "ext-fonts": "1.0.0", "ext-model-loader": "1.0.0"}

        def fetch(url):
            name, version = url.split("/")[-3:-1]
            if name == "ext-model-loader":
                raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
            return release(version=version, name=name)

        with self.assertRaises(ext_tools.NotReleased) as raised:
            ext_tools.resolve(versions, "https://r2", fetch=fetch, head=head_of)
        self.assertEqual(str(raised.exception), "ext-model-loader 1.0.0 is not released: HTTP Error 404: Not Found. Publish it (ext-model-loader.yml) before pinning this version.")

        def fetch_none(url):
            raise urllib.error.URLError("down")

        with self.assertRaises(ext_tools.NotReleased) as raised:
            ext_tools.resolve(versions, "https://r2", fetch=fetch_none, head=head_of)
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

        def resolve(versions, base_url):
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
