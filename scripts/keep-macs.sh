#!/bin/sh
# keep-macs.sh: GitHub hands out few macOS runners, and the merge queue drops an entry that waits too
# long for one. While the queue has an entry, a pull request's ci run that is waiting for a Mac and
# holds none is cancelled; once the queue is empty, what was cancelled is rerun. Only pull_request runs
# are ever looked at, so main's push run, the queue's own and a release are out of reach. Each call
# compares the queue with the runs as they are, so it does not matter which event asked. A Mac handed
# to a run between the look and the cancel is lost: GitHub has no cancel that checks.
#
# Each cancelled run is noted in the name of its own artifact, keep-macs-<run>-<attempt>, which the workflow
# uploads from the "runs" output. A note is written before its cancel so that none is lost; the price
# is that a run whose cancel failed, and that a person later cancels, is rerun once. A run with a job, on
# any system, that had already ended cancelled on its runner gets no new note: that is how a test that hung
# until GitHub stopped it ends. A note the run has from an earlier call stays, and can still get it rerun. A
# run with a red job, on any system, is not rerun, noted or not. A rerun here counts toward the three attempts
# rerun-unacquired.sh allows a run.
set -eu

repo=${GITHUB_REPOSITORY:-omit-nz/brain}
ci=repos/$repo/actions/workflows/ci.yml/runs
err=$(mktemp)
trap 'rm -f "$err"' EXIT

# The two macOS tests by the names GitHub gives them: it adds the matrix's value once a job starts, and leaves it
# out of one that was skipped, or cancelled before it was asked for.
names='def mac_first: .name | IN("mac-first (macos-15)", "mac-first");
  def mac_second: .name | IN("mac-second (macos-15)", "mac-second");'

# Whether the run waits for a Mac and holds none: "false", "true", or "stopped" when it does and one of its jobs,
# on any system, had a runner or ran a step and has already ended cancelled, before the cancel here. A run whose
# mac-first never got a runner asks for one again in mac-second, which is not listed until mac-missed has looked.
# That is asked as "never" in mac-second-try.sh asks it, since its answer starts mac-second.
# shellcheck disable=SC2016  # the filter's own name, not the shell's
waits="$names"'([.jobs[] | select(mac_second)] == []
    and any(.jobs[]; mac_first and .status == "completed" and (.conclusion == "cancelled" or .conclusion == "failure")
      and (.runner_name // "") == "" and (.steps // []) == [])) as $again
  | any(.jobs[]; .status == "completed" and .conclusion == "cancelled"
      and ((.runner_name // "") != "" or (.steps // []) != [])) as $stopped
  | [.jobs[] | select(any(.labels[]; ascii_downcase | startswith("macos")))]
  | (($again or any(.status == "queued"))
    and all(.status == "completed" or (.status != "in_progress" and (.runner_name // "") == ""))) as $waiting
  | if $waiting and $stopped then "stopped" else $waiting end'

# How many jobs went red: each that timed out, and each that failed and had a runner or ran a step. One that failed
# with neither lost its runner. The Linux pkg and the checks that wait for the Linux shards and for the macOS test
# are left out: they run in a cancelled run too, so the cancel here turns them red. On a branch from before them
# those names are the tests, which count. Unlike unwell in rerun-unacquired.sh, these lines do not ask for a
# runner's name: unwell looks for lost jobs, and a report with no runner is one, but here a report is no test
# whether its runner is named or not.
red='[.jobs[] | select((.name != "pkg" or .labels != ["ubuntu-24.04"])
    and (.name != "test (ubuntu-24.04)" or ([.steps[]?.name] | index("Every Linux shard passed") | not))
    and (.name != "test (macos-15)" or ([.steps[]?.name] | index("The macOS test passed") | not)))
  | select(.conclusion == "timed_out"
    or (.conclusion == "failure" and ((.runner_name // "") != "" or (.steps // []) != [])))] | length'

keep() {
  runs=''
  for status in queued in_progress; do
    some=$(gh api -X GET "$ci" -f event=pull_request -f status="$status" -f per_page=100 \
      -q '.workflow_runs[] | "\(.id)-\(.run_attempt)"') || { failed=1; continue; }
    runs="$runs $some"
  done
  # A run that starts between the two lists is in both, and one rerun between them at two attempts: the
  # later is the one there to cancel.
  # shellcheck disable=SC2086
  for one in $(printf '%s\n' $runs | sort -t- -k1,1n -k2,2nr | awk -F- '!seen[$1]++'); do
    run=${one%-*}
    case $cancelled in *" $one "*) continue ;; esac
    if ! waiting=$(gh api "repos/$repo/actions/runs/$run/attempts/${one#*-}/jobs?per_page=100" -q "$waits"); then
      failed=1
      continue
    fi
    case $waiting in
      true | stopped) ;;
      false) continue ;;
      *) echo "run $run: no telling whether it waits for a Mac"; failed=1; continue ;;
    esac
    # Once each: a cancel that was refused is asked for again.
    case $noted in
      *"\"$one\""*) ;;
      *)
        if [ "$waiting" = stopped ]; then
          echo "run $run had a job stopped on its runner: no new note"
        else
          noted="$noted${noted:+,}\"$one\""
          echo "runs=[$noted]" >>"$GITHUB_OUTPUT"
        fi ;;
    esac
    if gh run cancel "$run" -R "$repo"; then
      cancelled="$cancelled$one "
      echo "cancelled run $run: it was waiting for a Mac"
    else
      failed=1
    fi
  done
}

# look <run> <filter>: the run through the filter, or nothing once it is deleted.
look() {
  if seen=$(gh api "repos/$repo/actions/runs/$1" -q "$2" 2>"$err"); then
    printf '%s\n' "$seen"
  elif ! grep -qF '(HTTP 404)' "$err"; then
    cat "$err" >&2
    return 1
  fi
}

# again <run> <the attempt that was noted>: non-zero while the note is still needed. A red test is never tried
# again, on any system, and a rerun of the failed jobs would take it along, so its run is left as it is. A
# job cancelled on its runner is no red test: it may be what the cancel here cost, since a run where one had
# ended so before that cancel got no new note.
again() {
  of=$(look "$1" 'select(.event == "pull_request" and .path == ".github/workflows/ci.yml")
    | "\(if .status != "completed" and .run_attempt > '"$2"' then "again" else .status end) \(.head_sha) \(.head_repository.full_name) \(.head_branch) \(.conclusion)"') || { failed=1; return 1; }
  # A deleted run, like any other that is not ci's, has nothing to redo.
  [ -n "$of" ] || return 0
  read -r status sha from branch conclusion <<OF
$of
OF
  # A later attempt that is still going: nothing to wait for. Once it ends, it is judged like any
  # other, since the rerun may have been of one job only.
  [ "$status" != again ] || return 1
  [ "$status" = completed ] || { echo "run $1 has not ended"; unended=1; return 1; }
  [ "$conclusion" = cancelled ] || return 0
  # A newer run of the commit, or a pull request that has moved on or closed, leaves nothing to redo.
  # Another branch or fork at the same commit has runs of its own. No run at all is said in a word, and only
  # for an empty list: a listed run with no number for an id is no answer.
  newest=$(gh api -X GET "$ci" -f event=pull_request -f head_sha="$sha" -f branch="$branch" -f per_page=100 \
    -q "[.workflow_runs[] | select(.head_repository.full_name == \"$from\")] | if . == [] then \"none\" else .[0].id end") || { failed=1; return 1; }
  case $newest in
    none) ;;
    '' | *[!0-9]*) echo "run $1: no telling which run is its commit's newest"; failed=1; return 1 ;;
  esac
  [ "$newest" = "$1" ] || return 0
  # Asked by owner and branch: a commit's own list of pull requests leaves out a fork's.
  open=$(gh api -X GET "repos/$repo/pulls" -f state=open -f head="${from%/*}:$branch" \
    -q "[.[] | select(.head.sha == \"$sha\" and (.draft | not))] | length") || { failed=1; return 1; }
  case $open in
    '' | *[!0-9]*) echo "run $1: no telling whether its pull request is open"; failed=1; return 1 ;;
  esac
  [ "$open" != 0 ] || return 0
  reds=$(gh api "repos/$repo/actions/runs/$1/jobs?per_page=100" -q "$red") || { failed=1; return 1; }
  case $reds in
    '' | *[!0-9]*) echo "run $1: no telling whether a job went red"; failed=1; return 1 ;;
  esac
  [ "$reds" = 0 ] || { echo "run $1 has a red job: no rerun"; return 0; }
  gh run rerun "$1" --failed -R "$repo" || { failed=1; return 1; }
  echo "rerun run $1: the queue is empty"
}

give_back() {
  notes=$(gh api --paginate "repos/$repo/actions/artifacts?per_page=100" \
    -q '.artifacts[] | select((.expired | not) and .workflow_run != null and (.name | test("^keep-macs-[0-9]+-[0-9]+$")))
      | "\(.id) \(.name | ltrimstr("keep-macs-") | sub("-"; " ")) \(.workflow_run.id)"') || { failed=1; return; }
  while read -r id run attempt maker; do
    [ -n "$id" ] || continue
    # Anyone's pull request can upload an artifact of any name from its own ci run. Only main's copy of
    # this workflow is believed, and each maker is asked about once.
    case $forgers in *" $maker "*) continue ;; esac
    case $trusted in
      *" $maker "*) ;;
      *)
        ours=$(look "$maker" \
          'select(.path == ".github/workflows/keep-macs.yml" and (.event == "workflow_run" or .event == "pull_request_target")) | .id' \
          </dev/null) || { failed=1; continue; }
        [ -n "$ours" ] || { forgers="$forgers$maker "; continue; }
        trusted="$trusted$maker " ;;
    esac
    # A run can have two notes. Once one is done with, so are the others: no second rerun.
    case $settled in
      *" $run "*) ;;
      *)
        again "$run" "$attempt" </dev/null || continue
        settled="$settled$run " ;;
    esac
    gh api -X DELETE "repos/$repo/actions/artifacts/$id" </dev/null || failed=1
  done <<NOTES
$notes
NOTES
}

forgers=' ' trusted=' ' settled=' ' noted='' cancelled=' ' naps=10
while :; do
  # The exit status is the last pass's: each one looks at everything that is left.
  failed=0 unended=0
  # shellcheck disable=SC2016  # GraphQL's variables, not the shell's
  if queued=$(gh api graphql -f 'query=query($owner:String!,$name:String!){repository(owner:$owner,name:$name){mergeQueue(branch:"main"){entries{totalCount}}}}' \
    -f owner="${repo%/*}" -f name="${repo#*/}" -q '.data.repository.mergeQueue.entries.totalCount'); then
    case $queued in
      '' | *[!0-9]*) echo "the merge queue could not be read"; exit 1 ;;
    esac
    if [ "$queued" -gt 0 ]; then
      keep
    else
      give_back
      # What this call cancelled is noted only once it ends, so it does not wait on older notes,
      # nor retry a failed read of them: the next call does.
      [ "$cancelled" = ' ' ] || break
    fi
  else
    failed=1
  fi
  # A cancel takes a while to land, a call to GitHub can fail for minutes, and no later event is sure
  # to come: one bounded wait a call, with the queue read again after each nap.
  { [ "$unended$failed" != 00 ] && [ "$naps" -gt 0 ]; } || break
  naps=$((naps - 1))
  sleep 30
done
exit "$failed"
