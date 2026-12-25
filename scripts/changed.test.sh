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
for base in '' 0000000000000000000000000000000000000000; do
  got=$(sh "$here/changed.sh" "$base" meet)
  [ "$got" = true ] || { echo "FAIL: a base of '$base' says run, got $got"; failed=1; }
done
# HEAD^1 is a pull request's base only when HEAD is its merge commit: on any other HEAD it is the branch's own last
# commit but one, which would hide every earlier commit, so the job runs.
got=$(sh "$here/changed.sh" 'HEAD^1' meet)
[ "$got" = true ] || { echo "FAIL: HEAD^1 of a commit that is no merge says run, got $got"; failed=1; }
git checkout -qb pr
git commit -qm pr --allow-empty
git checkout -q main
git merge -q --no-ff -m merge pr
got=$(sh "$here/changed.sh" 'HEAD^1' meet)
[ "$got" = false ] || { echo "FAIL: HEAD^1 of a merge commit that leaves meet alone says false, got $got"; failed=1; }
# The merge commit of a pull request whose earlier commit touched meet, not only its last one.
git checkout -qb early
check meet false early/file
mkdir -p plugins/meet
echo early >>plugins/meet/early
git add -f plugins/meet/early
git commit -qm early
git commit -qm later --allow-empty
git checkout -q main
git merge -q --no-ff -m merge early
got=$(sh "$here/changed.sh" 'HEAD^1' meet)
[ "$got" = true ] || { echo "FAIL: a pull request that touched meet before its last commit says run, got $got"; failed=1; }
# main moves on in meet while the pull request edits something else: that change is main's own, and only the base the
# event was opened on would count it as the pull request's.
old=$(git rev-parse HEAD)
git checkout -qb late
check meet false late/file
git checkout -q main
echo main >>plugins/meet/early
git commit -qam "main moves"
git merge -q --no-ff -m merge late
got=$(sh "$here/changed.sh" 'HEAD^1' meet)
[ "$got" = false ] || { echo "FAIL: main's own change to meet is not the pull request's, got $got"; failed=1; }
got=$(sh "$here/changed.sh" "$old" meet)
[ "$got" = true ] || { echo "FAIL: the old base counts main's change to meet, got $got"; failed=1; }
got=$(sh "$here/changed.sh" HEAD nothing)
[ "$got" = true ] || { echo "FAIL: a job with no list says run, got $got"; failed=1; }

[ "$failed" = 0 ] || exit 1
echo ok
