#!/usr/bin/env python3
"""Build the official model Apps listed in models.json (design/aicc/local_models.md §5.1).

For each model: `buckyos pikg init/build --kind model` over the local weights folder, giving the
AppDoc, the weight PackageMeta (+ its .cyobj) and the `local-models` feed item. Optionally lay out
a cyfs-ndn-dir tree for the download service (weights hard-linked, `dirobj.meta` naming the root
`model`, the PackageMeta .cyobj next to it) and install the feed items into `apps/`.

  python3 build_model_apps.py --prefix https://<download service>/ndn --weights-root <dir> \
      --out <work dir> [--serve-root <ndn-dir root>] [--install] [--only <app name>] [--models <list>] \
      [--sources-root <dir> --llama-cpp <llama.cpp checkout> [--convert-python <python>]]

`--weights-root/<weights_dir>` holds each model's upstream files. `--install` is for official
builds only: it writes `apps/<name>.model_app.json`; run `config-feed lock` afterwards.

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
from pathlib import Path

HERE = Path(__file__).resolve().parent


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


def main():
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
    args = ap.parse_args()

    spec = json.loads(Path(args.models).read_text())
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
            tree = Path(args.serve_root) / name / "model"
            tree.mkdir(parents=True, exist_ok=True)
            for f in sorted(weights.rglob("*")):
                rel = f.relative_to(weights)
                if f.is_file() and not any(part.startswith(".") for part in rel.parts):
                    (tree / rel).parent.mkdir(parents=True, exist_ok=True)
                    link_or_copy(f, tree / rel)
            (tree / "dirobj.meta").write_text(json.dumps({"name": "model"}) + "\n")
            shutil.copy2(cyobj, Path(args.serve_root) / f"{name}.package_meta.cyobj")
        if args.install:
            shutil.copy2(item_file, HERE / "apps" / item_file.name)
        built.append(item_file)
    items = out / "feed_items"
    items.mkdir(exist_ok=True)
    for f in built:
        shutil.copy2(f, items / f.name)


if __name__ == "__main__":
    main()
