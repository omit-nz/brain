#!/bin/sh
# Runs `gh api` with the arguments given, trying again after each wait in GH_RETRY_WAITS (seconds,
# "5 20 60" unless set; set and empty, it tries once). Only the call that succeeds writes to
# stdout: a failed call's output, which can be an error body, goes to stderr, so it never reaches
# what the caller reads.
#
# Exits 0 on success; 4 at once on a 404, the one answer that says the thing is not there; 2 at
# once on any other 4xx but a rate limit (429, or a 403 that names one), since trying again does not
# change it; and 1 when every try failed in a way worth trying again.
set -eu

out=$(mktemp)
err=$(mktemp)
trap 'rm -f "$out" "$err"' EXIT

for wait in ${GH_RETRY_WAITS-5 20 60} last; do
  if gh api "$@" >"$out" 2>"$err"; then
    cat "$out"
    exit 0
  fi
  cat "$out" "$err" >&2
  if grep -qE 'HTTP 404' "$err"; then
    exit 4
  fi
  if grep -qE 'HTTP 4[0-9][0-9]' "$err" && ! grep -qE 'HTTP 429' "$err" &&
    ! { grep -qE 'HTTP 403' "$err" && grep -qi 'rate limit' "$err"; }; then
    exit 2
  fi
  [ "$wait" = last ] || sleep "$wait"
done
exit 1
