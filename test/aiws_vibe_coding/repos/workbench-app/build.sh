#!/bin/sh
set -eu
out=$1
mkdir -p "$out"
{
  printf '#!/bin/sh\nset -eu\nif [ "${1:-}" = --version ]; then echo "%s"; exit 0; fi\n' "$(cat VERSION)"
  printf 'printf "# workbench-app %s\\n"\ncat "$1"\n' "$(cat VERSION)"
} > "$out/workbench-app"
cp VERSION "$out/VERSION"
cp release-test.sh "$out/release-test.sh"
cp samples/app.log "$out/app.log"
if command -v sha256sum > /dev/null 2>&1; then sum=sha256sum; else sum="shasum -a 256"; fi
(cd "$out" && LC_ALL=C $sum VERSION app.log release-test.sh workbench-app | sed 's/ \*/  /' > SHA256SUMS)
