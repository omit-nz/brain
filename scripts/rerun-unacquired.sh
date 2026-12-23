#!/bin/sh
# rerun-unacquired.sh: reruns the failed jobs of one finished ci run that GitHub never gave a runner,
# once no other run holds or waits for a Mac: a Mac job is dropped after 15 minutes and a run keeps
# one for longer, so a rerun beside another run is dropped again. One job that says anything else, or
# nothing, leaves its run alone, so a real failure is never rerun. Two reruns of a lost runner at most, only of its
# branch's newest run, only while its pull request is open, and only of a run made in the last day.
# Every finished ci or release run asks again. The token has 1,000 calls an hour, shared with
# release.yml, so a held Mac ends the ask before anything else is read.
set -eu

repo=repos/$GITHUB_REPOSITORY
ci=$repo/actions/workflows/ci.yml/runs

# Prints a run that has a Mac job still to go, if there is one. A pending ci run has listed no job yet.
holder() {
  pending=$(gh api -X GET "$ci" -f status=pending -f per_page=100 -q '.workflow_runs[].id') || return 1
  for other in $pending; do
    echo "$other"
    return 0
  done
  for status in queued in_progress; do
    live=$(gh api -X GET "$repo/actions/runs" -f status="$status" -f per_page=100 -q '.workflow_runs[].id') || return 1
    for other in $live; do
      macs=$(gh api "$repo/actions/runs/$other/jobs?per_page=100" \
        -q '[.jobs[] | select(.status != "completed" and any(.labels[]; startswith("macos")))] | length') || return 1
      [ "$macs" = 0 ] || { echo "$other"; return 0; }
    done
  done
}

# 0: no unsuccessful job had a runner and each says it got none. 1: not so. 2: could not be read.
# A job that had a runner ran its steps, whatever it says.
lost_job() {
  said=$(gh api "$repo/check-runs/$1/annotations" -q '.[].message') || return 2
  case $said in
    *"was not acquired by Runner"*) ;;
    *) return 1 ;;
  esac
}

unacquired() {
  jobs=$(gh api "$repo/actions/runs/$1/jobs?per_page=100" \
    -q '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | if .runner_name == "" then .id else "ran" end') || return 2
  [ -n "$jobs" ] || return 1
  for job in $jobs; do
    [ "$job" != ran ] || return 1
    lost_job "$job" || return
  done
}

# 0: fewer than three attempts of the run lost a runner. An attempt a person or keep-macs cancelled is
# not one of them, so the attempt number alone does not say. 1: three or more. 2: could not be read.
may_rerun() {
  gone=$(gh api --paginate "$repo/actions/runs/$1/jobs?filter=all&per_page=100" \
    -q '.jobs[] | select(.conclusion == "cancelled" and .runner_name == "") | "\(.run_attempt) \(.id)"') || return 2
  losses=0 last=''
  while read -r of job; do
    [ -n "$of" ] && [ "$of" != "$last" ] || continue
    status=0
    lost_job "$job" </dev/null || status=$?
    [ "$status" != 2 ] || return 2
    [ "$status" = 0 ] || continue
    losses=$((losses + 1)) last=$of
  done <<GONE
$(printf '%s\n' "$gone" | sort -n)
GONE
  [ "$losses" -lt 3 ]
}

held=$(holder)
[ -z "$held" ] || { echo "run $held has a Mac job to go: no rerun yet"; exit 0; }

since=$(jq -nr 'now - 86400 | todate')
listed=$(gh api --paginate -X GET "$ci" -f created=">=$since" -f per_page=100 \
  -q '.workflow_runs[] | "\(.id) \(.run_attempt) \(.event) \(.head_branch) \(.head_repository.full_name) \(.conclusion)"')
# The list is newest first, so the first line of a branch is its newest run. Then oldest first. The queue
# drops an entry within a minute of losing a required job, before a rerun could land.
dropped=$(printf '%s\n' "$listed" |
  awk '!seen[$3, $4, $5]++ && $3 != "merge_group" && ($6 == "cancelled" || $6 == "failure")' |
  sort -n)

failed=0
while read -r run attempt event branch from _; do
  [ -n "$run" ] || continue
  lost=0
  unacquired "$run" || lost=$?
  [ "$lost" != 2 ] || { echo "run $run cannot be read"; failed=1; }
  [ "$lost" = 0 ] || continue
  if [ "$attempt" -ge 3 ]; then
    may=0
    may_rerun "$run" || may=$?
    [ "$may" != 2 ] || { echo "run $run's earlier attempts cannot be read"; failed=1; }
    [ "$may" = 0 ] || continue
  fi
  if [ "$event" = pull_request ]; then
    open=$(gh api -X GET "$repo/pulls" -f state=open -f head="${from%/*}:$branch" -q length) || { failed=1; continue; }
    [ "$open" != 0 ] || continue
  fi
  # GitHub can answer a rerun with a 500 for minutes, even one it then applies.
  for try in 1 2 3 4 5; do
    [ "$try" = 1 ] || sleep 60
    held=$(holder) || continue
    [ -z "$held" ] || { echo "run $held has a Mac job to go: no rerun yet"; exit "$failed"; }
    # A rerun joins its branch's concurrency group and would cancel a newer run there.
    newest=$(gh api -X GET "$ci" -f event="$event" -f branch="$branch" -f per_page=100 \
      -q "[.workflow_runs[] | select(.head_repository.full_name == \"$from\")][0] | \"\(.id) \(.run_attempt)\"") || continue
    if [ "$newest" != "$run $attempt" ]; then
      echo "the newest run and attempt on $branch is $newest: no rerun"
      # This run at a later attempt is the rerun that reported failure and landed.
      [ "${newest% *}" != "$run" ] || exit "$failed"
      continue 2
    fi
    ! gh run rerun "$run" --failed -R "$GITHUB_REPOSITORY" || exit "$failed"
  done
  failed=1
done <<OF
$dropped
OF
exit "$failed"
