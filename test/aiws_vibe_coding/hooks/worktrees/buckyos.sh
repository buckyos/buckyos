#!/bin/sh
set -eu
export LC_ALL=C
[ "$#" -eq 1 ] || exit 2
task=$1
case "$task" in
  ''|[!a-z]*|*[!a-z0-9-]*|*-) exit 2 ;;
esac
[ "${#task}" -le 48 ] || exit 2
root=$PWD/$task
[ -d "$root" ] && [ ! -L "$root" ] || exit 2
count=0
while IFS="$(printf '\t')" read -r name cache head branch; do
  case "$name" in
    ''|[!a-zA-Z0-9]*|*[!a-zA-Z0-9_-]*) exit 2 ;;
  esac
  case "$head" in
    ''|*[!0-9a-f]*) exit 2 ;;
  esac
  count=$((count + 1))
  path=$root/$name
  [ ! -L "$path" ] || exit 2
  if [ -e "$path" ]; then
    [ -f "$path/.git" ] || exit 2
    continue
  fi
  if [ "$branch" = '-' ]; then
    git -C "$cache" -c core.hooksPath=/dev/null worktree add --quiet --detach "$path" "$head"
  else
    git -C "$cache" -c core.hooksPath=/dev/null worktree add --quiet -b "$branch" "$path" "$head"
  fi
done
[ "$count" -gt 0 ]
