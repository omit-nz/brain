#!/bin/sh
# keep-macs.sh: GitHub hands out few macOS runners, and the merge queue drops an entry that waits too
# long for one. While the queue has an entry, a pull request's ci run that is waiting for a Mac and
# holds none is cancelled; once the queue is empty, what was cancelled is rerun. Only pull_request runs
# are ever looked at, so main's push run, the queue's own and a release are out of reach. Each call
# compares the queue with the runs as they are, so it does not matter which event asked. A Mac handed
# to a run between the look and the cancel is lost: GitHub has no cancel that checks.
#
# What is cancelled is noted in the name of an artifact, keep-macs-<run>-<run>, which the workflow
# uploads from the "name" output. A note is written before its cancel so that none is lost; the price
# is that a run whose cancel failed, and that a person later cancels, is rerun once.
set -eu

repo=${GITHUB_REPOSITORY:-omit-nz/brain}
ci=repos/$repo/actions/workflows/ci.yml/runs
failed=0

# Whether the run waits for a Mac and holds none.
waits='[.jobs[] | select(any(.labels[]; startswith("macos")))]
  | any(.status == "queued") and all(.status != "in_progress")'

keep() {
  runs=''
  for status in queued in_progress; do
    some=$(gh api -X GET "$ci" -f event=pull_request -f status="$status" -f per_page=100 -q '.workflow_runs[].id')
    runs="$runs $some"
  done
  note='' noted=0
  for run in $runs; do
    if ! waiting=$(gh api "repos/$repo/actions/runs/$run/jobs?per_page=100" -q "$waits"); then
      failed=1
      continue
    fi
    [ "$waiting" = true ] || continue
    # An artifact's name has a limit. The next event takes the rest.
    [ "$noted" -lt 15 ] || break
    note="$note-$run" noted=$((noted + 1))
    echo "name=keep-macs$note" >>"$GITHUB_OUTPUT"
    if gh run cancel "$run" -R "$repo"; then
      echo "cancelled run $run: it was waiting for a Mac"
    else
      failed=1
    fi
  done
}

# again <run> <when its note was written>: non-zero while the note is still needed. A real failure in a
# noted run is rerun with the rest; the first attempt keeps its record.
again() {
  of=$(gh api "repos/$repo/actions/runs/$1" \
    -q 'select(.event == "pull_request" and .path == ".github/workflows/ci.yml")
      | "\(if .status != "completed" and .run_started_at > "'"$2"'" then "again" else .status end) \(.head_sha) \(.head_repository.full_name) \(.head_branch) \(.conclusion)"') || { failed=1; return 1; }
  [ -n "$of" ] || return 0
  read -r status sha from branch conclusion <<OF
$of
OF
  # Started since the note and still going: nothing to wait for. Once it ends, it is judged like any
  # other, since the rerun may have been of one job only.
  [ "$status" != again ] || return 1
  [ "$status" = completed ] || { echo "run $1 has not ended"; unended=1; return 1; }
  [ "$conclusion" = cancelled ] || return 0
  # A newer run of the commit, or a pull request that has moved on or closed, leaves nothing to redo.
  newest=$(gh api -X GET "$ci" -f event=pull_request -f head_sha="$sha" -f per_page=1 -q '.workflow_runs[0].id') ||
    { failed=1; return 1; }
  [ "$newest" = "$1" ] || return 0
  # Asked by owner and branch: a commit's own list of pull requests leaves out a fork's.
  open=$(gh api -X GET "repos/$repo/pulls" -f state=open -f head="${from%/*}:$branch" \
    -q "[.[] | select(.head.sha == \"$sha\")] | length") || { failed=1; return 1; }
  [ "$open" != 0 ] || return 0
  gh run rerun "$1" --failed -R "$repo" || { failed=1; return 1; }
  echo "rerun run $1: the queue is empty"
}

give_back() {
  unended=0
  notes=$(gh api --paginate "repos/$repo/actions/artifacts?per_page=100" \
    -q '.artifacts[] | select((.expired | not) and (.name | test("^keep-macs(-[0-9]+)+$"))) | "\(.id) \(.name) \(.workflow_run.id) \(.created_at)"')
  while read -r id name maker written; do
    [ -n "$id" ] || continue
    # Anyone's pull request can upload an artifact of any name from its own ci run. Only main's copy of
    # this workflow is believed, and a maker that is not is asked about once.
    case $forgers in *" $maker "*) continue ;; esac
    ours=$(gh api "repos/$repo/actions/runs/$maker" \
      -q 'select(.path == ".github/workflows/keep-macs.yml" and (.event == "workflow_run" or .event == "pull_request_target")) | .id' \
      </dev/null) || { failed=1; continue; }
    [ -n "$ours" ] || { forgers="$forgers$maker "; continue; }
    done=1
    for run in $(echo "${name#keep-macs-}" | tr - ' '); do
      again "$run" "$written" </dev/null || done=0
    done
    [ "$done" = 0 ] || gh api -X DELETE "repos/$repo/actions/artifacts/$id" </dev/null || failed=1
  done <<NOTES
$notes
NOTES
}

forgers=' ' naps=10
while :; do
  # shellcheck disable=SC2016  # GraphQL's variables, not the shell's
  queued=$(gh api graphql -f 'query=query($owner:String!,$name:String!){repository(owner:$owner,name:$name){mergeQueue(branch:"main"){entries{totalCount}}}}' \
    -f owner="${repo%/*}" -f name="${repo#*/}" -q '.data.repository.mergeQueue.entries.totalCount')
  case $queued in
    '' | *[!0-9]*) echo "the merge queue could not be read"; exit 1 ;;
  esac
  if [ "$queued" -gt 0 ]; then
    keep
    break
  fi
  give_back
  # A cancel takes a while to land, and no later event is sure to come: one bounded wait a call, with
  # the queue read again after each nap.
  { [ "$unended" = 1 ] && [ "$naps" -gt 0 ]; } || break
  naps=$((naps - 1))
  sleep 30
done
exit "$failed"
