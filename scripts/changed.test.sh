#!/bin/sh
# Drives changed.sh in a scratch repository: true for a change to anything that job reads and when the
# answer cannot be told, false for anything else.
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

# check <job> <true|false> <file>...: what a commit touching that file alone says for the job.
check() {
  job=$1 want=$2
  shift 2
  for file in "$@"; do
    base=$(git rev-parse HEAD)
    mkdir -p "$(dirname "$file")"
    echo "$job $file" >>"$file"
    git add -f "$file"
    git commit -qm "$file"
    got=$(sh "$here/changed.sh" "$base" "$job")
    [ "$got" = "$want" ] || { echo "FAIL: $job, $file: expected $want, got $got"; failed=1; }
  done
}

check meet true plugins/meet/Sources/main.swift .github/workflows/ci.yml scripts/changed.sh
check meet false crates/brain/src/cli.rs plugins/other/file pkg/distribution.xml Cargo.lock
check pkg true pkg/scripts/postinstall scripts/build-pkg.sh scripts/sign-macos.sh scripts/sign-macos.test.sh \
  crates/brain/src/keys/team_id Cargo.toml Cargo.lock crates/brain/Cargo.toml rust-toolchain.toml rust-toolchain \
  scripts/pack-release.sh scripts/fetch-ort.sh scripts/check-notices.py NOTICE LICENSE THIRD-PARTY-CRATES.txt \
  .cargo/config.toml .gitattributes .github/workflows/ci.yml scripts/changed.sh
check pkg false crates/brain/src/cli.rs scripts/crate-notices.sh about.toml other/NOTICE other/pkg plugins/meet/Package.swift
for base in '' 0000000000000000000000000000000000000000; do
  got=$(sh "$here/changed.sh" "$base" pkg)
  [ "$got" = true ] || { echo "FAIL: a base of '$base' says run, got $got"; failed=1; }
done
got=$(sh "$here/changed.sh" HEAD nothing)
[ "$got" = true ] || { echo "FAIL: a job with no list says run, got $got"; failed=1; }

[ "$failed" = 0 ] || exit 1
echo ok
