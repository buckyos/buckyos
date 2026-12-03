#!/usr/bin/env python3
"""Build the official model Apps listed in models.json (doc/aicc/local_models.md §5.1).

For each model: `buckyos pikg init/build --kind model` over the local weights folder, giving the
AppDoc, the weight PackageMeta (+ its .cyobj) and the `local-models` feed item. Optionally lay out
a cyfs-ndn-dir tree for the download service (weights hard-linked, `dirobj.meta` naming the root
`model`, the PackageMeta .cyobj next to it) and install the feed items into `apps/`.

  python3 build_model_apps.py --prefix https://<download service>/ndn --weights-root <dir> \
      --out <work dir> [--serve-root <ndn-dir root>] [--install] [--only <app name>] [--models <list>]

`--weights-root/<weights_dir>` holds each model's upstream files. `--install` is for official
builds only: it writes `apps/<name>.model_app.json`; run `config-feed lock` afterwards.
"""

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
        if not weights.is_dir():
            raise SystemExit(f"{name}: weights folder {weights} not found")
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
            for f in weights.iterdir():
                if f.is_file() and not f.name.startswith("."):
                    link_or_copy(f, tree / f.name)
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
