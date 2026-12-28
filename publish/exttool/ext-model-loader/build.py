#!/usr/bin/env python3
"""Build the payloads of ext-model-loader, the model loader of local models: the inference engines that load model Apps (notepads/local-model-runtime-todo.md 4.5).

The package carries no model and no engine. Each build of llama.cpp, the CUDA runtime a CUDA build needs, and mlx-serve (MLX models on
Apple Silicon), is an online item of ext-manifest.json: a node downloads the upstream's own release archive into <tools>/online/<item>/ when it deploys a
model that needs that build, or when an administrator asks for it. Every item unpacks to <item>/bin/, so a node finds
llama-server at online/<item>/bin/llama-server[.exe] and a runtime's libraries in online/<item>/bin/. What the payload
holds is the manifest and a notice, and on Linux libgomp (GOMP below). The notice names the platform (a PIKG takes no
two sub-packages with one digest), and a build gives the same bytes every time.

  build.py                       payload/<platform>/
  build.py --archive             and dist/ext-model-loader-<version>-<platform>.tar.gz
  build.py release --pikg <file> dist/manifest.json of a release: per platform the file, sha256, size and R2 path; and
                                 libgomp's corresponding source in dist/
  build.py feed-item --version <v>
                                 the local-models feed item of a published version, from its release manifest on R2,
                                 into src/frame/local_models/model_apps/engine_packages/ (--out elsewhere): how
                                 installed Zones get the version (design/aicc/local_models.md section 11)

Downloads (libgomp and its source, pinned by SHA256) are kept in .cache/ ($EXT_MODEL_LOADER_CACHE).
"""
from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import tarfile
import urllib.request

HERE = Path(__file__).resolve().parent
MANIFEST = HERE / "ext-manifest.json"
PACKAGE = "ext-model-loader"
SCHEMA = "buckyos.ext-tools/v1"
CACHE = Path(os.environ.get("EXT_MODEL_LOADER_CACHE") or HERE / ".cache")
BASE_URL = "https://buckyos-installer.tbudr.top"
R2 = f"{BASE_URL}/ext-tools/{PACKAGE}"
FEED_ITEM = HERE.parents[2] / "src" / "frame" / "local_models" / "model_apps" / "engine_packages" / f"{PACKAGE}.engine_package.json"

# libgomp.so.1, GCC's OpenMP runtime: every Linux build of llama.cpp loads it and a minimal system (a cloud image, a
# container) lacks it, so a Linux payload carries one in store/ext-model-loader/lib/, which node_daemon puts on the engines'
# library path (model_runtime/detect.rs `build_lib_dirs`). It is Ubuntu 20.04's build of GCC 10.5, unchanged: it needs
# glibc 2.17, has the OpenMP symbols llama.cpp uses (GOMP_4.5, OMP_1.0), and its package unpacks with the standard
# library (xz). GPL-3.0 with the GCC Runtime Library Exception 3.1: the texts are in LICENSES/libgomp/ (from the GCC
# 10.5.0 source), and a release publishes the corresponding source, Ubuntu's source package, next to the payloads.
GOMP_PACKAGE = "libgomp1 10.5.0-1ubuntu1~20.04"
GOMP = {
    "linux-x86_64": {
        "url": "https://archive.ubuntu.com/ubuntu/pool/main/g/gcc-10/libgomp1_10.5.0-1ubuntu1~20.04_amd64.deb",
        "sha256": "1748606410f62d406588ff7c84ec6e0664cca48d7ecac0b539fecd51ac2219bd",
        "member": "usr/lib/x86_64-linux-gnu/libgomp.so.1.0.0",
    },
    "linux-aarch64": {
        "url": "https://ports.ubuntu.com/ubuntu-ports/pool/main/g/gcc-10/libgomp1_10.5.0-1ubuntu1~20.04_arm64.deb",
        "sha256": "8d2c8b1cda22249a8deb105ee274d622315026f7394be31ddc94073c30b82378",
        "member": "usr/lib/aarch64-linux-gnu/libgomp.so.1.0.0",
    },
}
GOMP_SOURCE_PACKAGE = "gcc-10 10.5.0-1ubuntu1~20.04"
GOMP_SOURCE = [
    {"url": "https://archive.ubuntu.com/ubuntu/pool/main/g/gcc-10/gcc-10_10.5.0-1ubuntu1~20.04.dsc",
     "sha256": "74c66739e1b4e5d6add5d8ab8f37f8509cbb5a08052827c88805fa397ea4382e"},
    {"url": "https://archive.ubuntu.com/ubuntu/pool/main/g/gcc-10/gcc-10_10.5.0.orig.tar.gz",
     "sha256": "57aee1976fee1f8d4b89ee7c40e4421fd7382590faeba9a2b1edd79ab8f7b2ee"},
    {"url": "https://archive.ubuntu.com/ubuntu/pool/main/g/gcc-10/gcc-10_10.5.0-1ubuntu1~20.04.debian.tar.xz",
     "sha256": "c28ebc634208673949953344b3df402537c595a22df7496978f9e697c01b4ffe"},
]
GOMP_LICENSES = HERE / "LICENSES" / "libgomp"


def manifest() -> dict:
    return json.loads(MANIFEST.read_text(encoding="utf-8"))


def notice(m: dict, platform: str) -> str:
    gomp = GOMP.get(platform)
    lines = [
        f"# ext-model-loader {m['version']} for {platform}",
        "",
        "This package carries no model and no engine. Each build below is an online item: a node downloads it, when it deploys a local",
        "model that needs it or when an administrator asks for it, from the address given here, which is the engine",
        "project's own release on GitHub, and checks it against the SHA256 given here. BuckyOS does not distribute these",
        "builds. Each comes under its own license.",
        "",
        "ext-manifest.json and this notice are BuckyOS's, AGPL-3.0-only." + (" lib/ and LICENSES/ are libgomp's (last section)." if gomp else ""),
        "",
    ]
    for item in m["online"]:
        source = item["platforms"].get(platform)
        if source is None:
            continue
        lines += [f"## {item['id']} {item['version']}", "", item["desc"], "", f"- {source['url']}", f"- sha256 {source['sha256']}", f"- {item['license']}", ""]
    if gomp:
        lines += [
            "## libgomp 10.5.0 (lib/libgomp.so.1)",
            "",
            "GCC's OpenMP runtime. Every Linux build of llama.cpp above loads it and a minimal system lacks it, so this",
            "package carries it; node_daemon puts lib/ on the engines' library path. It is Ubuntu's build, unchanged:",
            f"{GOMP_PACKAGE}, {gomp['url']}, sha256 {gomp['sha256']}.",
            "It comes under the GNU General Public License version 3 with the GCC Runtime Library Exception version 3.1,",
            "whose texts are in LICENSES/libgomp/.",
            "",
            f"Its corresponding source is Ubuntu's source package {GOMP_SOURCE_PACKAGE}, published with this release of",
            "ext-model-loader:",
            "",
        ]
        for source in GOMP_SOURCE:
            name = source["url"].rsplit("/", 1)[-1]
            lines += [f"- {R2}/{m['version']}/source/{name}", f"  sha256 {source['sha256']}, also at {source['url']}"]
        lines.append("")
    return "\n".join(lines)


def fetch(url: str, sha256: str) -> Path:
    """A pinned download, kept in the cache under its SHA256."""
    target = CACHE / f"{sha256}-{url.rsplit('/', 1)[-1]}"
    if target.is_file() and sha256_of(target) == sha256:
        return target
    CACHE.mkdir(parents=True, exist_ok=True)
    partial = target.with_name(target.name + ".part")
    with urllib.request.urlopen(url, timeout=600) as response, partial.open("wb") as out:
        shutil.copyfileobj(response, out)
    actual = sha256_of(partial)
    if actual != sha256:
        partial.unlink()
        raise ValueError(f"{url}: sha256 {actual}, expected {sha256}")
    partial.replace(target)
    return target


def deb_file(deb: Path, member: str) -> bytes:
    """One file of a .deb: an ar archive around data.tar.xz."""
    data = deb.read_bytes()
    if not data.startswith(b"!<arch>\n"):
        raise SystemExit(f"{deb}: not a .deb")
    offset = 8
    while offset + 60 <= len(data):
        header = data[offset:offset + 60]
        name = header[:16].decode().strip().rstrip("/")
        size = int(header[48:58].decode().strip())
        if name == "data.tar.xz":
            with tarfile.open(fileobj=io.BytesIO(data[offset + 60:offset + 60 + size]), mode="r:xz") as tar:
                return tar.extractfile("./" + member).read()
        offset += 60 + size + (size & 1)
    raise SystemExit(f"{deb}: no data.tar.xz")


def write_payload(dest: Path, platform: str) -> None:
    m = manifest()
    if dest.exists():
        shutil.rmtree(dest)
    store = dest / "store" / PACKAGE
    store.mkdir(parents=True)
    shutil.copyfile(MANIFEST, dest / "ext-manifest.json")
    (store / "NOTICE.md").write_text(notice(m, platform), encoding="utf-8")
    gomp = GOMP.get(platform)
    if gomp:
        (store / "lib").mkdir()
        (store / "lib" / "libgomp.so.1").write_bytes(deb_file(fetch(gomp["url"], gomp["sha256"]), gomp["member"]))
        shutil.copytree(GOMP_LICENSES, store / "LICENSES" / "libgomp")


def write_tar(payload: Path, target: Path) -> None:
    """Sorted members, no owners and no times, so that the same payload is the same tar."""
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=tarfile.PAX_FORMAT) as tar:
        for path in sorted(payload.rglob("*")):
            info = tar.gettarinfo(str(path), arcname=path.relative_to(payload).as_posix())
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            info.mtime = 0
            info.mode = 0o755 if info.isdir() else 0o644
            if info.isfile():
                with path.open("rb") as handle:
                    tar.addfile(info, handle)
            else:
                tar.addfile(info)
    with target.open("wb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", compresslevel=9, mtime=0) as gz:
        gz.write(data.getvalue())


def sha256_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def tar_name(version: str, platform: str) -> str:
    return f"{PACKAGE}-{version}-{platform}.tar.gz"


def release(dist: Path, pikg: Path | None) -> dict:
    m = manifest()
    version = m["version"]
    platforms = {}
    for platform in m["platforms"]:
        tar = dist / tar_name(version, platform)
        if not tar.is_file():
            raise SystemExit(f"{tar}: missing; run build.py --archive first")
        sha = sha256_of(tar)
        platforms[platform] = {"file": tar.name, "sha256": f"sha256:{sha}", "size": tar.stat().st_size, "path": f"ext-tools/{PACKAGE}/{version}/{platform}/{sha}.tar.gz"}
    package = {"version": version, "manifest": m, "platforms": platforms, "sources": []}
    for source in GOMP_SOURCE:
        name = source["url"].rsplit("/", 1)[-1]
        shutil.copyfile(fetch(source["url"], source["sha256"]), dist / name)
        package["sources"].append({"file": name, "sha256": f"sha256:{source['sha256']}", "size": (dist / name).stat().st_size, "path": f"ext-tools/{PACKAGE}/{version}/source/{name}", "for": "libgomp"})
    if pikg is not None:
        sha = sha256_of(pikg)
        package["pikg_digest"] = f"sha256:{sha}"
        package["pikg"] = {"file": pikg.name, "sha256": f"sha256:{sha}", "size": pikg.stat().st_size, "path": f"ext-tools/{PACKAGE}/{version}/{pikg.name}"}
    return {"schema": SCHEMA, "packages": {PACKAGE: package}}


def app_id() -> str:
    """The package's AppId (`did:bns:<name>` -> `<name>.bns.did`), what `ext_tools_seed_app_id` gives."""
    did = json.loads((HERE / "dapp_meta" / "app.json").read_text())["did"]
    method, _, name = did.removeprefix("did:").partition(":")
    return f"{name}.{method}.did"


def fetch_release(version: str, base_url: str) -> dict:
    # R2 is behind Cloudflare, which refuses urllib's default User-Agent.
    request = urllib.request.Request(f"{base_url}/ext-tools/{PACKAGE}/{version}/manifest.json",
                                     headers={"Cache-Control": "no-cache", "User-Agent": "buckyos-ext-tools/1"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.loads(response.read())


def feed_item(release_manifest: dict, version: str, base_url: str) -> dict:
    """The `local-models` feed item (`EnginePackageFeedItem`) of a published release: where its .pikg is and its digest."""
    package = release_manifest["packages"][PACKAGE]
    if package.get("version") != version:
        raise SystemExit(f"the release manifest is of {package.get('version')}, not {version}")
    pikg = package.get("pikg") or {}
    if not pikg.get("path") or package.get("pikg_digest") != pikg.get("sha256"):
        raise SystemExit(f"{PACKAGE} {version}: the release has no .pikg with its digest")
    return {
        "schema_version": 1,
        "id": PACKAGE,
        "app_id": app_id(),
        "version": version,
        "url": f"{base_url.rstrip('/')}/{pikg['path']}",
        "pikg_digest": package["pikg_digest"],
        "platforms": list(package["platforms"]),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", nargs="?", choices=["payload", "release", "feed-item"], default="payload")
    parser.add_argument("--archive", action="store_true")
    parser.add_argument("--out", type=Path, help="payload: the payloads (default payload/); feed-item: the item file")
    parser.add_argument("--dist", type=Path, default=HERE / "dist")
    parser.add_argument("--pikg", type=Path)
    parser.add_argument("--version", help="feed-item: the published version (default: ext-manifest.json's)")
    parser.add_argument("--base-url", default=BASE_URL)
    args = parser.parse_args(argv)
    m = manifest()
    if args.command == "release":
        (args.dist / "manifest.json").write_text(json.dumps(release(args.dist, args.pikg), indent=2) + "\n")
        return 0
    if args.command == "feed-item":
        version = args.version or m["version"]
        out = args.out or FEED_ITEM
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(feed_item(fetch_release(version, args.base_url), version, args.base_url), indent=2) + "\n")
        return 0
    out = args.out or HERE / "payload"
    for platform in m["platforms"]:
        write_payload(out / platform, platform)
        if args.archive:
            args.dist.mkdir(parents=True, exist_ok=True)
            write_tar(out / platform, args.dist / tar_name(m["version"], platform))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
