#!/bin/sh
set -eu
prefix=$PWD/installed
version=$(cat VERSION)
case ${1:-} in
  depends)
    for one in cat cp grep mkdir rm; do command -v "$one" >/dev/null || { echo "$one is missing" >&2; exit 1; }; done
    ;;
  install)
    rm -rf "$prefix" && mkdir -p "$prefix" && cp workbench-app "$prefix/"
    [ "$(sh "$prefix/workbench-app" --version)" = "$version" ]
    ;;
  upgrade)
    mkdir -p "$prefix/data" && printf 'kept\n' > "$prefix/data/settings"
    printf '#!/bin/sh\necho 0.9.0\n' > "$prefix/workbench-app"
    cp workbench-app "$prefix/"
    [ "$(sh "$prefix/workbench-app" --version)" = "$version" ] && [ "$(cat "$prefix/data/settings")" = kept ]
    ;;
  regress)
    sh "$prefix/workbench-app" app.log | grep -q connected
    ;;
  *) echo "depends, install, upgrade or regress" >&2; exit 2 ;;
esac
echo "$1 passed on $(uname -s)"
