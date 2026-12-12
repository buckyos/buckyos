#!/usr/bin/env python3
"""Publish the schemas of publish/schemas/ to https://ndn.buckyos.org/ (notepads/aiws-scene-template-schema-todo.md §3.9, S4).

    python3 publish/schemas/publish.py check                   every document well formed; the lock matches
    python3 publish/schemas/publish.py lock <url>               record a final version (v1 on) in schemas.lock.json
    python3 publish/schemas/publish.py stage <dir>              write the tree the site serves into <dir>
    python3 publish/schemas/publish.py push <user@host:/path>   stage into a temporary folder, then rsync it there
                                         [--dry-run]            (rsync -n: list what would change)

The site serves two trees (gateway: `/schemas/…` as a `dir` service, `/ndn/<ObjId>` as `cyfs-dir`):

    schemas/<name>/v<major>.json              every document, as it is in the repository (drafts too)
    ndn/<name>-v<major>.cyschema.cyobj         each final version as a bare named object (its RFC 8785 text); cyfs-dir
                                               takes the type from the file name and serves it by ObjId

A final version never changes: `lock` refuses to change an entry, and the aiworkspace test
(store/tests/scene.rs) and this `check` fail when a locked document no longer has its ObjId. v0 drafts are served but
never locked. ObjId = `cyschema:` + SHA-256 of the document's RFC 8785 (JCS) text; the Rust and TypeScript sides compute
the same (publish/schemas/tests/jcs-vectors.json), this script only for the plain JSON a schema is (strings, integers,
booleans, null, simple decimals).

Pushing is an operation on the aimeta machine: ask the owner before running `push` without `--dry-run`, and back up
the gateway configuration first (/root/backups/aimeta-gateway-config/). This script never changes the gateway.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
LOCK = HERE / "schemas.lock.json"
BASE = "https://ndn.buckyos.org/schemas/"
DIALECT = "https://json-schema.org/draft/2020-12/schema"
URL = re.compile(r"^https://ndn\.buckyos\.org/schemas/([a-z0-9][a-z0-9-]*(?:/[a-z0-9][a-z0-9-]*)*)/v(0|[1-9][0-9]*)\.json$")


def jcs(value) -> str:
    """RFC 8785 text of plain JSON: keys sorted by UTF-16 code units, no whitespace, shortest numbers."""
    if value is None:
        return "null"
    if value is True:
        return "true"
    if value is False:
        return "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        if not math.isfinite(value):
            raise ValueError("JSON has no NaN or infinity")
        if value == int(value) and abs(value) < 1e21:
            return str(int(value))
        text = repr(value)
        if "e" in text or "E" in text:
            raise ValueError(f"{text}: exponent numbers are not handled here; compute the ObjId with the Rust test")
        return text
    if isinstance(value, str):
        return json.dumps(value, ensure_ascii=False)
    if isinstance(value, list):
        return "[" + ",".join(jcs(v) for v in value) + "]"
    if isinstance(value, dict):
        keys = sorted(value, key=lambda k: k.encode("utf-16-be"))
        return "{" + ",".join(json.dumps(k, ensure_ascii=False) + ":" + jcs(value[k]) for k in keys) + "}"
    raise TypeError(f"not JSON: {value!r}")


def obj_id(doc) -> str:
    return "cyschema:" + hashlib.sha256(jcs(doc).encode("utf-8")).hexdigest()


def documents() -> dict[str, tuple[Path, dict]]:
    """Every `<name>/v<major>.json` under publish/schemas/, by its `$id` (which must be where it lies)."""
    out: dict[str, tuple[Path, dict]] = {}
    for path in sorted(HERE.rglob("v*.json")):
        rel = path.relative_to(HERE).as_posix()
        if rel.startswith("tests/"):
            continue
        doc = json.loads(path.read_text(encoding="utf-8"))
        url = doc.get("$id")
        if url != BASE + rel:
            raise SystemExit(f"{rel}: $id must be {BASE + rel}, is {url!r}")
        if doc.get("$schema") != DIALECT:
            raise SystemExit(f"{rel}: $schema must be {DIALECT}")
        out[url] = (path, doc)
    return out


def major(url: str) -> int:
    m = URL.match(url)
    if not m:
        raise SystemExit(f"{url}: not https://ndn.buckyos.org/schemas/<name>/v<major>.json")
    return int(m.group(2))


def read_lock() -> dict:
    return json.loads(LOCK.read_text(encoding="utf-8"))


def check() -> dict[str, tuple[Path, dict]]:
    docs = documents()
    for url, (_, doc) in docs.items():
        major(url)
        kind = doc.get("x-buckyos:obj-type")
        if kind is not None and not re.fullmatch(r"[a-z0-9-]{1,64}", str(kind)):
            raise SystemExit(f"{url}: x-buckyos:obj-type must be lower-case letters, digits and -")
    for item in read_lock()["items"]:
        url = item["url"]
        if url not in docs:
            raise SystemExit(f"locked {url} is missing")
        now = obj_id(docs[url][1])
        if now != item["obj_id"]:
            raise SystemExit(f"{url} changed after it was final: locked {item['obj_id']}, now {now}")
    for url in docs:
        if major(url) >= 1 and url not in {i["url"] for i in read_lock()["items"]}:
            raise SystemExit(f"{url} is a final version (v1 on) and not locked: run `publish.py lock {url}`")
    return docs


def lock(url: str) -> None:
    docs = documents()
    if url not in docs:
        raise SystemExit(f"no document {url}")
    if major(url) == 0:
        raise SystemExit("v0 is a draft: drafts are never locked")
    data = read_lock()
    id_now = obj_id(docs[url][1])
    for item in data["items"]:
        if item["url"] == url:
            if item["obj_id"] != id_now:
                raise SystemExit(f"{url} is locked as {item['obj_id']}; a final version never changes: publish v{major(url) + 1}")
            print(f"{url} already locked as {id_now}")
            return
    data["items"].append({"url": url, "obj_id": id_now})
    data["items"].sort(key=lambda i: i["url"])
    LOCK.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"locked {url} as {id_now}")


def stage(target: Path) -> None:
    docs = check()
    locked = {i["url"] for i in read_lock()["items"]}
    for url, (path, doc) in docs.items():
        rel = url[len("https://ndn.buckyos.org/"):]
        out = target / rel
        out.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, out)
        if url in locked:
            name, ver = URL.match(url).group(1, 2)
            cyobj = target / "ndn" / f"{name.replace('/', '-')}-v{ver}.cyschema.cyobj"
            cyobj.parent.mkdir(parents=True, exist_ok=True)
            cyobj.write_text(jcs(doc), encoding="utf-8")
            print(f"{obj_id(doc)}  {cyobj.relative_to(target)}")
        print(f"{url}")


def push(dest: str, dry_run: bool) -> None:
    with tempfile.TemporaryDirectory(prefix="schemas-") as tmp:
        stage(Path(tmp))
        # no --delete: a version once served stays served
        cmd = ["rsync", "-rlt", "--itemize-changes", *(["-n"] if dry_run else []), f"{tmp}/", dest]
        print(" ".join(cmd), file=sys.stderr)
        subprocess.run(cmd, check=True)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("check")
    p = sub.add_parser("lock")
    p.add_argument("url")
    p = sub.add_parser("stage")
    p.add_argument("dir", type=Path)
    p = sub.add_parser("push")
    p.add_argument("dest")
    p.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()
    if a.cmd == "check":
        print(f"{len(check())} documents, {len(read_lock()['items'])} locked")
    elif a.cmd == "lock":
        lock(a.url)
    elif a.cmd == "stage":
        stage(a.dir)
    else:
        push(a.dest, a.dry_run)


if __name__ == "__main__":
    main()
