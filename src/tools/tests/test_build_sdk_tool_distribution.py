import importlib.util
import hashlib
import json
import os
import tarfile
import tempfile
import unittest
from pathlib import Path, PurePosixPath
from types import SimpleNamespace
from unittest import mock


SCRIPT_PATH = Path(__file__).resolve().parents[1] / "build_sdk_tool_distribution.py"
SPEC = importlib.util.spec_from_file_location("build_sdk_tool_distribution", SCRIPT_PATH)
MODULE = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(MODULE)


class WindowsOrderedPath:
    def __init__(self, actual: Path, relative: str) -> None:
        self.actual = actual
        self.relative = relative

    def __lt__(self, other: "WindowsOrderedPath") -> bool:
        return self.relative.casefold() < other.relative.casefold()

    def is_file(self) -> bool:
        return self.actual.is_file()

    def relative_to(self, _root: object) -> PurePosixPath:
        return PurePosixPath(self.relative)

    def open(self, *args, **kwargs):
        return self.actual.open(*args, **kwargs)

    def stat(self):
        return self.actual.stat()


class PackageRoot:
    def __init__(self, files: list[WindowsOrderedPath]) -> None:
        self.files = files

    def rglob(self, _pattern: str) -> list[WindowsOrderedPath]:
        return self.files


class PackageFileManifestTests(unittest.TestCase):
    def test_manifest_ignores_native_windows_path_order(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            temporary_root = Path(temporary)
            source_files = []
            for index, relative in enumerate(("cli/main.ts", "LICENSE", "README.md")):
                actual = temporary_root / str(index)
                actual.write_text(relative, encoding="utf-8")
                source_files.append(WindowsOrderedPath(actual, relative))
            package_root = PackageRoot(source_files)

            manifest = MODULE.package_file_manifest(package_root)

        self.assertEqual(
            [item["path"] for item in manifest],
            ["LICENSE", "README.md", "cli/main.ts"],
        )

    def _test_build_does_not_modify_committed_launchers(self, *, windows: bool, posix_allows: str = "HOME,BUCKYOS_ROOT,BUCKYOS_EXTTOOL_DIR") -> None:
        with tempfile.TemporaryDirectory() as temporary:
            temporary_root = Path(temporary)
            package_root = temporary_root / "package"
            package_files = {
                "LICENSE": "license",
                "dist/node.mjs": "export {};",
                "dist/owner-extensions/object_extensions.toml": '[[objects]]\nprofile="profile.json"\n[objects.actions.who]\nscript="who.mjs"',
                "dist/owner-extensions/profile.json": "{}",
                "dist/owner-extensions/who.mjs": "export default () => ({});",
                "cli/main.ts": "export {};",
                "cli/system_bootstrap.ts": "export {};",
                "cli/system_launcher.ts": "export {};",
                "cli/runtime/host.ts": "export const TOOL_ENVIRONMENT_NAMES = [\n  'HOME',\n  'BUCKYOS_ROOT',\n  // a comment\n  'BUCKYOS_EXTTOOL_DIR',\n] as const\n",
                "package.json": json.dumps({"name": "buckyos", "version": "1.2.3"}),
            }
            for relative, content in package_files.items():
                path = package_root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")

            artifact = temporary_root / "buckyos.tgz"
            with tarfile.open(artifact, "w:gz") as archive:
                for path in sorted(package_root.rglob("*")):
                    if path.is_file():
                        archive.add(path, arcname=f"package/{path.relative_to(package_root).as_posix()}")

            npm_files = MODULE.package_file_manifest(package_root)
            npm_files_sha256 = hashlib.sha256(
                json.dumps(npm_files, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
            ).hexdigest()
            release = {
                "schema_version": 1,
                "buckyos_version": "0.6.0",
                "build_id": "test",
                "tool_version": "1.2.3",
                "sdk_version": "1.2.3",
                "npm_tarball_sha256": "test",
                "npm_integrity": "test",
                "npm_files_sha256": npm_files_sha256,
                "npm_files": npm_files,
                "deno_version": "2.9.6",
                "deno_sha256": "test",
                "sbom_sha256": "test",
                "protocol_version": "1",
                "capability_range": "buckyos.tool.v1",
            }
            release_manifest = temporary_root / "release.json"
            release_manifest.write_text(json.dumps(release), encoding="utf-8")
            deno = temporary_root / ("deno.exe" if windows else "deno")
            deno.write_bytes(b"deno")
            sbom = temporary_root / "sbom.json"
            sbom.write_text("{}", encoding="utf-8")

            rootfs = temporary_root / "rootfs"
            bin_dir = rootfs / "bin"
            bin_dir.mkdir(parents=True)
            posix_launcher = bin_dir / "buckyos"
            windows_launcher = bin_dir / "buckyos.cmd"
            posix_text = f'#!/bin/sh\nexec "$DENO" run --no-prompt --allow-env="{posix_allows}" "$TOOL/cli/system_bootstrap.ts" "$@"\n'.encode()
            windows_text = b'@echo off\r\n"%DENO%" run --no-prompt --allow-env="HOME,BUCKYOS_ROOT,BUCKYOS_EXTTOOL_DIR" "%TOOL%\\cli\\system_bootstrap.ts" %*\r\n'
            posix_launcher.write_bytes(posix_text)
            windows_launcher.write_bytes(windows_text)

            args = SimpleNamespace(
                artifact=artifact,
                deno=deno,
                sbom=sbom,
                release_manifest=release_manifest,
                deno_version="2.9.6",
                rootfs=rootfs,
                windows=windows,
            )
            with mock.patch.object(MODULE, "verify_artifacts"):
                MODULE.build(args)

            self.assertEqual(posix_launcher.read_bytes(), posix_text)
            self.assertEqual(windows_launcher.read_bytes(), windows_text)
            self.assertTrue((rootfs / "libexec" / "buckyos-tool" / "distribution.json").is_file())
            runtime_name = "deno.exe" if windows else "deno"
            runtime_path = rootfs / "libexec" / "buckyos-tool" / "runtime" / runtime_name
            self.assertTrue(runtime_path.is_file())
            if not windows:
                self.assertTrue(runtime_path.stat().st_mode & 0o100)

    def test_windows_build_does_not_modify_committed_launchers(self) -> None:
        self._test_build_does_not_modify_committed_launchers(windows=True)

    def test_posix_build_does_not_modify_committed_launchers(self) -> None:
        self._test_build_does_not_modify_committed_launchers(windows=False)

    def test_a_name_the_tool_reads_and_a_launcher_does_not_allow_stops_the_build(self) -> None:
        # Deno would stop every command of the tool (NotCapable) at the first read of that name.
        with self.assertRaisesRegex(ValueError, r"bin/buckyos does not allow BUCKYOS_EXTTOOL_DIR\. Add them"):
            self._test_build_does_not_modify_committed_launchers(windows=False, posix_allows="HOME,BUCKYOS_ROOT")

    def test_the_committed_launchers_allow_what_the_tool_reads(self) -> None:
        websdk_host = Path(__file__).resolve().parents[4] / "buckyos-websdk" / "cli" / "runtime" / "host.ts"
        if not websdk_host.is_file():
            self.skipTest("no buckyos-websdk checkout next to this repository")
        with tempfile.TemporaryDirectory() as temporary:
            staging = Path(temporary)
            (staging / "cli" / "runtime").mkdir(parents=True)
            (staging / "cli" / "runtime" / "host.ts").write_text(websdk_host.read_text(encoding="utf-8"), encoding="utf-8")
            self.assertEqual(MODULE.launcher_environment_gaps(staging, SCRIPT_PATH.parents[1] / "rootfs"), [])

    @unittest.skipIf(os.name == "nt", "directory symlinks can require privileges on Windows")
    def test_posix_build_with_symlinked_temp_directory(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            temp_dir = Path(temporary).resolve() / "temp"
            temp_dir.mkdir()
            link = temp_dir.with_name("temp-link")
            link.symlink_to(temp_dir, target_is_directory=True)
            with mock.patch.object(tempfile, "tempdir", str(link)):
                self._test_build_does_not_modify_committed_launchers(windows=False)


if __name__ == "__main__":
    unittest.main()
