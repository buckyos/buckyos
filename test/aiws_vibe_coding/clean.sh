#!/bin/sh
set -eu
run=$1
write=${4:-}
echo "$run" | grep -Eq '^aiws-[0-9]{8}-[a-f0-9]{6}$' || exit 2
for id in "$2" "$3"; do
  echo "$id" | grep -Eq '^[0-9a-f]{64}$' || exit 2
  root=.buckyos-aiws/workspaces/$id
  [ -d "$root" ] && [ ! -L "$root" ] || continue
  for repo in "$root"/repos/*.git; do
    [ -d "$repo" ] && [ ! -L "$repo" ] || continue
    git -C "$repo" for-each-ref --format='%(refname:strip=2)' "refs/heads/$run/" | while read -r branch; do
      case $branch in "$run"/*) ;; *) exit 2 ;; esac
      if [ "$write" = --write ]; then
        git -C "$repo" branch --quiet -D "$branch" < /dev/null
      fi
      echo "remove $branch of $repo"
    done
  done
  for tree in "$root"/work/*; do
    [ -d "$tree/.git" ] && [ ! -L "$tree" ] || continue
    basename "$tree" | grep -Eq '^[0-9a-f]{64}$' || continue
    branch=$(git -C "$tree" symbolic-ref --short HEAD) || continue
    case $branch in "$run"/*) ;; *) continue ;; esac
    if [ "$write" = --write ]; then rm -rf -- "$tree"; fi
    echo "remove $tree of $branch"
  done
done
