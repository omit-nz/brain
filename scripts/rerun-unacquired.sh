#!/bin/sh
# rerun-unacquired.sh <run-id> <attempt>: reruns a finished run's failed jobs when GitHub never gave any
# of them a runner. One job that says anything else, or nothing, leaves the run alone, so a real
# failure is never rerun. Two reruns at most, and only of its branch's newest run.
set -eu

run=$1 attempt=$2
[ "$attempt" -lt 3 ] || { echo "attempt $attempt: no more reruns"; exit 0; }

repo=repos/$GITHUB_REPOSITORY

# A job that had a runner ran its steps, whatever it says.
jobs=$(gh api "$repo/actions/runs/$run/jobs?per_page=100" \
  -q '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | if .runner_name == "" then .id else "ran" end')
[ -n "$jobs" ] || exit 0

for job in $jobs; do
  [ "$job" != ran ] || { echo "a job ran and did not pass: no rerun"; exit 0; }
  said=$(gh api "$repo/check-runs/$job/annotations" -q '.[].message')
  case $said in
    *"was not acquired by Runner"*) ;;
    *) echo "job $job did not merely miss a runner: no rerun"; exit 0 ;;
  esac
done

# A rerun joins its branch's concurrency group and would cancel a newer run there.
of=$(gh api "$repo/actions/runs/$run" -q '"\(.event) \(.head_branch) \(.head_repository.full_name)"')
read -r event branch from <<OF
$of
OF
# The queue drops an entry within a minute of losing a required job, before a rerun could land.
[ "$event" != merge_group ] || { echo "a merge queue run: no rerun"; exit 0; }
newest=$(gh api -X GET "$repo/actions/workflows/ci.yml/runs" -f event="$event" -f branch="$branch" -f per_page=100 \
  -q "[.workflow_runs[] | select(.head_repository.full_name == \"$from\")][0].id")
[ "$newest" = "$run" ] || { echo "run $newest is newer on $branch: no rerun"; exit 0; }

gh run rerun "$run" --failed -R "$GITHUB_REPOSITORY"
