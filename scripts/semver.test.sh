#!/usr/bin/env bash
# Tests for semver.sh, against throwaway repositories with real commits and tags.
#
# Usage: semver.test.sh
set -euo pipefail
# shellcheck disable=SC2046
unset $(git rev-parse --local-env-vars 2>/dev/null) 2>/dev/null || true

semver=$(cd "$(dirname "$0")" && pwd)/semver.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid
export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
failed=0

commit() { git commit -q --allow-empty -m "$1" ${2:+-m "$2"}; }

# A repository whose last release is tag v$1.
repo() {
  rm -rf "$work/repo"
  git init -q -b main "$work/repo"
  cd "$work/repo"
  commit "chore: start"
  git tag -a "v$1" -m "v$1"
}

# expect <exit> <name> <semver.sh arguments...>
expect() {
  local want=$1 name=$2 got=0
  shift 2
  "$semver" "$@" >"$work/out" 2>"$work/err" || got=$?
  if [ "$got" = "$want" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: wanted exit $want, got $got" >&2
    cat "$work/err" >&2
    failed=1
  fi
}

says() {
  if grep -qF -- "$2" "$work/$1"; then
    echo "ok   says $2"
  else
    echo "FAIL $1 does not say: $2" >&2
    cat "$work/$1" >&2
    failed=1
  fi
}

repo 0.2.14
commit "fix: one"
commit "docs: two"
expect 1 "a fix-only range with a minor bump is refused" release 0.3.0
says err "0.2.15"
expect 0 "a fix-only range takes a patch bump" release 0.2.15

repo 0.2.14
commit "fix: one"
commit "feat(room): two"
expect 1 "a feat range with a patch bump is refused" release 0.2.15
expect 0 "a feat range takes a minor bump" release 0.3.0
expect 1 "a skipped minor is refused" release 0.4.0

repo 0.2.14
commit "feat!: one"
commit "fix: two" "BREAKING CHANGE: old indexes are read again"
expect 1 "a breaking range before 1.0 refuses a major bump" release 1.0.0
expect 0 "a breaking range before 1.0 takes a minor bump" release 0.3.0
says out "Breaking: feat!: one"
says out "Breaking: old indexes are read again"

repo 1.2.3
commit "feat!: one"
expect 1 "from 1.0 a breaking range refuses a minor bump" release 1.3.0
expect 0 "from 1.0 a breaking range takes a major bump" release 2.0.0

repo 1.2.3
commit "feat: one"
expect 0 "from 1.0 a feat takes a minor bump" release 1.3.0

repo 0.2.14
commit "0.2.15: no type on this one"
expect 1 "a subject with no type counts as a feature" release 0.2.15
expect 0 "so it takes a minor bump" release 0.3.0

repo 0.2.14
commit "feat: one"
git tag -a v0.3.0 -m v0.3.0
expect 0 "the tag being released is not its own previous release" release 0.3.0

repo 0.2.14
commit "fix: one"
git tag -a v0.2.15 -m v0.2.15
expect 0 "previous names the release before the tag on HEAD" previous
says out "v0.2.14"
commit "fix: two"
expect 0 "and the last release when HEAD has no tag" previous
says out "v0.2.15"

# A rollback: the next release is cut from the last good commit, behind the bad tag.
repo 0.2.14
commit "feat: bad"
git tag -a v0.3.0 -m v0.3.0
git checkout -q v0.2.14
expect 0 "a rollback release moves past the bad one" release 0.3.1

# A release cut from a side branch, as v0.12.0 was, is still the floor for main.
repo 0.2.14
git checkout -q -b release
commit "chore: version 0.3.0"
git tag -a v0.3.0 -m v0.3.0
git checkout -q main
commit "fix: one"
expect 1 "a version below a side branch's release is refused" release 0.2.15
says err "make this 0.3.1"
expect 1 "and that release's own number" release 0.3.0
expect 0 "the next one after it passes" release 0.3.1

git init -q -b main "$work/bare"
cd "$work/bare"
commit "feat: one"
expect 1 "with no earlier release tag nothing is passed" release 0.1.0
says err "no earlier release tag"

repo 0.2.14
git checkout -q -b topic
commit "fix: one"
commit 'Revert "fix: one"'
expect 0 "typed subjects pass" pr "fix: a thing" main
commit "feat: two"
expect 0 "a title as high as its commits passes" pr "feat: a thing" main
expect 1 "a title lower than its commits is refused" pr "fix: a thing" main
expect 1 "an untyped title is refused" pr "0.2.15: a thing" main
commit "tidy up"
expect 1 "an untyped commit is refused" pr "feat: a thing" main
says err "tidy up"

exit $failed
