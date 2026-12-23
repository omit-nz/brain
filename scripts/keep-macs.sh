#!/bin/sh
# keep-macs.sh: GitHub hands out few macOS runners, and the merge queue drops an entry that waits too
# long for one. While the queue has an entry, a pull request's ci run that is waiting for a Mac and
# holds none is cancelled; once the queue is empty, what was cancelled is rerun. Only pull_request runs
# are ever looked at, so main's push run, the queue's own and a release are out of reach. Each call
# compares the queue with the runs as they are, so a skipped or repeated event costs nothing.
#
# What was cancelled is noted in the name of an artifact, keep-macs-<run>-<run>, which the workflow
# uploads from the "name" output.
set -eu

repo=${GITHUB_REPOSITORY:-omit-nz/brain}
failed=0

# shellcheck disable=SC2016  # GraphQL's variables, not the shell's
queued=$(gh api graphql -f 'query=query($owner:String!,$name:String!){repository(owner:$owner,name:$name){mergeQueue(branch:"main"){entries{totalCount}}}}' \
  -f owner="${repo%/*}" -f name="${repo#*/}" -q '.data.repository.mergeQueue.entries.totalCount')

mac='[.jobs[] | select(any(.labels[]; startswith("macos")))]'
waits="$mac | any(.status == \"queued\") and all(.status != \"in_progress\")"

keep() {
  runs=$(gh api "repos/$repo/actions/workflows/ci.yml/runs?event=pull_request&per_page=100" \
    -q '.workflow_runs[] | select(.status != "completed") | .id')
  note=''
  for run in $runs; do
    if ! waiting=$(gh api "repos/$repo/actions/runs/$run/jobs?per_page=100" -q "$waits"); then
      failed=1
      continue
    fi
    [ "$waiting" = true ] || continue
    if gh run cancel "$run" -R "$repo"; then
      echo "cancelled run $run: it was waiting for a Mac"
      note="$note-$run"
    else
      failed=1
    fi
  done
  [ -z "$note" ] || echo "name=keep-macs$note" >>"$GITHUB_OUTPUT"
}

# Returns non-zero while the run's note is still needed.
again() {
  of=$(gh api "repos/$repo/actions/runs/$1" \
    -q 'select(.event == "pull_request" and .path == ".github/workflows/ci.yml")
      | "\(.status) \(.conclusion) \(.head_branch) \(.head_repository.full_name)"') || return 1
  [ -n "$of" ] || return 0
  read -r status conclusion branch from <<OF
$of
OF
  [ "$status" = completed ] || { echo "run $1 has not ended"; return 1; }
  [ "$conclusion" = cancelled ] || return 0
  # A rerun joins its branch's concurrency group and would cancel a newer run there.
  newest=$(gh api -X GET "repos/$repo/actions/workflows/ci.yml/runs" -f event=pull_request -f branch="$branch" \
    -f per_page=100 -q "[.workflow_runs[] | select(.head_repository.full_name == \"$from\")][0].id") || return 1
  [ "$newest" = "$1" ] || return 0
  gh run rerun "$1" --failed -R "$repo" || { failed=1; return 1; }
  echo "rerun run $1: the queue is empty"
}

give_back() {
  notes=$(gh api "repos/$repo/actions/artifacts?per_page=100" \
    -q '.artifacts[] | select((.expired | not) and (.name | test("^keep-macs(-[0-9]+)+"))) | "\(.id) \(.name)"')
  echo "$notes" | {
    while read -r id name; do
      [ -n "$id" ] || continue
      done=1
      for run in $(echo "${name#keep-macs-}" | tr -c '0-9\n' ' '); do
        again "$run" </dev/null || done=0
      done
      [ "$done" = 0 ] || gh api -X DELETE "repos/$repo/actions/artifacts/$id"
    done
    exit "$failed"
  } || failed=1
}

if [ "$queued" -gt 0 ]; then keep; else give_back; fi
exit "$failed"
