#!/usr/bin/env python3
"""Build the official model Apps listed in models.json (design/aicc/local_models.md §5.1).

For each model: `buckyos pikg init/build --kind model` over the local weights folder, giving the
AppDoc, the weight PackageMeta (+ its .cyobj) and the `local-models` feed item. Optionally lay out
a cyfs-ndn-dir tree for the download service (weights hard-linked, `dirobj.meta` naming the root
`model`, the PackageMeta .cyobj next to it) and install the feed items into `apps/`.

  python3 build_model_apps.py --prefix https://<download service>/ndn --weights-root <dir> \
      --out <work dir> [--serve-root <ndn-dir root>] [--install] [--only <app name>] [--models <list>] \
      [--sources-root <dir> --llama-cpp <llama.cpp checkout> [--convert-python <python>]]
  python3 build_model_apps.py verify --prefix https://<download service>/ndn [--only <app name>] [--items <dir>]

`--weights-root/<weights_dir>` holds each model's upstream files. What the download service leaves
out of a `cydir` is not content, so `pikg build` leaves it out too and it is not laid out: hidden
names (`.DS_Store`, `.git`, ...), `*.cyobj`, `dirobj.meta`, `object.template` and what file managers
leave behind (`NOT_SERVED`). What the two would read differently is refused before `pikg` runs, as
`pikg build` refuses it: a symlink to a folder, a symlink that does not reach a file inside the
folder, a special file. `--install` is for official builds only (`--prefix` must be the official
service): it writes `apps/<name>.model_app.json`; run `config-feed lock` afterwards.

`verify` checks that the download service serves what each item of `apps/` (or `--items`) pins: the
PackageMeta byte for byte under its id, and the `cydir` closure it names, every DirObject, FileObject
and chunk list under the id it is referenced by (names and sizes included), every chunk present with
its size.

A model with a `convert` section is converted here, on the publishing machine, never on a node:
`--sources-root/<convert.source_dir>` holds the upstream repository at the pinned revision (every
`model.upstream` file is checked), each `convert.runs` entry is one run of llama.cpp's
`convert_hf_to_gguf.py` (from `--llama-cpp`, the `convert.llama_cpp` release, with the Python that
has its requirements), and the outputs must be byte-identical to `convert.outputs`. Weights already
in place with those digests are not converted again.
"""

import hashlib

import argparse
import json
import os
import shlex
import shutil
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
OFFICIAL_PREFIX = "https://aimeta.buckyos.org/ndn"
# Besides hidden names and `*.cyobj`, what the download service (cyfs-ndn NdnDirServer `is_not_content`) and
# `pikg build --content-dir` leave out of a `cydir`.
NOT_SERVED = ("dirobj.meta", "object.template", "__MACOSX", "Thumbs.db", "ehthumbs.db", "desktop.ini", "$RECYCLE.BIN",
              "System Volume Information")


def app_name(catalog_id: str, variant: str) -> str:
    raw = f"{catalog_id}-{variant}".lower()
    mapped = "".join(c if c.isascii() and c.isalnum() else "-" for c in raw)
    return "-".join(p for p in mapped.split("-") if p)


def run(cmd, env=None):
    proc = subprocess.run(cmd, env=env, capture_output=True, text=True)
    if proc.returncode != 0:
        sys.stderr.write(proc.stdout + proc.stderr)
        raise SystemExit(f"failed: {' '.join(cmd)}")
    return proc.stdout


def link_or_copy(src: Path, dst: Path):
    if dst.exists():
        dst.unlink()
    try:
        os.link(src, dst)
    except OSError:
        shutil.copy2(src, dst)


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 22), b""):
            digest.update(chunk)
    return digest.hexdigest()


def matches(path: Path, expected: dict) -> bool:
    return path.is_file() and path.stat().st_size == expected["size"] and sha256_of(path) == expected["sha256"]


def not_served(name: str) -> bool:
    return name.startswith(".") or name.endswith(".cyobj") or name in NOT_SERVED


def served_entries(weights: Path):
    """The folders and files (relative paths) the `cydir` of a weights folder holds, and what `pikg build` refuses
    because the download service would read it differently. A `not_served` name is not looked at."""
    root = weights.resolve()
    dirs, files, refused = [], [], []
    pending = [Path()]
    while pending:
        rel_dir = pending.pop()
        for entry in sorted(os.scandir(weights / rel_dir), key=lambda e: e.name):
            if not_served(entry.name):
                continue
            rel = rel_dir / entry.name
            if entry.is_symlink():
                target = Path(entry.path).resolve()
                if target.is_dir():
                    refused.append(f"{rel.as_posix()} (symlink to a folder)")
                elif not target.is_file() or not target.is_relative_to(root):
                    refused.append(f"{rel.as_posix()} (symlink that does not reach a file inside the folder)")
                else:
                    files.append(rel)
            elif entry.is_dir(follow_symlinks=False):
                dirs.append(rel)
                pending.append(rel)
            elif entry.is_file(follow_symlinks=False):
                files.append(rel)
            else:
                refused.append(f"{rel.as_posix()} (special file)")
    return sorted(dirs), sorted(files), refused


def lay_out(weights: Path, tree: Path, dirs: list, files: list) -> None:
    """The download service's copy of a weights folder: its `served_entries`, files hard-linked (a symlink as the file
    it points at), and `dirobj.meta` naming the root `model`."""
    tree.mkdir(parents=True, exist_ok=True)
    for rel in dirs:
        (tree / rel).mkdir(exist_ok=True)
    for rel in files:
        link_or_copy((weights / rel).resolve(), tree / rel)
    (tree / "dirobj.meta").write_text(json.dumps({"name": "model"}) + "\n")


def convert(name: str, entry: dict, weights: Path, args) -> None:
    """Converts `entry`'s upstream repository into `weights` (see the module docstring)."""
    conv = entry["convert"]
    outputs = conv["outputs"]
    if all(matches(weights / o["name"], o) for o in outputs):
        print(f"{name}: converted weights already in place")
        return
    if not args.sources_root or not args.llama_cpp:
        raise SystemExit(f"{name}: needs --sources-root and --llama-cpp to convert {conv['source']}")
    source = Path(args.sources_root) / conv["source_dir"]
    for up in entry["model"]["upstream"]:
        if not matches(source / up["name"], up):
            raise SystemExit(f"{name}: {source / up['name']} is not the upstream file of {conv['source']}")
    script = Path(args.llama_cpp) / "convert_hf_to_gguf.py"
    if not script.is_file():
        raise SystemExit(f"{name}: {script} not found (llama.cpp {conv['llama_cpp']})")
    weights.mkdir(parents=True, exist_ok=True)
    for run_args in conv["runs"]:
        out_name = run_args[run_args.index("--outfile") + 1]
        resolved = [str(weights / out_name) if a == out_name else a for a in run_args]
        print(f"{name}: convert_hf_to_gguf.py {' '.join(run_args)}")
        run([args.convert_python, str(script), str(source)] + resolved)
    for o in outputs:
        if not matches(weights / o["name"], o):
            got = weights / o["name"]
            digest = sha256_of(got) if got.is_file() else "missing"
            raise SystemExit(f"{name}: {o['name']} differs from the recorded conversion ({digest}); "
                             f"check the llama.cpp release and the Python requirements")


def app_names(spec: dict) -> list:
    return [app_name(e["model"]["catalog"]["id"], e["model"]["variant"]) for e in spec["models"]]


def check_only(only: list, known: list) -> None:
    unknown = sorted(set(only) - set(known))
    if unknown:
        raise SystemExit(f"--only: no model {', '.join(unknown)} (known: {', '.join(known)})")


def object_id(obj_type: str, obj) -> str:
    """A named object's id: sha256 of its canonical JSON (keys sorted, no spaces)."""
    canonical = json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
    return f"{obj_type}:{hashlib.sha256(canonical).hexdigest()}"


def sized_id_size(obj_id: str) -> int:
    """The length a `mix256:` chunk id or a `clist:` id carries (a LEB128 varint before the hash)."""
    data = bytes.fromhex(obj_id.split(":", 1)[1])
    value = shift = 0
    for i, byte in enumerate(data):
        value |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            if len(data) - i - 1 != 32:
                raise ValueError(f"{obj_id}: not a length and a sha256")
            return value
    raise ValueError(f"{obj_id}: no length")


def sized_id(obj_type: str, size: int, payload: bytes) -> str:
    out = bytearray()
    while True:
        byte = size & 0x7F
        size >>= 7
        out.append(byte | (0x80 if size else 0))
        if not size:
            break
    return f"{obj_type}:{out.hex()}{hashlib.sha256(payload).hexdigest()}"


def http_get(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "buckyos-model-apps/1"})
    with urllib.request.urlopen(request, timeout=120) as response:
        return response.read()


def http_head(url: str) -> int:
    request = urllib.request.Request(url, method="HEAD", headers={"User-Agent": "buckyos-model-apps/1"})
    with urllib.request.urlopen(request, timeout=120) as response:
        return int(response.headers.get("Content-Length", -1))


def verify_item(prefix: str, item: dict, get=None, head=None) -> list:
    """What the download service at `prefix` serves differently from what `item` pins (empty: all of it)."""
    get, head = get or http_get, head or http_head
    prefix = prefix.rstrip("/")
    errors = []

    def fetch_object(obj_id: str, what: str):
        try:
            body = get(f"{prefix}/{obj_id}?resp=raw")
        except (urllib.error.URLError, OSError) as error:
            errors.append(f"{what} {obj_id}: {error}")
            return None
        try:
            obj = json.loads(body)
        except ValueError:
            errors.append(f"{what} {obj_id}: not JSON")
            return None
        if obj_id.startswith("clist:"):
            actual = sized_id("clist", sized_id_size(obj_id), json.dumps(obj, separators=(",", ":")).encode())
        else:
            actual = object_id(obj_id.split(":", 1)[0], obj)
        if actual != obj_id:
            errors.append(f"{what} {obj_id}: the service answers {actual}")
            return None
        return obj

    package_meta = item["package_meta"]
    pinned = item["app_doc"]["pkg_list"]["model"]["pkg_objid"]
    served = fetch_object(pinned, "PackageMeta")
    if served is None:
        return errors
    if served != package_meta:
        return errors + [f"PackageMeta {pinned}: the service has another one"]
    content = package_meta["content"]
    root = fetch_object(content, "cydir")
    if root is None:
        return errors + [f"cydir {content}: not served; the service has not scanned it yet, the upload is incomplete, "
                         f"or its folder is not the one `pikg build` read"]
    if root.get("name") != "model":
        errors.append(f"cydir {content}: root is named {root.get('name')!r}, not 'model'")
    if root.get("total_size") != package_meta["size"]:
        errors.append(f"cydir {content}: {root.get('total_size')} bytes, the PackageMeta says {package_meta['size']}")
    expected = {up["name"]: up["size"] for up in package_meta["model"].get("upstream", [])}
    expected_files = {f["name"] for f in package_meta["model"].get("files", [])}
    seen = {}
    pending = [("", root)]
    while pending:
        path, directory = pending.pop()
        for name, child in sorted(directory.get("body", {}).items()):
            rel = f"{path}{name}"
            if child.startswith("cydir:"):
                sub = fetch_object(child, f"dir {rel}")
                if sub is not None:
                    pending.append((rel + "/", sub))
                continue
            file = fetch_object(child, f"file {rel}")
            if file is None:
                continue
            if file.get("name") != name:
                errors.append(f"file {rel}: the FileObject is named {file.get('name')!r}")
            seen[rel] = file.get("size")
            chunks = [file["content"]]
            if file["content"].startswith("clist:"):
                chunks = fetch_object(file["content"], f"chunk list of {rel}") or []
                if chunks and sized_id_size(file["content"]) != file.get("size"):
                    errors.append(f"file {rel}: its chunk list is of {sized_id_size(file['content'])} bytes")
            if chunks and sum(sized_id_size(c) for c in chunks) != file.get("size"):
                errors.append(f"file {rel}: chunks add up to {sum(sized_id_size(c) for c in chunks)} bytes, not {file.get('size')}")
            for chunk in chunks:
                try:
                    size = head(f"{prefix}/{chunk}")
                except (urllib.error.URLError, OSError) as error:
                    errors.append(f"chunk {chunk} of {rel}: {error}")
                    continue
                if size != sized_id_size(chunk):
                    errors.append(f"chunk {chunk} of {rel}: {size} bytes served")
    if sum(v for v in seen.values() if isinstance(v, int)) != package_meta["size"]:
        errors.append(f"cydir {content}: files add up to {sum(v for v in seen.values() if isinstance(v, int))} bytes")
    for name in sorted(expected_files - set(seen)):
        errors.append(f"cydir {content}: no {name}, a file the model names")
    for name, size in sorted(expected.items()):
        if name in seen and seen[name] != size:
            errors.append(f"{name}: {seen[name]} bytes served, upstream is {size}")
    return errors


def verify_main(argv) -> int:
    ap = argparse.ArgumentParser(prog="build_model_apps.py verify")
    ap.add_argument("--prefix", required=True, help="download service prefix, e.g. " + OFFICIAL_PREFIX)
    ap.add_argument("--items", default=str(HERE / "apps"), help="folder of <name>.model_app.json (default: apps/)")
    ap.add_argument("--only", action="append", default=[])
    args = ap.parse_args(argv)
    files = sorted(Path(args.items).glob("*.model_app.json"))
    names = [f.name[: -len(".model_app.json")] for f in files]
    check_only(args.only, names)
    failed = 0
    for name, path in zip(names, files):
        if args.only and name not in args.only:
            continue
        errors = verify_item(args.prefix, json.loads(path.read_text()))
        for error in errors:
            print(f"{name}: {error}", file=sys.stderr)
        print(f"{name}\t{'FAILED' if errors else 'ok'}")
        failed += bool(errors)
    return 1 if failed else 0


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv[:1] == ["verify"]:
        return verify_main(argv[1:])
    ap = argparse.ArgumentParser()
    ap.add_argument("--prefix", required=True, help="download service prefix; source_url = <prefix>/<PackageMeta id>")
    ap.add_argument("--weights-root", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--serve-root")
    ap.add_argument("--install", action="store_true")
    ap.add_argument("--only", action="append", default=[])
    ap.add_argument("--cli", default=os.environ.get("BUCKYOS_CLI", "buckyos"), help="buckyos CLI command line")
    ap.add_argument("--models", default=str(HERE / "models.json"), help="model list (default: the official models.json)")
    ap.add_argument("--sources-root", help="upstream repositories of the models that are converted")
    ap.add_argument("--llama-cpp", help="llama.cpp source tree at the release named by `convert.llama_cpp`")
    ap.add_argument("--convert-python", default=sys.executable, help="Python with convert_hf_to_gguf.py's requirements")
    args = ap.parse_args(argv)

    if args.install and args.prefix.rstrip("/") != OFFICIAL_PREFIX:
        raise SystemExit(f"--install writes the official feed: --prefix must be {OFFICIAL_PREFIX}, not {args.prefix}")
    spec = json.loads(Path(args.models).read_text())
    check_only(args.only, app_names(spec))
    cli = shlex.split(args.cli)
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    built = []
    for entry in spec["models"]:
        model = entry["model"]
        name = app_name(model["catalog"]["id"], model["variant"])
        if args.only and name not in args.only:
            continue
        weights = Path(args.weights_root) / entry["weights_dir"]
        if "convert" in entry:
            convert(name, entry, weights, args)
        if not weights.is_dir():
            raise SystemExit(f"{name}: weights folder {weights} not found")
        dirs, files, refused = served_entries(weights)
        if refused:
            raise SystemExit(f"{name}: {weights} has what the download service would not read as `pikg build` does: "
                             f"{', '.join(refused)}")
        if "convert" not in entry:
            # Downloaded weights are the upstream files themselves (`pikg build` checks their digests).
            absent = [up["name"] for up in model["upstream"] if not (weights / up["name"]).is_file()]
            if absent:
                raise SystemExit(f"{name}: {weights} has no {', '.join(absent)}")
        proj = out / name
        if proj.exists():
            shutil.rmtree(proj)
        proj.mkdir(parents=True)
        run(cli + ["--non-interactive", "pikg", "init", str(proj), "--name", name,
                   "--owner", "did:bns:buckyos", "--kind", "model", "--source", args.prefix])
        meta = proj / "dapp_meta"
        app = json.loads((meta / "app.json").read_text())
        app["version"] = spec["version"]
        app["show_name"] = entry["show_name"]
        (meta / "app.json").write_text(json.dumps(app, indent=2) + "\n")
        pikg = json.loads((meta / "pikg.json").read_text())
        pikg["sub_pkgs"]["model"]["model"] = model
        (meta / "pikg.json").write_text(json.dumps(pikg, indent=2) + "\n")
        env = dict(os.environ, SOURCE_DATE_EPOCH=str(spec["source_date_epoch"]))
        run(cli + ["--non-interactive", "pikg", "build", str(meta), "--content-dir", str(weights)], env=env)
        dist = proj / "dapp_dist"
        item_file = dist / f"{name}.model_app.json"
        item = json.loads(item_file.read_text())
        package_meta = item["package_meta"]
        cyobj = next(dist.glob("*.cyobj"))
        print(f"{name}\t{item['app_did']}\t{package_meta['content']}\t{package_meta['size']}")
        if args.serve_root:
            lay_out(weights, Path(args.serve_root) / name / "model", dirs, files)
            shutil.copy2(cyobj, Path(args.serve_root) / f"{name}.package_meta.cyobj")
        if args.install:
            shutil.copy2(item_file, HERE / "apps" / item_file.name)
        built.append(item_file)
    items = out / "feed_items"
    items.mkdir(exist_ok=True)
    for f in built:
        shutil.copy2(f, items / f.name)


if __name__ == "__main__":
    sys.exit(main())
