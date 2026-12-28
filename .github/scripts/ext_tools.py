#!/usr/bin/env python3
"""Keep ext-core's facts in one piece and resolve the packages a release seeds (ExtTools TODO section 3.10, T2a / T2b).

check-table   ext-core: the paios container requirements, section 6.4 table B <-> ext-manifest.json provides <-> what the
              build pins, and the manifest's online items <-> the build's versions and pins
resolve       the packages a release seeds (ext-core, ext-fonts, ext-model-loader), each at the version its
              publish/exttool/<package>/ext-manifest.json names: its release manifest from R2, every tar checked with HEAD,
              all in one bin/ext-tools/ext_tools.json. A package without that release fails, naming the workflow that
              publishes it; so does a release whose ext-manifest.json is not the tree's (a changed manifest needs a new
              version), and for ext-model-loader a local-models feed item (--engine-package, default the tree's) that is
              not this release. --package (with --version) resolves only that package.
unpublished   succeeds only when R2 has no release of --package --version (a published version is never replaced)
latest        latest.json of a release, for ext-core-latest and R2
"""
import argparse
import json
from pathlib import Path
import re
import sys
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
EXTTOOL = ROOT / "publish" / "exttool"
EXT_CORE = EXTTOOL / "ext-core"
# The packages a release seeds, and the workflow that publishes each.
SEEDED = {"ext-core": "ext-core.yml", "ext-fonts": "ext-fonts.yml", "ext-model-loader": "ext-model-loader.yml"}
# Packages whose payloads carry third-party builds, and how their release lists the corresponding source: ext-core
# has an archive next to each payload, ext-model-loader (libgomp, in the Linux payloads) a list for the package.
WITH_SOURCES = {"ext-core": "platform", "ext-model-loader": "package"}
# The local-models feed item that brings ext-model-loader to installed Zones (design/aicc/local_models.md section 11).
ENGINE_PACKAGE_ITEM = ROOT / "src" / "frame" / "local_models" / "model_apps" / "engine_packages" / "ext-model-loader.engine_package.json"
TABLE_DOC = ROOT / "design" / "app_service" / "paios\u5bb9\u5668\u9700\u6c42.md"
SCHEMA = "buckyos.ext-tools/v1"
PLATFORMS = ("linux-x86_64", "linux-aarch64", "darwin-arm64", "darwin-x86_64", "windows-x86_64")
DEFAULT_BASE_URL = "https://buckyos-installer.tbudr.top"
# A row of table B names its tool in the source column: who has to pin it.
CONDA_TOOLS = {"ffmpeg", "imagemagick", "poppler", "tesseract", "curl", "xz", "git", "tree", "unzip", "avahi", "libgbm"}
OFFICIAL_TOOLS = {"pandoc": "pandoc-", "python": "cpython-", "uv": "uv-", "node": "node-", "deno": "deno-", "jq": "jq-", "mingit": "MinGit-", "busybox": "busybox-", "libreoffice": "LibreOffice_", "noto-cjk": "NotoSansCJK-", "chromium": "chrome-for-testing-", "playwright-core": "playwright-core-"}


def table_commands(text):
    """The command column of table B."""
    start = text.index("**\u8868 B")
    end = text.index("**\u8868 C", start)
    commands = set()
    for line in text[start:end].splitlines():
        cells = line.split("|")
        if len(cells) < 4 or not line.startswith("|") or cells[1].strip() in ("\u547d\u4ee4", "---"):
            continue
        commands.update(re.findall(r"`([^`\s]+)`", re.sub(r"\uff08.*?\uff09", "", cells[1])))
    return commands


def check_table(table_text, manifest, conda_env_text, sources_text):
    errors = []
    documented = table_commands(table_text)
    provided = {p["command"] for p in manifest["provides"]}
    for name in sorted(documented - provided):
        errors.append(f"table B lists `{name}`, ext-manifest.json does not provide it")
    for name in sorted(provided - documented):
        errors.append(f"ext-manifest.json provides `{name}`, table B does not list it")
    for tool in sorted(CONDA_TOOLS):
        if not re.search(rf"^\s*-\s*{re.escape(tool)}\b", conda_env_text, re.M):
            errors.append(f"conda-env.yml does not ask for {tool}")
    for tool, prefix in sorted(OFFICIAL_TOOLS.items()):
        if not re.search(rf"\s{re.escape(prefix)}", sources_text):
            errors.append(f"sources.sha256 pins nothing for {tool}")
    return errors


def check_online(manifest, build_text, sources_text):
    """The online items a node downloads are the archives the build checked: the same version, layout and bytes."""
    errors = []
    pinned = {fields[0] for line in sources_text.splitlines() if (fields := line.split())}
    versions = dict(re.findall(r"^([A-Z_]+)=(\S+)$", build_text, re.M))
    items = {item["id"]: item for item in manifest.get("online", [])}
    for name, item in sorted(items.items()):
        for platform, entry in sorted(item["platforms"].items()):
            if entry["sha256"] not in pinned:
                errors.append(f"online {name} on {platform}: sources.sha256 does not pin the archive")
    chromium = items.get("chromium")
    if chromium is None:
        return errors + ["ext-manifest.json declares no online item `chromium`"]
    if chromium["version"] != versions.get("CHROMIUM_VERSION"):
        errors.append(f"online chromium is {chromium['version']}, build.sh checks {versions.get('CHROMIUM_VERSION')}")
    for platform in PLATFORMS:
        entry = chromium["platforms"].get(platform)
        if entry is None:
            errors.append(f"online chromium has nothing for {platform}")
            continue
        if f"/{chromium['version']}/" not in entry["url"]:
            errors.append(f"online chromium on {platform}: the address is not of {chromium['version']}")
        if entry.get("into") != f"chromium-{versions.get('CHROMIUM_REVISION')}":
            errors.append(f"online chromium on {platform}: not unpacked into chromium-{versions.get('CHROMIUM_REVISION')}, where Playwright looks")
    return errors


def request_of(url, method="GET"):
    # The host is behind Cloudflare, which refuses urllib's default User-Agent (403, error 1010).
    return urllib.request.Request(url, method=method, headers={"Cache-Control": "no-cache", "User-Agent": "buckyos-ext-tools/1"})


def fetch_json(url):
    with urllib.request.urlopen(request_of(url), timeout=60) as response:
        return json.loads(response.read())


def head_size(url):
    with urllib.request.urlopen(request_of(url, "HEAD"), timeout=60) as response:
        return int(response.headers.get("Content-Length", -1))


class NotReleased(ValueError):
    pass


class NotTheTree(ValueError):
    """The release is there, but it is not what the tree says."""


def manifest_differences(released, repo):
    """Where a release's ext-manifest.json and the tree's differ: every online item's url, sha256 and size on every
    platform, then any other field."""
    differences = []
    released_items = {item["id"]: item for item in released.get("online", [])}
    repo_items = {item["id"]: item for item in repo.get("online", [])}
    for item_id in sorted(set(released_items) | set(repo_items)):
        if item_id not in released_items or item_id not in repo_items:
            differences.append(f"online {item_id}: only in {'the tree' if item_id in repo_items else 'the release'}")
            continue
        ours, theirs = repo_items[item_id]["platforms"], released_items[item_id]["platforms"]
        found = []
        for platform in sorted(set(ours) | set(theirs)):
            if platform not in ours or platform not in theirs:
                found.append(f"online {item_id} on {platform}: only in {'the tree' if platform in ours else 'the release'}")
                continue
            found += [f"online {item_id} on {platform}: {field} differs" for field in ("url", "sha256", "size_bytes")
                      if ours[platform].get(field) != theirs[platform].get(field)]
        if not found and repo_items[item_id] != released_items[item_id]:
            found.append(f"online {item_id}: differs")
        differences += found
    for field in sorted(set(released) | set(repo)):
        if field != "online" and released.get(field) != repo.get(field):
            differences.append(f"{field} differs")
    return differences


def repo_manifest(name):
    return json.loads((EXTTOOL / name / "ext-manifest.json").read_text())


def check_artifact(artifact, prefix, what, base_url, head):
    path = artifact.get("path", "")
    if not path.startswith(prefix) or ".." in path.split("/"):
        raise ValueError(f"{what}: invalid artifact path: {path}")
    if not re.fullmatch(r"sha256:[0-9a-f]{64}", artifact.get("sha256", "")):
        raise ValueError(f"{what}: invalid artifact checksum")
    if not isinstance(artifact.get("size"), int) or artifact["size"] <= 0:
        raise ValueError(f"{what}: invalid artifact size")
    artifact["url"] = f"{base_url.rstrip('/')}/{path}"
    size = head(artifact["url"])
    if size != artifact["size"]:
        raise ValueError(f"{artifact['url']}: {size} bytes, the release says {artifact['size']}")


def resolve_package(name, version, base_url, fetch=fetch_json, head=head_size, repo=None):
    """`fetch` and `head` raising means the version is not released. `repo` is the tree's ext-manifest.json of the
    package (default: read from publish/exttool/); a release that carries another one raises NotTheTree."""
    release = fetch(f"{base_url}/ext-tools/{name}/{version}/manifest.json")
    if release.get("schema") != SCHEMA:
        raise ValueError(f"schema is {release.get('schema')}")
    package = release["packages"][name]
    if package.get("version") != version:
        raise ValueError(f"the release says {package.get('version')}")
    missing = [p for p in PLATFORMS if p not in package["platforms"]]
    if missing:
        raise ValueError(f"no payload for {', '.join(missing)}")
    sources = WITH_SOURCES.get(name)
    for platform, entry in package["platforms"].items():
        check_artifact(entry, f"ext-tools/{name}/{version}/{platform}/", platform, base_url, head)
        if sources == "platform":
            source = entry.get("corresponding_source")
            if not isinstance(source, dict):
                raise ValueError(f"{platform}: no corresponding source archive")
            if not re.fullmatch(r"sha256:[0-9a-f]{64}", source.get("manifest_sha256", "")):
                raise ValueError(f"{platform}: no valid source manifest checksum")
            check_artifact(source, f"ext-tools/{name}/{version}/{platform}/", platform, base_url, head)
    if sources == "package":
        listed = package.get("sources")
        if not isinstance(listed, list) or not listed:
            raise ValueError("no corresponding source archives")
        for source in listed:
            if not source.get("for"):
                raise ValueError(f"source {source.get('file')}: does not say what it is the source of")
            check_artifact(source, f"ext-tools/{name}/{version}/source/", f"source {source.get('file')}", base_url, head)
    differences = manifest_differences(package.get("manifest") or {}, repo if repo is not None else repo_manifest(name))
    if differences:
        raise NotTheTree(f"the released ext-manifest.json is not the tree's ({'; '.join(differences)}). "
                         f"A changed ext-manifest.json needs a new version")
    return package


def engine_package_differences(package, base_url, item):
    """Where the local-models feed item of ext-model-loader does not name this release (O12)."""
    if item is None:
        return ["there is none"]
    pikg = package.get("pikg") or {}
    expected = {
        "schema_version": 1,
        "id": "ext-model-loader",
        "version": package["version"],
        "url": f"{base_url.rstrip('/')}/{pikg.get('path', '')}",
        "pikg_digest": package.get("pikg_digest"),
        "platforms": list(package["platforms"]),
    }
    differences = [f"{field} is {item.get(field)!r}, the release has {value!r}" for field, value in expected.items() if item.get(field) != value]
    if pikg.get("sha256") != package.get("pikg_digest"):
        differences.append("the release's pikg_digest is not its .pikg's sha256")
    return differences


def resolve(versions, base_url, fetch=fetch_json, head=head_size, engine_package=ENGINE_PACKAGE_ITEM):
    """package -> version, as one pin file. Any package not released, or not the tree's, raises NotReleased, a line
    for each, and a main build must then fail. With ext-model-loader, `engine_package` (a path) is the local-models
    feed item that must name the release."""
    packages, errors = {}, []
    for name, version in versions.items():
        try:
            packages[name] = resolve_package(name, version, base_url, fetch, head)
        except NotTheTree as error:
            errors.append(f"{name} {version}: {error}.")
        except (urllib.error.URLError, OSError, ValueError, KeyError, TypeError) as error:
            errors.append(f"{name} {version} is not released: {error}. Publish it ({SEEDED[name]}) before pinning this version.")
    if "ext-model-loader" in packages:
        item = json.loads(Path(engine_package).read_text()) if Path(engine_package).is_file() else None
        differences = engine_package_differences(packages["ext-model-loader"], base_url, item)
        if differences:
            errors.append(f"the local-models feed item {engine_package} is not ext-model-loader {versions['ext-model-loader']}: "
                          f"{'; '.join(differences)}. Write it with publish/exttool/ext-model-loader/build.py feed-item "
                          f"(or take the artifact of ext-model-loader.yml) and run config-feed lock.")
    if errors:
        raise NotReleased("\n".join(errors))
    return {"schema": SCHEMA, "packages": packages}


def on_r2(name, version, base_url, fetch=fetch_json):
    """Whether R2 has a release of this version; anything but a 404 raises."""
    try:
        fetch(f"{base_url}/ext-tools/{name}/{version}/manifest.json")
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return False
        raise
    return True


def manifest_version(name):
    return json.loads((EXTTOOL / name / "ext-manifest.json").read_text())["version"]


def latest_of(version, release):
    package = release["packages"]["ext-core"]
    return {"schema": SCHEMA, "version": version, "pikg_digest": package.get("pikg_digest"), "platforms": package["platforms"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check-table")
    resolve_parser = commands.add_parser("resolve")
    resolve_parser.add_argument("--package", action="append", choices=sorted(SEEDED), help="default: every package a release seeds")
    resolve_parser.add_argument("--version", help="with one --package: this version instead of its ext-manifest.json's")
    resolve_parser.add_argument("--base-url", default=DEFAULT_BASE_URL)
    resolve_parser.add_argument("--engine-package", type=Path, default=ENGINE_PACKAGE_ITEM, help="the local-models feed item of ext-model-loader (default: the tree's)")
    resolve_parser.add_argument("--output", type=Path, required=True)
    unpublished_parser = commands.add_parser("unpublished")
    unpublished_parser.add_argument("--package", required=True, choices=sorted(SEEDED))
    unpublished_parser.add_argument("--version", required=True)
    unpublished_parser.add_argument("--base-url", default=DEFAULT_BASE_URL)
    latest_parser = commands.add_parser("latest")
    latest_parser.add_argument("--version", required=True)
    latest_parser.add_argument("--manifest", type=Path, required=True)
    latest_parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "check-table":
        manifest = json.loads((EXT_CORE / "ext-manifest.json").read_text())
        sources = (EXT_CORE / "sources.sha256").read_text()
        errors = check_table(TABLE_DOC.read_text(encoding="utf-8"), manifest, (EXT_CORE / "conda-env.yml").read_text(), sources)
        errors += check_online(manifest, (EXT_CORE / "build.sh").read_text(encoding="utf-8"), sources)
        for error in errors:
            print(error, file=sys.stderr)
        return 1 if errors else 0
    if args.command == "latest":
        release = json.loads(args.manifest.read_text())
        args.output.write_text(json.dumps(latest_of(args.version, release), indent=2) + "\n")
        return 0
    if args.command == "unpublished":
        if on_r2(args.package, args.version, args.base_url):
            print(f"{args.package} {args.version} is already on R2: a published version is never replaced; raise the version in ext-manifest.json", file=sys.stderr)
            return 1
        return 0
    names = args.package or list(SEEDED)
    if args.version and len(names) != 1:
        resolve_parser.error("--version takes one --package")
    versions = {name: args.version or manifest_version(name) for name in names}
    try:
        release = resolve(versions, args.base_url, engine_package=args.engine_package)
    except NotReleased as error:
        print(error, file=sys.stderr)
        return 1
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(release, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
