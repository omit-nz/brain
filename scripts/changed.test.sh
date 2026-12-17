#!/bin/sh
# Drives changed.sh in a scratch repository: true for a change to a path it was given and when the answer
# cannot be told, false for anything else.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE
failed=0

cd "$work"
git init -q -b main
git config user.email t@t
git config user.name t
git config commit.gpgsign false
git commit -qm base --allow-empty

# check <file> <true|false>: what a commit touching that file alone says, asked about pkg and a manifest.
check() {
  base=$(git rev-parse HEAD)
  mkdir -p "$(dirname "$1")"
  echo "$1" >>"$1"
  git add "$1"
  git commit -qm "$1"
  got=$(sh "$here/changed.sh" "$base" pkg ':(glob)**/Cargo.toml')
  [ "$got" = "$2" ] || { echo "FAIL: $1: expected $2, got $got"; failed=1; }
}

check crates/brain/src/cli.rs false
check other/pkg false
check pkg/scripts/postinstall true
check Cargo.toml true
check crates/brain/Cargo.toml true
for base in '' 0000000000000000000000000000000000000000; do
  got=$(sh "$here/changed.sh" "$base" pkg)
  [ "$got" = true ] || { echo "FAIL: a base of '$base' says run, got $got"; failed=1; }
done

[ "$failed" = 0 ] || exit 1
echo ok
