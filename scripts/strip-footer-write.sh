#!/bin/sh
# Takes the harness footer out of one pull request body or comment on GitHub:
#
#   strip-footer-write.sh <api path> <repo> <number> [--comment]
#
# Reads the text at <api path>, strips it with strip-footer.py and writes it back only if it
# changed, then prints the lines it took out. A write that fails in a way worth trying again is sent
# again only after a fresh read and strip, after each wait in GH_RETRY_WAITS, so an edit made in
# the meantime is never overwritten. With --comment, text that strips to nothing is left as it is
# with a warning, since GitHub refuses an empty comment. When STRIP_FOOTER_TEXT names a file, the
# text as it now stands is left there. Exits as gh-retry.sh does.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
path=$1
repo=$2
number=$3
mode=${4:-}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for wait in ${GH_RETRY_WAITS-5 20 60} last; do
  sh "$here/gh-retry.sh" "$path" >"$work/item.json"
  jq -j '.body // ""' "$work/item.json" >"$work/text"
  python3 -I "$here/strip-footer.py" "$work/text" "$repo" "$number" ${mode:+"$mode"} >"$work/removed"
  if [ ! -s "$work/removed" ]; then
    echo "nothing to take out of $repo #$number"
    break
  fi
  if [ "$mode" = --comment ] && ! grep -q '[^[:space:]]' "$work/text"; then
    echo "::warning::a comment on $repo #$number is only the footer; GitHub refuses an empty one, so it is left"
    jq -j '.body // ""' "$work/item.json" >"$work/text"
    break
  fi
  jq -Rs '{body: .}' "$work/text" >"$work/patch.json"
  status=0
  GH_RETRY_WAITS='' sh "$here/gh-retry.sh" -X PATCH "$path" --input "$work/patch.json" >/dev/null || status=$?
  if [ "$status" = 0 ]; then
    cat "$work/removed"
    break
  fi
  [ "$status" = 1 ] && [ "$wait" != last ] || exit "$status"
  sleep "$wait"
done

if [ -n "${STRIP_FOOTER_TEXT:-}" ]; then
  cp "$work/text" "$STRIP_FOOTER_TEXT"
fi
