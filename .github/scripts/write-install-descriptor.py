#!/usr/bin/env python3
import argparse
import hashlib
import subprocess
import json
from pathlib import Path, PurePosixPath
import re

import yaml


def path_value(value):
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9._/+\-]+", value):
        raise ValueError("Invalid install path")
    path = PurePosixPath(value)
    if not path.parts or path.is_absolute() or ".." in path.parts or path.parts[0].startswith(".install-") or path.parts[0] == ".buckyos_installer_defaults":
        raise ValueError("Unsafe install path")
    return value


def create(project, component, version, platform, root):
    if component not in ("buckyos", "cyfs-gateway") or platform not in ("amd64-linux", "arm64-linux", "amd64-macos", "arm64-macos", "amd64-windows", "arm64-windows"):
        raise ValueError("Unsupported component or platform")
    if not re.fullmatch(r"[0-9]+(?:\.[0-9]+)*\+build[0-9]{6}", version):
        raise ValueError("Invalid component version")
    app = project["apps"][component]
    modules, data_paths, clean_paths = app["modules"], app.get("data_paths", []), app.get("clean_paths", [])
    if not isinstance(modules, dict) or not isinstance(data_paths, list) or not isinstance(clean_paths, list):
        raise ValueError("Invalid project installation layout")
    def staged_path(value, executable=False):
        path_value(value)
        source = root / value
        if executable and platform.endswith("-windows") and not source.exists() and not source.suffix and not value.endswith("/"):
            for suffix in (".ps1", ".cmd", ".exe"):
                candidate = source.with_name(source.name + suffix)
                if candidate.is_file():
                    source = candidate
                    value += suffix
                    break
        if not source.exists():
            raise ValueError("Declared staged path is missing: " + value)
        if not source.resolve().is_relative_to(root.resolve()):
            raise ValueError("Staged path escapes its root: " + value)
        if value.endswith("/") and not source.is_dir():
            raise ValueError("Declared staged directory is not a directory: " + value)
        return value

    for value in modules.values():
        staged_path(value, executable=True)
    for value in data_paths:
        staged_path(value)
    for value in clean_paths:
        path_value(value)
    return {"schema": 1, "component": component, "version": version, "platform": platform,
            "modules": modules, "data_paths": data_paths, "clean_paths": clean_paths}


def record_updater_release(root, version, platform):
    directory = root / "bin/node-updater"
    exe = directory / ("node_updater.exe" if platform.endswith("-windows") else "node_updater")
    if not exe.is_file() or not exe.resolve().is_relative_to(root.resolve()):
        raise ValueError("Missing target node_updater in service payload")
    raw = subprocess.run([str(exe.resolve()), "--identity"], check=True, capture_output=True,
                         text=True, timeout=30).stdout
    identity = json.loads(raw)
    if identity["target_build"] != version or identity["platform"] != platform:
        raise ValueError(f"Staged updater {identity['target_build']}/{identity['platform']} "
                         f"does not match payload {version}/{platform}")
    if not isinstance(identity["schemas"], dict) or not identity["schemas"]:
        raise ValueError("Missing linked node_updater schema registry")
    with exe.open("rb") as stream:
        identity["sha256"] = hashlib.sha256(stream.read()).hexdigest()
    record = directory / "release.json"
    if record.is_symlink():
        raise ValueError("Unsafe updater release record")
    record.write_text(json.dumps(identity, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description="Add an installation description to an existing staged root")
    parser.add_argument("--project", type=Path, required=True)
    parser.add_argument("--component", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--platform", required=True)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--vc-redist-min-version", help="File version of the MSVC redistributable for the Windows target")
    args = parser.parse_args()
    descriptor = create(yaml.safe_load(args.project.read_text()), args.component, args.version, args.platform, args.root)
    if args.platform.endswith("-windows"):
        if (not re.fullmatch(r"14(?:\.[0-9]{1,5}){3}", args.vc_redist_min_version or "")
                or max(map(int, args.vc_redist_min_version.split("."))) > 65535):
            parser.error("Windows builds require --vc-redist-min-version in the form 14.x.x.x")
        descriptor["vc_redist_min_version"] = args.vc_redist_min_version
    if args.component == "buckyos":
        record_updater_release(args.root, args.version, args.platform)
    destination = args.root / (".install-" + args.component + ".json")
    if destination.is_symlink():
        raise ValueError("Installation descriptor destination must not be a symlink")
    destination.write_text(json.dumps(descriptor, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
