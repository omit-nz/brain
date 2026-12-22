#!/bin/sh
# rerun-unacquired.sh: reruns the failed jobs of one finished ci run that GitHub never gave a runner,
# once no other ci run holds or waits for a Mac: a Mac job is dropped after 15 minutes and a run keeps
# one for longer, so a rerun beside another run is dropped again. One job that says anything else, or
# nothing, leaves its run alone, so a real failure is never rerun. Two reruns at most, only of its
# branch's newest run, and only for a day. Every finished ci run asks again.
set -eu

repo=repos/$GITHUB_REPOSITORY
runs=$repo/actions/workflows/ci.yml/runs

# A job that had a runner ran its steps, whatever it says.
unacquired() {
  jobs=$(gh api "$repo/actions/runs/$1/jobs?per_page=100" \
    -q '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | if .runner_name == "" then .id else "ran" end') || return 1
  [ -n "$jobs" ] || return 1
  for job in $jobs; do
    [ "$job" != ran ] || return 1
    said=$(gh api "$repo/check-runs/$job/annotations" -q '.[].message') || return 1
    case $said in
      *"was not acquired by Runner"*) ;;
      *) return 1 ;;
    esac
  done
}

# Prints a run that has a Mac job still to go, if there is one.
holder() {
  for status in queued in_progress; do
    live=$(gh api -X GET "$runs" -f status="$status" -f per_page=100 -q '.workflow_runs[].id') || return 1
    for other in $live; do
      macs=$(gh api "$repo/actions/runs/$other/jobs?per_page=100" \
        -q '[.jobs[] | select(.status != "completed" and any(.labels[]; startswith("macos")))] | length') || return 1
      [ "$macs" = 0 ] || { echo "$other"; return 0; }
    done
  done
}

# Oldest first. The queue drops an entry within a minute of losing a required job, before a rerun
# could land, so its runs are left to it.
finished=$(gh api -X GET "$runs" -f status=completed -f per_page=100 -q '
  [.workflow_runs[] | select(.conclusion != "success" and .conclusion != "skipped" and .run_attempt < 3
    and .event != "merge_group" and now - (.updated_at | fromdate) < 86400)]
  | reverse[] | "\(.id) \(.run_attempt) \(.event) \(.head_branch) \(.head_repository.full_name)"')

while read -r run attempt event branch from; do
  [ -n "$run" ] || continue
  unacquired "$run" || continue
  # GitHub can answer a rerun with a 500 for minutes, even one it then applies.
  for try in 1 2 3 4 5; do
    [ "$try" = 1 ] || sleep 60
    held=$(holder) || continue
    [ -z "$held" ] || { echo "run $held has a Mac job to go: no rerun yet"; exit 0; }
    # A rerun joins its branch's concurrency group and would cancel a newer run there.
    newest=$(gh api -X GET "$runs" -f event="$event" -f branch="$branch" -f per_page=100 \
      -q "[.workflow_runs[] | select(.head_repository.full_name == \"$from\")][0] | \"\(.id) \(.run_attempt)\"") || continue
    [ "$newest" = "$run $attempt" ] || { echo "the newest run and attempt on $branch is $newest: no rerun"; continue 2; }
    ! gh run rerun "$run" --failed -R "$GITHUB_REPOSITORY" || exit 0
  done
  exit 1
done <<OF
$finished
OF
