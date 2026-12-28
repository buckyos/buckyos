#!/usr/bin/env python3
"""Stage a Windows x64 Lite development node without running target executables."""
import argparse
import hashlib
import io
import json
import mmap
import os
from pathlib import Path, PureWindowsPath
import re
import runpy
import shutil
import subprocess
import sys
import tarfile
import tempfile
from types import SimpleNamespace

import yaml

REPO = Path(__file__).resolve().parents[3]
TOOLS = REPO / "src/tools"
DEFAULT_DENO = REPO / "publish/exttool/ext-core/payload/windows-x86_64/store/ext-core/deno/deno.exe"


def require_x64(path: Path, *, min_stack: int = 0) -> None:
    with path.open("rb") as f:
        if f.read(2) == b"MZ":
            f.seek(60)
            f.seek(int.from_bytes(f.read(4), "little"))
            if f.read(6) == b"PE\0\0\x64\x86":
                if min_stack:
                    f.seek(18, os.SEEK_CUR)
                    optional = f.read(80)
                    if optional[:2] != b"\x0b\x02" or int.from_bytes(optional[72:80], "little") < min_stack:
                        raise ValueError(f"Insufficient Windows dev stack in {path}. Rebuild with build-node.")
                return
    raise ValueError(f"Expected a Windows x64 PE file: {path}")


def deno_version(path: Path, declared: str | None) -> str:
    require_x64(path)
    with path.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as data:
        pos = data.rfind("FileVersion\0".encode("utf-16le"))
        found = re.search(r"\d+\.\d+\.\d+", data[pos:pos + 96].decode("utf-16le", "ignore")) if pos >= 0 else None
    if declared and found and declared != found.group():
        raise ValueError(f"Deno version mismatch: {declared} vs {found.group()}")
    if not declared and not found:
        raise ValueError("Missing Deno version resource, pass --deno-version")
    return declared or found.group()


def check_asset(path: Path) -> None:
    name = path.name.lower()
    if (name.startswith(".env") or name in {".git", ".npmrc", ".ssh", "node_modules", "node_identity.json",
                                           "start_config.json", "devenv.json", "host_account.json"}
            or path.suffix.lower() in {".key", ".pem", ".pfx", ".p12", ".log", ".db", ".sqlite", ".sqlite3"}):
        raise ValueError(f"Unexpected entry in static assets: {path}")


def copy_static(src: Path, dst: Path) -> None:
    check_asset(src)
    if src.is_symlink():
        raise ValueError(f"Unexpected entry in static assets: {src}")
    if src.is_dir():
        for item in src.iterdir():
            copy_static(item, dst / item.name)
    else:
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dst)


def copy_templates(templates: Path, root: Path, allowed: list[str]) -> None:
    archive = subprocess.check_output(["git", "archive", "--format=tar", "HEAD", "."], cwd=templates)
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        for entry in tar:
            path = entry.name
            if not entry.isfile() or path.endswith(".sh") or path.startswith(("logs/", "security/", "local/")):
                continue
            if path == "bin/xcall" or (path.startswith("data/") and not Path(path).name.startswith("readme")):
                continue
            if path.startswith("storage/") and path != "storage/named_store.json":
                continue
            if any(path == d or (d.endswith("/") and path.startswith(d)) for d in allowed):
                tar.extract(entry, root, filter="data")


def component(src: Path, binaries: Path, name: str, root: Path, assets: Path | None = None) -> None:
    project = yaml.safe_load((src / "bucky_project.yaml").read_text(encoding="utf-8"))
    app = project["apps"][name]
    templates = src / app["rootfs"]
    modules = app["modules"]
    paths = [*modules.values(), *app.get("data_paths", [])]
    for dest in paths:
        path = PureWindowsPath(dest)
        if not path.parts or path.anchor or ".." in path.parts or "\\" in dest:
            raise ValueError(f"Unsafe install path: {dest}")
        if dest.endswith("/"):
            (root / dest).mkdir(parents=True, exist_ok=True)
    copy_templates(templates, root, [*paths, "bin/buckyos.cmd", "bin/xcall.cmd"])
    assets = (assets or templates).resolve()
    for key, dest in modules.items():
        spec = project["modules"].get(key, {})
        if spec.get("type") == "rust":
            if not re.fullmatch(r"[\w-]+", key):
                raise ValueError(f"Invalid executable name: {key}")
            binary = binaries / f"{key}.exe"
            require_x64(binary)
            target = root / dest / binary.name if dest.endswith("/") else root / (dest + ".exe")
            shutil.copyfile(binary, target)
        elif spec.get("type") == "web" or spec.get("format") == "pikg" or key == "buckyos-agent":
            if (assets / dest).resolve() != assets / dest:
                raise ValueError(f"Unexpected link in static assets: {dest}")
            copy_static(assets / dest, root / dest)
            if spec.get("type") == "web" and dest.endswith("/") and not (root / dest / "index.html").is_file():
                raise ValueError(f"Missing web entry point in {dest}")


def pack_websdk(websdk: Path, work: Path) -> tuple[Path, str]:
    packed, = json.loads(subprocess.check_output([
        "npm", "pack", "--json", "--offline", "--ignore-scripts", "--no-update-notifier",
        "--cache", work / "npm-cache", "--pack-destination", work,
    ], cwd=websdk))
    return work / Path(packed["filename"]).name, packed["integrity"]


def build_sdk(args: argparse.Namespace, root: Path, work: Path, commit: str) -> None:
    version = deno_version(args.deno_exe, args.deno_version)
    sdk = SimpleNamespace(**runpy.run_path(str(TOOLS / "prepare_sdk_tool_distribution.py")))
    artifact, integrity = pack_websdk(args.websdk, work)
    files, pkg = sdk.npm_file_manifest(artifact)
    if pkg["name"] != "buckyos" or "dist/provision.mjs" not in {f["path"] for f in files}:
        raise ValueError("Expected a built buckyos-websdk checkout including dist/provision.mjs")
    sbom = work / "sbom.cdx.json"
    sdk.write_json(sbom, sdk.create_sbom(artifact, pkg["name"], pkg["version"], args.deno_exe, version))
    manifest = work / "release.json"
    sdk.write_json(manifest, dict(
        schema_version=1, buckyos_version=(args.source / "VERSION").read_text().strip(),
        build_id=f"{commit}:win32:amd64:dev", tool_version=pkg["version"], sdk_version=pkg["version"],
        npm_tarball_sha256=sdk.digest(artifact), npm_integrity=integrity, npm_files=files,
        npm_files_sha256=hashlib.sha256(json.dumps(files, separators=(",", ":"), ensure_ascii=False).encode()).hexdigest(),
        deno_version=version, deno_sha256=sdk.digest(args.deno_exe), sbom_sha256=sdk.digest(sbom),
        protocol_version="1", capability_range="buckyos.tool.v1",
    ))
    subprocess.run([sys.executable, TOOLS / "build_sdk_tool_distribution.py", "--windows",
                    "--deno", args.deno_exe, "--deno-version", version, "--rootfs", root,
                    "--artifact", artifact, "--release-manifest", manifest, "--sbom", sbom], check=True)
    (root / "bin/buckyos").unlink()
    print(f"WebSDK {pkg['version']}, Windows Deno {version}")


def launcher(src: Path, root: Path) -> None:
    dev = root / "dev"
    for name in ("make_config.ts", "devenv_config.ts", "product/lite.json"):
        copy_static(src / name, dev / name)
    imports = {"buckyos/provision": "../libexec/buckyos-tool/dist/provision.mjs"}
    (dev / "deno.json").write_text(json.dumps({"imports": imports}))
    script = r"""@echo off
setlocal
cd /d "%~dp0" || exit /b 1
set "BUCKYOS_ROOT=%CD%"
set "BUCKYOS_SECURITY_ROOT="
set "BUCKYOS_IDENTITY_ROOT="
set "DENO_DIR=%CD%\dev\deno-cache"
set "DENO_NO_UPDATE_CHECK=1"
set "RUST_MIN_STACK=8388608"
if exist dev\configured goto run
if exist etc\node_identity.json exit /b 1
libexec\buckyos-tool\runtime\deno.exe run -A --cached-only --no-lock --config dev\deno.json dev\make_config.ts dev --edition lite --rootfs "%CD%" --env_root "%CD%\dev\seed"
if errorlevel 1 exit /b 1
echo lite>dev\configured
:run
bin\node-daemon\node_daemon.exe --enable_active
exit /b %errorlevel%
"""
    (root / "start-dev.cmd").write_text(script, encoding="ascii", newline="\r\n")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=REPO / "src")
    parser.add_argument("--gateway-src", type=Path, default=REPO.parent / "cyfs-gateway/src")
    parser.add_argument("--websdk", type=Path, default=REPO.parent / "buckyos-websdk")
    parser.add_argument("--assets", type=Path, help="Web, PIKG and buckyos-agent tree (default: SOURCE/rootfs)")
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--gateway-bin-dir", type=Path, help="Defaults to --bin-dir")
    parser.add_argument("--deno-exe", type=Path, default=os.environ.get("BUCKYOS_WINDEV_DENO") or DEFAULT_DENO)
    parser.add_argument("--deno-version", help="e.g. 2.9.2, defaults to the PE version resource")
    parser.add_argument("--out", type=Path, required=True, help="New directory outside source trees")
    args = parser.parse_args(None if argv is None else list(map(str, argv)))
    out = args.out.resolve()
    inputs = (args.source, args.gateway_src, args.websdk, args.assets)
    if args.out.is_symlink() or out.exists() or any(p and out.is_relative_to(p.resolve()) for p in inputs):
        parser.error("--out must be a new directory outside source trees")
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        work = Path(tmp)
        root = work / "root"
        component(args.source, args.bin_dir, "buckyos", root, args.assets)
        component(args.gateway_src, args.gateway_bin_dir or args.bin_dir, "cyfs-gateway", root)
        prepare = runpy.run_path(str(TOOLS / "prepare_licenses.py"))["prepare"]
        record = prepare(root / "licenses/buckyos", repository=args.source.resolve().parent)
        build_sdk(args, root, work, record["commit"])
        launcher(args.source, root)
        for path in root.rglob("*"):
            check_asset(path)
            if path.is_file():
                with path.open("rb") as f:
                    if f.read(4) == b"\x7fELF":
                        raise ValueError(f"Linux binary in Windows tree: {path}")
        root.rename(out)
    print(f"Staged Windows Lite at {out}")


if __name__ == "__main__":
    main()
