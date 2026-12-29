#!/bin/sh
# rerun-unacquired.sh: reruns the failed jobs of one finished ci run that GitHub never gave a runner,
# once no other run holds or waits for a Mac: a Mac job is dropped after 15 minutes and a run keeps
# one for longer, so a rerun beside another run is dropped again. One job that says anything else, or
# nothing, leaves its run alone, so a real failure is never rerun. Two reruns of a lost runner at most
# (an attempt where any job ended another way is not counted), only of its branch's newest run, only
# while its pull request is open, and only of a run made in the last day.
# A run whose mac-second made a lost mac-first good is never rerun with --failed, which would take mac-first again
# and throw a green check away: one lost job that a required check needs is rerun by itself, the next in a later ask.
# Every finished ci or release run asks again. The token has 1,000 calls an hour, shared with
# release.yml, so a held Mac ends the ask before anything else is read.
set -eu

repo=repos/$GITHUB_REPOSITORY
ci=$repo/actions/workflows/ci.yml/runs

# The two macOS tests by the names GitHub gives them: it adds the matrix's value once a job starts, and leaves it
# out of one that was skipped, or cancelled before it was asked for.
names='def mac_first: .name | IN("mac-first (macos-15)", "mac-first");
  def mac_second: .name | IN("mac-second (macos-15)", "mac-second");'

# How many Mac jobs a run has still to go. A run whose mac-first never got a runner asks for a Mac again in
# mac-second, which is not listed until mac-missed has looked. That is asked as "never" in mac-second-try.sh asks
# it, since its answer starts mac-second.
# shellcheck disable=SC2016  # the filter's own name, not the shell's
to_go="$names"'([.jobs[] | select(mac_second)] == []) as $unasked
  | [.jobs[] | select((.status != "completed" and any(.labels[]; startswith("macos")))
      or ($unasked and mac_first and .status == "completed" and (.conclusion == "cancelled" or .conclusion == "failure")
        and (.runner_name // "") == "" and (.steps // []) == []))] | length'

# Prints a run that comes before any rerun, if there is one: a run with a Mac job still to go. A job is
# listed only once what it needs is done, and a run just asked for or just rerun lists none, or only its
# last attempt's. So a pending, requested or queued ci run and a live release count without their jobs,
# and so does a live merge queue run, whose entry the queue drops if it waits too long.
holder() {
  for status in pending requested queued; do
    waiting=$(gh api -X GET "$ci" -f status="$status" -f per_page=100 -q '.workflow_runs[].id') || return 1
    for other in $waiting; do
      echo "$other"
      return 0
    done
  done
  for status in queued in_progress; do
    live=$(gh api -X GET "$repo/actions/runs" -f status="$status" -f per_page=100 \
      -q '.workflow_runs[] | if .event == "merge_group" or .path == ".github/workflows/release.yml" then "first:\(.id)" else .id end') || return 1
    for other in $live; do
      case $other in first:*) echo "${other#first:}"; return 0 ;; esac
      macs=$(gh api "$repo/actions/runs/$other/jobs?per_page=100" -q "$to_go") || return 1
      [ "$macs" = 0 ] || { echo "$other"; return 0; }
    done
  done
}

# Prints the job that job $2 of run $1 is a copy of, if it is one. A rerun of one job lists every other job again
# under a new id, with the name and the end it had but without what it said.
copied_from() {
  copies=$(gh api --paginate "$repo/actions/runs/$1/jobs?filter=all&per_page=100" \
    -q '.jobs[] | {id, name, run_attempt, completed_at}') || return 2
  printf '%s\n' "$copies" | jq -rs --argjson id "$2" '(.[] | select(.id == $id)) as $copy
    | [.[] | select(.name == $copy.name and .completed_at != null and .completed_at == $copy.completed_at
      and .run_attempt < $copy.run_attempt)] | min_by(.run_attempt).id // empty'
}

# lost_job <run> <attempt> <job>. 0: no unsuccessful job had a runner and each says it got none. 1: not so.
# 2: could not be read. A job that had a runner ran its steps, whatever it says.
lost_job() {
  said=$(gh api "$repo/check-runs/$3/annotations" -q '.[].message') || return 2
  if [ -z "$said" ] && [ "$2" -gt 1 ]; then
    from_job=$(copied_from "$1" "$3") || return 2
    [ -n "$from_job" ] || return 1
    said=$(gh api "$repo/check-runs/$from_job/annotations" -q '.[].message') || return 2
  fi
  case $said in
    *"was not acquired by Runner"*) ;;
    *) return 1 ;;
  esac
}

# The jobs that did not end well, each as its attempt, its id, or "ran" if it had a runner, and how it may be
# rerun: "failed" with every other one, or, in an attempt whose mac-second passed, by itself: 1 before 2 before 3, as
# what waits for a job is rerun with it, and "never" for one that no required check needs. The Linux
# pkg is left out: it only reports how the test jobs ended, and is rerun with them. So are the checks that
# wait for the Linux shards and for the macOS test, known by their names and their steps: on a branch from
# before them those names are the tests. None is left out without a runner: then it is a job that was lost
# itself. A mac-first that got no runner is left out when mac-second passed in the same attempt: nothing is lost.
# shellcheck disable=SC2016  # the filter's own name, not the shell's
unwell="$names"'[.jobs[] | select(mac_second and .conclusion == "success") | .run_attempt] as $made_good
  | .jobs[] | select(.conclusion != "success" and .conclusion != "skipped" and (.name != "pkg" or (.runner_name // "") == "" or .labels != ["ubuntu-24.04"])
    and (.name != "test (ubuntu-24.04)" or (.runner_name // "") == "" or ([.steps[]?.name] | index("Every Linux shard passed") | not))
    and (.name != "test (macos-15)" or (.runner_name // "") == "" or ([.steps[]?.name] | index("The macOS test passed") | not))
    and ((mac_first | not) or (.runner_name // "") != "" or (.run_attempt | IN($made_good[]) | not)))
  | "\(.run_attempt) \(if (.runner_name // "") == "" then .id else "ran" end) \(
      if .run_attempt | IN($made_good[]) | not then "failed"
      elif .name | IN("changes", "meet", "install-windows") then "never"
      elif .name == "pkg" then 3
      elif .labels == ["ubuntu-24.04"] and ((.name // "") | startswith("test (")) then 2
      else 1 end)"'

# all_lost <run> <attempt> <job>...
# 0: there are such jobs, and every one lost its runner. 1: not so. 2: could not be read.
all_lost() {
  of_run=$1 of_attempt=$2
  shift 2
  [ $# -gt 0 ] || return 1
  for job in "$@"; do
    [ "$job" != ran ] || return 1
    lost_job "$of_run" "$of_attempt" "$job" || return
  done
}

# unacquired <run> <attempt>: leaves the jobs that did not end well in "jobs".
unacquired() {
  jobs=$(gh api "$repo/actions/runs/$1/jobs?per_page=100" -q "$unwell") || return 2
  # shellcheck disable=SC2046  # one word a job
  all_lost "$1" "$2" $(printf '%s\n' "$jobs" | awk '{ print $2 }')
}

# 0: fewer than three attempts of the run could have been rerun here. A cancelled attempt that lost no
# runner is not one of them, so the attempt number alone does not say. 1: three or more. 2: could not
# be read.
may_rerun() {
  every=$(gh api --paginate "$repo/actions/runs/$1/jobs?filter=all&per_page=100" -q "$unwell") || return 2
  losses=0
  for of in $(printf '%s\n' "$every" | awk '{ print $1 }' | sort -un); do
    status=0
    # shellcheck disable=SC2046
    all_lost "$1" "$of" $(printf '%s\n' "$every" | awk -v of="$of" '$1 == of { print $2 }') || status=$?
    [ "$status" != 2 ] || return 2
    [ "$status" != 0 ] || losses=$((losses + 1))
  done
  [ "$losses" -lt 3 ]
}

held=$(holder)
[ -z "$held" ] || { echo "run $held comes first: no rerun yet"; exit 0; }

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
  unacquired "$run" "$attempt" || lost=$?
  [ "$lost" != 2 ] || { echo "run $run cannot be read"; failed=1; }
  [ "$lost" = 0 ] || continue
  set -- "$run" --failed
  if [ -n "$(printf '%s\n' "$jobs" | awk '$3 != "failed"')" ]; then
    one=$(printf '%s\n' "$jobs" | awk '$3 != "never"' | sort -s -k3,3n | awk 'NR == 1 { print $2 }')
    [ -n "$one" ] || { echo "run $run lost no job that a required check needs: no rerun"; continue; }
    set -- --job "$one"
  fi
  if [ "$attempt" -ge 3 ]; then
    may=0
    may_rerun "$run" || may=$?
    [ "$may" != 2 ] || { echo "run $run's earlier attempts cannot be read"; failed=1; }
    [ "$may" = 0 ] || continue
  fi
  # GitHub can answer a rerun with a 500 for minutes, even one it then applies.
  for try in 1 2 3 4 5; do
    [ "$try" = 1 ] || sleep 60
    if [ "$event" = pull_request ]; then
      # A draft takes no Mac, but a rerun keeps what its run was asked with, from before it was a draft.
      open=$(gh api -X GET "$repo/pulls" -f state=open -f head="${from%/*}:$branch" \
        -q '[.[] | select(.draft | not)] | length') || continue
      [ "$open" != 0 ] || continue 2
    fi
    held=$(holder) || continue
    [ -z "$held" ] || { echo "run $held comes first: no rerun yet"; exit "$failed"; }
    # A rerun joins its branch's concurrency group and would cancel a newer run there.
    newest=$(gh api -X GET "$ci" -f event="$event" -f branch="$branch" -f per_page=100 \
      -q "[.workflow_runs[] | select(.head_repository.full_name == \"$from\")][0] | \"\(.id) \(.run_attempt)\"") || continue
    if [ "$newest" != "$run $attempt" ]; then
      echo "the newest run and attempt on $branch is $newest: no rerun"
      # This run at a later attempt is the rerun that reported failure and landed.
      [ "${newest% *}" != "$run" ] || exit "$failed"
      continue 2
    fi
    ! gh run rerun "$@" -R "$GITHUB_REPOSITORY" || exit "$failed"
  done
  failed=1
  # The last try may still land: the next run must see it before it takes the Mac.
  sleep 60
done <<OF
$dropped
OF
exit "$failed"
