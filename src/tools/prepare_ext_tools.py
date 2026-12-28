#!/usr/bin/env python3
"""The seed payloads of ext-core, ext-fonts and ext-model-loader for this machine: rootfs/bin/ext-tools/ (ExtTools TODO section 3.10, T2d).

node_daemon unpacks them into $BUCKYOS_ROOT/tools the first time, on a developer's machine as on an installed one. This
script only gets the files there, and ext-core only when it is not there yet:

  prepare_ext_tools.py                    the version publish/exttool/ext-core/ext-manifest.json pins, from R2
  prepare_ext_tools.py --latest           the newest release instead
  prepare_ext_tools.py --force            download again
  prepare_ext_tools.py --local <payload>  package a payload built by publish/exttool/ext-core/build.sh; start.py
                                          then has node_daemon seed it in place of an ext-core an earlier seed put
                                          there (not of one the Zone asked for)

ext-fonts, the font package, carries no font (its fonts are online items an administrator downloads), so it is built
here from publish/exttool/ext-fonts every time, whichever way ext-core came or did not. So is ext-model-loader, the model loader
of local models (inference engines, no model), from publish/exttool/ext-model-loader: its builds are online items a node downloads when it needs one.
On Linux it carries libgomp, which its build downloads from Ubuntu's archive once.

Packages this script does not produce leave the pin and the directory, their tars with them.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import platform as host_platform
import re
import shutil
import sys
import tarfile
import tempfile
import urllib.error
import urllib.request
from pathlib import Path

SRC_DIR = Path(__file__).resolve().parent.parent
MANIFEST = SRC_DIR.parent / "publish" / "exttool" / "ext-core" / "ext-manifest.json"
FONTS_BUILD = SRC_DIR.parent / "publish" / "exttool" / "ext-fonts" / "build.py"
MODEL_LOADER_BUILD = SRC_DIR.parent / "publish" / "exttool" / "ext-model-loader" / "build.py"
DEFAULT_OUT = SRC_DIR / "rootfs" / "bin" / "ext-tools"
PIN_FILE = "ext_tools.json"
PIN_SCHEMA = "buckyos.ext-tools/v1"
PACKAGES = ("ext-core", "ext-fonts", "ext-model-loader")
R2_BASE = os.environ.get("BUCKYOS_EXT_TOOLS_BASE_URL", "https://buckyos-installer.tbudr.top")
LATEST_URL = os.environ.get("BUCKYOS_EXT_TOOLS_LATEST_URL", f"{R2_BASE}/ext-tools/ext-core/latest.json")


def current_platform() -> str:
    machine = host_platform.machine().lower()
    arch = {"amd64": "x86_64", "x86_64": "x86_64", "arm64": "aarch64", "aarch64": "aarch64"}.get(machine)
    if arch is None:
        raise SystemExit(f"no extension packages for {machine}")
    if sys.platform == "win32":
        return "windows-x86_64"
    if sys.platform == "darwin":
        return "darwin-arm64" if arch == "aarch64" else "darwin-x86_64"
    return f"linux-{arch}"


def pinned_version() -> str:
    return json.loads(MANIFEST.read_text())["version"]


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return f"sha256:{digest.hexdigest()}"


def ready(out: Path, version: str | None, platform: str) -> bool:
    """Is the tar of this platform here, whole, and of the wanted version (`None`: any)?"""
    try:
        pin = json.loads((out / PIN_FILE).read_text())
        package = pin["packages"]["ext-core"]
        entry = package["platforms"][platform]
    except (OSError, ValueError, KeyError):
        return False
    if version is not None and package.get("version") != version:
        return False
    tar = out / entry["file"]
    return tar.is_file() and tar.stat().st_size == entry["size"]


def app_id_of(app_json: Path) -> str:
    """The AppId of a package's AppDoc DID (`did:bns:<name>` -> `<name>.bns.did`), recorded so a seed names its publisher."""
    did = json.loads(app_json.read_text())["did"]
    method, _, name = did.removeprefix("did:").partition(":")
    return f"{name}.{method}.did"


def write_pin(out: Path, release: dict, platform: str, tar_name: str) -> None:
    """Only this machine's platform: the pin says what is in the directory, not what the release has."""
    package = dict(release["packages"]["ext-core"])
    package["platforms"] = {platform: {**package["platforms"][platform], "file": tar_name}}
    (out / PIN_FILE).write_text(json.dumps({"schema": PIN_SCHEMA, "packages": {"ext-core": package}}, indent=2) + "\n")


def request_of(url: str) -> urllib.request.Request:
    # The host is behind Cloudflare, which refuses urllib's default User-Agent (403, error 1010).
    return urllib.request.Request(url, headers={"Cache-Control": "no-cache", "User-Agent": "buckyos-ext-tools/1"})


def fetch_json(url: str) -> dict:
    with urllib.request.urlopen(request_of(url), timeout=60) as response:
        return json.loads(response.read())


def download(url: str, dest: Path, size: int, sha256: str) -> None:
    temp = dest.with_suffix(dest.suffix + ".part")
    with urllib.request.urlopen(request_of(url), timeout=600) as response, temp.open("wb") as handle:
        while True:
            block = response.read(1024 * 1024)
            if not block:
                break
            handle.write(block)
    if temp.stat().st_size != size or sha256_of(temp) != sha256:
        temp.unlink()
        raise SystemExit(f"{url}: not the file the release lists (size or sha256 differs)")
    temp.replace(dest)


def from_release(out: Path, version: str, platform: str) -> None:
    release = fetch_json(f"{R2_BASE}/ext-tools/ext-core/{version}/manifest.json")
    entry = release["packages"]["ext-core"]["platforms"].get(platform)
    if entry is None:
        raise SystemExit(f"ext-core {version} has no payload for {platform}")
    out.mkdir(parents=True, exist_ok=True)
    for old in out.glob("ext-core-*.tar.gz"):
        old.unlink()
    print(f"Downloading ext-core {version} for {platform} ({entry['size'] // (1024 * 1024)} MiB)", flush=True)
    download(f"{R2_BASE}/{entry['path']}", out / entry["file"], entry["size"], entry["sha256"])
    write_pin(out, release, platform, entry["file"])


def from_local(out: Path, payload: Path, platform: str) -> None:
    manifest = json.loads((payload / "ext-manifest.json").read_text())
    if platform not in manifest["platforms"]:
        raise SystemExit(f"{payload} does not list {platform}")
    out.mkdir(parents=True, exist_ok=True)
    for old in out.glob("ext-core-*.tar.gz"):
        old.unlink()
    name = f"ext-core-{manifest['version']}-{platform}.tar.gz"
    with tarfile.open(out / name, "w:gz", compresslevel=6) as archive:
        for child in sorted(payload.iterdir()):
            archive.add(child, arcname=child.name)
    entry = {"file": name, "sha256": sha256_of(out / name), "size": (out / name).stat().st_size}
    release = {"packages": {"ext-core": {"version": manifest["version"], "app_id": app_id_of(MANIFEST.parent / "dapp_meta" / "app.json"), "manifest": manifest, "platforms": {platform: entry}}}}
    write_pin(out, release, platform, name)
    print(f"{out / name}: {entry['size'] // (1024 * 1024)} MiB, {entry['sha256']}")


def add_fonts(out: Path, platform: str, build_script: Path = FONTS_BUILD) -> None:
    """ext-fonts next to whatever ext-core the pin has, also when this one could not be had: the same bytes every time."""
    spec = importlib.util.spec_from_file_location("ext_fonts_build", build_script)
    fonts = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(fonts)
    manifest = fonts.manifest()
    out.mkdir(parents=True, exist_ok=True)
    pin = json.loads((out / PIN_FILE).read_text()) if (out / PIN_FILE).is_file() else {"schema": PIN_SCHEMA, "packages": {}}
    pin["packages"].pop("ext-fonts", None)
    for old in out.glob("ext-fonts-*.tar.gz"):
        old.unlink()
    if platform in manifest["platforms"]:
        name = fonts.tar_name(manifest["version"], platform)
        with tempfile.TemporaryDirectory() as temporary:
            payload = Path(temporary) / platform
            fonts.write_payload(payload, platform)
            fonts.write_tar(payload, out / name)
        entry = {"file": name, "sha256": sha256_of(out / name), "size": (out / name).stat().st_size}
        pin["packages"]["ext-fonts"] = {"version": manifest["version"], "app_id": app_id_of(build_script.parent / "dapp_meta" / "app.json"), "manifest": manifest, "platforms": {platform: entry}}
    (out / PIN_FILE).write_text(json.dumps(pin, indent=2) + "\n")


def add_model_loader(out: Path, platform: str, build_script: Path = MODEL_LOADER_BUILD) -> None:
    """ext-model-loader, the model loader of local models (inference engines, no model), the way ext-fonts is seeded: its engine builds are online items."""
    spec = importlib.util.spec_from_file_location("ext_model_loader_build", build_script)
    llm = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(llm)
    manifest = llm.manifest()
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temporary:
        # Built before the seed there was goes: a build that cannot download libgomp leaves it.
        built = None
        if platform in manifest["platforms"]:
            name = llm.tar_name(manifest["version"], platform)
            payload = Path(temporary) / platform
            llm.write_payload(payload, platform)
            built = Path(temporary) / name
            llm.write_tar(payload, built)
        pin = json.loads((out / PIN_FILE).read_text()) if (out / PIN_FILE).is_file() else {"schema": PIN_SCHEMA, "packages": {}}
        pin["packages"].pop("ext-model-loader", None)
        for old in out.glob("ext-model-loader-*.tar.gz"):
            old.unlink()
        if built:
            shutil.move(built, out / name)
            entry = {"file": name, "sha256": sha256_of(out / name), "size": (out / name).stat().st_size}
            pin["packages"]["ext-model-loader"] = {"version": manifest["version"], "app_id": app_id_of(build_script.parent / "dapp_meta" / "app.json"), "manifest": manifest, "platforms": {platform: entry}}
    (out / PIN_FILE).write_text(json.dumps(pin, indent=2) + "\n")


def drop_others(out: Path) -> None:
    """Drop the pin entries and tars of packages this script does not produce: the directory is filled incrementally,
    and node_daemon seeds whatever the pin names."""
    pin_path = out / PIN_FILE
    if pin_path.is_file():
        pin = json.loads(pin_path.read_text())
        others = [name for name in pin["packages"] if name not in PACKAGES]
        for name in others:
            del pin["packages"][name]
        if others:
            pin_path.write_text(json.dumps(pin, indent=2) + "\n")
    for tar in out.glob("*.tar.gz"):
        if not any(re.match(rf"{re.escape(name)}-\d", tar.name) for name in PACKAGES):
            tar.unlink()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--latest", action="store_true")
    parser.add_argument("--force", action="store_true")
    parser.add_argument("--local", type=Path)
    parser.add_argument("--platform", default=None)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    args = parser.parse_args(argv)
    platform = args.platform or current_platform()
    status = prepare_core(args, platform)
    drop_others(args.out)
    add_fonts(args.out, platform)
    try:
        add_model_loader(args.out, platform)
    except (urllib.error.URLError, OSError, ValueError) as error:
        print(f"ext-model-loader for {platform} could not be built: {error}", file=sys.stderr)
        return 1
    return status


def prepare_core(args: argparse.Namespace, platform: str) -> int:
    if args.local:
        from_local(args.out, args.local, platform)
        return 0
    version = fetch_json(LATEST_URL)["version"] if args.latest else pinned_version()
    if not args.force and ready(args.out, version, platform):
        return 0
    # A seed image built on a developer's machine takes what that machine already prepared.
    if not args.force and args.out != DEFAULT_OUT and ready(DEFAULT_OUT, version, platform):
        args.out.mkdir(parents=True, exist_ok=True)
        pin = json.loads((DEFAULT_OUT / PIN_FILE).read_text())
        shutil.copy2(DEFAULT_OUT / pin["packages"]["ext-core"]["platforms"][platform]["file"], args.out)
        shutil.copy2(DEFAULT_OUT / PIN_FILE, args.out)
        return 0
    try:
        from_release(args.out, version, platform)
    except (urllib.error.URLError, OSError, ValueError) as error:
        print(f"ext-core {version} for {platform} is not available: {error}", file=sys.stderr)
        print("Build it with publish/exttool/ext-core/build.sh and pass the payload with --local.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
