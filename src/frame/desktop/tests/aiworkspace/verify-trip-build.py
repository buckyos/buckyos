"""Build the distribution and two package-only updates for package-version.spec.ts."""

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
src = here.parents[3]
source = src / "tools/buckyos-agent/aiws-packages/team-trip"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("out", type=Path)
parser.add_argument("--bin", default=os.environ.get("AIWS_BIN", src / "target/debug/aiworkspace"))
parser.add_argument("--nfs-bin", default=os.environ.get("NFS_BIN", src / "target/debug/nfs_server"))
args = parser.parse_args()


def generate(package):
    subprocess.run(["deno", "run", "-A", package / "make.ts", "--bin", args.bin, "--nfs-bin", args.nfs_bin], check=True)


def package_bytes(package, version, out):
    subprocess.run([sys.executable, here / "pack-trip.py", out, "--version", version, "--source", package], check=True)
    return (out / f"team-trip-{version}.pikg").read_bytes()


def generated(package):
    return {
        path.relative_to(package): hashlib.sha256(path.read_bytes()).hexdigest()
        for folder in ("controls", "templates", "aiws-manifest.json", "app.json")
        for top in [package / folder]
        for path in ([top] if top.is_file() else top.rglob("*"))
        if path.is_file()
    }


with tempfile.TemporaryDirectory(prefix="aiws-versions-") as tmp:
    work = Path(tmp)
    first, second = work / "first", work / "second"
    for package in (first, second):
        shutil.copytree(source, package, ignore=shutil.ignore_patterns("controls", "templates", "aiws-manifest.json"))
        generate(package)
        if generated(package) != generated(source):
            raise SystemExit(f"Generated files differ from the distribution: {package.name}")
    version = json.loads((source / "app.json").read_text(encoding="utf-8"))["version"]
    expected = package_bytes(first, version, args.out)
    if package_bytes(second, version, work / "check") != expected:
        raise SystemExit("The two PIKGs differ")
    prefix, patch = version.rsplit(".", 1)
    for offset, name, before, after in [
        (1, "bar.js", "当前行程", "此刻行程"),
        (2, "bookings.js", "filter(r => r.values.needs_booking)", "filter(r => r.values.needs_booking || !!r.values.time)"),
    ]:
        path = second / "src" / name
        text = path.read_text(encoding="utf-8")
        if text.count(before) != 1:
            raise SystemExit(f"Expected one rule in {name}")
        path.write_text(text.replace(before, after), encoding="utf-8")
        generate(second)
        package_bytes(second, f"{prefix}.{int(patch) + offset}", args.out)
    for package in sorted(args.out.glob("team-trip-*.pikg")):
        print(hashlib.sha256(package.read_bytes()).hexdigest(), package)
