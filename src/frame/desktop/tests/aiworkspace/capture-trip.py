import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
repo = here.parents[4]
parser = argparse.ArgumentParser()
parser.add_argument("out", type=Path)
parser.add_argument("--work", type=Path)
args = parser.parse_args()
out = args.out.resolve()
out.mkdir(exist_ok=True, parents=True)
temp = tempfile.TemporaryDirectory(prefix="aiws-baseline-") if not args.work else None
work = Path(temp.name) if temp else args.work.resolve()


def run(*cmd, cwd=repo, **env):
    subprocess.run(cmd, check=True, cwd=cwd, env={**os.environ, **env})


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


for ref, version in [("15b9fa3ea", "0.1.8"), ("5f4f57522", "0.1.9")]:
    revision = subprocess.check_output(["git", "rev-parse", ref], cwd=repo, text=True).strip()
    root = work / ref
    src = root / "src"
    if not src.is_dir():
        root.mkdir(exist_ok=True, parents=True)
        archive = root / "source.tar"
        run("git", "archive", "--output", archive, revision)
        run("tar", "-xf", archive, "-C", root)
        archive.unlink()
        for name in [".cargo/config.toml", "Cargo.lock"]:
            if (repo / "src" / name).is_file():
                (src / name).parent.mkdir(exist_ok=True, parents=True)
                shutil.copyfile(repo / "src" / name, src / name)
    desktop = src / "frame/desktop"
    modules = desktop / "node_modules"
    if not modules.exists():
        shutil.copytree(repo / "src/frame/desktop/node_modules", modules, symlinks=True, ignore=shutil.ignore_patterns(".vite", ".vite-temp"))
        if (modules / "buckyos").is_symlink() and not (modules / "buckyos").exists():
            (modules / "buckyos").unlink()
            (modules / "buckyos").symlink_to((repo / "src/frame/desktop/node_modules/buckyos").resolve(), target_is_directory=True)
    config = desktop / "playwright.aiworkspace.config.ts"
    settings = config.read_text(encoding="utf-8").replace("pnpm exec vite", "node_modules/.bin/vite")
    if "// The offline specs" in settings:
        settings = settings[:settings.rindex("    {", 0, settings.index("// The offline specs"))] + settings[settings.index("  ],\n  projects:"):]
    config.write_text(settings, encoding="utf-8")
    binary = root / "aiworkspace"
    if not binary.is_file():
        for file in src.rglob("*.rs"):
            file.touch()
        run("cargo", "build", "-p", "aiworkspace", cwd=src, CARGO_TARGET_DIR=str(work / "target"), CARGO_PROFILE_DEV_DEBUG="0")
        shutil.copy2(work / "target/debug/aiworkspace", binary)
    run(sys.executable, here / "pack-trip.py", out, "--version", version, "--source", src / "tools/buckyos-agent/aiws-packages/team-trip")
    package = out / f"team-trip-{version}.pikg"
    tests = desktop / "tests/aiworkspace"
    shutil.copyfile(here / "start-backend.mjs", tests / "start-backend.mjs")
    old = (tests / "team-trip.spec.ts").read_text(encoding="utf-8")
    helpers = old[:old.index("test.describe.configure")] + old[old.index("async function resolveLunch"):old.index("test('B04")]
    (tests / "capture.spec.ts").write_text(helpers + (here / "capture-trip.ts.txt").read_text(encoding="utf-8"), encoding="utf-8")
    run(desktop / "node_modules/.bin/playwright", "test", "-c", "playwright.aiworkspace.config.ts", "capture.spec.ts", cwd=desktop,
        AIWS_E2E_PIKG=str(package), AIWS_E2E_PACKAGE_VERSION=version, AIWS_BIN=str(binary),
        NFS_BIN=os.environ.get("NFS_BIN", str(repo / "src/target/debug/nfs_server")), AIWS_CAPTURE=str(out / version))
    meta = out / f"{version}.json"
    data = json.loads(meta.read_text(encoding="utf-8"))
    data.update(revision=revision, package=package.name, version=version,
                sha256={file.name: digest(file) for file in [binary, package, out / f"{version}.bcanvas"]})
    meta.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
if temp:
    temp.cleanup()
print("Fixtures:", out)
