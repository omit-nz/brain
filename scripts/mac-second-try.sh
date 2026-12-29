#!/bin/sh
# mac-second-try.sh missed|gate: what decides ci.yml's second macOS test. GitHub often gives a macOS job no
# runner and gives it up after 15 minutes or more. Such a job tested nothing, so it is tried once more
# in the same run. A test that had a runner is never tried again, however it ended.
#
# missed: prints missed=true when this run's mac-first never got a runner, else missed=false. An answer
# that cannot be read is false: then there is no second try and the gate is red, as without one. A run
# cancelled by hand while the job waited looks the same here, so ci.yml asks only when the run was not cancelled.
# gate: passes when the macOS test did, from DRAFT, FIRST, MISSED and SECOND.
set -eu

# A job that got no runner has no runner's name and no steps. One with either ran. Anything but one
# finished job is asked for again: GitHub's list can lag behind the job that has just ended. GitHub adds the matrix's
# value to a job's name, and leaves it out of one that was skipped, or cancelled before it was asked for.
never='[.jobs[] | select(.name | IN("mac-first (macos-15)", "mac-first"))]
  | if length != 1 or .[0].status != "completed" then "unsure"
    else .[0] | (.conclusion == "cancelled" or .conclusion == "failure")
      and (.runner_name // "") == "" and (.steps // []) == [] end'

missed() {
  for try in 1 2 3 4 5 6; do
    [ "$try" = 1 ] || sleep 10
    # The list holds each job's latest attempt.
    said=$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/jobs?per_page=100" -q "$never") || continue
    case $said in true | false) echo "missed=$said"; return ;; esac
  done
  echo "mac-first could not be read: no second try" >&2
  echo missed=false
}

gate() {
  # A draft asks for no Mac. The gate has another name there, so the required check stays missing.
  [ "$DRAFT" != true ] || { echo "a draft runs no macOS test"; return; }
  [ "$FIRST" != success ] || { echo "the first macOS test passed"; return; }
  case "$FIRST $MISSED $SECOND" in
    "abandoned true success" | "cancelled true success" | "failure true success")
      echo "the first macOS test never got a runner, and the second passed"
      return ;;
  esac
  echo "the macOS test did not pass: first '$FIRST', never got a runner '$MISSED', second '$SECOND'" >&2
  return 1
}

case ${1-} in
  missed) missed ;;
  gate) gate ;;
  *) echo "usage: mac-second-try.sh missed|gate" >&2; exit 2 ;;
esac
