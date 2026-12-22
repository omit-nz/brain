#!/bin/sh
# Drives changed.sh in a scratch repository: true for a change to anything that job reads and when the
# answer cannot be told, false for anything else; and for test, the tests a change needs.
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
  .cargo/config.toml .gitattributes .github/workflows/ci.yml scripts/changed.sh
check pkg false crates/brain/src/cli.rs other/pkg plugins/meet/Package.swift
for base in '' 0000000000000000000000000000000000000000; do
  got=$(sh "$here/changed.sh" "$base" pkg)
  [ "$got" = true ] || { echo "FAIL: a base of '$base' says run, got $got"; failed=1; }
done
got=$(sh "$here/changed.sh" HEAD nothing)
[ "$got" = true ] || { echo "FAIL: a job with no list says run, got $got"; failed=1; }

# test: which tests a pull request runs, as a nextest filterset. all() for whatever the script cannot
# place, and otherwise the crates that build on what changed, beside the tests that read the whole tree.
for krate in brain brain-hours brain-index brain-reflex brain-usage; do
  mkdir -p "crates/$krate"
  echo "$krate" >"crates/$krate/Cargo.toml"
done
git add -f crates
git commit -qm crates
mkdir docs
echo x >docs/a.md
git add docs
git commit -qm docs
always=$(sh "$here/changed.sh" HEAD^1 test)
case $always in
  *'package(brain-repo-rules)'*) ;;
  *) echo "FAIL: the repo's own rules are not always run: $always"; failed=1 ;;
esac
check test "$always" docs/install.md docs/omit/specs/a.md README.md NOTICE pkg/distribution.xml \
  plugins/meet/Sources/main.swift scripts/install.sh scripts/install.ps1 scripts/perf-bench.py .githooks/pre-commit
check test "$always | rdeps(brain)" crates/brain/src/cli.rs plugin/SKILL.md plugin-agy/hooks.json mcpb/manifest.json
check test "$always | rdeps(brain-usage)" crates/brain-usage/src/lib.rs
check test "$always | rdeps(brain-index)" crates/brain-index/src/db.rs
# brain-index's tests read these two crates' migrations, though it does not build on them.
check test "$always | package(brain-index) | rdeps(brain-hours)" crates/brain-hours/migrations/0001_hours.sql
check test "$always | package(brain-index) | rdeps(brain-reflex)" crates/brain-reflex/migrations/0001_verdicts.sql
check test 'all()' Cargo.toml Cargo.lock crates/brain/Cargo.toml .config/nextest.toml .gitattributes .gitignore \
  clippy.toml rust-toolchain.toml .github/workflows/ci.yml .github/workflows/release.yml scripts/changed.sh \
  scripts/slips-replay.py scripts/clearing-rollback-check.py scripts/new.py \
  crates/loose.rs crates/unknown/src/lib.rs 'crates/a) | none(/src/lib.rs' plugins/other/file new/folder/file \
  "$(printf 'docs/caf\303\251.md')"
# Whatever script the test job itself runs is one whose change runs every test.
named=$(awk '/^  test:$/{on=1;next} /^  [a-z-]+:$/{on=0} on' "$here/../.github/workflows/ci.yml" |
  grep -v '^ *#' | grep -o 'scripts/[A-Za-z0-9._-]*' | sort -u)
[ -n "$named" ] || { echo "FAIL: no script found in the test job"; failed=1; }
for script in $named; do check test 'all()' "$script"; done

# scope <want> <what>: what the last commit says to run.
scope() {
  got=$(sh "$here/changed.sh" HEAD^1 test)
  [ "$got" = "$1" ] || { echo "FAIL: test, $2: expected $1, got $got"; failed=1; }
}
echo x >>docs/install.md
echo x >>crates/brain/src/cli.rs
echo x >>crates/brain-usage/src/lib.rs
git commit -qam several
scope "$always | rdeps(brain) | rdeps(brain-usage)" "two crates and a page"
echo x >>docs/install.md
echo x >>Cargo.lock
git commit -qam mixed
scope 'all()' "a page beside the lock file"
# A move counts where the file left as well as where it went.
mv crates/brain/src/cli.rs docs/cli.md
git add -A
git commit -qm moved
scope "$always | rdeps(brain)" "a file moved out of a crate"
git rm -rqf crates/brain-usage
git commit -qm gone
scope 'all()' "a crate removed"
git commit -qm empty --allow-empty
scope 'all()' "nothing changed"
for base in '' 0000000000000000000000000000000000000000; do
  got=$(sh "$here/changed.sh" "$base" test)
  [ "$got" = 'all()' ] || { echo "FAIL: a base of '$base' runs every test, got $got"; failed=1; }
done

[ "$failed" = 0 ] || exit 1
echo ok
