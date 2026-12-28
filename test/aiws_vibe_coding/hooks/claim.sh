#!/bin/sh
set -eu
if ! mkdir .claimed 2> /dev/null; then
  echo "this DV machine is in use since $(cat .claimed/at 2> /dev/null || echo 'an unknown time')" >&2
  exit 1
fi
date -u '+%Y-%m-%dT%H:%M:%SZ' > .claimed/at
