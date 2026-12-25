#!/bin/sh
# rerun-unacquired.sh <run-id> <attempt>: reruns a finished run's failed jobs when GitHub never gave any
# of them a runner. One job that says anything else, or nothing, leaves the run alone, so a real
# failure is never rerun. Two reruns at most, and only of its branch's newest run.
set -eu

run=$1 attempt=$2
[ "$attempt" -lt 3 ] || { echo "attempt $attempt: no more reruns"; exit 0; }

repo=repos/$GITHUB_REPOSITORY

# A job that had a runner ran its steps, whatever it says. The Linux pkg is left out: it only reports how
# the test matrix ended, and is rerun with it. So is the check that waits for the Linux shards.
jobs=$(gh api "$repo/actions/runs/$run/jobs?per_page=100" \
  -q '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped" and (.name != "pkg" or .runner_name == "" or .labels != ["ubuntu-24.04"])
    and (.runner_name == "" or ([.steps[]?.name] | index("Every Linux shard passed") | not))) | if .runner_name == "" then .id else "ran" end')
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
# GitHub can answer a rerun with a 500 for minutes, even one it then applies. Each try asks whether this
# attempt is still the branch's newest.
for try in 1 2 3 4 5; do
  [ "$try" = 1 ] || sleep 60
  newest=$(gh api -X GET "$repo/actions/workflows/ci.yml/runs" -f event="$event" -f branch="$branch" -f per_page=100 \
    -q "[.workflow_runs[] | select(.head_repository.full_name == \"$from\")][0] | \"\(.id) \(.run_attempt)\"") || continue
  [ "$newest" = "$run $attempt" ] || { echo "the newest run and attempt on $branch is $newest: no rerun"; exit 0; }
  ! gh run rerun "$run" --failed -R "$GITHUB_REPOSITORY" || exit 0
done
exit 1
