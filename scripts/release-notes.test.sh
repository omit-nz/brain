#!/usr/bin/env bash
# Tests for release-notes.sh, against a throwaway repository with real commits and a stub gh
# that answers from files, one per commit.
#
# Usage: release-notes.test.sh
set -euo pipefail
# shellcheck disable=SC2046
unset $(git rev-parse --local-env-vars 2>/dev/null) 2>/dev/null || true

notes=$(cd "$(dirname "$0")" && pwd)/release-notes.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid
export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
export GITHUB_REPOSITORY=example/repo FIXTURES=$work/fixtures
failed=0

# gh api repos/<repo>/commits/<sha>/pulls reads the commit's file, failing every time while a
# fail- file names the commit and once for each drop- file; gh release view reads the body file.
# Anything else fails.
mkdir -p "$work/bin" "$FIXTURES"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
case "$1 $2" in
  "api repos/example/repo/commits/"*)
    sha=${2#repos/example/repo/commits/}
    [ ! -f "$FIXTURES/fail-${sha%/pulls}" ] || { echo "HTTP 502" >&2; exit 1; }
    for drop in "$FIXTURES/drop-${sha%/pulls}"-*; do
      [ ! -f "$drop" ] || { rm "$drop"; echo "unexpected end of JSON input" >&2; exit 1; }
    done
    for empty in "$FIXTURES/empty-${sha%/pulls}"-*; do
      [ ! -f "$empty" ] || { rm "$empty"; exit 0; }
    done
    cat "$FIXTURES/${sha%/pulls}" 2>/dev/null || echo '[]' ;;
  "release view")
    [ -f "$FIXTURES/body-$3" ] || { echo "release not found" >&2; exit 1; }
    cat "$FIXTURES/body-$3" ;;
  *) echo "stub gh: $*" >&2; exit 2 ;;
esac
EOF
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH"

commit() { git commit -q --allow-empty -m "$1"; }

# pr <number> <title> <body>: HEAD's commit was merged by this PR.
pr() {
  jq -n --argjson n "$1" --arg t "$2" --arg b "$3" \
    '[{number: $n, title: $t, body: $b, merged_at: "2026-01-01T00:00:00Z"}]' \
    >"$FIXTURES/$(git rev-parse HEAD)"
}

# expect <exit> <name> <release-notes.sh arguments...>
expect() {
  local want=$1 name=$2 got=0
  shift 2
  "$notes" "$@" >"$work/out" 2>"$work/err" || got=$?
  if [ "$got" = "$want" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: wanted exit $want, got $got" >&2
    cat "$work/err" >&2
    failed=1
  fi
}

# is <name> <expected output>
is() {
  if [ "$(cat "$work/out")" = "$2" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1" >&2
    diff <(printf '%s\n' "$2") "$work/out" >&2 || true
    failed=1
  fi
}

# says <text>: stderr holds it.
says() {
  if grep -qF -- "$1" "$work/err"; then
    echo "ok   says $1"
  else
    echo "FAIL stderr does not say: $1" >&2
    cat "$work/err" >&2
    failed=1
  fi
}

git init -q -b main "$work/repo"
cd "$work/repo"
commit "chore: start"
git tag v0.1.0

commit "fix: one thing (0.1.1) (#1)"
pr 1 "fix: keep one thing (0.1.1)" $'## What and why\r\n\r\n<!-- say why -->\r\nOne thing was lost.\r\nNow it is kept.\r\n\r\nMore detail.\r\n\r\n## Review\r\n\r\nFine.'
commit "0.1.1: brain does two (#2)"
pr 2 "0.1.1: brain does two" $'brain now does two.\n\nand more'
commit "ci: no body (#3)"
pr 3 "ci(release): check the tag" ""
commit "docs: pushed straight to main"
# Two commits of one PR make one entry, and an unmerged PR that holds a commit is not it.
commit "fix: a part"
pr 4 "feat!: change the index" $'## What and why\n- first\n- second\n## Review\nx'
commit "fix: another part"
pr 4 "feat!: change the index" $'## What and why\n- first\n- second\n## Review\nx'
jq '. + [{number: 9, title: "fix: still open", body: "no", merged_at: null}]' \
  "$FIXTURES/$(git rev-parse HEAD)" >"$work/two"
mv "$work/two" "$FIXTURES/$(git rev-parse HEAD)"
git tag v0.1.1

expect 0 "writes the notes of a range" write v0.1.0 v0.1.1
is "one section per PR, oldest first" '### Keep one thing (#1)

One thing was lost.
Now it is kept.

### brain does two (#2)

brain now does two.

### Check the tag (#3)

### Pushed straight to main

### Change the index (#4)

- first
- second'

# A reply dropped now and then, as one was among the 246 lookups of 0.9.0, is asked again.
cp "$work/out" "$work/whole"
# Not piped into head: head leaves early, and under pipefail the SIGPIPE git gets ends the script.
first=$(git rev-list --reverse v0.1.0..v0.1.1)
first=${first%%$'\n'*}
: >"$FIXTURES/drop-$first-1"
: >"$FIXTURES/drop-$first-2"
expect 0 "a lookup that fails twice is asked again" write v0.1.0 v0.1.1
is "and the notes are whole" "$(cat "$work/whole")"
: >"$FIXTURES/empty-$first-1"
expect 0 "an empty reply is asked again" write v0.1.0 v0.1.1
is "and the notes keep its commit" "$(cat "$work/whole")"
: >"$FIXTURES/drop-$first-1"
: >"$FIXTURES/drop-$first-2"
: >"$FIXTURES/drop-$first-3"
expect 1 "a lookup is asked three times, no more" write v0.1.0 v0.1.1
says "unexpected end of JSON input"
is "and prints no notes" ""

# Bodies that would break the page, or publish what nobody wrote for it.
commit "fix: a (#10)"
pr 10 "fix: a fence" $'## What and why\n\n```sh\n# set up\nbrain setup\n\nbrain init\n```\n\nafter'
commit "fix: b (#11)"
pr 11 "fix: an open fence" $'Run:\n```\nbrain'
commit "fix: c (#12)"
pr 12 "fix: nothing said" $'## What and why\n\n<!--\nsay why\n-->\n\n## Review\n\nnot for the notes'
commit "fix: d (#13)"
pr 13 "fix: a marker" $'A leading `<!--` is held.\nAlso a `-->` closer.'
commit "fix: e (#14)"
pr 14 "fix: never closed" $'Said.\n<!-- left open'
commit "fix: f (#15)"
pr 15 "fix: numbers" $'#36 broke search,\n#37 fixes it.'
commit "fix: g (#16)"
pr 16 "fix: a lead-in" $'Two things:\n\n- one\n- two\n\nmore'
git checkout -q -b side
commit "fix: on a branch"
git checkout -q main
git merge -q --no-ff -m "Merge branch side" side
commit "fix: straight to main (#99)"
git tag v0.1.2

expect 0 "writes bodies that need care" write v0.1.1 v0.1.2
# shellcheck disable=SC2016 # backticks in a body, not a command
is "each body stays inside its own section" '### A fence (#10)

```sh
# set up
brain setup

brain init
```

### An open fence (#11)

Run:
```
brain
```

### Nothing said (#12)

### A marker (#13)

A leading `<!--` is held.
Also a `-->` closer.

### Never closed (#14)

Said.

### Numbers (#15)

#36 broke search,
#37 fixes it.

### A lead-in (#16)

Two things:

- one
- two

### On a branch

### Straight to main'

# A cherry-pick has no pull request of its own: the squash commit it copies does, with or
# without the number in the copy's subject. It takes one only when exactly one fits.
git checkout -q -b squashed
commit "fix: picked with its number (#20)"
pr 20 "fix: picked with its number" $'## What and why\nFirst said.'
commit "feat: picked without it (#21)"
pr 21 "feat: picked without it" $'## What and why\nSecond said.'
picked_without=$(git rev-parse HEAD)
git commit -q --allow-empty -m "feat: picked without it (#21)" -m "Held by a second commit too."
pr 21 "feat: picked without it" $'## What and why\nSecond said.'
commit "fix: only alike, and more (#22)"
pr 22 "fix: only alike, and more" $'## What and why\nNot for these notes.'
commit "fix: typo (#30)"
pr 30 "fix: typo" $'## What and why\nThe first typo.'
commit "fix: typo (#35)"
pr 35 "fix: typo" $'## What and why\nThe second typo.'
commit "fix: keep it (#40)"
pr 40 "fix: keep it" $'## What and why\nKept.'
commit 'Revert "fix: keep it (#40)" (#41)'
pr 41 'Revert "fix: keep it (#40)"' $'## What and why\nTaken back.'
commit "fix: another number (#50)"
pr 51 "fix: another number" $'## What and why\nNot for these notes.'
git update-ref refs/remotes/origin/main HEAD
git checkout -q -b tagged v0.1.2
commit "fix: only [tagged] (#60)"
pr 60 "fix: only [tagged]" $'## What and why\nTagged.'
git tag v0.1.2-side
git checkout -q squashed
git branch -q -D tagged
# Only here, so gh has never heard of it.
commit "feat: picked without it (#21)"
: >"$FIXTURES/fail-$(git rev-parse HEAD)"
git checkout -q -b release v0.1.2
# First, so no copy below has the parent and message, and so the id, of what it copies.
commit "chore: version 0.1.3"
commit "fix: picked with its number (#20)"
commit "feat: picked without it"
commit "fix: only alike"
commit "fix: typo (#30)"
git commit -q --allow-empty -m "fix: typo" -m "A second copy, of which of the two is not said."
commit "fix: keep it"
commit "fix: another number"
commit "fix: only [tagged]"
git tag v0.1.3
git checkout -q main

expect 0 "writes the notes of cherry-picks" write v0.1.2 v0.1.3
is "a cherry-pick takes the one pull request that fits" '### Version 0.1.3

### Picked with its number (#20)

First said.

### Picked without it (#21)

Second said.

### Only alike

### Typo (#30)

The first typo.

### Typo

### Keep it (#40)

Kept.

### Another number

### Only [tagged] (#60)

Tagged.'

: >"$FIXTURES/fail-$picked_without"
expect 1 "a gh failure on the commit copied writes nothing" write v0.1.2 v0.1.3
says "HTTP 502"
is "and prints no notes for the copies" ""
rm "$FIXTURES/fail-$picked_without"

# The same subject again, pushed straight to main, is not a copy of what is already under it.
git checkout -q -b bumped
commit "fix: bump (#61)"
pr 61 "fix: bump" $'## What and why\nBumped once.'
git tag v0.1.4
commit "fix: bump"
git tag v0.1.5
git update-ref refs/remotes/origin/bumped HEAD
git checkout -q main
expect 0 "writes the notes of a repeated subject" write v0.1.4 v0.1.5
is "a commit takes no pull request from its own history" '### Bump'

# gh failing part way through is a failure, not a section written from the subject.
: >"$FIXTURES/fail-$(git rev-parse HEAD)"
expect 1 "a gh failure writes nothing" write v0.1.1 v0.1.2
says "HTTP 502"
is "and prints no notes" ""

expect 1 "a range with no commit is refused" write v0.1.1 v0.1.1
says "no commits"
expect 1 "a range that names no tag is refused" write v9.9.9 v0.1.1
says "v9.9.9"

printf '### A thing\n' >"$FIXTURES/body-v0.1.1"
expect 0 "a release with notes passes the check" check v0.1.1
printf '\r\n  \n' >"$FIXTURES/body-v0.1.2"
expect 1 "a release with an empty body is refused" check v0.1.2
says "empty body"
expect 1 "a release that cannot be read is refused" check v0.1.9
says "release not found"

exit $failed
