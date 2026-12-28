#!/bin/sh
set -eu
run=$1
write=${2:-}
case $run in aiws-*) ;; *) echo "Not a run: $run" >&2; exit 2 ;; esac
for repo in repos/*.git; do
  [ -d "$repo" ] || continue
  git -C "$repo" for-each-ref --format='%(refname:short) %(worktreepath)' "refs/heads/$run" | while read -r branch tree; do
    if [ "$write" = --write ]; then
      [ -z "$tree" ] || git -C "$repo" worktree remove --force "$tree" < /dev/null
      git -C "$repo" branch --quiet -D "$branch" < /dev/null
    fi
    echo "remove $branch of $repo${tree:+ and $tree}"
  done
done
