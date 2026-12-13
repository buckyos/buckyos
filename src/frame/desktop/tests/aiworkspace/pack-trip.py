import json
import sys
import time
from pathlib import Path

tools = Path(__file__).resolve().parents[4] / "tools"
sys.path.insert(0, str(tools))
from finish_agent_tools_copy import _bundle, pack_aiws

source = tools / "buckyos-agent/aiws-packages/team-trip"
app = json.loads((source / "app.json").read_text())
package, data = pack_aiws(app, _bundle(source), int(time.time()))
out = Path(sys.argv[1])
out.mkdir(exist_ok=True)
(out / f"team-trip-{app['version']}.pikg").write_bytes(data)
print(package)
