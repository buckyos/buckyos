#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
state=${AIWS_REHEARSAL:-$HOME/.aiws-rehearsal}
programs="/usr/local/bin/codex /usr/local/bin/claude"
[ $# -eq 0 ] || programs="$programs /usr/bin/gh"
for path in $programs; do
  if [ -e "$path" ] && ! grep -q AIWS_REHEARSAL "$path"; then
    echo "$path is a real program: use a machine of its own for a rehearsal" >&2
    exit 1
  fi
done
sudo mkdir -p /usr/local/bin
mkdir -p "$state"
sudo install -m 755 "$here"/bin/codex "$here"/bin/claude "$here"/answer /usr/local/bin/
if [ $# -eq 0 ]; then
  echo "This machine now rehearses Codex and Claude Code. Nothing here counts as acceptance."
  exit 0
fi
sudo install -m 755 "$here"/bin/gh /usr/bin/gh
sudo install -m 755 "$here"/../faults/gh "$here"/../faults/fault /usr/local/bin/
mkdir -p "$state/origin"
if [ ! -f "$state/github.json" ]; then
  python3 - "$state" "$@" <<'P'
import json, os, subprocess, sys
state, repos = sys.argv[1], sys.argv[2:]
data = {"login": "lab-bot", "repos": {}, "faults": []}
for i, repo in enumerate(repos):
    path, base = repo.split("=")
    subprocess.run(["git", "init", "--quiet", "--bare", "--initial-branch", base, os.path.join(state, "origin", path + ".git")], check=True)
    data["repos"][path] = {"id": "R_" + path.replace("/", "_"), "default": base, "permission": "WRITE", "issues_on": True, "last": 0, "issues": [], "pulls": [], "runs": {}}
json.dump(data, open(os.path.join(state, "github.json"), "w"))
P
fi
git config --global "url.$state/origin/.insteadOf" https://github.com/
git config --global user.name "AIWS rehearsal"
git config --global user.email rehearsal@example.invalid
echo "This machine now rehearses GitHub, Codex and Claude Code from $state. Nothing here counts as acceptance."
