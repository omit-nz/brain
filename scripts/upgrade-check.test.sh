#!/usr/bin/env bash
# upgrade-check.sh with stub brains: it passes only when the candidate indexes, reports and finds
# the note on the folder the release made.
set -euo pipefail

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

# shellcheck disable=SC2016
brain released '[ "$1" = index ] && touch "$BRAIN_HOME/made"; exit 0'
# shellcheck disable=SC2016
brain good '[ -f "$BRAIN_HOME/made" ] || exit 1
[ "$1" = search ] && echo spare-key.md; exit 0'
# shellcheck disable=SC2016
brain refuses '[ "$1" = index ] && { echo "awaits an upgrade" >&2; exit 1; }; exit 0'
# shellcheck disable=SC2016
brain forgets '[ "$1" = search ] && echo "no notes"; exit 0'

expect 0 "a candidate that opens the folder passes" good
expect 1 "a candidate that refuses the folder fails" refuses
expect 1 "a candidate that loses the note fails" forgets
grep -q "does not find the note" "$work/out" || { echo "FAIL: the lost note is not said"; failures=1; }

[ "$failures" = 0 ] && echo "upgrade-check.test.sh: ok"
exit "$failures"
