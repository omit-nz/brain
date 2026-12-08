#!/usr/bin/env bash
# Tests for automerge.sh, with gh stood in for by a script that answers in GitHub's JSON, applies
# --jq to it as gh does, and logs what it was asked.
#
# Usage: automerge.test.sh
set -euo pipefail

automerge=$(cd "$(dirname "$0")" && pwd)/automerge.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

mkdir "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
asked="$*"
echo "$asked" >>"$GH/log"
filter=.
while [ $# -gt 0 ]; do
  [ "$1" = --jq ] && filter=$2
  shift
done
case "$asked" in
  "api repos/{owner}/{repo}/commits/"*) answer=pulls ;;
  "pr view"*)
    n=$(($(cat "$GH/views") + 1))
    echo "$n" >"$GH/views"
    answer=view.$n
    [ -f "$GH/$answer" ] || answer=view
    ;;
  "api repos/{owner}/{repo}/compare/"*) answer=compare ;;
  "api --paginate repos/{owner}/{repo}/pulls/"*) answer=files ;;
  *) exit 0 ;;
esac
jq -r "$filter" "$GH/$answer"
EOF
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH" GH="$work" AUTOMERGE_WAIT=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: wanted [$3], got [$2]" >&2
    failed=1
  fi
}

# pr <author> <draft> <files...>: pull request 7, open into main, up to date and ready to merge,
# at head abc1234. A file "new<TAB>old" was renamed from old.
pr() {
  local author=$1 draft=$2
  shift 2
  rm -f "$work"/view.*
  echo '[{"number": 7, "state": "open", "head": {"sha": "abc1234"}}]' >"$work/pulls"
  echo '{"behind_by": 0}' >"$work/compare"
  printf '%s\n' "$@" |
    jq -R 'split("\t") | {filename: .[0]} + (if .[1] then {previous_filename: .[1]} else {} end)' |
    jq -s . >"$work/files"
  jq -n --arg a "$author" --argjson d "$draft" --argjson n $# \
    '{author: {login: $a}, isDraft: $d, baseRefName: "main", state: "OPEN",
      mergeStateStatus: "CLEAN", changedFiles: $n}' >"$work/view"
  echo 0 >"$work/views"
  : >"$work/log"
}

# view <field> <value>: the pull request gh pr view describes, with one field changed.
view() {
  jq --arg k "$1" --arg v "$2" '.[$k] = ($v | tonumber? // $v)' "$work/view" >"$work/v"
  mv "$work/v" "$work/view"
}

run() { "$automerge" merge abc1234; }
merged() { grep -c '^pr merge 7 --merge --match-head-commit abc1234$' "$work/log" || true; }
commented() { grep -c '^pr comment 7 ' "$work/log" || true; }

pr robinslange false README.md docs/rooms.md
run >/dev/null
check "a docs pull request is merged at the head ci passed" "$(merged)" 1
check "and says so on it" "$(commented)" 1

pr robinslange false crates/brain/src/cli.rs crates/brain/tests/it/hook.rs
run >/dev/null
check "a code pull request is merged" "$(merged)" 1

for path in .github/workflows/ci.yml .githooks/pre-commit plugin/hooks.json scripts/install.sh \
  scripts/sign-macos.sh pkg/scripts/postinstall mcpb/manifest.json crates/brain/src/keys/release.pub \
  crates/brain/src/keys/team_id .config/nextest.toml .gitleaksignore; do
  pr robinslange false docs/rooms.md "$path"
  out=$(run)
  check "a pull request touching $path is held" "$(merged)" 0
  check "and says why" "$out" "#7: hold: touches $path"
  check "and comments nothing" "$(commented)" 0
done

pr robinslange false "$(printf 'docs/sign-macos.sh\tscripts/sign-macos.sh')"
check "a rename out of a held path is held" "$(run)" "#7: hold: touches scripts/sign-macos.sh"

for name in '".github/workflows/r\303\251lease.yml"' '.github/workflows/rélease.yml' \
  'scripts/a b/c.sh' 'docs/a"b.md' 'docs/a\b.md'; do
  pr robinslange false docs/rooms.md "$name"
  check "an unusual file name is held: $name" "$(run)" "#7: hold: an unusual file name"
done

# A tab or a newline in a name, which @tsv writes out as \t or \n.
for c in '\t' '\n'; do
  pr robinslange false docs/rooms.md
  jq -n --arg n "$(printf 'docs/a%bb.md' "$c")" '[{filename: $n}]' >"$work/files"
  check "a name holding $c is held" "$(run)" "#7: hold: an unusual file name"
done

pr robinslange false docs/rooms.md docs/sessions.md
view changedFiles 3
check "a list missing a file is held" "$(run)" "#7: hold: not every file listed"

pr someone-else false docs/rooms.md
check "another author's pull request is held" "$(run)" "#7: hold: opened by someone-else"

pr robinslange true docs/rooms.md
check "a draft is held" "$(run)" "#7: hold: a draft"

pr robinslange false docs/rooms.md
view baseRefName feat/x
check "a pull request into another branch is held" "$(run)" "#7: hold: into feat/x"

pr robinslange false docs/rooms.md
echo '{"behind_by": 2}' >"$work/compare"
check "a pull request behind main is held" "$(run)" "#7: hold: behind main"

pr robinslange false docs/rooms.md
view mergeStateStatus BLOCKED
run >/dev/null
check "a pull request with a check still running waits" "$(merged)" 0

pr robinslange false docs/rooms.md
view state MERGED
run >/dev/null
check "a merged pull request is left alone" "$(merged)" 0

pr robinslange false docs/rooms.md
echo '[{"number": 7, "state": "closed", "head": {"sha": "abc1234"}}]' >"$work/pulls"
run >/dev/null
check "a head no open pull request has merges nothing" "$(merged)" 0

pr robinslange false docs/rooms.md
echo '[{"number": 7, "state": "open", "head": {"sha": "fff0000"}}]' >"$work/pulls"
run >/dev/null
check "a pull request that has moved past the head merges nothing" "$(merged)" 0

# GitHub says UNKNOWN until it has worked out the merge; then the same run merges.
pr robinslange false docs/rooms.md
cp "$work/view" "$work/view.2"
view mergeStateStatus UNKNOWN
cp "$work/view" "$work/view.1"
run >/dev/null
check "a pull request GitHub has not yet worked out is merged once it has" "$(merged)" 1

pr robinslange false docs/rooms.md
view mergeStateStatus UNKNOWN
run >/dev/null
check "one GitHub never works out is left" "$(merged)" 0

# A path that only starts like a held one is not held.
check "a look-alike path is merged" "$(printf 'docs/scripts/x.md\n' | "$automerge" decide robinslange false)" merge

exit $failed
