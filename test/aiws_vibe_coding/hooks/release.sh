#!/bin/sh
set -eu
owner=$1
if [ "$(cat .claimed 2>/dev/null || true)" = "$owner" ]; then
  rm -f .claimed
fi
rm -f ".lease-$owner"
