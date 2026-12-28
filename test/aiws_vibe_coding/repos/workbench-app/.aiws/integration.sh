#!/bin/sh
set -eu
app=$(cat API_VERSION)
sdk=$(cat ../sdk/API_VERSION)
if [ "$app" != "$sdk" ]; then
  echo "interface mismatch: workbench-app speaks $app, workbench-sdk speaks $sdk" >&2
  exit 1
fi
out=$(WORKBENCH_FORMAT="sh ../sdk/src/format.sh" sh src/export.sh samples/app.log)
printf '%s\n' "$out" | grep -q '^| 10:00:02 | connected |$'
echo "workbench-app and workbench-sdk work together on interface $app"
