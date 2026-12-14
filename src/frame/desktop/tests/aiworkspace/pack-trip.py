import argparse
import json
import os
from pathlib import Path
import sys
import tempfile
import shutil

tools = Path(__file__).resolve().parents[4] / "tools"
sys.path.insert(0, str(tools))
from finish_agent_tools_copy import pack_aiws_packages

parser = argparse.ArgumentParser()
parser.add_argument("out", type=Path)
parser.add_argument("--version", required=True)
parser.add_argument("--source", type=Path, default=tools / "buckyos-agent/aiws-packages/team-trip")
args = parser.parse_args()
app = json.loads((args.source / "app.json").read_text(encoding="utf-8"))
if app["name"] != "team-trip" or app["version"] != args.version:
    parser.error(f"expected team-trip {args.version}, got {app['name']} {app['version']}")
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp) / "aiws-packages"
    shutil.copytree(args.source, root / app["name"])
    os.environ.setdefault("SOURCE_DATE_EPOCH", "1796000000")
    if pack_aiws_packages(Path(tmp)):
        sys.exit(2)
    [package] = root.glob("*.pikg")
    args.out.mkdir(parents=True, exist_ok=True)
    print(shutil.copyfile(package, args.out / package.name))
