#!/usr/bin/env python3
"""Build Web, PIKG and agent files for a Windows development node on Linux."""
import argparse
import hashlib
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile

import yaml

REPO = Path(__file__).resolve().parents[3]
BASE = Path(os.environ.get("BUCKYOS_WINDEV_DIR", REPO / ".win-dev")).expanduser().resolve()
SRC = REPO / "src"
SDK = REPO.parent / "buckyos-websdk"
PROJECT = yaml.safe_load((SRC / "bucky_project.yaml").read_text(encoding="utf-8"))
DEST = PROJECT["apps"]["buckyos"]["modules"]
MODULES = ("desktop", "node_active", "opendan_web", "text_editor", "jarvis_agent", "buckyos_systest")
IGNORE = shutil.ignore_patterns("node_modules", "dist", "dapp_dist", "test-results*", ".env*", ".git", "coverage", "playwright-report")


def run(directory, *cmd):
    print(directory.name, *cmd, flush=True)
    subprocess.run(cmd, cwd=directory, check=True)


def fingerprint(*paths):
    digest = hashlib.sha256()
    for index, root in enumerate(paths):
        files = [root] if root.is_file() else sorted(root.rglob("*"))
        for path in files:
            if path.is_file():
                digest.update(f"{index}/{path.relative_to(root)}\0".encode())
                digest.update(hashlib.sha256(path.read_bytes()).digest())
    return digest.hexdigest()


def web_dependencies(rel, prepare=False):
    src = SRC / rel
    hook = SRC / "tools/pnpm_local_sdk.cjs"
    manifests = [src / name for name in ("package.json", "pnpm-workspace.yaml", "web/package.json") if (src / name).is_file()]
    cache = BASE / "cache/web" / rel / fingerprint(hook, *manifests)
    vite = Path("web" if (src / "web/package.json").is_file() else ".") / "node_modules/vite/bin/vite.js"
    if not prepare:
        for existing in (cache, src):
            if (existing / vite).is_file():
                return existing
    cache.mkdir(parents=True, exist_ok=True)
    for manifest in manifests:
        target = cache / manifest.relative_to(src)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(manifest, target)
    shutil.copyfile(hook, cache / ".pnpmfile.cjs")
    run(cache, "pnpm", "install", "--no-lockfile")
    if not (cache / vite).is_file():
        raise RuntimeError(f"Missing Vite after installing dependencies for {rel}")
    return cache


def web_source(work, spec, prepare):
    rel = spec["src_dir"]
    app = work / rel
    shutil.copytree(SRC / rel, app, ignore=IGNORE)
    if spec.get("type") == "web":
        source = web_dependencies(rel, prepare)
        for folder in (Path("."), Path("web")):
            if not (app / folder / "package.json").is_file():
                continue
            linked = app / folder / "node_modules"
            linked.mkdir()
            for dep in (source / folder / "node_modules").iterdir():
                if dep.name != "buckyos" and (not dep.name.startswith(".") or dep.name == ".bin"):
                    (linked / dep.name).symlink_to(dep)
            (linked / "buckyos").symlink_to(SDK)
    return app


def pack(app, filename):
    cli = ("node", SDK / "cli/launcher.mjs", "--output", "json", "pikg")
    run(app, *cli, "build", "dapp_meta")
    run(app, *cli, "pack", "dapp_dist")
    package = app / "dapp_dist" / filename
    run(app, *cli, "info", package)
    return package


def systest(app, filename, refresh):
    key = fingerprint(app, SRC / "apps/shared", SDK / "dist", SDK / "cli", SDK / "package.json",
                      app / "web/node_modules/vite/package.json")
    cached = BASE / "cache/systest" / key / filename
    if refresh or not cached.is_file():
        run(app / "web", "node", "node_modules/vite/bin/vite.js", "build")
        run(app, "node", "prepare.mjs")
        cached.parent.mkdir(parents=True, exist_ok=True)
        pack(app, filename).replace(cached)
    print("Using systest package", cached, flush=True)
    return cached


def build_assets(work, dest, refresh_systest, prepare):
    for rel in ("frame/aiworkspace", "frame/jump", "apps/shared", "tools/buckyos-agent"):
        path = work / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.symlink_to(SRC / rel)
    for key in MODULES:
        spec = PROJECT["modules"][key]
        target = dest / DEST[key]
        target.parent.mkdir(parents=True, exist_ok=True)
        app = web_source(work, spec, prepare)
        if key == "buckyos_systest":
            shutil.copyfile(systest(app, target.name, refresh_systest), target)
            continue
        if spec.get("type") == "web":
            run(app, "node", "node_modules/vite/bin/vite.js", "build")
        if spec.get("format") == "pikg":
            shutil.copyfile(pack(app, target.name), target)
        else:
            shutil.copytree(app / "dist", target)
    prepare_tools = runpy.run_path(str(SRC / "buckyos-build.py"))["_prepare_agent_tools"]
    if prepare_tools(target=dest / DEST["buckyos-agent"]):
        raise RuntimeError("Failed to build agent tools")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare", action="store_true", help="Install Web dependencies in the isolated cache, even when node_modules exists")
    parser.add_argument("--refresh-systest", action="store_true", help="Rebuild systest, including its online licenses")
    parser.add_argument("--out", type=Path, help="New output directory, required unless only preparing dependencies")
    args = parser.parse_args()
    if not args.out and (not args.prepare or args.refresh_systest):
        parser.error("--out is required for a build")
    if args.out and args.out.exists():
        parser.error("Supply a new --out path")
    if not (SDK / "dist/node.mjs").is_file():
        parser.error(f"Build the sibling WebSDK first: {SDK}")
    BASE.mkdir(parents=True, exist_ok=True)
    os.environ["BUCKYOS_SDK_TOOL_SOURCE"] = str(SDK)
    os.environ["PATH"] += os.pathsep + str(Path.home() / ".deno/bin")
    os.environ["DENO_NO_UPDATE_CHECK"] = "1"
    os.environ.setdefault("DENO_DIR", str(BASE / "cache/deno"))
    if not args.out:
        for key in MODULES:
            spec = PROJECT["modules"][key]
            if spec.get("type") == "web":
                web_dependencies(spec["src_dir"], prepare=True)
        return
    with tempfile.TemporaryDirectory(dir=BASE, prefix="web-") as tmp:
        out = Path(tmp) / "result"
        build_assets(Path(tmp), out, args.refresh_systest, args.prepare)
        args.out.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(out, args.out)


if __name__ == "__main__":
    main()
