#!/bin/sh
set -eu
while read -r time text; do
  printf '| %s | %s |\n' "$time" "$text"
done
