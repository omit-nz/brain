#!/usr/bin/env bash
# Tests for automerge.sh, with gh stood in for by a script that answers from files and logs
# what it was asked.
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
echo "$*" >>"$GH_LOG"
case "$1 $2" in
  "pr view") cat "$GH_VIEW" ;;
  "pr diff") cat "$GH_FILES" ;;
esac
EOF
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH" GH_LOG="$work/log" GH_VIEW="$work/view" GH_FILES="$work/files"

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: wanted [$3], got [$2]" >&2
    failed=1
  fi
}

# pr <author> <draft> <armed> <state> <paths...>: the PR gh describes, at head abc1234.
pr() {
  printf '%s\t%s\tabc1234\t%s\t%s\n' "$1" "$2" "$3" "$4" >"$work/view"
  shift 4
  printf '%s\n' "$@" >"$work/files"
  : >"$work/log"
}

merged() { grep -c '^pr merge 7 --auto --merge$' "$work/log" || true; }

pr robinslange false false OPEN README.md docs/rooms.md
"$automerge" arm 7 abc1234 >/dev/null
check "a docs PR is armed" "$(merged)" 1
check "and says so on the PR" "$(grep -c '^pr comment 7 ' "$work/log" || true)" 1

pr robinslange false false OPEN crates/brain/src/cli.rs crates/brain/tests/it/hook.rs
"$automerge" arm 7 abc1234 >/dev/null
check "a code PR is armed" "$(merged)" 1

for path in .github/workflows/ci.yml .githooks/pre-commit plugin/hooks.json \
  scripts/install.sh scripts/sign-macos.sh pkg/scripts/postinstall mcpb/manifest.json; do
  pr robinslange false false OPEN docs/rooms.md "$path"
  out=$("$automerge" arm 7 abc1234)
  check "a PR touching $path is held" "$(merged)" 0
  check "and says why" "$out" "#7: hold: touches $path"
  check "and comments nothing" "$(grep -c '^pr comment' "$work/log" || true)" 0
done

pr someone-else false false OPEN docs/rooms.md
"$automerge" arm 7 abc1234 >/dev/null
check "another author's PR is held" "$(merged)" 0

pr robinslange true false OPEN docs/rooms.md
"$automerge" arm 7 abc1234 >/dev/null
check "a draft is held" "$(merged)" 0

pr robinslange false false OPEN docs/rooms.md
"$automerge" arm 7 def5678 >/dev/null
check "a run for an older head arms nothing" "$(merged)" 0

pr robinslange false true OPEN docs/rooms.md
"$automerge" arm 7 abc1234 >/dev/null
check "an armed PR is not armed or commented again" "$(wc -l <"$work/log" | tr -d ' ')" 1

pr robinslange false false MERGED docs/rooms.md
"$automerge" arm 7 abc1234 >/dev/null
check "a merged PR is left alone" "$(merged)" 0

# A path that only starts like a held one is not held.
check "a look-alike path is armed" "$(printf 'docs/scripts/x.md\n' | "$automerge" decide robinslange false)" arm

exit $failed
