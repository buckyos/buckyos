#!/bin/sh
set -eu
rm -f .claimed/at
rmdir .claimed 2> /dev/null || true
