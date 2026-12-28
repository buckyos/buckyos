#!/usr/bin/env python3
"""Finish a distributed copy of the buckyos-agent commands.

A distributed copy (`libexec/buckyos-agent` on a host, `bin/opendan/buckyos-agent`
in the agent image) runs without a package cache and without the network. Every
`npm:` specifier in its `deno.json` becomes one bundled module in `vendor/`,
with the license texts of what went into it beside it, and the import is
rewritten to that file. Each AI Workspace package source
`aiws-packages/<name>/` (`app.json` and a bundle: `aiws-manifest.json`, the
`controls/` and `templates/` it lists) becomes `aiws-packages/<name>-<version>.pikg`,
packed as the aiworkspace service packs one (its `store/src/pack.rs`), and the
source folder is left out. What only development leaves behind (the lock file,
the package and test output of the garden template, whose tests do ship: a
Work runs them in its copy) is left out. `buckyos-build.py` and `build_aios`
both call this on the directory they copied.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile
from pathlib import Path

NPM_IMPORT = re.compile(r"""(?:from|import)\s*\(?\s*["']npm:""")
LICENSE_NAMES = ("license", "licence", "copying", "notice")


def _run(command: list[str], cwd: Path) -> subprocess.CompletedProcess[str]:
    return subprocess.run(command, cwd=cwd, text=True, capture_output=True)


def _licenses(deno: str, entry: Path) -> str:
    info = _run([deno, "info", "--json", entry.name], entry.parent)
    cache = _run([deno, "info", "--json"], entry.parent)
    if info.returncode != 0 or cache.returncode != 0:
        raise RuntimeError(f"deno info failed: {(info.stderr or cache.stderr).strip()}")
    registry = Path(json.loads(cache.stdout)["npmCache"]) / "registry.npmjs.org"
    parts: list[str] = []
    for package in sorted(json.loads(info.stdout).get("npmPackages", {}).values(), key=lambda p: (p["name"], p["version"])):
        root = registry / package["name"] / package["version"]
        declared = "unknown"
        if (root / "package.json").is_file():
            declared = str(json.loads((root / "package.json").read_text(encoding="utf-8")).get("license", "unknown"))
        texts = sorted(f for f in root.iterdir() if f.is_file() and f.name.lower().split(".")[0] in LICENSE_NAMES) if root.is_dir() else []
        body = "\n\n".join(f.read_text(encoding="utf-8", errors="replace").strip() for f in texts)
        parts.append(f"{package['name']}@{package['version']} — {declared}\n\n{body or '(the package ships no license file)'}")
    return ("\n\n" + "-" * 78 + "\n\n").join(parts) + "\n"


DEVELOPMENT_ONLY = (
    "deno.lock",
    "garden-template/dapp_dist",
    "garden-template/test/test-results",
    "garden-template/test/screenshots",
)


AIWS_PACKAGES = "aiws-packages"
APP_DOCUMENT_LIFETIME_SECONDS = 5 * 365 * 24 * 60 * 60
DNS_LABEL = re.compile(r"^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$")


def _canonical(value: object) -> bytes:
    """JCS of the values an AppDoc and a manifest digest hold (text, integers, lists, objects)."""
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")


def _pretty(value: object) -> bytes:
    return (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _content_digest(files: dict[str, bytes]) -> str:
    return "sha256:" + _sha256(_canonical(sorted([name, _sha256(data)] for name, data in files.items())))


def _tar(files: dict[str, bytes]) -> bytes:
    """A ustar archive of the bundle: folders before what they hold, files 0644, folders 0755, owner 0, mtime 0."""
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        folders: set[str] = set()
        for path in sorted(files):
            parts = path.split("/")
            for i in range(1, len(parts)):
                folder = "/".join(parts[:i]) + "/"
                if folder not in folders:
                    folders.add(folder)
                    info = tarfile.TarInfo(folder)
                    info.type, info.mode = tarfile.DIRTYPE, 0o755
                    tar.addfile(info)
            info = tarfile.TarInfo(path)
            info.mode, info.size = 0o644, len(files[path])
            tar.addfile(info, io.BytesIO(files[path]))
    return buffer.getvalue()


def _stored_zip(entries: list[tuple[str, bytes]]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_STORED) as archive:
        for name, data in entries:
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.create_system, info.external_attr = 3, 0o100644 << 16
            archive.writestr(info, data)
    return buffer.getvalue()


def _bundle(source: Path) -> dict[str, bytes]:
    """The bundle of a package source: the manifest, the folders of its controls and templates, each matching its
    digest (`make.ts` or a build wrote them; anything else in the source stays out)."""
    manifest_bytes = (source / "aiws-manifest.json").read_bytes()
    manifest = json.loads(manifest_bytes)
    files = {"aiws-manifest.json": manifest_bytes}
    controls = manifest.get("controls", [])
    templates = manifest.get("workspace_templates", [])
    identities = {c["ident"] for c in controls}
    if len(identities) != len(controls):
        raise ValueError("duplicate control identity")
    for c in controls:
        if not re.fullmatch(r"controls/[^/\\]+/", c["dir"]) or ".." in Path(c["dir"]).parts:
            raise ValueError(f"invalid control directory {c['dir']}")
        if not set(c.get("deps", [])).issubset(identities):
            raise ValueError(f"missing dependencies for {c['ident']}")
    for t in templates:
        if not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", t["id"]):
            raise ValueError(f"invalid template id {t['id']}")
        if not set(t.get("requires", {}).get("controls", [])).issubset(identities):
            raise ValueError(f"missing controls for {t['id']}")
    items = [(c["dir"], c["digest"]) for c in controls]
    items += [(f"templates/{t['id']}/", t["digest"]) for t in templates]
    for folder, digest in items:
        held = {f.relative_to(source / folder).as_posix(): f.read_bytes() for f in sorted((source / folder).rglob("*")) if f.is_file()}
        if not held or _content_digest(held) != digest:
            raise ValueError(f"{source.name}/{folder}: the files do not match the manifest digest (run its make.ts again)")
        files.update({folder + name: data for name, data in held.items()})
    return files


def pack_aiws(app: dict, files: dict[str, bytes], timestamp: int) -> tuple[str, bytes]:
    """An `aiws` PIKG of a bundle (aiworkspace README "AIWS manifest and the `aiws` package"): `APPDOC.json`
    (`app_type: aiws`, one sub-package `aiws`, not signed), `PACKAGE_META.json` and `aiws.tar.gz`. Answers the package
    id (`<name>.<owner label>.bns.did`) and the bytes."""
    name, version, owner = app["name"], app["version"], app["owner"]
    label = owner.removeprefix("did:bns:")
    if not owner.startswith("did:bns:") or not DNS_LABEL.match(label) or not DNS_LABEL.match(name) or not 0 < len(version) <= 64:
        raise ValueError(f"app.json: name and owner (did:bns:<label>) must be lowercase DNS labels, version 1…64 characters: {app}")
    pkg_id = f"{name}.{label}.bns.did"
    payload = gzip.compress(_tar(files), compresslevel=6, mtime=0)
    digest = "sha256:" + _sha256(payload)
    length, size = bytearray(), len(payload)
    while True:
        length.append((size & 0x7F) | (0x80 if size > 0x7F else 0))
        size >>= 7
        if not size:
            break
    package_name = f"all.aiws.{pkg_id}"
    package = {"name": package_name, "author": owner, "owner": owner, "create_time": timestamp, "last_update_time": timestamp,
               "size": len(payload), "content": "mix256:" + (bytes(length) + hashlib.sha256(payload).digest()).hex(), "version": version}
    package_id = "pkg:" + _sha256(_canonical(package))
    app_doc = {"schema_version": 1, "doc_type": "app", "did": f"did:bns:{name}.{label}", "name": name, "version": version, "app_type": "aiws",
               "author": owner, "owner": owner, "controller": owner, "create_time": timestamp, "last_update_time": timestamp,
               "exp": timestamp + APP_DOCUMENT_LIFETIME_SECONDS, "categories": ["aiws"],
               "pkg_list": {"aiws": {"pkg_id": f"{package_name}#{version}", "pkg_objid": package_id, "required": True}},
               "show_name": app.get("show_name", name), "selector_type": "single", "service_config_tips": {}}
    meta = {"@schema": "buckyos.pikg.package-meta.v1", "app_doc_id": "appdoc:" + _sha256(_canonical(app_doc)), "package_objects": {package_id: package},
            "content_index": {digest: {"sub_pkg_name": "aiws", "path": "aiws.tar.gz", "format": "tar.gz", "size": len(payload), "digest": digest}}}
    return pkg_id, _stored_zip([("APPDOC.json", _pretty(app_doc)), ("PACKAGE_META.json", _pretty(meta)), ("aiws.tar.gz", payload)])


def pack_aiws_packages(directory: Path) -> int:
    root = directory / AIWS_PACKAGES
    timestamp = int(os.environ.get("SOURCE_DATE_EPOCH") or time.time())
    if not root.is_dir():
        return 0
    products = {}
    sources = sorted(p for p in root.iterdir() if p.is_dir())
    for source in sources:
        try:
            app = json.loads((source / "app.json").read_text(encoding="utf-8"))
            _, pikg = pack_aiws(app, _bundle(source), timestamp)
        except (OSError, ValueError, KeyError) as error:
            print(f"{AIWS_PACKAGES}/{source.name} cannot be packed: {error}")
            return 2
        name = f"{app['name']}-{app['version']}.pikg"
        if Path(name).name != name or name in products:
            print(f"invalid or duplicate package filename: {name}")
            return 2
        products[name] = pikg
    for old in root.glob("*.pikg"):
        if old.name not in products:
            old.unlink()
    for name, data in products.items():
        (root / name).write_bytes(data)
    for source in sources:
        shutil.rmtree(source)
    return 0


def finish(directory: Path, deno: str | None) -> int:
    for name in DEVELOPMENT_ONLY:
        path = directory / name
        if path.is_dir():
            shutil.rmtree(path)
        else:
            path.unlink(missing_ok=True)
    packed = pack_aiws_packages(directory)
    if packed:
        return packed
    config_path = directory / "deno.json"
    config = json.loads(config_path.read_text(encoding="utf-8"))
    imports = config.get("imports", {})
    wanted = {name: spec for name, spec in imports.items() if isinstance(spec, str) and spec.startswith("npm:")}
    direct = [
        str(path.relative_to(directory))
        for path in sorted(directory.rglob("*.ts"))
        if "vendor" not in path.relative_to(directory).parts and NPM_IMPORT.search(path.read_text(encoding="utf-8"))
    ]
    if direct:
        print("npm packages are imported through deno.json, not by an `npm:` specifier in the source: " + ", ".join(direct))
        return 2
    if not wanted:
        return 0
    deno = deno or shutil.which("deno")
    if not deno:
        print("Deno is needed to bundle the npm imports of the buckyos-agent commands (" + ", ".join(wanted) + ").")
        return 127
    vendor_dir = directory / "vendor"
    vendor_dir.mkdir(exist_ok=True)
    for name, spec in wanted.items():
        file_name = re.sub(r"[^A-Za-z0-9._-]", "_", name)
        with tempfile.TemporaryDirectory() as temporary:
            entry = Path(temporary) / "entry.ts"
            (entry.parent / "deno.json").write_text('{"nodeModulesDir": "none"}\n', encoding="utf-8")
            # `export *` leaves the default export out (postal-mime has only that one), so it is named too. A bundler
            # that refuses it for a package without one gets the entry without it.
            for text in (f'export * from "{spec}";\nexport {{ default }} from "{spec}";\n', f'export * from "{spec}";\n'):
                entry.write_text(text, encoding="utf-8")
                bundled = _run([deno, "bundle", "--platform", "deno", "--output", str(vendor_dir / f"{file_name}.mjs"), entry.name], entry.parent)
                if bundled.returncode == 0:
                    break
            if bundled.returncode != 0:
                print(f"deno bundle {spec} failed:\n{bundled.stderr.strip()}")
                return bundled.returncode
            (vendor_dir / f"{file_name}.LICENSES.txt").write_text(_licenses(deno, entry), encoding="utf-8")
        imports[name] = f"./vendor/{file_name}.mjs"
    config_path.write_text(json.dumps(config, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="the copied buckyos-agent directory (holds deno.json)")
    parser.add_argument("--deno", help="the Deno to bundle with (default: deno on PATH)")
    args = parser.parse_args()
    return finish(args.directory.resolve(), args.deno)


if __name__ == "__main__":
    sys.exit(main())
