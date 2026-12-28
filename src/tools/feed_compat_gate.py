#!/usr/bin/env python3
"""Compatibility gate of the configuration subscription (design/arch/config_feed.md sections 8.7 and 13).

Every compatibility version of a namespace that is still published has a source directory: the current one
(src/frame/aicc/driver_metadata) and the frozen ones (driver_metadata_compat/v<N>). For each of them the gate

  - runs `config-feed check-lock` and `config-feed build` to get the candidate snapshot,
  - checks the candidate with the baseline checker of that version, the pinned `aicc` binary that
    feed.checker.json names: the oldest client of the version must accept what is about to be published,
  - rebuilds what feed.published.json says is published and checks it with the same checker,

and for the version the AICC in this tree subscribes to, it also checks the candidate and the published
configuration with that AICC (`aicc check-feed`): a newer client must keep accepting what is already out.

  feed_compat_gate.py                         all source directories (developers, CI)
  feed_compat_gate.py --candidate <feed_root> also check the snapshots about to be signed in <feed_root>
  feed_compat_gate.py --live                  also download the public streams, verify and check them
  feed_compat_gate.py freeze                  copy the published state of the current version into
                                              driver_metadata_compat/v<N> before the version is raised

A version whose feed.checker.json is missing, or whose checker cannot be had or has another SHA-256, fails. Only
a manifest that says "status": "development" (a version no client has been released for) is checked with the
AICC of this tree. The checker binary is cached by its SHA-256, and hashed again every time it is used.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import platform as host_platform
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path

SRC_DIR = Path(__file__).resolve().parent.parent
REPO_DIR = SRC_DIR.parent
CHECKER_FILE = "feed.checker.json"
PUBLISHED_FILE = "feed.published.json"
LAYOUT_FILE = "feed.layout.json"
DEFAULT_CHANNEL = "stable"
DEFAULT_URL = "https://aimeta.buckyos.org"
TRUST_FILE = SRC_DIR / "kernel" / "config_feed" / "official-publishers.json"
STATUSES = ("development", "provisional", "frozen")
ITEM_PATH = re.compile(r"items/[0-9a-f]{64}\.json")


@dataclass(frozen=True)
class Namespace:
    name: str
    current: Path
    frozen: Path
    package: str
    binary: str


NAMESPACES = (
    Namespace(
        name="aicc",
        current=SRC_DIR / "frame" / "aicc" / "driver_metadata",
        frozen=SRC_DIR / "frame" / "aicc" / "driver_metadata_compat",
        package="aicc",
        binary="aicc",
    ),
)


class GateError(Exception):
    pass


def current_platform() -> str:
    machine = host_platform.machine().lower()
    arch = {"amd64": "x86_64", "x86_64": "x86_64", "arm64": "aarch64", "aarch64": "aarch64"}.get(machine, machine)
    system = {"linux": "linux", "darwin": "macos", "win32": "windows"}.get(sys.platform, sys.platform)
    return f"{system}-{arch}"


def default_cache() -> Path:
    base = os.environ.get("XDG_CACHE_HOME") or str(Path.home() / ".cache")
    return Path(base) / "buckyos" / "feed-compat"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def read_json(path: Path) -> dict:
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise GateError(f"{path} is missing") from None
    except (OSError, ValueError) as error:
        raise GateError(f"{path}: {error}") from None
    if not isinstance(value, dict):
        raise GateError(f"{path}: not a JSON object")
    return value


def stream_path(compat_version: int, channel: str) -> str:
    return channel if compat_version == 1 else f"v{compat_version}/{channel}"


def layout_of(source: Path) -> tuple[str, int]:
    layout = read_json(source / LAYOUT_FILE)
    version = layout.get("compat_version", 1)
    if not isinstance(layout.get("namespace"), str) or not isinstance(version, int) or version < 1:
        raise GateError(f"{source / LAYOUT_FILE}: needs a namespace and a compat_version of at least 1")
    return layout["namespace"], version


@dataclass
class Stream:
    namespace: Namespace
    source: Path
    compat_version: int
    current: bool

    @property
    def label(self) -> str:
        return f"{self.namespace.name} compat version {self.compat_version}"


def streams_of(namespace: Namespace) -> list[Stream]:
    name, version = layout_of(namespace.current)
    if name != namespace.name:
        raise GateError(f"{namespace.current}: layout is for namespace `{name}`")
    streams = [Stream(namespace, namespace.current, version, True)]
    if namespace.frozen.is_dir():
        for entry in sorted(namespace.frozen.iterdir()):
            if not entry.is_dir():
                continue
            match = re.fullmatch(r"v([1-9][0-9]*)", entry.name)
            frozen_name, frozen_version = layout_of(entry)
            if match is None or int(match.group(1)) != frozen_version or frozen_name != namespace.name:
                raise GateError(f"{entry}: must be named v<N> and hold compat version N of `{namespace.name}`")
            if frozen_version >= version:
                raise GateError(f"{entry}: not older than the current compat version {version}")
            streams.append(Stream(namespace, entry, frozen_version, False))
    return streams


@dataclass
class Checker:
    """What checks a stream as its oldest client: a pinned binary, or the AICC of this tree."""

    status: str
    binary: Path | None
    baseline: str | None = None

    @property
    def uses_current(self) -> bool:
        return self.binary is None


def load_checker_manifest(stream: Stream) -> dict:
    path = stream.source / CHECKER_FILE
    manifest = read_json(path)
    status = manifest.get("status")
    if status not in STATUSES:
        raise GateError(f"{path}: status must be one of {', '.join(STATUSES)}")
    if manifest.get("namespace") != stream.namespace.name or manifest.get("compat_version") != stream.compat_version:
        raise GateError(f"{path}: is not the manifest of {stream.label}")
    if status == "development":
        if not stream.current:
            raise GateError(f"{path}: a frozen directory cannot be in development")
        if manifest.get("binaries"):
            raise GateError(f"{path}: a version in development pins no checker")
        return manifest
    if not re.fullmatch(r"[0-9a-f]{40}", str(manifest.get("baseline", ""))):
        raise GateError(f"{path}: baseline must be the full commit of the baseline client")
    binaries = manifest.get("binaries")
    if not isinstance(binaries, dict) or not binaries:
        raise GateError(f"{path}: pins no checker binary")
    for platform, entry in binaries.items():
        if not isinstance(entry, dict) or not re.fullmatch(r"[0-9a-f]{64}", str(entry.get("sha256", ""))):
            raise GateError(f"{path}: binaries.{platform} needs a sha256")
        if not str(entry.get("url", "")).startswith("https://"):
            raise GateError(f"{path}: binaries.{platform} needs an https url")
    return manifest


def download(url: str, target: Path) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    partial = target.with_name(target.name + ".part")
    try:
        with urllib.request.urlopen(url, timeout=120) as response, open(partial, "wb") as out:
            shutil.copyfileobj(response, out)
        os.replace(partial, target)
    finally:
        partial.unlink(missing_ok=True)


def resolve_checker(stream: Stream, cache: Path, local_binaries: list[Path] | None = None) -> Checker:
    manifest = load_checker_manifest(stream)
    if manifest["status"] == "development":
        return Checker("development", None)
    platform = current_platform()
    entry = manifest["binaries"].get(platform)
    if entry is None:
        raise GateError(f"{stream.source / CHECKER_FILE}: no checker for {platform}; run the gate on one of {', '.join(sorted(manifest['binaries']))}")
    expected = entry["sha256"]
    cached = cache / expected / stream.namespace.binary
    if not cached.is_file():
        local = next((path for path in local_binaries or [] if path.is_file() and sha256_file(path) == expected), None)
        if local is not None:
            cached.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(local, cached)
        else:
            try:
                download(entry["url"], cached)
            except Exception as error:
                raise GateError(f"{stream.label}: checker not available from {entry['url']}: {error}") from None
    actual = sha256_file(cached)
    if actual != expected:
        cached.unlink(missing_ok=True)
        raise GateError(f"{stream.label}: checker has sha256 {actual}, {CHECKER_FILE} pins {expected}")
    cached.chmod(0o755)
    return Checker(manifest["status"], cached, manifest["baseline"])


class Tools:
    """The commands the gate runs; tests replace them."""

    def __init__(self, config_feed: list[str] | None = None, aicc: dict[str, list[str]] | None = None):
        self._config_feed = config_feed
        self._aicc = aicc or {}
        self._built: dict[tuple[str, str], list[str]] = {}

    def config_feed(self, *args: str) -> subprocess.CompletedProcess:
        command = self._config_feed or self._build("config_feed", "config-feed")
        return run(command + list(args))

    def current_client(self, namespace: Namespace) -> list[str]:
        return self._aicc.get(namespace.name) or self._build(namespace.package, namespace.binary)

    def _build(self, package: str, binary: str) -> list[str]:
        """Builds a binary of this tree once and returns its path, so a check prints only its own output."""
        if (package, binary) not in self._built:
            result = run(["cargo", "build", "--quiet", "--message-format=json", "-p", package, "--bin", binary])
            executable, errors = None, []
            for line in result.stdout.splitlines():
                try:
                    message = json.loads(line)
                except ValueError:
                    continue
                if message.get("reason") == "compiler-artifact" and message["target"]["name"] == binary:
                    executable = message.get("executable") or executable
                elif message.get("reason") == "compiler-message" and message["message"].get("level") == "error":
                    errors.append(message["message"].get("rendered") or message["message"].get("message", ""))
            if result.returncode != 0 or not executable:
                detail = "\n".join(errors).strip() or result.stderr.strip()
                raise GateError(f"cannot build {binary} of this tree:\n{detail}")
            self._built[(package, binary)] = [executable]
        return self._built[(package, binary)]


def run(command: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(command, cwd=SRC_DIR, capture_output=True, text=True)


def last_lines(result: subprocess.CompletedProcess, limit: int = 40) -> str:
    lines = [line for line in (result.stdout + result.stderr).splitlines() if line.strip()]
    return "\n".join("    " + line for line in lines[-limit:])


@dataclass
class Report:
    passed: list[str] = field(default_factory=list)
    failed: list[str] = field(default_factory=list)

    def ok(self, message: str) -> None:
        self.passed.append(message)
        print(f"ok    {message}", flush=True)

    def fail(self, message: str, detail: str = "") -> None:
        self.failed.append(message)
        print(f"FAIL  {message}" + (f"\n{detail}" if detail else ""), flush=True)


def build_candidate(tools: Tools, source: Path, out: Path, channel: str) -> tuple[Path, Path]:
    """Builds `source` into the publish folder `out`: its unsigned snapshot and its namespace directory."""
    namespace, version = layout_of(source)
    result = tools.config_feed("check-lock", str(source))
    if result.returncode != 0:
        raise GateError(f"{source}: the lock file is stale\n{last_lines(result)}")
    result = tools.config_feed("build", str(source), "--channel", channel, "--out", str(out))
    if result.returncode != 0:
        raise GateError(f"{source}: config-feed build failed\n{last_lines(result)}")
    return out / namespace / stream_path(version, channel) / "snapshot.unsigned.json", out / namespace


def ensure_commit(commit: str) -> None:
    probe = ["git", "-C", str(REPO_DIR), "cat-file", "-e", f"{commit}^{{commit}}"]
    if subprocess.run(probe, capture_output=True).returncode == 0:
        return
    fetched = subprocess.run(
        ["git", "-C", str(REPO_DIR), "fetch", "--no-tags", "--depth=1", "origin", commit], capture_output=True, text=True
    )
    if fetched.returncode != 0 or subprocess.run(probe, capture_output=True).returncode != 0:
        raise GateError(f"commit {commit} is not in this clone and could not be fetched\n{last_lines(fetched)}")


def export_source(commit: str, path: str, target: Path) -> Path:
    """The source directory `path` as it was at `commit`."""
    ensure_commit(commit)
    target.mkdir(parents=True, exist_ok=True)
    archive = subprocess.run(["git", "-C", str(REPO_DIR), "archive", commit, "--", path], capture_output=True)
    if archive.returncode != 0:
        raise GateError(f"git archive {commit} {path}: {archive.stderr.decode(errors='replace').strip()}")
    unpack = subprocess.run(["tar", "-x", "-C", str(target)], input=archive.stdout, capture_output=True)
    if unpack.returncode != 0:
        raise GateError(f"unpack {path} of {commit}: {unpack.stderr.decode(errors='replace').strip()}")
    return target / path


def load_published(stream: Stream) -> dict | None:
    path = stream.source / PUBLISHED_FILE
    if not path.exists():
        return None
    record = read_json(path)
    if record.get("namespace") != stream.namespace.name or record.get("compat_version") != stream.compat_version:
        raise GateError(f"{path}: is not the record of {stream.label}")
    if not re.fullmatch(r"[0-9a-f]{40}", str(record.get("commit", ""))):
        raise GateError(f"{path}: commit must be the full commit the stream was published from")
    source = record.get("source")
    if not isinstance(source, str) or source.startswith("/") or ".." in Path(source).parts:
        raise GateError(f"{path}: source must be the repository path of the published directory")
    return record


def entries_of(snapshot: Path) -> dict[tuple[str, str], dict]:
    text = snapshot.read_text(encoding="utf-8").strip()
    if text.startswith("{"):
        claims = json.loads(text)
    else:
        payload = text.split(".")[1]
        claims = json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))
    return {(item["kind"], item["id"]): item for item in claims["items"]}


def entry_differences(left: dict, right: dict, left_name: str, right_name: str) -> list[str]:
    out = [f"{kind}/{name}: only in {left_name}" for kind, name in sorted(set(left) - set(right))]
    out += [f"{kind}/{name}: only in {right_name}" for kind, name in sorted(set(right) - set(left))]
    out += [f"{kind}/{name}: differs" for (kind, name) in sorted(set(left) & set(right)) if left[(kind, name)] != right[(kind, name)]]
    return out


def check_snapshot(report: Report, what: str, command: list[str], snapshot: Path, namespace_dir: Path) -> None:
    result = run(command + ["check-feed", str(snapshot), str(namespace_dir)])
    if result.returncode == 0:
        report.ok(what)
    else:
        report.fail(what, last_lines(result))


def download_live(url: str, stream: Stream, channel: str, target: Path) -> Path:
    """The public snapshot of a stream and every item it lists, as a publish folder."""
    base = f"{url.rstrip('/')}/{stream.namespace.name}"
    root = target / stream.namespace.name
    relative = f"{stream_path(stream.compat_version, channel)}/snapshot.jwt"
    snapshot = root / relative
    download(f"{base}/{relative}", snapshot)
    for item in entries_of(snapshot).values():
        if not ITEM_PATH.fullmatch(item["path"]):
            raise GateError(f"{stream.label}: unexpected item path {item['path']!r} in the public snapshot")
        if not (root / item["path"]).is_file():
            download(f"{base}/{item['path']}", root / item["path"])
    return snapshot


def check_stream(report: Report, tools: Tools, stream: Stream, args: argparse.Namespace, work: Path) -> None:
    label = stream.label
    try:
        checker = resolve_checker(stream, args.checker_cache, args.checker_bin)
    except GateError as error:
        report.fail(f"{label}: baseline checker", f"    {error}")
        return
    current = tools.current_client(stream.namespace)
    baseline = current if checker.uses_current else [str(checker.binary)]
    baseline_name = "the AICC of this tree (version in development)" if checker.uses_current else f"baseline client {checker.baseline[:9]} ({checker.status})"

    def check_both(what: str, snapshot: Path, namespace_dir: Path) -> None:
        check_snapshot(report, f"{label}: {what} accepted by {baseline_name}", baseline, snapshot, namespace_dir)
        if stream.current and not checker.uses_current:
            check_snapshot(report, f"{label}: {what} accepted by the AICC of this tree", current, snapshot, namespace_dir)

    try:
        candidate, candidate_dir = build_candidate(tools, stream.source, work / "candidate", args.channel)
    except GateError as error:
        report.fail(f"{label}: candidate", f"    {error}")
        return
    check_both("candidate", candidate, candidate_dir)

    if args.candidate is not None:
        signed_root = args.candidate / stream.namespace.name
        to_sign = signed_root / stream_path(stream.compat_version, args.channel) / "snapshot.unsigned.json"
        if to_sign.is_file():
            differences = entry_differences(entries_of(candidate), entries_of(to_sign), "this tree", str(to_sign))
            if differences:
                report.fail(f"{label}: {to_sign} is what this tree builds", "\n".join("    " + d for d in differences[:20]))
            else:
                report.ok(f"{label}: {to_sign} is what this tree builds")
            check_both(f"snapshot to sign {to_sign}", to_sign, signed_root)
        elif args.compat is None or stream.compat_version in args.compat:
            report.fail(f"{label}: no snapshot to sign at {to_sign}")

    try:
        record = load_published(stream)
    except GateError as error:
        report.fail(f"{label}: publish record", f"    {error}")
        return
    published = None
    if record is None:
        if checker.uses_current:
            report.ok(f"{label}: nothing published yet")
        else:
            report.fail(f"{label}: {PUBLISHED_FILE} is missing: a released version records what it published")
    else:
        try:
            source = export_source(record["commit"], record["source"], work / "published-source")
            published, published_dir = build_candidate(tools, source, work / "published", args.channel)
        except GateError as error:
            report.fail(f"{label}: published configuration of {record['commit'][:9]}", f"    {error}")
        else:
            check_both(f"published configuration ({record['commit'][:9]})", published, published_dir)

    if args.live:
        try:
            live = download_live(args.url, stream, args.channel, work / "live")
        except Exception as error:
            report.fail(f"{label}: public stream at {args.url}", f"    {error}")
            return
        verified = tools.config_feed("verify", str(work / "live"), "--trust", str(args.trust))
        if verified.returncode == 0:
            report.ok(f"{label}: public snapshot verifies with {args.trust.name}")
        else:
            report.fail(f"{label}: public snapshot verifies with {args.trust.name}", last_lines(verified))
        if published is not None:
            differences = entry_differences(entries_of(published), entries_of(live), PUBLISHED_FILE, "the public snapshot")
            if differences:
                report.fail(f"{label}: {PUBLISHED_FILE} matches the public snapshot", "\n".join("    " + d for d in differences[:20]))
            else:
                report.ok(f"{label}: {PUBLISHED_FILE} matches the public snapshot")
        check_both("public snapshot", live, work / "live" / stream.namespace.name)


def run_gate(args: argparse.Namespace, tools: Tools | None = None) -> Report:
    tools = tools or Tools()
    report = Report()
    for namespace in NAMESPACES:
        try:
            streams = streams_of(namespace)
        except GateError as error:
            report.fail(f"{namespace.name}: source directories", f"    {error}")
            continue
        for stream in streams:
            if args.compat is not None and stream.compat_version not in args.compat:
                continue
            with tempfile.TemporaryDirectory(prefix="feed-compat-") as work:
                check_stream(report, tools, stream, args, Path(work))
    return report


def freeze(args: argparse.Namespace, tools: Tools | None = None) -> int:
    """Copies the published state of the current version into driver_metadata_compat/v<N>."""
    tools = tools or Tools()
    namespace = next((n for n in NAMESPACES if n.name == args.namespace), None)
    if namespace is None:
        raise GateError(f"unknown namespace `{args.namespace}`")
    stream = streams_of(namespace)[0]
    manifest = load_checker_manifest(stream)
    if manifest["status"] != "frozen" and not args.rehearsal:
        raise GateError(f"{stream.label}: its checker is `{manifest['status']}`; freeze the checker of the first release before the version is raised")
    record = load_published(stream)
    if record is None:
        raise GateError(f"{stream.label}: {PUBLISHED_FILE} is missing, nothing to freeze")
    target = namespace.frozen / f"v{stream.compat_version}"
    if target.exists():
        raise GateError(f"{target} already exists")
    with tempfile.TemporaryDirectory(prefix="feed-freeze-") as temp:
        work = Path(temp)
        source = export_source(record["commit"], record["source"], work / "source")
        rebuilt, _ = build_candidate(tools, source, work / "rebuilt", args.channel)
        if not args.skip_live:
            live = download_live(args.url, stream, args.channel, work / "live")
            verified = tools.config_feed("verify", str(work / "live"), "--trust", str(args.trust))
            if verified.returncode != 0:
                raise GateError(f"the public snapshot does not verify\n{last_lines(verified)}")
            differences = entry_differences(entries_of(rebuilt), entries_of(live), f"commit {record['commit'][:9]}", "the public snapshot")
            if differences:
                raise GateError("the published commit does not rebuild the public snapshot:\n" + "\n".join("    " + d for d in differences[:20]))
        namespace.frozen.mkdir(parents=True, exist_ok=True)
        shutil.copytree(source, target)
    for name in (CHECKER_FILE, PUBLISHED_FILE):
        shutil.copyfile(stream.source / name, target / name)
    print(f"froze {stream.label} of commit {record['commit'][:9]} into {target}")
    print(f"next: raise compat_version in {stream.source / LAYOUT_FILE}, write a development {CHECKER_FILE} there and remove its {PUBLISHED_FILE}")
    return 0


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("command", nargs="?", choices=("check", "freeze"), default="check")
    parser.add_argument("--channel", default=DEFAULT_CHANNEL)
    parser.add_argument("--compat", type=int, action="append", help="only this compatibility version (repeatable)")
    parser.add_argument("--candidate", type=Path, help="publish folder whose unsigned snapshots are about to be signed")
    parser.add_argument("--live", action="store_true", help="also download, verify and check the public streams")
    parser.add_argument("--url", default=DEFAULT_URL, help="the public source that --live and freeze read")
    parser.add_argument("--trust", type=Path, default=TRUST_FILE, help="trust table the public snapshots are verified with")
    parser.add_argument("--checker-cache", type=Path, default=default_cache())
    parser.add_argument("--checker-bin", type=Path, action="append", help="a local copy of a pinned checker (repeatable); used only when its SHA-256 is the pinned one")
    parser.add_argument("--namespace", default=NAMESPACES[0].name, help="freeze: the namespace to freeze")
    parser.add_argument("--skip-live", action="store_true", help="freeze: do not compare with the public snapshot")
    parser.add_argument("--rehearsal", action="store_true", help="freeze: allow a checker that is not frozen yet")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    try:
        if args.command == "freeze":
            return freeze(args)
        report = run_gate(args)
    except GateError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    print(f"feed compatibility gate: {len(report.passed)} passed, {len(report.failed)} failed")
    return 1 if report.failed or not report.passed else 0


if __name__ == "__main__":
    sys.exit(main())
