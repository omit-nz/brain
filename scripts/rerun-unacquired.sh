#!/bin/sh
# rerun-unacquired.sh <run-id> <attempt>: reruns a finished run's failed jobs when GitHub never gave any
# of them a runner. One job that says anything else, or nothing, leaves the run alone, so a real
# failure is never rerun. Two reruns at most.
set -eu

run=$1 attempt=$2
[ "$attempt" -lt 3 ] || { echo "attempt $attempt: no more reruns"; exit 0; }

jobs=$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$run/jobs?per_page=100" \
  -q '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | .id')
[ -n "$jobs" ] || exit 0

for job in $jobs; do
  said=$(gh api "repos/$GITHUB_REPOSITORY/check-runs/$job/annotations" -q '.[].message')
  case $said in
    *"was not acquired by Runner"*) ;;
    *) echo "job $job did not merely miss a runner: no rerun"; exit 0 ;;
  esac
done

gh run rerun "$run" --failed -R "$GITHUB_REPOSITORY"
