#!/bin/sh
set -eu
grep -Eq '^[0-9]+$' API_VERSION
out=$(sh src/export.sh samples/app.log)
[ "$(printf '%s\n' "$out" | head -n 1)" = "# workbench-app $(cat VERSION)" ]
[ "$(printf '%s\n' "$out" | wc -l | tr -d ' ')" -ge 3 ]
printf '%s\n' "$out" | grep -q 'connected'
echo "workbench-app verified"
