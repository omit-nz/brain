#!/bin/sh
# Drives keep-macs.sh against a stand-in gh that answers from JSON through the script's own -q filters:
# while the queue has an entry, a pull request's ci run still waiting for a macOS runner is cancelled
# and noted; once the queue is empty, the noted runs are rerun.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
# shellcheck source=scripts/ci-names.sh
. "$here/ci-names.sh"
first=$(ci_name mac-first) second=$(ci_name mac-second)
second_skipped=$(ci_name mac-second skipped) first_skipped=$(ci_name mac-first skipped)

cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
# As a gh that reads its input would.
cat >/dev/null
if [ "$1" = run ]; then
  case "$*" in "run cancel $3 -R o/r" | "run rerun $3 --failed -R o/r") ;; *) exit 1 ;; esac
  # What was noted by the time of each cancel.
  [ "$2" != cancel ] || echo "$3:$(sed -n 's/^runs=//p' "$here/out" | tail -1)" >>"$here/noted_first"
  [ ! -f "$here/refuse.$3" ] || exit 1
  echo "$3" >>"$here/$2"
  exit
fi
path='' filter='' method=GET asked=''
shift
while [ $# -gt 0 ]; do
  case $1 in
    -q) filter=$2; shift ;;
    -X) method=$2; shift ;;
    -f | -F) asked="$asked $2 "; shift ;;
    --paginate) asked="$asked paginate " ;;
    *) path=$1 ;;
  esac
  shift
done
if [ "$method" = DELETE ]; then
  [ ! -f "$here/undeletable" ] || exit 1
  echo "${path##*/}" >>"$here/deleted"
  # A dropped artifact is listed no more.
  jq --arg id "${path##*/}" '.artifacts |= map(select((.id | tostring) != $id))' "$here/artifacts.json" >"$here/left.json"
  mv "$here/left.json" "$here/artifacts.json"
  exit
fi
has() { case $asked in *" $1 "*) ;; *) return 1 ;; esac; }
case $path in
  graphql) [ ! -f "$here/flaky.queue" ] || exit 1
    reply=$here/queue.json ;;
  */actions/artifacts*)
    [ ! -f "$here/flaky.artifacts" ] || exit 1
    reply=$here/artifacts.json
    has paginate || reply=$here/page.json ;;
  */workflows/ci.yml/runs)
    has event=pull_request || exit 1
    if has status=in_progress && [ -f "$here/flaky.in_progress" ]; then exit 1; fi
    if has status=queued && [ -f "$here/flaky.queued" ]; then exit 1; fi
    if has status=queued; then reply=$here/queued.json
    elif has status=in_progress; then reply=$here/in_progress.json
    elif has head_sha=s1; then
      # GitHub's own narrowing by branch.
      branch=$(echo "$asked" | sed -n 's/.* branch=\([^ ]*\) .*/\1/p')
      reply=$here/narrowed.json
      jq --arg b "$branch" '.workflow_runs |= map(select($b == "" or .head_branch == $b))' "$here/newest.json" >"$reply"
    else exit 1; fi ;;
  */pulls)
    { has state=open && has head=fork:b; } || exit 1
    reply=$here/pulls.json ;;
  */attempts/*/jobs*) id=${path%/attempts/*}; attempt=${path%/jobs*}; echo "${id##*/}-${attempt##*/}" >>"$here/asked_jobs"
    reply=$here/jobs.${id##*/} ;;
  */actions/runs/*/jobs\?per_page=100)
    [ ! -f "$here/flaky.latest" ] || exit 1
    id=${path%/jobs*}
    reply=$here/jobs.${id##*/}
    [ -f "$reply" ] || { reply=$here/none.json; echo '{"jobs":[]}' >"$reply"; } ;;
  */actions/runs/*)
    echo "${path##*/}" >>"$here/looked"
    [ ! -f "$here/gone.${path##*/}" ] || { echo '{"message":"Not Found"}'; echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
    [ ! -f "$here/noisy" ] || echo "a warning from gh" >&2
    reply=$here/run.${path##*/} ;;
  *) exit 1 ;;
esac
[ -f "$reply" ] || exit 1
# gh prints a null as an empty line, where jq prints the word.
jq -r "($filter) | if . == null then \"\" else . end" "$reply"
STUB
cat >"$work/sleep" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
echo "$1" >>"$here/slept"
for f in "$here"/later.*; do
  [ ! -f "$f" ] || mv "$f" "$here/run.${f##*.}"
done
[ ! -f "$here/later_queue" ] || mv "$here/later_queue" "$here/queue.json"
[ ! -f "$here/relents" ] || rm -f "$here"/refuse.* "$here"/flaky.* "$here/undeletable"
STUB
chmod +x "$work/gh" "$work/sleep"

reset() {
  rm -f "$work"/cancel "$work"/rerun "$work"/deleted "$work"/out "$work"/jobs.* "$work"/run.* "$work"/later.* \
    "$work"/refuse.* "$work"/noted_first "$work"/slept "$work"/undeletable "$work"/later_queue "$work"/looked \
    "$work"/gone.* "$work"/asked_jobs "$work"/relents "$work"/flaky.* "$work"/noisy
  echo '{"workflow_runs":[]}' >"$work/queued.json"
  echo '{"workflow_runs":[]}' >"$work/in_progress.json"
  echo '{"artifacts":[]}' >"$work/page.json"
  echo '[{"state":"open","head":{"sha":"s1"}}]' >"$work/pulls.json"
  # The run that uploads an honest note.
  echo '{"id":500,"path":".github/workflows/keep-macs.yml","event":"workflow_run"}' >"$work/run.500"
}
queue() { echo "{\"data\":{\"repository\":{\"mergeQueue\":{\"entries\":{\"totalCount\":$1}}}}}" >"$work/queue.json"; }
# job <label> <status> [conclusion]
job() { echo "{\"status\":\"$2\",\"conclusion\":\"${3:-}\",\"labels\":[\"$1\"]}"; }
# jobs <run> <job>...
jobs() {
  id=$1
  shift
  list=''
  for j in "$@"; do list="$list${list:+,}$j"; done
  echo "{\"jobs\":[$list]}" >"$work/jobs.$id"
}
# runs <status> <id>...
runs() {
  file=$work/$1.json
  shift
  list=''
  for r in "$@"; do list="$list${list:+,}{\"id\":$r,\"run_attempt\":1}"; done
  echo "{\"workflow_runs\":[$list]}" >"$file"
}
# noted <name>[@maker]...: the artifacts, numbered from 100.
noted() {
  list='' n=100
  for name in "$@"; do
    maker=500
    case $name in *@*) maker=${name#*@} name=${name%@*} ;; esac
    expired=false
    case $name in old:*) expired=true name=${name#old:} ;; esac
    list="$list${list:+,}{\"id\":$n,\"name\":\"$name\",\"expired\":$expired,\"created_at\":\"2026-01-02T00:00:00Z\",\"workflow_run\":{\"id\":$maker}}"
    n=$((n + 1))
  done
  echo "{\"artifacts\":[$list]}" >"$work/artifacts.json"
}
# run <id> <status> <conclusion> [event] [path], at its first attempt.
run() {
  echo "{\"id\":$1,\"status\":\"$2\",\"conclusion\":\"$3\",\"event\":\"${4:-pull_request}\",\"path\":\"${5:-.github/workflows/ci.yml}\",\"head_sha\":\"s1\",\"run_attempt\":1,\"run_started_at\":\"2026-01-01T00:00:00Z\",\"head_branch\":\"b\",\"head_repository\":{\"full_name\":\"fork/r\"}}" >"$work/run.$1"
}
# listed <id> [branch] [repository]: one entry of a commit's runs.
listed() { echo "{\"id\":$1,\"head_branch\":\"${2:-b}\",\"head_repository\":{\"full_name\":\"${3:-fork/r}\"}}"; }
newest() { echo "{\"workflow_runs\":[$(listed "$1")]}" >"$work/newest.json"; }

# said <file>: its lines on one, or nothing.
said() { [ ! -f "$work/$1" ] || xargs <"$work/$1"; }

# A noted first attempt is shown as its run's id alone.
first() { sed 's/"\([0-9]*\)-1"/\1/g'; }

# check <name> <status> <cancelled> <rerun> <deleted> <noted runs>
check() {
  status=0
  : >"$work/out"
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r GITHUB_OUTPUT="$work/out" sh "$here/keep-macs.sh" </dev/null >"$work/log" 2>&1 || status=$?
  got="$status|$(said cancel)|$(said rerun)|$(said deleted)|$(sed -n 's/^runs=//p' "$work/out" | tail -1 | first)"
  want="$2|$3|$4|$5|$6"
  if [ "$got" = "$want" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: want $want got $got"
    cat "$work/log"
    failed=1
  fi
}

reset
queue 1
runs queued 1
jobs 1 '{"status":"queued","runner_name":"r","labels":["macos-15"]}' "$(job macos-26 queued)"
check "a queued Mac job with a runner holds its Mac" 0 "" "" "" ""

reset
queue 1
runs queued 1 4
runs in_progress 2 3
jobs 1 "$(job ubuntu-24.04 in_progress)" "$(job macos-15 queued)"
jobs 2 "$(job macos-15 in_progress)" "$(job macos-26 queued)"
jobs 3 '{"status":"completed","runner_name":"r","labels":["macos-15"]}' "$(job macos-26 queued)"
jobs 4 "$(job ubuntu-24.04 queued)"
check "only a run waiting for a Mac and holding none is cancelled" 0 "1 3" "" "" "[1,3]"
[ "$(first <"$work/noted_first" | xargs)" = "1:[1] 3:[1,3]" ] || { echo "FAIL a run is noted before it is cancelled: $(xargs <"$work/noted_first")"; failed=1; }

reset
queue 1
runs queued 1
jobs 1 "$(job macos-15 queued)" "$(job ubuntu-24.04 completed failure)"
check "a run with a failed job gives up its place like any other" 0 "1" "" "" "[1]"

reset
queue 1
runs queued 1 3
jobs 1 "$(job macos-15 queued)"
jobs 3 "$(job macos-15 queued)"
: >"$work/refuse.1"
check "a refused cancel fails and the next run is still cancelled" 1 "3" "" "" "[1,3]"

reset
queue 1
runs queued 3 1
jobs 1 "$(job macos-15 queued)"
check "a run whose jobs cannot be read does not stop the others" 1 "1" "" "" "[1]"

reset
queue 1
ids='' n=1
while [ "$n" -le 17 ]; do
  jobs "$n" "$(job macos-15 queued)"
  ids="$ids $n"
  n=$((n + 1))
done
# shellcheck disable=SC2086
runs queued $ids
check "every waiting run is noted in one call" 0 "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17" "" "" "[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17]"

reset
queue 1
runs queued 1
runs in_progress 1
jobs 1 "$(job macos-15 queued)"
check "a run in both lists is cancelled and noted once" 0 "1" "" "" "[1]"

# mac <name> <status> <conclusion> <runner>: one of the two macOS tests.
mac() { echo "{\"name\":\"$1\",\"status\":\"$2\",\"conclusion\":\"$3\",\"runner_name\":\"$4\",\"labels\":[\"macos-15\"]}"; }
reset
queue 1
runs in_progress 1 2 3 4 5 6 7
jobs 1 "$(mac "$first" completed cancelled '')" "$(job ubuntu-24.04 in_progress)"
jobs 2 "$(mac "$first" completed cancelled '')" "$(mac "$second" queued '' '')"
jobs 3 "$(mac "$first" completed cancelled '')" "$(mac "$second" in_progress '' r)"
jobs 4 "$(mac "$first" completed cancelled '')" "$(mac "$second_skipped" completed skipped '')"
jobs 5 "$(mac "$first" completed failure r)" "$(job ubuntu-24.04 in_progress)"
jobs 6 "$(mac "$first_skipped" completed skipped '')" "$(job ubuntu-24.04 in_progress)"
jobs 7 "$(mac "$first" completed cancelled '')" "$(job macos-26 in_progress)"
check "a run whose first macOS test got no runner still waits for a Mac until the second has one" 0 "1 2" "" "" "[1,2]"

reset
queue 1
runs queued 1
jobs 1 "$(job macOS-latest queued)"
check "a runner label is a Mac's in any case" 0 "1" "" "" "[1]"

reset
echo '{"data":{"repository":{"mergeQueue":null}}}' >"$work/queue.json"
noted keep-macs-1-1
run 1 completed cancelled
newest 1
check "a queue that cannot be read is not an empty one" 1 "" "" "" ""

reset
queue 1
noted keep-macs-1-1
run 1 completed cancelled
newest 1
check "nothing is rerun while the queue has an entry" 0 "" "" "" ""

reset
queue 0
noted keep-macs-1-1 keep-macs-3-1 something-else "keep-macs-9-1 planted" old:keep-macs-9-1 keep-macs-9
run 1 completed cancelled
run 3 completed cancelled
run 9 completed cancelled
newest 1
check "an empty queue reruns what is still its commit's newest, and drops each note" 0 "" "1" "100 101" ""

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
echo '[{"state":"open","head":{"sha":"s2"}}]' >"$work/pulls.json"
check "a commit no open pull request is at is not rerun" 0 "" "" "100" ""

reset
queue 0
noted keep-macs-1-1
run 1 in_progress ""
newest 1
mv "$work/run.1" "$work/held"
run 1 completed cancelled
mv "$work/run.1" "$work/later.1"
mv "$work/held" "$work/run.1"
check "a run still being cancelled is waited for" 0 "" "1" "100" ""
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 1 ] || { echo "FAIL the wait ends once the run has"; failed=1; }

reset
queue 0
noted keep-macs-1-1
run 1 in_progress ""
echo '{"data":{"repository":{"mergeQueue":{"entries":{"totalCount":1}}}}}' >"$work/later_queue"
runs queued 2
jobs 2 "$(job macos-15 queued)"
check "a queue that fills during the wait is served at once" 0 "2" "" "" "[2]"

reset
queue 0
noted keep-macs-1-1 keep-macs-3-1
run 1 in_progress ""
run 3 in_progress ""
check "two runs that do not end share one wait" 0 "" "" "" ""
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 10 ] || { echo "FAIL one wait for all notes"; failed=1; }

reset
queue 0
noted keep-macs-1-1
run 1 in_progress ""
sed -i.bak 's/"run_attempt":1/"run_attempt":2/' "$work/run.1"
check "a run going again since its note keeps it, with no wait: one job may be all a person reran" 0 "" "" "" ""
[ ! -f "$work/slept" ] || { echo "FAIL no nap for a rerun in progress"; failed=1; }

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
sed -i.bak 's/"run_attempt":1/"run_attempt":2/' "$work/run.1"
check "a later attempt that ended cancelled is rerun like any other" 0 "" "1" "100" ""

reset
queue 0
noted keep-macs-1-1
run 1 in_progress ""
check "a run that does not end keeps its note" 0 "" "" "" ""
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 10 ] || { echo "FAIL the wait is bounded at ten naps"; failed=1; }

reset
queue 0
noted keep-macs-1-1 keep-macs-3-1
run 1 completed cancelled
run 3 completed success
newest 1
: >"$work/refuse.1"
check "a rerun refused to the end keeps its note and fails" 1 "" "" "101" ""
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 10 ] || { echo "FAIL the retries are bounded at ten naps"; failed=1; }

reset
queue 0
noted keep-macs-1-1
check "a run that cannot be read keeps its note and fails" 1 "" "" "" ""

reset
queue 0
noted keep-macs-3-1
run 3 completed success
: >"$work/undeletable"
check "a note that cannot be dropped fails" 1 "" "" "" ""

reset
queue 0
noted keep-macs-7-1
run 7 completed cancelled push
newest 7
check "a note cannot rerun anything but a pull request's run" 0 "" "" "100" ""

reset
queue 0
noted keep-macs-7-1
run 7 completed cancelled pull_request .github/workflows/release.yml
newest 7
check "a note cannot rerun another workflow" 0 "" "" "100" ""

reset
queue 0
noted keep-macs-1-1@600 keep-macs-1-1@700
run 600 completed success workflow_run .github/workflows/ci.yml
run 700 completed success pull_request .github/workflows/keep-macs.yml
run 1 completed cancelled
newest 1
check "a note another run uploaded is not believed" 0 "" "" "" ""

reset
queue 0
noted keep-macs-1-1@600 keep-macs-2-1@600 keep-macs-3-1@600
run 600 completed success pull_request
check "a forger is asked about once" 0 "" "" "" ""
[ "$(grep -c '^600$' "$work/looked")" = 1 ] || { echo "FAIL one lookup for each forger"; failed=1; }

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
: >"$work/refuse.1"
: >"$work/relents"
check "a refused rerun is tried again, and a later success passes" 0 "" "1" "100" ""

reset
queue 0
noted keep-macs-1-1 keep-macs-3-1
run 1 completed cancelled
run 3 completed success
mv "$work/run.3" "$work/later.3"
run 3 in_progress ""
newest 1
: >"$work/refuse.1"
: >"$work/relents"
check "a failure that a later pass makes good does not fail the call" 0 "" "1" "100 101" ""

reset
queue 0
noted keep-macs-1-1 keep-macs-1-1
run 1 completed cancelled
newest 1
check "two notes of one run rerun it once" 0 "" "1" "100 101" ""

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
: >"$work/undeletable"
: >"$work/relents"
check "a note dropped at the second try does not rerun its run again" 0 "" "1" "100" ""

reset
queue 0
noted keep-macs-1-1
: >"$work/gone.1"
check "a deleted run's note is dropped" 0 "" "" "100" ""

reset
queue 0
echo '{"artifacts":[{"id":100,"name":"keep-macs-1-1","expired":false,"created_at":"2026-01-02T00:00:00Z","workflow_run":null}]}' >"$work/artifacts.json"
check "a note with no maker is left to expire" 0 "" "" "" ""

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
echo '[{"state":"open","draft":true,"head":{"sha":"s1"}}]' >"$work/pulls.json"
check "a pull request made a draft since is not given a Mac" 0 "" "" "100" ""

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
echo "{\"workflow_runs\":[$(listed 2 c),$(listed 3 b other/r),$(listed 1)]}" >"$work/newest.json"
check "another branch or fork at the same commit does not hide a run" 0 "" "1" "100" ""

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
: >"$work/flaky.queue"
: >"$work/relents"
check "a queue read that fails is tried again" 0 "" "1" "100" ""

reset
queue 0
noted keep-macs-1-1
: >"$work/flaky.queue"
check "a queue never read fails after the bounded wait, with nothing done" 1 "" "" "" ""
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 10 ] || { echo "FAIL the queue reads are bounded at ten naps"; failed=1; }

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
: >"$work/flaky.artifacts"
: >"$work/relents"
check "a list of notes that cannot be read is asked for again" 0 "" "1" "100" ""

reset
queue 1
runs queued 1
jobs 1 "$(job macos-15 queued)"
: >"$work/flaky.in_progress"
check "a failed list of runs does not lose the other" 1 "1" "" "" "[1]"

reset
queue 1
runs queued 1
runs in_progress 2
jobs 1 "$(job macos-15 queued)"
jobs 2 "$(job macos-15 queued)"
: >"$work/flaky.in_progress"
: >"$work/relents"
check "a failed list is read again, and each run is cancelled and noted once" 0 "1 2" "" "" "[1,2]"

reset
queue 1
runs queued 1
runs in_progress 2
jobs 1 "$(job macos-15 queued)"
jobs 2 "$(job macos-15 queued)"
: >"$work/flaky.queued"
check "a failed first list does not lose the second" 1 "2" "" "" "[2]"

reset
queue 1
runs queued 1 3
jobs 1 "$(job macos-15 queued)"
jobs 3 "$(job macos-15 queued)"
: >"$work/refuse.1"
: >"$work/relents"
check "a refused cancel is tried again and noted once" 0 "3 1" "" "" "[1,3]"

reset
queue 1
echo '{"workflow_runs":[{"id":1,"run_attempt":2}]}' >"$work/queued.json"
jobs 1 "$(job macos-15 queued)"
check "a note names the attempt it cancelled" 0 "1" "" "" '["1-2"]'

reset
queue 0
noted keep-macs-1-1
run 1 in_progress ""
sed -i.bak -e 's/"run_attempt":1/"run_attempt":2/' -e 's/2026-01-01/2025-12-31/' "$work/run.1"
check "a rerun begun before its note was uploaded is not waited for" 0 "" "" "" ""
[ ! -f "$work/slept" ] || { echo "FAIL no nap for a later attempt"; failed=1; }

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
: >"$work/noisy"
check "a warning from gh is not read as the run" 0 "" "1" "100" ""

reset
queue 0
noted keep-macs-1-1 keep-macs-3-1
run 1 completed success
run 3 completed success
check "two notes of one maker are both dropped" 0 "" "" "100 101" ""
[ "$(grep -c '^500$' "$work/looked")" = 1 ] || { echo "FAIL one lookup for each maker"; failed=1; }

reset
queue 0
noted keep-macs-1-1@600 keep-macs-3-1
: >"$work/gone.600"
run 3 completed success
check "a note whose maker is deleted is left to expire" 0 "" "" "101" ""
[ ! -f "$work/slept" ] || { echo "FAIL no nap for a deleted maker"; failed=1; }

reset
queue 0
noted keep-macs-1-1@600 keep-macs-3-1
run 3 completed success
check "a maker that cannot be read fails, and the next note is still served" 1 "" "" "101" ""

reset
queue 1
echo '{"workflow_runs":[{"id":1,"run_attempt":1}]}' >"$work/queued.json"
echo '{"workflow_runs":[{"id":1,"run_attempt":2}]}' >"$work/in_progress.json"
jobs 1 "$(job macos-15 queued)"
check "a run rerun between the two lists is noted at its later attempt" 0 "1" "" "" '["1-2"]'
[ "$(said asked_jobs)" = 1-2 ] || { echo "FAIL the jobs read are those of the attempt noted: $(said asked_jobs)"; failed=1; }

reset
queue 1
runs queued 1 3
jobs 1 "$(job macos-15 queued)"
jobs 3 "$(job macos-15 queued)"
: >"$work/refuse.1"
echo '{"data":{"repository":{"mergeQueue":{"entries":{"totalCount":0}}}}}' >"$work/later_queue"
noted keep-macs-9-1 keep-macs-8-1
run 9 in_progress ""
run 8 completed success
check "what this call cancelled is noted at once, after the older notes are served" 0 "3" "" "101" "[1,3]"
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 1 ] || { echo "FAIL no wait with notes to upload"; failed=1; }

reset
queue 0
noted keep-macs-1-1
run 1 in_progress ""
sed 's/"run_attempt":1/"run_attempt":2/' "$work/run.1" >"$work/later.1"
run 1 completed cancelled
newest 1
: >"$work/refuse.1"
check "a rerun refused because a person got there first does not fail the call" 0 "" "" "" ""
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 1 ] || { echo "FAIL no nap after the later attempt is seen"; failed=1; }

reset
queue 1
runs queued 1 3
jobs 1 "$(job macos-15 queued)"
jobs 3 "$(job macos-15 queued)"
: >"$work/refuse.1"
echo '{"data":{"repository":{"mergeQueue":{"entries":{"totalCount":0}}}}}' >"$work/later_queue"
: >"$work/flaky.artifacts"
check "with a run cancelled, a failed read of the notes fails at once" 1 "3" "" "" "[1,3]"
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 1 ] || { echo "FAIL the upload does not wait on the retries"; failed=1; }

reset
queue 1
runs queued 1
jobs 1 "$(job macos-15 queued)"
: >"$work/refuse.1"
echo '{"data":{"repository":{"mergeQueue":{"entries":{"totalCount":0}}}}}' >"$work/later_queue"
noted keep-macs-9-1
run 9 completed cancelled
newest 9
: >"$work/refuse.9"
check "a call whose every cancel was refused still retries an older note to the end" 1 "" "" "" "[1]"
[ "$(wc -l <"$work/slept" | tr -d ' ')" = 10 ] || { echo "FAIL every nap is taken for the refused rerun"; failed=1; }

# A red macOS test beside another macOS job that waits: the run gives up its place, and is not tried again.
reset
queue 1
runs in_progress 1
jobs 1 "$(mac "$first" completed failure r)" "$(job macos-26 queued)"
check "a run with a red macOS test gives up its place" 0 "1" "" "" "[1]"
# One that ended cancelled on its Mac before the cancel here hung until GitHub stopped it: no note, so no rerun.
for hung in "$(mac "$first" completed cancelled r)" "$(mac "$second" completed cancelled r)" "$(mac meet completed cancelled r)"; do
  reset
  queue 1
  runs in_progress 1
  jobs 1 "$hung" "$(job macos-26 queued)"
  check "a run whose macOS test was already stopped on its Mac is cancelled with no note: $hung" 0 "1" "" "" ""
done
reset
queue 1
runs in_progress 1 2 3 4
jobs 1 "$(mac "$first" completed cancelled r)" "$(job macos-26 queued)"
jobs 2 "$(mac "$first" completed cancelled '')" "$(job macos-26 queued)"
jobs 3 '{"status":"completed","conclusion":"cancelled","runner_name":"r","labels":["ubuntu-24.04"]}' "$(job macos-26 queued)"
jobs 4 "$(mac "$first" completed cancelled r)" "$(job macos-26 in_progress)"
check "only a job stopped on its runner, on any system, takes the note from its run" 0 "1 2 3" "" "" "[2]"
reset
queue 1
runs in_progress 1
jobs 1 "$(mac "$first" completed cancelled r)" "$(job macos-26 queued)"
: >"$work/refuse.1"
: >"$work/relents"
check "a refused cancel of such a run is tried again, still with no note" 0 "1" "" "" ""
for red in "$(mac "$first" completed failure r)" "$(mac "$first" completed timed_out r)" "$(mac "$second" completed failure r)" \
  "$(mac 'test (macos-15)' completed failure r)" "$(mac meet completed failure r)"; do
  reset
  queue 0
  noted keep-macs-1-1
  run 1 completed cancelled
  newest 1
  jobs 1 "$red" "$(mac other completed cancelled '')"
  check "a red macOS test is never tried again: $red" 0 "" "" "100" ""
done
for lost in "$(mac "$first" completed cancelled '')" "$(mac "$first" completed failure '')" "$(mac "$first" completed cancelled r)" \
  "$(mac "$first" completed success r)" "$(job ubuntu-24.04 completed failure)"; do
  reset
  queue 0
  noted keep-macs-1-1
  run 1 completed cancelled
  newest 1
  jobs 1 "$lost" "$(mac other completed cancelled '')"
  check "a run with no red macOS test is rerun: $lost" 0 "" "1" "100" ""
done
# ended <name> <label> <conclusion> <runner> [step]: a job of any system that has ended.
ended() {
  steps=''
  [ -z "${5:-}" ] || steps="{\"name\":\"$5\"}"
  echo "{\"name\":\"$1\",\"status\":\"completed\",\"conclusion\":\"$3\",\"runner_name\":\"$4\",\"labels\":[\"$2\"],\"steps\":[$steps]}"
}
# A job of any system that ended cancelled on its runner before the cancel here may have hung too. Its steps show
# that it had a runner when no name does.
for stopped in "$(ended 'linux-shard (1)' ubuntu-24.04 cancelled r 'Set up job')" \
  "$(ended 'test (windows-2025)' windows-2025 cancelled r 'Set up job')" \
  "$(ended 'linux-shard (1)' ubuntu-24.04 cancelled '' 'Set up job')" \
  "$(ended "$first" macos-15 cancelled '' 'Set up job')"; do
  reset
  queue 1
  runs in_progress 1
  jobs 1 "$stopped" "$(job macos-26 queued)"
  check "a run with a job already stopped on its runner is cancelled with no note: $stopped" 0 "1" "" "" ""
done
reset
queue 1
runs in_progress 1
jobs 1 "$(ended 'linux-shard (1)' ubuntu-24.04 cancelled '')" "$(job macos-26 queued)"
check "a job cancelled with no runner and no step does not take the note" 0 "1" "" "" "[1]"
# An answer that is none of the filter's three words says nothing about the run: here no job list at all, and two.
for answers in 0 2; do
  reset
  queue 1
  runs queued 1 3
  jobs 3 "$(job macos-15 queued)"
  : >"$work/jobs.1"
  [ "$answers" = 0 ] || cat "$work/jobs.3" "$work/jobs.3" >"$work/jobs.1"
  check "a run with $answers answers about its Mac is left alone and fails, and the next is served" 1 "3" "" "" "[3]"
done
# A first macOS test that ran a step had a runner, named or not, and one that timed out gets no second try either:
# mac-missed says so, and nothing in such a run asks for a Mac again. Run 4 lost its runner.
reset
queue 1
runs in_progress 1 2 3 4
jobs 1 "$(ended "$first" macos-15 cancelled '' 'Set up job')" "$(job ubuntu-24.04 in_progress)"
jobs 2 "$(ended "$first" macos-15 failure '' 'Set up job')" "$(job ubuntu-24.04 in_progress)"
jobs 3 "$(ended "$first" macos-15 timed_out '')" "$(job ubuntu-24.04 in_progress)"
jobs 4 "$(ended "$first" macos-15 failure '')" "$(job ubuntu-24.04 in_progress)"
check "a run whose first macOS test gets no second try waits for no Mac" 0 "4" "" "" "[4]"
# beside <what> <rerun> <job>...: a noted run with those jobs beside a macOS test the cancel here stopped in the line.
beside() {
  what=$1 rerun=$2
  shift 2
  reset
  queue 0
  noted keep-macs-1-1
  run 1 completed cancelled
  newest 1
  jobs 1 "$@" "$(mac "$first" completed cancelled '')"
  check "$what" 0 "" "$rerun" "100" ""
}
beside "a red Linux shard is never tried again" "" "$(ended 'linux-shard (1)' ubuntu-24.04 failure r 'Set up job')"
beside "a red Windows test is never tried again" "" "$(ended 'test (windows-2025)' windows-2025 failure r 'Set up job')"
beside "a red lint is never tried again" "" "$(ended 'lint (ubuntu-24.04)' ubuntu-24.04 failure r 'Set up job')"
beside "a red job on ubuntu-24.04 is never tried again" "" \
  '{"status":"completed","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"]}'
beside "a job that timed out with no runner's name is red" "" "$(ended 'linux-shard (1)' ubuntu-24.04 timed_out '')"
beside "a job that failed after a step is red with no runner's name" "" \
  "$(ended 'linux-shard (1)' ubuntu-24.04 failure '' 'Set up job')"
beside "a job that failed with no runner and no step lost its runner" 1 "$(ended 'linux-shard (1)' ubuntu-24.04 failure '')"
# The three that only report run in a cancelled run too, and the cancel turned them red.
pkg=$(ended pkg ubuntu-24.04 failure r 'Set up job')
linux=$(ended 'test (ubuntu-24.04)' ubuntu-24.04 failure r 'Every Linux shard passed')
macos=$(ended 'test (macos-15)' ubuntu-24.04 failure r 'The macOS test passed')
beside "a run where only the three reports are red is rerun" 1 "$pkg" "$linux" "$macos"
# A report whose runner GitHub does not name is still a report.
beside "a red pkg report with steps and no runner's name is no red test" 1 "$(ended pkg ubuntu-24.04 failure '' 'Set up job')"
beside "a red Linux report with steps and no runner's name is no red test" 1 \
  "$(ended 'test (ubuntu-24.04)' ubuntu-24.04 failure '' 'Every Linux shard passed')"
beside "a red macOS report with steps and no runner's name is no red test" 1 \
  "$(ended 'test (macos-15)' ubuntu-24.04 failure '' 'The macOS test passed')"
beside "a red test beside the three reports is never tried again" "" "$pkg" "$linux" "$macos" \
  "$(ended 'linux-shard (1)' ubuntu-24.04 failure r 'Set up job')"
# On a branch from before the reports, those names are the tests and the package build.
beside "an older branch's red Linux tests are never tried again" "" "$(ended 'test (ubuntu-24.04)' ubuntu-24.04 failure r Toolchain)"
beside "an older branch's red macOS tests are never tried again" "" "$(ended 'test (macos-15)' macos-15 failure r Toolchain)"
beside "an older branch's red package build is never tried again" "" "$(ended pkg macos-15 failure r 'Set up job')"
# The steps the reports are known by are those of ci.yml.
for step in 'Every Linux shard passed' 'The macOS test passed'; do
  grep -qxF -e "      - name: $step" "$here/../.github/workflows/ci.yml" || { echo "FAIL ci.yml has no step: $step"; failed=1; }
done

reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest 1
: >"$work/flaky.latest"
check "a run whose jobs cannot be read is not rerun, and keeps its note" 1 "" "" "" ""
: >"$work/relents"
check "a run whose jobs are read at the second try" 0 "" "1" "100" ""
# An answer that is no one number says neither that a job is red, nor that the pull request is open, nor which run
# is the newest. The next note is still served.
for unread in jobs.1 pulls.json newest.json; do
  for answers in 0 2; do
    reset
    queue 0
    noted keep-macs-1-1 keep-macs-3-1
    run 1 completed cancelled
    run 3 completed success
    newest 1
    jobs 1 "$(mac "$first" completed cancelled '')"
    mv "$work/$unread" "$work/one"
    : >"$work/$unread"
    [ "$answers" = 0 ] || cat "$work/one" "$work/one" >"$work/$unread"
    check "a run with $answers answers from $unread is not rerun and keeps its note, and the next is served" 1 "" "" "101" ""
  done
done
reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
newest '"x1"'
check "a newest run whose id is no number is no answer, and the note is kept" 1 "" "" "" ""
for id in null false; do
  reset
  queue 0
  noted keep-macs-1-1
  run 1 completed cancelled
  newest "$id"
  check "a newest run whose id is $id is not taken for no run, and the note is kept" 1 "" "" "" ""
done
reset
queue 0
noted keep-macs-1-1
run 1 completed cancelled
echo '{"workflow_runs":[]}' >"$work/newest.json"
check "a commit with no run listed has nothing to redo" 0 "" "" "100" ""

# The workflow uploads one note for each run the script names.
yml=$here/../.github/workflows/keep-macs.yml
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
for line in '      runs: ${{ steps.keep.outputs.runs }}' '        run: ${{ fromJSON(needs.keep.outputs.runs) }}' \
  '          name: keep-macs-${{ matrix.run }}' '    needs: keep' "    if: always() && needs.keep.outputs.runs != ''" \
  '      fail-fast: false'; do
  grep -qxF -e "$line" "$yml" || { echo "FAIL the workflow lacks: $line"; failed=1; }
done

exit "$failed"
