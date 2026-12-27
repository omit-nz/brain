#!/bin/sh
# requeue-unacquired.sh <pr>...: puts a pull request back in the merge queue when a runner that
# never came is all that threw it out, then cancels the runs of groups the queue has replaced. Run by
# hand, under the login that queued it: the queue starts no checks for what a workflow's token queues.
# It needs jq.
#
# Back only if every job of the dropped group that did not pass never got a runner, the head is the one
# that was queued, the same login queued it, and this is the head's first or second drop for failed checks in
# 24 hours. The maintainer's ruling of 24 December 2026 allows it: "a pull request the maintainer queued,
# same head, dropped for no fault of its own, is put back; three drops in a day: wait an hour and tell".
# At the third it is left alone and that is said: whoever runs this waits the hour and tells.
#
# Safe to run twice for one drop, at once too: a pull request in the queue is left alone, and it is looked
# at again just before it is put back.
set -eu

[ $# -gt 0 ] || { echo "usage: requeue-unacquired.sh <pr>..." >&2; exit 2; }
repo=${GITHUB_REPOSITORY:-omit-nz/brain}
me=$(gh api user -q .login)

# shellcheck disable=SC2016  # GraphQL's variables, not the shell's
history='query=query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){
  id state isInMergeQueue headRefOid timelineItems(last:50,itemTypes:[ADDED_TO_MERGE_QUEUE_EVENT,REMOVED_FROM_MERGE_QUEUE_EVENT]){nodes{__typename
  ... on AddedToMergeQueueEvent{enqueuer{login}}
  ... on RemovedFromMergeQueueEvent{createdAt reason beforeCommit{oid parents(first:3){nodes{oid}}}}}}}}}'
# The last queue event must be a drop of the head as it is now. Its drops of the last 24 hours are counted, and
# the count comes first: it can change with the clock alone.
# shellcheck disable=SC2016
dropped='.data.repository.pullRequest | .headRefOid as $head | .timelineItems.nodes as $events
  | def of_head: .reason == "failed_checks" and any(.beforeCommit.parents.nodes[]?; .oid == $head);
  if .state == "OPEN" and (.isInMergeQueue | not) and ($events | length > 0) and ($events | last | of_head) then
    "\([$events[] | select(of_head and (.createdAt | fromdate) > now - 86400)] | length) \(.id) \($head) \($events | last | .beforeCommit.oid) \([$events[] | select(.__typename == "AddedToMergeQueueEvent")] | last | .enqueuer.login // "nobody GitHub names")"
  else empty end'
# The two macOS tests by the names GitHub gives them: it adds the matrix's value once a job starts, and leaves it
# out of one that was skipped, or cancelled before it was asked for.
names='def mac_first: .name | IN("mac-first (macos-15)", "mac-first");
  def mac_second: .name | IN("mac-second (macos-15)", "mac-second");'
# One line for each job that did not pass. A pkg that ran on Linux only reports how the test jobs ended.
# So do the checks that wait for the Linux shards and for the macOS test, known by their names and their
# steps: on a branch from before them those names are the tests. None is left out without a runner: then it is a
# job that was lost itself. A mac-first that got no runner is left out when mac-second passed in the same attempt.
# A job still waiting for a runner has not failed.
# shellcheck disable=SC2016  # the filter's own name, not the shell's
unpassed="$names"'[.jobs[] | select(mac_second and .conclusion == "success") | .run_attempt] as $made_good
  | .jobs[] | select(.conclusion != "success" and .conclusion != "skipped")
  | select((.name == "pkg" and (.runner_name // "") != "" and any(.labels[]; startswith("ubuntu"))) | not)
  | select((.name == "test (ubuntu-24.04)" and (.runner_name // "") != "" and ([.steps[]?.name] | index("Every Linux shard passed"))) | not)
  | select((.name == "test (macos-15)" and (.runner_name // "") != "" and ([.steps[]?.name] | index("The macOS test passed"))) | not)
  | select((mac_first and (.runner_name // "") == "" and (.run_attempt | IN($made_good[]))) | not)
  | if .status == "completed" then (if (.runner_name // "") != "" then "ran" else .id end)
    elif .status == "in_progress" or (.runner_name // "") != "" then "running" else empty end'

failed=0

# look <pr> [filter]: its drops in a day, id, head, dropped group and who queued it, or nothing if it is not to
# go back. With a filter, what that says of it.
look() {
  gh api graphql -f "$history" -f owner="${repo%/*}" -f name="${repo#*/}" -F number="$1" -q "${2:-$dropped}"
}

judge() {
  pr=$1
  found=$(look "$pr")
  [ -n "$found" ] || { echo "#$pr: in the queue, or not dropped for failed checks at its present head: left alone"; return; }
  read -r drops id head group by <<FOUND
$found
FOUND
  [ "$by" = "$me" ] || { echo "#$pr: queued by $by, not $me: left alone"; return; }
  [ "$drops" -lt 3 ] || { echo "#$pr: dropped $drops times in a day at $head: left alone; wait an hour, and tell a person"; return; }

  runs=$(gh api "repos/$repo/actions/runs?head_sha=$group&event=merge_group&per_page=100" -q '.workflow_runs[].id')
  lost=''
  for run in $runs; do
    # A -q asks each page alone, and an attempt's two macOS tests can be on two. gh takes no --slurp beside it.
    # Not one pipe: sh would lose a gh that failed.
    pages=$(gh api --paginate --slurp "repos/$repo/actions/runs/$run/jobs?filter=all&per_page=100")
    jobs=$(printf '%s\n' "$pages" | jq -r "{jobs: [.[].jobs[]]} | $unpassed")
    lost="$lost $jobs"
  done
  # shellcheck disable=SC2086,SC2116  # one line, one space between words
  lost=$(echo $lost)
  case " $lost " in
    *" ran "*) echo "#$pr: a job ran and did not pass: left alone"; return ;;
    *" running "*) echo "#$pr: a job is still running: run this again when it ends"; return ;;
  esac
  [ -n "$lost" ] || { echo "#$pr: no job lost a runner: left alone"; return; }
  for job in $lost; do
    said=$(gh api "repos/$repo/check-runs/$job/annotations" -q '.[].message')
    case $said in
      *"was not acquired by Runner"*) ;;
      *) echo "#$pr: job $job did not merely miss a runner: left alone"; return ;;
    esac
  done

  # Another call may have put it back, and the queue dropped it again, while this one read the jobs. The count
  # is not compared: a drop that turned a day old in between changes nothing, and a new drop has a new group.
  now=$(look "$pr")
  [ "${now#* }" = "${found#* }" ] || { echo "#$pr: changed while it was judged: left alone"; return; }
  # shellcheck disable=SC2016
  if ! gh api graphql -f 'query=mutation($id:ID!,$oid:GitObjectID!){enqueuePullRequest(input:{pullRequestId:$id,expectedHeadOid:$oid}){mergeQueueEntry{position}}}' \
    -f id="$id" -f oid="$head" >/dev/null; then
    queued=$(look "$pr" .data.repository.pullRequest.isInMergeQueue)
    [ "$queued" != true ] || { echo "#$pr: another call put it back first"; return; }
    echo "#$pr: the queue refused it"
    return 1
  fi
  echo "#$pr: put back at $head; every unpassed job of group $group never got a runner"
}

# A subshell of its own, so that a failed call stops that pull request alone: set -e is off inside
# anything that tests a status.
for pr in "$@"; do
  set +e
  (set -e; judge "$pr")
  status=$?
  set -e
  [ "$status" = 0 ] || { echo "#$pr: could not be judged, or put back"; failed=1; }
done

# A group is replaced when the queue still holds its pull request under another commit. A dropped or
# merged pull request's run is left to finish: cancelling it would hide how its jobs ended.
# Runs first, then the queue: a group made between the two has no run in the first list.
running=$(gh api "repos/$repo/actions/runs?event=merge_group&per_page=100" \
  -q '.workflow_runs[] | select(.status != "completed") | "\(.id) \(.head_sha) \(.head_branch // "" | capture("/pr-(?<n>[0-9]+)-").n)"')
# shellcheck disable=SC2016
entries=$(gh api graphql -f 'query=query($owner:String!,$name:String!){repository(owner:$owner,name:$name){mergeQueue(branch:"main"){entries(first:100){nodes{headCommit{oid} pullRequest{number}}}}}}' \
  -f owner="${repo%/*}" -f name="${repo#*/}" -q '.data.repository.mergeQueue.entries.nodes[] | "\(.pullRequest.number) \(.headCommit.oid // "")"')
# shellcheck disable=SC2086,SC2116  # one line, one space between words
entries=" $(echo $entries) "
while read -r run sha pr; do
  [ -n "$run" ] || continue
  case $entries in
    *" $sha "*) ;;
    *" $pr "*)
      if gh run cancel "$run" -R "$repo" >/dev/null </dev/null; then
        echo "cancelled run $run: the queue replaced group $sha of #$pr"
      else
        echo "run $run of replaced group $sha of #$pr could not be cancelled"
        failed=1
      fi ;;
  esac
done <<RUNNING
$running
RUNNING
exit "$failed"
