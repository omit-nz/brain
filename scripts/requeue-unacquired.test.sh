#!/bin/sh
# Drives requeue-unacquired.sh against a stand-in gh that answers from JSON through the script's own -q
# filters: a pull request goes back in the merge queue only when a lost runner is all that threw
# it out, the head is the one queued, and only twice in a day. Runs of groups the queue no longer holds are
# cancelled.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
# shellcheck source=scripts/ci-names.sh
. "$here/ci-names.sh"
first=$(ci_name mac-first) second=$(ci_name mac-second)

cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
if [ "$1" = run ]; then
  # As a gh that reads its input would.
  cat >/dev/null
  [ "$*" = "run cancel $3 -R o/r" ] || exit 1
  [ ! -f "$here/refuse.$3" ] || exit 1
  echo "$3" >>"$here/cancelled"
  exit
fi
path='' filter='' query='' asked='' paged='' slurp=''
shift
while [ $# -gt 0 ]; do
  case $1 in
    -q) filter=$2; shift ;;
    -f | -F) case $2 in query=*) query=$2 ;; *) asked="$asked $2" ;; esac; shift ;;
    -R) shift ;;
    --paginate) paged=1 ;;
    --slurp) slurp=1 ;;
    *) path=$1 ;;
  esac
  shift
done
# As gh does: it takes no filter beside --slurp, and --slurp only with --paginate.
[ -z "$slurp" ] || { [ -z "$filter" ] && [ -n "$paged" ]; } || exit 1
case $path in
  user) reply=$here/user.json ;;
  graphql)
    case $query in
      *enqueuePullRequest*)
        echo "$asked" >>"$here/enqueued"
        # What the pull request is once it was put back, here or by another call.
        [ ! -f "$here/after.json" ] || mv "$here/after.json" "$here/pr.json"
        [ ! -f "$here/refuse" ]; exit ;;
      *mergeQueue\(*) reply=$here/queue.json ;;
      *timelineItems*)
        # What "meanwhile" holds is the answer from the second look on.
        jq -r "$filter" "$here/pr.json" || exit
        [ ! -f "$here/meanwhile.json" ] || mv "$here/meanwhile.json" "$here/pr.json"
        exit ;;
      *) exit 1 ;;
    esac ;;
  */actions/runs\?head_sha=group*) reply=$here/group.json ;;
  */actions/runs\?event=merge_group*) reply=$here/runs.json ;;
  */jobs*filter=all*) reply=$here/jobs.json; [ ! -f "$here/earlier.json" ] || reply=$here/earlier.json ;;
  */jobs*) reply=$here/jobs.json ;;
  */annotations*) id=${path%/annotations}; reply=$here/said.${id##*/} ;;
  *) exit 1 ;;
esac
pages=$reply
case $paged$path in 1*filter=all*) [ ! -f "$here/page2.json" ] || pages="$reply $here/page2.json" ;; esac
# A filter is asked of each page alone, and --slurp gives one list of the pages.
# shellcheck disable=SC2086  # one word a page
if [ -n "$slurp" ]; then jq -s . $pages; else jq -r "$filter" $pages; fi || exit
# A page that cannot be read fails the call after the pages before it are printed.
case $path in */jobs*) [ ! -f "$here/cut" ] ;; esac
STUB
chmod +x "$work/gh"

lost='The job was not acquired by Runner of type hosted even after multiple attempts'
printf '[{"message":"%s"}]' "$lost" >"$work/said.1"
printf '[{"message":"%s"}]' "$lost" >"$work/said.2"
echo '[{"message":"Process completed with exit code 101."}]' >"$work/said.3"
echo '[]' >"$work/said.4"
echo '[]' >"$work/said.15"
printf '[{"message":"%s"}]' "$lost" >"$work/said.5"
printf '[{"message":"%s"}]' "$lost" >"$work/said.14"
printf '[{"message":"%s"}]' "$lost" >"$work/said.17"
for id in 30 32 36; do printf '[{"message":"%s"}]' "$lost" >"$work/said.$id"; done

# job <id>: 1 and 2 lost their runner, 3 failed, 4 was cancelled unexplained, 5 ran and quotes the lost
# words, 6 is the Linux job reporting the tests, 7 is a macOS pkg that failed, 8 still waits for a
# runner, 9 is still running, 10 is running with no runner named yet, 11 has its runner and
# is not yet marked as running. 12 is the check that waits for the Linux shards, 13 an older branch's Linux
# tests, which failed, 14 the waiting check when it lost its runner itself, 15 that check cancelled
# unexplained with no runner, 16 another job with its step, 17 a Linux shard that lost its runner.
# macOS: 30 is a first test that lost its runner and 37 one that failed, 31 is a second that passed, 32 one that lost
# its runner and 33 one that failed, 34 is the check over them, 36 that check when it lost its runner itself, 35
# an older branch's macOS tests, which failed.
job() {
  case $1 in
    1 | 2) echo "{\"id\":$1,\"name\":\"test\",\"status\":\"completed\",\"conclusion\":\"cancelled\",\"runner_name\":\"\",\"labels\":[\"macos-15\"]}" ;;
    3) echo '{"id":3,"name":"test","status":"completed","conclusion":"failure","runner_name":"r","labels":["macos-15"]}' ;;
    4) echo '{"id":4,"name":"test","status":"completed","conclusion":"cancelled","runner_name":"","labels":["macos-15"]}' ;;
    5) echo '{"id":5,"name":"test","status":"completed","conclusion":"failure","runner_name":"r","labels":["macos-15"]}' ;;
    6) echo '{"id":6,"name":"pkg","status":"completed","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"]}' ;;
    7) echo '{"id":7,"name":"pkg","status":"completed","conclusion":"failure","runner_name":"r","labels":["macos-15"]}' ;;
    8) echo '{"id":8,"name":"test","status":"queued","conclusion":null,"runner_name":null,"labels":["macos-15"]}' ;;
    9) echo '{"id":9,"name":"test","status":"in_progress","conclusion":null,"runner_name":"r","labels":["ubuntu-24.04"]}' ;;
    11) echo '{"id":11,"name":"test","status":"queued","conclusion":null,"runner_name":"r","labels":["macos-15"]}' ;;
    12) echo '{"id":12,"name":"test (ubuntu-24.04)","status":"completed","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"],"steps":[{"name":"Set up job"},{"name":"Every Linux shard passed"}]}' ;;
    13) echo '{"id":13,"name":"test (ubuntu-24.04)","status":"completed","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"],"steps":[{"name":"Set up job"},{"name":"Toolchain"}]}' ;;
    14) echo '{"id":14,"name":"test (ubuntu-24.04)","status":"completed","conclusion":"cancelled","runner_name":"","labels":["ubuntu-24.04"],"steps":[]}' ;;
    15) echo '{"id":15,"name":"test (ubuntu-24.04)","status":"completed","conclusion":"cancelled","runner_name":"","labels":["ubuntu-24.04"],"steps":[{"name":"Every Linux shard passed"}]}' ;;
    16) echo '{"id":16,"name":"another","status":"completed","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"],"steps":[{"name":"Every Linux shard passed"}]}' ;;
    17) echo '{"id":17,"name":"linux-shard (1)","status":"completed","conclusion":"cancelled","runner_name":"","labels":["ubuntu-24.04"],"steps":[]}' ;;
    30) echo "{\"id\":30,\"name\":\"$first\",\"status\":\"completed\",\"conclusion\":\"cancelled\",\"runner_name\":\"\",\"labels\":[\"macos-15\"],\"steps\":[]}" ;;
    31) echo "{\"id\":31,\"name\":\"$second\",\"status\":\"completed\",\"conclusion\":\"success\",\"runner_name\":\"r\",\"labels\":[\"macos-15\"]}" ;;
    32) echo "{\"id\":32,\"name\":\"$second\",\"status\":\"completed\",\"conclusion\":\"cancelled\",\"runner_name\":\"\",\"labels\":[\"macos-15\"],\"steps\":[]}" ;;
    33) echo "{\"id\":33,\"name\":\"$second\",\"status\":\"completed\",\"conclusion\":\"failure\",\"runner_name\":\"r\",\"labels\":[\"macos-15\"]}" ;;
    34) echo '{"id":34,"name":"test (macos-15)","status":"completed","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"],"steps":[{"name":"Set up job"},{"name":"The macOS test passed"}]}' ;;
    35) echo '{"id":35,"name":"test (macos-15)","status":"completed","conclusion":"failure","runner_name":"r","labels":["macos-15"],"steps":[{"name":"Set up job"},{"name":"Toolchain"}]}' ;;
    36) echo '{"id":36,"name":"test (macos-15)","status":"completed","conclusion":"cancelled","runner_name":"","labels":["ubuntu-24.04"],"steps":[]}' ;;
    37) echo "{\"id\":37,\"name\":\"$first\",\"status\":\"completed\",\"conclusion\":\"failure\",\"runner_name\":\"r\",\"labels\":[\"macos-15\"]}" ;;
    10) echo '{"id":10,"name":"test","status":"in_progress","conclusion":null,"runner_name":null,"labels":["macos-15"]}' ;;
  esac
}
# jobs <[attempt:]job id>...: those beside one green and one skipped. The attempt is 1 where none is named.
jobs() {
  list='{"id":20,"run_attempt":1,"name":"repo","status":"completed","conclusion":"success","runner_name":"r","labels":[]},{"id":21,"run_attempt":1,"name":"meet","status":"completed","conclusion":"skipped","runner_name":null,"labels":[]}'
  for j in "$@"; do
    case $j in *:*) of=${j%:*} ;; *) of=1 ;; esac
    list="$list,$(job "${j#*:}" | jq -c --argjson a "$of" '. + {run_attempt: $a}')"
  done
  echo "{\"jobs\":[$list]}" >"$work/jobs.json"
}

added='{"__typename":"AddedToMergeQueueEvent","enqueuer":{"login":"me"}}'
theirs='{"__typename":"AddedToMergeQueueEvent","enqueuer":{"login":"someone"}}'
# removed <head> [reason] [group] [age in seconds]
removed() {
  at=$(jq -nr --argjson age "${4:-60}" 'now - $age | floor | todate')
  echo "{\"__typename\":\"RemovedFromMergeQueueEvent\",\"createdAt\":\"$at\",\"reason\":\"${2:-failed_checks}\",\"beforeCommit\":{\"oid\":\"${3:-group}\",\"parents\":{\"nodes\":[{\"oid\":\"main\"},{\"oid\":\"$1\"}]}}}"
}
# pr <state> <event>...: the pull request, whose head is "head", with its queue history.
pr() {
  state=$1
  shift
  nodes=''
  for n in "$@"; do nodes="$nodes${nodes:+,}$n"; done
  echo "{\"data\":{\"repository\":{\"pullRequest\":{\"id\":\"PR1\",\"state\":\"$state\",\"isInMergeQueue\":${queued:-false},\"headRefOid\":\"head\",\"timelineItems\":{\"nodes\":[$nodes]}}}}}" >"$work/pr.json"
}

echo '{"login":"me"}' >"$work/user.json"
echo '{"workflow_runs":[{"id":77}]}' >"$work/group.json"
echo '{"data":{"repository":{"mergeQueue":{"entries":{"nodes":[]}}}}}' >"$work/queue.json"
echo '{"workflow_runs":[]}' >"$work/runs.json"

run() {
  rm -f "$work/enqueued" "$work/cancelled"
  status=0
  out=$(PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/requeue-unacquired.sh" "$@" 2>&1) || status=$?
}
# check <name> <back|leave> [words the output must hold]
check() {
  run 5
  got=leave
  [ ! -f "$work/enqueued" ] || got=$(cat "$work/enqueued")
  want=leave
  [ "$2" = leave ] || want=' id=PR1 oid=head'
  [ "$got" = "$want" ] || { echo "FAIL: $1: expected '$want', got '$got' ($out)"; failed=1; }
  case $out in *"${3:-}"*) ;; *) echo "FAIL: $1: output lacks '$3': $out"; failed=1 ;; esac
}

pr OPEN "$added" "$(removed head)"
jobs 1 2
check "every lost job lost its runner" back "#5: put back"
jobs 1 3
check "a real failure beside a lost job" leave "ran and did not pass"
jobs 3 1
check "a real failure first" leave
jobs 1 4
check "a job cancelled with nothing said" leave
jobs 1 5
check "a job that ran and quotes the lost words" leave
jobs
check "nothing lost" leave "no job lost a runner"
jobs 1 6
check "a lost job and the pkg report it turned red" back
jobs 6
check "the pkg report alone" leave
jobs 1 7
check "a red macOS pkg is a real failure" leave
jobs 17 12
check "a lost shard and the check that waits for it" back
jobs 12
check "the waiting check alone" leave "no job lost a runner"
jobs 3 12
check "a failed shard and the check that waits for it" leave "ran and did not pass"
jobs 1 13
check "an older branch's Linux tests that failed beside a lost job" leave "ran and did not pass"
jobs 14
check "a waiting check that never got a runner itself" back
jobs 1 15
check "a waiting check with no runner is asked why, whatever steps it lists" leave "did not merely miss"
jobs 1 16
check "another job with a step of that name" leave "ran and did not pass"
jobs 30 32 34 6
check "both macOS tests lost their runners" back
jobs 30 31
check "a first macOS test that lost its runner, made good by the second" leave "no job lost a runner"
jobs 1:30 2:31
check "a first macOS test lost in one attempt is not made good by a second that passed in the next" back
jobs 31
mv "$work/jobs.json" "$work/page2.json"
jobs 30
check "a macOS loss made good on the next page of jobs" leave "no job lost a runner"
rm "$work/page2.json"
jobs 1
: >"$work/cut"
check "a job list whose next page cannot be read" leave "could not be judged"
[ "$status" != 0 ] || { echo "FAIL: a job list cut short must exit non-zero"; failed=1; }
rm "$work/cut"
jobs 30 31 17 12
check "a macOS loss made good beside a lost shard" back
jobs 30 33 34
check "a second macOS test that failed" leave "ran and did not pass"
jobs 37 34
check "a first macOS test that failed" leave "ran and did not pass"
jobs 34
check "the check over the macOS tests alone" leave "no job lost a runner"
jobs 31 36
check "a check over the macOS tests that never got a runner itself" back
jobs 1 35
check "an older branch's macOS tests that failed beside a lost job" leave "ran and did not pass"
jobs 1 8
check "a job still waiting for a runner has not failed" back
jobs 1 9
check "a job still running may yet be red" leave "still running"
jobs 1 10
check "a running job with no runner named is not a waiting one" leave "still running"
jobs 1 11
check "a job with a runner is not a waiting one" leave "still running"
jobs 1
echo "{\"jobs\":[$(job 3)]}" >"$work/page2.json"
check "a red job past the first page of jobs" leave "ran and did not pass"
rm "$work/page2.json"

jobs 1
pr OPEN "$added" "$(removed old)"
check "the head moved since it was queued" leave
pr OPEN "$added" "$(removed head manual)"
check "taken out by hand" leave
pr OPEN "$added" "$(removed head)" "$added"
check "already back in the queue" leave
pr MERGED "$added" "$(removed head)"
check "not open" leave
pr OPEN "$theirs" "$(removed head)"
check "queued by someone else" leave "someone"
pr OPEN "$added" "$(removed old)" '{"__typename":"AddedToMergeQueueEvent","enqueuer":null}' "$(removed head)"
check "the last queueing names no one, so an older one does not count" leave "queued by nobody"
pr OPEN "$added" "$(removed head)" "$added" "$(removed head)"
check "a second drop of the day" back "#5: put back"
pr OPEN "$added" "$(removed head)" "$added" "$(removed head)" "$added" "$(removed head)"
check "a third drop of the day is left alone and said" leave "#5: dropped 3 times in a day at head: left alone"
pr OPEN "$added" "$(removed head failed_checks group 86000)" "$added" "$(removed head)" "$added" "$(removed head)"
check "a third drop just inside the day" leave "#5: dropped 3 times in a day"
pr OPEN "$added" "$(removed head failed_checks group 86500)" "$added" "$(removed head)" "$added" "$(removed head)"
check "a drop from over a day ago does not count" back
pr OPEN "$added" "$(removed old)" "$added" "$(removed head)" "$added" "$(removed head)"
check "a drop of an earlier head is not one of the three" back
pr OPEN "$added" "$(removed head manual)" "$added" "$(removed head)" "$added" "$(removed head)"
check "a time it was taken out by hand is not one of the three" back
pr OPEN "$added" "$(removed head)" "$added" "$(removed head)"
jobs 1 3
check "a real failure at the second drop" leave "ran and did not pass"
jobs 1
pr OPEN "$theirs" "$(removed head)" "$theirs" "$(removed head)"
check "a second drop of what someone else queued" leave "someone"
pr OPEN "$added" "$(removed old)" "$added" "$(removed old)"
check "a second drop of a head that moved" leave

# Run twice for one drop, one after the other and at once.
put_back() { pr OPEN "$added" "$(removed head)" "$added"; }
put_back
mv "$work/pr.json" "$work/after.json"
pr OPEN "$added" "$(removed head)"
check "the first of two calls" back
check "the second of two calls for one drop" leave "#5: in the queue"
queued=true
pr OPEN "$added" "$(removed head)"
queued=false
check "in the queue, though its history does not say so yet" leave "#5: in the queue"
put_back
mv "$work/pr.json" "$work/meanwhile.json"
pr OPEN "$added" "$(removed head)"
check "put back by another call while this one read the jobs" leave "#5: changed while it was judged"
pr OPEN "$added" "$(removed head)" "$added" "$(removed head failed_checks later)"
mv "$work/pr.json" "$work/meanwhile.json"
pr OPEN "$added" "$(removed head)"
check "put back and dropped again while this one read the jobs" leave "#5: changed while it was judged"
pr OPEN "$added" "$(removed head failed_checks group 86000)" "$added" "$(removed head)"
jq '.data.repository.pullRequest.timelineItems.nodes[1].createdAt |= (fromdate - 1000 | todate)' "$work/pr.json" >"$work/meanwhile.json"
check "a drop that turned a day old while this one read the jobs" back "#5: put back"

# refused_as <name> <exit> <words>: the queue refuses it, and after.json is what it is by then.
refused_as() {
  mv "$work/pr.json" "$work/after.json"
  pr OPEN "$added" "$(removed head)"
  : >"$work/refuse"
  run 5
  case "$status $out" in "$2 "*"#5: $3"*) ;; *) echo "FAIL: $1: expected exit $2 and '$3', got exit $status, $out"; failed=1 ;; esac
  rm "$work/refuse"
}
queued=true
put_back
queued=false
refused_as "two calls at once" 0 "another call put it back first"
pr CLOSED "$added" "$(removed head)"
refused_as "closed just before it was put back" 1 "the queue refused it"
pr OPEN "$added" "$(removed old)"
refused_as "a new head just before it was put back" 1 "the queue refused it"
pr OPEN "$added" "$(removed head)" "$added" "$(removed head failed_checks later)"
refused_as "put back by another call and dropped again" 1 "the queue refused it"
pr OPEN "$added" "$(removed old)" "$added" "$(removed head)"
check "a drop of an earlier head does not count" back
pr OPEN "$added" "$(removed head)"
echo '{"workflow_runs":[]}' >"$work/group.json"
check "no run for the group" leave
echo '{"workflow_runs":[{"id":77}]}' >"$work/group.json"
rm "$work/jobs.json"
check "a job list that cannot be read" leave
[ "$status" != 0 ] || { echo "FAIL: an unreadable job list must exit non-zero"; failed=1; }

# A job that ran red in an earlier attempt of the group.
pr OPEN "$added" "$(removed head)"
jobs 1 3
mv "$work/jobs.json" "$work/earlier.json"
jobs 1
check "a red job in an earlier attempt" leave "ran and did not pass"
rm "$work/earlier.json"

# A refused enqueue is said, and does not stop the others.
touch "$work/refuse"
jobs 1
run 5 6
case $out in *"#5: the queue refused it"*"#6: the queue refused it"*) ;; *) echo "FAIL: a refusal stops the rest: $out"; failed=1 ;; esac
[ "$status" != 0 ] || { echo "FAIL: a refusal must exit non-zero"; failed=1; }
rm "$work/refuse"

# A read that fails for one pull request does not stop the next.
rm -f "$work/jobs.json"
run 5 6
case $out in *"#5: could not be judged, or put back"*"#6: could not be judged, or put back"*) ;; *) echo "FAIL: a failed read stops the rest: $out"; failed=1 ;; esac

# Runs of replaced groups: only those of a pull request the queue still holds, under another commit.
entry() { echo "{\"headCommit\":$2,\"pullRequest\":{\"number\":$1}}"; }
echo "{\"data\":{\"repository\":{\"mergeQueue\":{\"entries\":{\"nodes\":[$(entry 1 '{"oid":"live"}'),$(entry 2 null)]}}}}}" >"$work/queue.json"
one() { echo "{\"id\":$1,\"status\":\"$2\",\"head_sha\":\"$4\",\"head_branch\":\"gh-readonly-queue/main/pr-$3-base\"}"; }
echo "{\"workflow_runs\":[$(one 1 queued 1 live),$(one 2 in_progress 1 old),$(one 3 completed 1 old),$(one 4 queued 2 old),$(one 5 in_progress 3 dropped),$(one 6 queued 12 merged)]}" >"$work/runs.json"
# The job list is still unreadable here: a failed read does not stop the cancel pass.
run 5
[ "$(tr '\n' ' ' <"$work/cancelled")" = "2 4 " ] || { echo "FAIL: replaced groups' runs: $(cat "$work/cancelled") $out"; failed=1; }
# From here no pull request fails, so the exit status is the cancel pass's own.
pr MERGED "$added" "$(removed head)"
run 5
[ "$status" = 0 ] || { echo "FAIL: nothing failed, yet exit $status: $out"; failed=1; }
: >"$work/refuse.2"
run 5
[ "$(tr '\n' ' ' <"$work/cancelled")" = "4 " ] || { echo "FAIL: a refused cancel stops the rest: $out"; failed=1; }
case $out in *"run 2 of replaced group old of #1 could not be cancelled"*) ;; *) echo "FAIL: a refused cancel is not said: $out"; failed=1 ;; esac
[ "$status" != 0 ] || { echo "FAIL: a refused cancel must exit non-zero"; failed=1; }
rm "$work/refuse.2"
cp "$work/runs.json" "$work/kept.json"
nameless='{"id":9,"status":"queued","head_sha":"old","head_branch":null}'
echo "{\"workflow_runs\":[$nameless,$(one 2 in_progress 1 old)]}" >"$work/runs.json"
run 5
[ "$(cat "$work/cancelled" 2>/dev/null)" = 2 ] || { echo "FAIL: a run with no branch stops the cancel pass: $out"; failed=1; }
mv "$work/kept.json" "$work/runs.json"
rm "$work/queue.json"
run 5
[ ! -f "$work/cancelled" ] || { echo "FAIL: cancelled with an unreadable queue"; failed=1; }

[ "$failed" = 0 ] || exit 1
echo ok
