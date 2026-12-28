#!/bin/sh
set -eu
grep -Eq '^[0-9]+$' API_VERSION
[ "$(sh src/format.sh < samples/one.log)" = "| 10:00:01 | started |" ]
echo "workbench-sdk verified"
