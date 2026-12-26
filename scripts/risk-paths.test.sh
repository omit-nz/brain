#!/usr/bin/env bash
# Drives risk-paths.sh with the real list and with planted faults, in a scratch repository.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
unset GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE
failed=0

# expect <what> <exit> <paths wanted, one a line> <command...>: stdin goes to the command.
expect() {
  local what=$1 want=$2 lines=$3 code=0 got said
  shift 3
  got=$("$@" 2>/dev/null) || code=$?
  said="label needed"
  [ "$want" != 0 ] || said="no label needed"
  [ -z "$lines" ] || said+=$'\n  '${lines//$'\n'/$'\n'  }
  if [ "$code" != "$want" ] || [ "$got" != "$said" ]; then
    printf 'FAIL: %s: expected exit %s and\n%s\ngot exit %s and\n%s\n' "$what" "$want" "$said" "$code" "$got"
    failed=1
  fi
}
check="$here/risk-paths.sh"

# --- paths on stdin, the real list ---
plan=docs/omit/plans/2026-12-22-a-plan.md
spec=docs/omit/specs/2027-01-02-a-design.md
expect "a plan and two specs" 0 "" "$check" <<<"$plan"$'\n'"$spec"$'\n'docs/specs/2026-12-04-x.md
expect "no line end at the end" 0 "" "$check" < <(printf %s "$plan")

# One of each kind of risk, and each way a path can only look safe.
risky=(
  crates/brain/src/callers.rs crates/brain-index/src/store.rs crates/brain-index/migrations/store/0001_store.sql
  crates/brain/src/keys/release.pub crates/brain-hours/src/spans.rs crates/brain-usage/src/shell.rs
  crates/brain/tests/it/callers.rs crates/brain-repo-rules/tests/rules.rs crates/a-new-crate/src/lib.rs
  .github/workflows/ci.yml .github/CODEOWNERS .githooks/pre-commit lefthook.yml .config/nextest.toml .gitattributes
  scripts/install.sh scripts/risk-paths.sh scripts/risk-paths.test.sh scripts/safe-paths.txt
  pkg/scripts/postinstall mcpb/manifest.json plugin/hooks.json plugin-agy/hooks.json plugins/meet/Package.swift
  Cargo.toml Cargo.lock rust-toolchain.toml LICENSE NOTICE README.md SECURITY.md VISION.md
  CLAUDE.md ARCHITECTURE.md CODING_STANDARDS.md processes/people.md crates/brain/CONTEXT.md
  docs/install.md docs/usage.md docs/visibility.md docs/omit/speed/risk-paths.md docs/a-new-page.md
  a-new-folder/2026-12-22-x.md 2026-12-22-x.md a-new-file
  docs/omit/plans/CLAUDE.md docs/omit/specs/AGENTS.md docs/omit/plans/undated.md
  docs/omit/plans/2026-12-22-x.sh docs/omit/plans/2026-12-22-x.md.sh docs/omit/plans/2026-12-22-x/run.md
  docs/omit/plans/2026/../../../../scripts/x.md ./docs/omit/plans/2026-12-22-x.md /docs/omit/plans/2026-12-22-x.md
  docs/omit/plans docs/omit/plans/ docs/omit/plans2026-12-22-x.md Docs/omit/plans/2026-12-22-x.md
  x/docs/omit/plans/2026-12-22-x.md 'docs/omit/plans/20*.md.sh'
)
for path in "${risky[@]}"; do
  expect "$path" 1 "$(printf %q "$path")" "$check" <<<"$path"
  expect "$path beside a plan" 1 "$(printf %q "$path")" "$check" <<<"$plan"$'\n'"$path"$'\n'"$spec"
done
expect "each risky path is named" 1 $'LICENSE\nCargo.toml' "$check" <<<LICENSE$'\n'"$plan"$'\n'Cargo.toml
expect "a rename out of scripts" 1 scripts/x.sh "$check" <<<scripts/x.sh$'\n'"$plan"

expect "no paths" 2 "" "$check" </dev/null
expect "blank lines alone" 2 "" "$check" <<<$'\n\n'
expect "one argument" 2 "" "$check" HEAD <<<"$plan"
expect "three arguments" 2 "" "$check" HEAD HEAD HEAD <<<"$plan"

# --- a list with a fault in it ---
mkdir "$work/scripts"
cp "$check" "$work/scripts/"
planted() {
  printf '%b' "$2" >"$work/scripts/safe-paths.txt"
  expect "a list with $1" "$3" "$4" "$work/scripts/risk-paths.sh" <<<"$5"
}
planted "a whole tree" 'docs/omit/plans/20*.md\ncrates/*\n' 2 "" "$plan"
planted "everything" '*\n' 2 "" "$plan"
planted "a folder's every page" 'docs/*.md\n' 2 "" docs/install.md
planted "a star for a folder" 'docs/*/20*.md\n' 2 "" "$plan"
planted "a pattern" 'docs/omit/plans/[a-z].md\n' 2 "" "$plan"
planted "Windows line ends" 'docs/omit/plans/20*.md\r\n' 2 "" "$plan"
planted "a space after a path" 'docs/omit/plans/20*.md \n' 2 "" "$plan"
planted "nothing in it" '' 2 "" "$plan"
planted "comments alone" '# docs/omit/plans/20*.md\n' 2 "" "$plan"
planted "a folder named bare" 'crates\n' 1 crates/x.rs crates/x.rs
planted "a dot, which is only a dot" 'docs/a.md\n' 1 docs/axmd docs/axmd
planted "a full path" 'docs/a.md' 0 "" docs/a.md
for own in risk-paths.sh risk-paths.test.sh safe-paths.txt; do
  planted "the check's own $own" "scripts/$own\n" 1 "scripts/$own" "scripts/$own"
done
rm "$work/scripts/safe-paths.txt"
expect "no list" 2 "" "$work/scripts/risk-paths.sh" <<<"$plan"
mkdir "$work/scripts/safe-paths.txt"
expect "a folder for a list" 2 "" "$work/scripts/risk-paths.sh" <<<"$plan"

# --- a base and a head ---
mkdir "$work/repo"
cd "$work/repo"
git init -q -b main
git config user.email t@t
git config user.name t
git config commit.gpgsign false
git config core.hooksPath /dev/null
# Settings of the person's own that would hide a path from a plain git diff.
git config diff.renames copies
git config diff.relative true
write() {
  mkdir -p "$(dirname "$1")"
  seq 1 40 >"$1"
}
commit() {
  git add -A
  git commit -qm "$1"
}
write "$plan"
write scripts/tool.sh
write docs/omit/plans/2026-12-01-old.md
commit base

# change <what> <exit> <paths wanted>: what the change made in the work tree says, then undoes it.
change() {
  commit "$1"
  expect "$1" "$2" "$3" "$check" HEAD~1 HEAD </dev/null
  git reset -q --hard HEAD~1
}
echo more >>"$plan"
change "an edited plan" 0 ""
git rm -q "$plan"
change "a deleted plan" 0 ""
git mv docs/omit/plans/2026-12-01-old.md docs/omit/plans/2026-12-02-new.md
change "a renamed plan" 0 ""
git mv scripts/tool.sh docs/omit/plans/2026-12-03-tool.md
change "a script renamed to a plan" 1 scripts/tool.sh
git mv "$plan" scripts/plan.md
change "a plan renamed into scripts" 1 scripts/plan.md
git rm -q scripts/tool.sh
change "a deleted script" 1 scripts/tool.sh
echo more >>"$plan"
echo more >>scripts/tool.sh
change "a plan and a script" 1 scripts/tool.sh
odd=$'docs/omit/plans/2026-12-22-a.md\nscripts/b c.sh'
write "$odd"
change "a name with a line end in it" 1 "$(printf %q "$odd")"
chmod +x scripts/tool.sh
change "a mode alone" 1 scripts/tool.sh

mkdir -p docs/omit/plans
echo more >>scripts/tool.sh
commit "a script, asked from a folder below"
cd docs/omit/plans
expect "a script, asked from a folder below" 1 scripts/tool.sh "$check" HEAD~1 HEAD </dev/null
cd "$work/repo"
git reset -q --hard HEAD~1

# main going on after the branch left it is not the branch's change.
git switch -qc branch
echo more >>"$plan"
commit "a plan on a branch"
git switch -q main
echo more >>scripts/tool.sh
commit "a script on main"
expect "a branch behind main" 0 "" "$check" main branch </dev/null

expect "a base that is the head" 2 "" "$check" main main </dev/null
# Each beside a branch that changed a plan alone, which git would compare with HEAD for want of a name.
expect "a base git does not have" 2 "" "$check" 0000000000000000000000000000000000000000 branch </dev/null
expect "an empty base" 2 "" "$check" "" branch </dev/null
expect "an option for a base" 2 "" "$check" --cached branch </dev/null
git switch -q branch
expect "a head git does not have" 2 "" "$check" main nothing </dev/null
git switch -q main

# A git that fails part way, having named a plan.
mkdir "$work/bin"
# shellcheck disable=SC2016  # the $1 and $@ are the stub's
printf '#!/bin/sh\n[ "$1" = diff ] || exec "%s" "$@"\nprintf "%s\\0"\nexit 1\n' "$(command -v git)" "$plan" >"$work/bin/git"
chmod +x "$work/bin/git"
expect "a git that fails" 2 "" env PATH="$work/bin:$PATH" "$check" main branch </dev/null
git switch -q --orphan apart
write "$plan"
commit "no history in common"
expect "a base with no history in common" 2 "" "$check" main apart </dev/null
cd "$work"
expect "no repository" 2 "" env GIT_CEILING_DIRECTORIES="$work" "$check" main branch </dev/null

[ "$failed" = 0 ] || exit 1
echo ok
