#!/usr/bin/env bash
# upgrade-check.sh with stub brains: it passes only when the candidate indexes, reports and finds
# the note on the folder the release made.
set -euo pipefail
# The cases set them themselves; a models folder inherited would stage a real model in every one.
unset LL_MODELS_DIR ORT_DYLIB_PATH

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0

# brain <name> <body>: a stub brain whose body sees the command as $1.
brain() {
  printf '#!/bin/sh\n%s\n' "$2" >"$work/$1"
  chmod +x "$work/$1"
}

# expect <exit> <what> <candidate>
expect() {
  local got=0
  bash "$here/upgrade-check.sh" "$work/released" "$work/$3" >"$work/out" 2>&1 || got=1
  if [ "$got" != "$1" ]; then
    echo "FAIL: $2 (exit $got)"
    sed 's/^/  /' "$work/out"
    failures=1
  fi
}

ok='1 embedded, 0 failed, 0 pending'
kept='  "id": "a1",'
# candidate <name> <what index does> <what status does> <what search prints>
candidate() {
  brain "$1" "[ -f \"\$BRAIN_HOME/made\" ] || exit 1
case \$1 in
index) touch \"\$BRAIN_HOME/indexed\"; $2 ;;
status) $3 ;;
search) [ -f \"\$BRAIN_HOME/indexed\" ] && echo '$4' ;;
esac"
}

model=data/models/bge-small-en-v1.5/tokenizer.json
# shellcheck disable=SC2016
brain released 'case $1 in
index) [ "${ORT_DYLIB_PATH:-}" = "${NEEDS_ORT:-}" ] || exit 1; [ -z "${NEEDS_MODEL:-}" ] || [ -f "$BRAIN_HOME/$NEEDS_MODEL" ] || exit 1; touch "$BRAIN_HOME/made"; echo "${HAD:-1 embedded, 0 failed, 0 pending}" ;;
search) echo "  \"id\": \"a1\"," ;;
esac'
candidate good "echo '$ok'" true "$kept"
candidate refuses "echo 'awaits an upgrade' >&2; exit 1" true "$kept"
candidate unembedded "echo 'embeddings skipped'" true "$kept"
candidate no_status "echo '$ok'" 'exit 1' "$kept"
candidate anew "echo '$ok'" true '  "id": "b2",'
candidate forgets "echo '$ok'" true 'no notes'
candidate reembeds "echo '2 embedded, 0 failed, 0 pending'" true "$kept"
brain crashes "\"$work/good\" \"\$@\" || exit 1; [ \"\$1\" != search ] || exit 139"

expect 0 "a candidate that opens the folder passes" good
HAD='0 embedded, 0 failed, 1 pending' expect 1 "a release that did not embed its note fails" good
expect 0 "a candidate that embeds every note again passes" reembeds
expect 1 "a candidate whose search prints and then crashes fails" crashes
expect 1 "a candidate that refuses the folder fails" refuses
expect 1 "a candidate that cannot embed fails" unembedded
expect 1 "a candidate whose status fails fails" no_status
expect 1 "a candidate that reads the folder anew fails" anew
grep -q "did not keep the release's record" "$work/out" || { echo "FAIL: the new record is not said"; failures=1; }
expect 1 "a candidate that loses the note fails" forgets
candidate staged "[ -f \"\$BRAIN_HOME/$model\" ] || exit 1; echo '$ok'" true "$kept"
mkdir -p "$work/models/bge-small-en-v1.5"
: >"$work/models/bge-small-en-v1.5/tokenizer.json"
expect 1 "with nothing staged the home has no model" staged
LL_MODELS_DIR="$work/models" NEEDS_MODEL="$model" expect 0 "a staged model is in the home before both brains run" staged
LL_MODELS_DIR="$work/nowhere" expect 0 "a models folder that is not there yet is passed over" good
# shellcheck disable=SC2016
candidate no_lib '[ "${ORT_DYLIB_PATH:-}" = "$NEEDS_ORT" ] || exit 1; echo "1 embedded, 0 failed, 0 pending"' true "$kept"
ORT_DYLIB_PATH="$work/a runtime" NEEDS_ORT="$work/a runtime" expect 0 "the runtime the caller names reaches both brains" no_lib
# macOS's mktemp puts a folder it is given no template for beside TMPDIR and not in it.
mkdir "$work/bin" "$work/tmp"
printf '#!/bin/sh\n[ "$*" != -d ] || set -- -d "%s/beside.XXXXXX"\nexec "%s" "$@"\n' "$work" "$(command -v mktemp)" >"$work/bin/mktemp"
chmod +x "$work/bin/mktemp"
PATH="$work/bin:$PATH" TMPDIR="$work/tmp" expect 0 "a caller's own TMPDIR is where the check runs" good

[ "$failures" = 0 ] && echo "upgrade-check.test.sh: ok"
exit "$failures"
