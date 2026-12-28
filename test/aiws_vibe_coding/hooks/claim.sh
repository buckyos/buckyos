#!/bin/sh
set -eu
owner=$1
printf '%s\n' "$owner" > ".lease-$owner"
if ! ln ".lease-$owner" .claimed 2>/dev/null; then
  rm -f ".lease-$owner"
  echo "this DV machine is in use" >&2
  exit 1
fi
