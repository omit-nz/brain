#!/bin/sh
# keep-macs.sh: GitHub hands out few macOS runners, and the merge queue drops an entry that waits too
# long for one. While the queue has an entry, a pull request's ci run that is waiting for a Mac and
# holds none is cancelled; once the queue is empty, what was cancelled is rerun. Only pull_request runs
# are ever looked at, so main's push run, the queue's own and a release are out of reach. Each call
# compares the queue with the runs as they are, so it does not matter which event asked. A Mac handed
# to a run between the look and the cancel is lost: GitHub has no cancel that checks.
#
# What is cancelled is noted in the name of an artifact, keep-macs-<run>-<run>, which the workflow
# uploads from the "name" output. A note is written before its cancel: noting too much is harmless.
set -eu

repo=${GITHUB_REPOSITORY:-omit-nz/brain}
ci=repos/$repo/actions/workflows/ci.yml/runs
failed=0

# shellcheck disable=SC2016  # GraphQL's variables, not the shell's
queued=$(gh api graphql -f 'query=query($owner:String!,$name:String!){repository(owner:$owner,name:$name){mergeQueue(branch:"main"){entries{totalCount}}}}' \
  -f owner="${repo%/*}" -f name="${repo#*/}" -q '.data.repository.mergeQueue.entries.totalCount')
case $queued in
  '' | *[!0-9]*) echo "the merge queue could not be read"; exit 1 ;;
esac

# Whether the run waits for a Mac and holds none, and whether a job of it has already failed.
# shellcheck disable=SC2016  # jq's variable, not the shell's
look='.jobs | [.[] | select(any(.labels[]; startswith("macos")))] as $macs
  | "\($macs | any(.status == "queued") and all(.status != "in_progress")) \(any(.conclusion == "failure"))"'

keep() {
  runs=''
  for status in queued in_progress; do
    some=$(gh api -X GET "$ci" -f event=pull_request -f status="$status" -f per_page=100 -q '.workflow_runs[].id')
    runs="$runs $some"
  done
  note='' noted=0
  for run in $runs; do
    if ! seen=$(gh api "repos/$repo/actions/runs/$run/jobs?per_page=100" -q "$look"); then
      failed=1
      continue
    fi
    case $seen in
      # Already red: its Mac can go, and a rerun would hide the failure.
      'true true') ;;
      'true false')
        # An artifact's name has a limit. The next event takes the rest.
        [ "$noted" -lt 15 ] || break
        note="$note-$run" noted=$((noted + 1))
        echo "name=keep-macs$note" >>"$GITHUB_OUTPUT" ;;
      *) continue ;;
    esac
    if gh run cancel "$run" -R "$repo"; then
      echo "cancelled run $run: it was waiting for a Mac"
    else
      failed=1
    fi
  done
}

naps=10

# Returns non-zero while the run's note is still needed.
again() {
  while :; do
    of=$(gh api "repos/$repo/actions/runs/$1" \
      -q 'select(.event == "pull_request" and .path == ".github/workflows/ci.yml")
        | "\(.status) \(.head_sha) \(.conclusion)"') || { failed=1; return 1; }
    [ -n "$of" ] || return 0
    read -r status sha conclusion <<OF
$of
OF
    [ "$status" != completed ] || break
    # A cancel takes a while to land, and no later event is sure to come.
    [ "$naps" -gt 0 ] || { echo "run $1 has not ended"; return 1; }
    naps=$((naps - 1))
    sleep 30
  done
  [ "$conclusion" = cancelled ] || return 0
  # A newer run of the commit, or a pull request that has moved on or closed, leaves nothing to redo.
  newest=$(gh api -X GET "$ci" -f event=pull_request -f head_sha="$sha" -f per_page=1 -q '.workflow_runs[0].id') ||
    { failed=1; return 1; }
  [ "$newest" = "$1" ] || return 0
  open=$(gh api "repos/$repo/commits/$sha/pulls" \
    -q "[.[] | select(.state == \"open\" and .head.sha == \"$sha\")] | length") || { failed=1; return 1; }
  [ "$open" != 0 ] || return 0
  gh run rerun "$1" --failed -R "$repo" || { failed=1; return 1; }
  echo "rerun run $1: the queue is empty"
}

give_back() {
  notes=$(gh api --paginate "repos/$repo/actions/artifacts?per_page=100" \
    -q '.artifacts[] | select((.expired | not) and (.name | test("^keep-macs(-[0-9]+)+$"))) | "\(.id) \(.name) \(.workflow_run.id)"')
  while read -r id name maker; do
    [ -n "$id" ] || continue
    # Anyone's pull request can upload an artifact of any name from its own ci run. Only main's copy of
    # this workflow is believed.
    ours=$(gh api "repos/$repo/actions/runs/$maker" \
      -q 'select(.path == ".github/workflows/keep-macs.yml" and (.event == "workflow_run" or .event == "pull_request_target")) | .id' \
      </dev/null) || { failed=1; continue; }
    [ -n "$ours" ] || continue
    done=1
    for run in $(echo "${name#keep-macs-}" | tr - ' '); do
      again "$run" </dev/null || done=0
    done
    [ "$done" = 0 ] || gh api -X DELETE "repos/$repo/actions/artifacts/$id" </dev/null || failed=1
  done <<NOTES
$notes
NOTES
}

if [ "$queued" -gt 0 ]; then keep; else give_back; fi
exit "$failed"
