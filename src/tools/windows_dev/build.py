"""Cross-build a Windows x64 BuckyOS Lite development ZIP on Linux."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import zipfile

import yaml

if __package__:
    from . import stage
else:
    import stage


TOOLS = Path(__file__).resolve().parent
REPO = TOOLS.parents[2]
GATEWAY = REPO.parent / "cyfs-gateway"
SDK = REPO.parent / "buckyos-websdk"
CLIENT = REPO.parent / "BuckyOSApp"
CACHE = Path(os.environ.get("BUCKYOS_WINDEV_DIR", REPO / ".win-dev")).expanduser().resolve()
TARGET = "x86_64-pc-windows-msvc"
BIN = CACHE / "target" / TARGET / "debug"
APP = CACHE / "app-target" / TARGET / "debug"
EXT = REPO / "publish/exttool/ext-core"


def modules(repo, project):
    config = yaml.safe_load((repo / "src/bucky_project.yaml").read_text(encoding="utf-8"))
    result = {}
    for key, path in config["apps"][project]["modules"].items():
        spec = config["modules"].get(key, {})
        if spec.get("type") == "rust":
            output = path + (key if path.endswith("/") else "") + ".exe"
            result[key] = (spec["name"], output)
    return result


def run(label, *cmd, cwd=REPO):
    log = CACHE / "logs" / (label + ".log")
    print(f"Building {label}  →  {log}", flush=True)
    with log.open("w") as f:
        result = subprocess.run(cmd, cwd=cwd, stdout=f, stderr=subprocess.STDOUT)
    if result.returncode:
        print("\n".join(log.read_text(errors="replace").splitlines()[-30:]), file=sys.stderr)
        raise SystemExit(f"{label} failed, see {log}")


def windows_deno(work, prepare=False):
    override = os.environ.get("BUCKYOS_WINDEV_DENO")
    local = stage.DEFAULT_DENO
    if override or local.is_file():
        deno = Path(override).expanduser().resolve() if override else local
    else:
        manifest = json.loads((EXT / "official-sources.json").read_text())
        component = next(c for c in manifest["components"] if c["name"] == "deno")
        binary = component["binaries"]["windows-x86_64"]
        compliance = runpy.run_path(str(EXT / "compliance.py"))
        archive = compliance["download"]([binary["url"]], binary["sha256"],
                                         CACHE / "cache/downloads", offline=not prepare)
        deno = work / "deno.exe"
        with zipfile.ZipFile(archive) as z, z.open(binary["archive_member"]) as src, deno.open("wb") as out:
            shutil.copyfileobj(src, out)
    stage.require_x64(deno)
    return deno


def prepare(args, work):
    flags = ["--accept-ms-license"] if args.accept_ms_license else []
    run("toolchain", TOOLS / "bootstrap.sh", *flags)
    windows_deno(work, prepare=True)
    run("sdk-install", "pnpm", "install", "--frozen-lockfile", cwd=SDK)
    run("sdk", "pnpm", "run", "build", cwd=SDK)
    if CLIENT.is_dir():
        run("client-install", "pnpm", "install", "--lockfile=false", cwd=CLIENT)
    run("web-install", sys.executable, TOOLS / "assets.py", "--prepare")


def build_app(work):
    app = work / "client"
    for directory, entries in (
        ("", ("public", "LICENSE", "NOTICE", "src", "index.html", "vite.config.ts",
              "package.json", "tsconfig.json", "tsconfig.node.json")),
        ("src-tauri", ("Cargo.toml", "Cargo.lock", "tauri.conf.json", "build.rs", "capabilities",
                       "icons", "permissions", "src", "LICENSE", "NOTICE")),
    ):
        (app / directory).mkdir()
        for entry in entries:
            src = CLIENT / directory / entry
            dest = app / directory / entry
            if src.is_dir():
                shutil.copytree(src, dest)
            else:
                shutil.copyfile(src, dest)
    (app / ".buckyos").symlink_to(REPO)
    deps = app / "node_modules"
    deps.mkdir()
    for path in (CLIENT / "node_modules").iterdir():
        if not path.name.startswith(".") or path.name == ".bin":
            (deps / path.name).symlink_to(path)
    run("client-tsc", deps / ".bin/tsc", cwd=app)
    run("client-web", deps / ".bin/vite", "build", cwd=app)
    run("client", TOOLS / "build-app", cwd=app / "src-tauri")


def copy_app(root):
    app = root / "BuckyOSApp"
    app.mkdir()
    shutil.copyfile(APP / "buckyosapp.exe", app / "buckyosapp.exe")
    shutil.copytree(APP / "licenses", app / "licenses")


def write_archive(root, output):
    archive = root.parent / output.name
    seen = set()
    binaries = 0
    with zipfile.ZipFile(archive, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=2) as z:
        for path in sorted(root.rglob("*")):
            rel = path.relative_to(root).as_posix()
            if path.is_symlink() or rel.casefold() in seen:
                raise ValueError(f"Unsafe or duplicate archive entry {rel}")
            seen.add(rel.casefold())
            if path.suffix.lower() == ".exe":
                stack = 16 * 1024 * 1024 if path.name in {"scheduler.exe", "node_daemon.exe"} else 0
                stage.require_x64(path, min_stack=stack)
                binaries += 1
            z.write(path, rel)
    with zipfile.ZipFile(archive) as z:
        bad = z.testzip()
        if bad:
            raise ValueError(f"Bad ZIP entry {bad}")
    with archive.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    checksum = archive.with_suffix(".zip.sha256")
    checksum.write_text(f"{digest}  {output.name}\n")
    archive.replace(output)
    checksum.replace(output.with_suffix(".zip.sha256"))
    print(f"{output}  ({output.stat().st_size / 2**20:.1f} MiB, Windows x64 executables: {binaries})\nSHA256 {digest}")


def build(args, work, services, gateway):
    only = args.only
    root = work / "root"
    if not only:
        deno = windows_deno(work)
    if not args.stage_only:
        for label, script, group in (("services", "build-node", services), ("gateway", "build-gateway", gateway)):
            if not only or only in group:
                packages = [group[only][0]] if only else [p for p, _ in group.values()]
                run(label, TOOLS / script, *(v for p in packages for v in ("-p", p)))
        if only == "app" or (not only and CLIENT.is_dir()):
            build_app(work)
    if only:
        root.mkdir()
        if only == "app":
            copy_app(root)
        else:
            dest = root / (services | gateway)[only][1]
            if not dest.resolve().is_relative_to(root):
                raise ValueError(f"Unsafe destination {dest}")
            dest.parent.mkdir(parents=True)
            shutil.copyfile(BIN / (only + ".exe"), dest)
        return write_archive(root, args.out / f"patch-{only}.zip")

    assets = CACHE / "assets-dev"
    if not args.stage_only:
        with tempfile.TemporaryDirectory(dir=CACHE) as temp:
            fresh = Path(temp) / "assets"
            run("web", sys.executable, TOOLS / "assets.py", "--out", fresh,
                *(["--refresh-systest"] if args.refresh_systest else []))
            if assets.exists():
                assets.rename(Path(temp) / "previous-assets")
            fresh.rename(assets)
    stage.main(["--out", str(root), "--bin-dir", str(BIN), "--assets", str(assets), "--deno-exe", str(deno)])
    if CLIENT.is_dir():
        copy_app(root)
    for path in [TOOLS / "vm/README.txt", *(TOOLS / "vm").glob("*.cmd")]:
        if path.name == "start-app.cmd" and not CLIENT.is_dir():
            continue
        (root / path.name).write_text(path.read_text(encoding="utf-8"), encoding="utf-8", newline="\r\n")
    for name in ("openssl-buckyos.txt", "openssl-gateway.txt"):
        shutil.copyfile(CACHE / "licenses" / name, root / "licenses" / name)
    write_archive(root, args.out / "buckyos-lite-x64-dev.zip")


def main(argv=None):
    services = modules(REPO, "buckyos")
    gateway = modules(GATEWAY, "cyfs-gateway") if (GATEWAY / "src/bucky_project.yaml").is_file() else {}
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--prepare", action="store_true", help="Prepare the toolchain and frontend dependencies, then exit")
    mode.add_argument("--only", choices=[*services, *gateway, "app"], help="Build a patch for one module")
    mode.add_argument("--stage-only", action="store_true", help="Reuse host-built executables and Web assets")
    mode.add_argument("--refresh-systest", action="store_true", help="Rebuild the system test PIKG (requires network)")
    parser.add_argument("--accept-ms-license", action="store_true", help="Accept Microsoft SDK and CRT terms for --prepare")
    parser.add_argument("--out", type=Path, default=REPO / "windows-dev", help="Output directory for ZIPs")
    args = parser.parse_args(argv)
    if sys.platform != "linux" or os.uname().machine != "x86_64":
        parser.error("Use a Linux x86_64 build host")
    if any(c.isspace() for c in str(CACHE)):
        parser.error("Set BUCKYOS_WINDEV_DIR to a cache path without whitespace")
    if args.accept_ms_license and not args.prepare:
        parser.error("--accept-ms-license requires --prepare")
    if not args.only and not gateway:
        parser.error(f"Check out cyfs-gateway next to {REPO}")
    if not args.only and not (SDK / "package.json").is_file():
        parser.error(f"Check out buckyos-websdk next to {REPO}")
    if args.only == "app" and not CLIENT.is_dir():
        parser.error(f"Check out BuckyOSApp next to {REPO}")
    if not args.only and not CLIENT.is_dir():
        print("No sibling BuckyOSApp checkout, omitting the desktop client")
    if not args.prepare and not (CACHE / "cache/xwin/xwin/DONE").is_file():
        parser.error("Missing Windows toolchain. Run --prepare first")
    os.environ["BUCKYOS_WINDEV_DIR"] = str(CACHE)
    (CACHE / "logs").mkdir(parents=True, exist_ok=True)
    args.out = args.out.resolve()
    if not args.prepare:
        args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=CACHE if args.prepare else args.out, prefix=".building-") as temp:
        if args.prepare:
            prepare(args, Path(temp))
        else:
            build(args, Path(temp), services, gateway)


if __name__ == "__main__":
    main()
