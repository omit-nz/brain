#!/bin/sh
# Drives requeue-unacquired.sh against a stand-in gh that answers from JSON through the script's own -q
# filters: a pull request goes back in the merge queue only when a lost macOS runner is all that threw
# it out, the head is the one queued, and only once. Runs of groups the queue no longer holds are
# cancelled.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
if [ "$1" = run ]; then echo "$3" >>"$here/cancelled"; exit; fi
path='' filter='' query='' asked=''
shift
while [ $# -gt 0 ]; do
  case $1 in
    -q) filter=$2; shift ;;
    -f | -F) case $2 in query=*) query=$2 ;; *) asked="$asked $2" ;; esac; shift ;;
    -R) shift ;;
    *) path=$1 ;;
  esac
  shift
done
case $path in
  user) reply=$here/user.json ;;
  graphql)
    case $query in
      *enqueuePullRequest*) echo "$asked" >>"$here/enqueued"; exit ;;
      *mergeQueue\(*) reply=$here/queue.json ;;
      *timelineItems*) reply=$here/pr.json ;;
      *) exit 1 ;;
    esac ;;
  */actions/runs\?head_sha=group*) reply=$here/group.json ;;
  */actions/runs\?event=merge_group*) reply=$here/runs.json ;;
  */jobs*) reply=$here/jobs.json ;;
  */annotations*) id=${path%/annotations}; reply=$here/said.${id##*/} ;;
  *) exit 1 ;;
esac
jq -r "$filter" "$reply"
STUB
chmod +x "$work/gh"

lost='The job was not acquired by Runner of type hosted even after multiple attempts'
printf '[{"message":"%s"}]' "$lost" >"$work/said.1"
printf '[{"message":"%s"}]' "$lost" >"$work/said.2"
echo '[{"message":"Process completed with exit code 101."}]' >"$work/said.3"
echo '[]' >"$work/said.4"
printf '[{"message":"%s"}]' "$lost" >"$work/said.5"

# job <id>: 1 and 2 lost their runner, 3 failed, 4 was cancelled unexplained, 5 ran and quotes the lost
# words, 6 is the Linux job reporting the tests, 7 is a macOS pkg that failed, 8 still waits for a
# runner, 9 is still running.
job() {
  case $1 in
    1 | 2) echo "{\"id\":$1,\"name\":\"test\",\"status\":\"completed\",\"conclusion\":\"cancelled\",\"runner_name\":\"\",\"labels\":[\"macos-15\"]}" ;;
    3) echo '{"id":3,"name":"test","status":"completed","conclusion":"failure","runner_name":"r","labels":["macos-15"]}' ;;
    4) echo '{"id":4,"name":"test","status":"completed","conclusion":"cancelled","runner_name":"","labels":["macos-15"]}' ;;
    5) echo '{"id":5,"name":"test","status":"completed","conclusion":"failure","runner_name":"r","labels":["macos-15"]}' ;;
    6) echo '{"id":6,"name":"pkg","status":"completed","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"]}' ;;
    7) echo '{"id":3,"name":"pkg","status":"completed","conclusion":"failure","runner_name":"r","labels":["macos-15"]}' ;;
    8) echo '{"id":8,"name":"test","status":"queued","conclusion":null,"runner_name":null,"labels":["macos-15"]}' ;;
    9) echo '{"id":9,"name":"test","status":"in_progress","conclusion":null,"runner_name":"r","labels":["ubuntu-24.04"]}' ;;
  esac
}
jobs() {
  list='{"id":20,"name":"repo","status":"completed","conclusion":"success","runner_name":"r","labels":[]},{"id":21,"name":"meet","status":"completed","conclusion":"skipped","runner_name":null,"labels":[]}'
  for id in "$@"; do list="$list,$(job "$id")"; done
  echo "{\"jobs\":[$list]}" >"$work/jobs.json"
}

added='{"__typename":"AddedToMergeQueueEvent","enqueuer":{"login":"me"}}'
theirs='{"__typename":"AddedToMergeQueueEvent","enqueuer":{"login":"someone"}}'
# removed <head> [reason] [group]
removed() {
  echo "{\"__typename\":\"RemovedFromMergeQueueEvent\",\"reason\":\"${2:-failed_checks}\",\"beforeCommit\":{\"oid\":\"${3:-group}\",\"parents\":{\"nodes\":[{\"oid\":\"main\"},{\"oid\":\"$1\"}]}}}"
}
# pr <state> <event>...: the pull request, whose head is "head", with its queue history.
pr() {
  state=$1
  shift
  nodes=''
  for n in "$@"; do nodes="$nodes${nodes:+,}$n"; done
  echo "{\"data\":{\"repository\":{\"pullRequest\":{\"id\":\"PR1\",\"state\":\"$state\",\"headRefOid\":\"head\",\"timelineItems\":{\"nodes\":[$nodes]}}}}}" >"$work/pr.json"
}

echo '{"login":"me"}' >"$work/user.json"
echo '{"workflow_runs":[{"id":77}]}' >"$work/group.json"
echo '{"data":{"repository":{"mergeQueue":{"entries":{"nodes":[{"headCommit":{"oid":"live"}},{"headCommit":null}]}}}}}' >"$work/queue.json"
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
jobs 1 8
check "a job still waiting for a runner has not failed" back
jobs 1 9
check "a job still running may yet be red" leave "still running"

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
pr OPEN "$added" "$(removed head)" "$added" "$(removed head)"
check "a second drop stops and says so" leave "#5: dropped twice"
pr OPEN "$added" "$(removed old)" "$added" "$(removed head)"
check "a drop of an earlier head does not count" back
pr OPEN "$added" "$(removed head)"
echo '{"workflow_runs":[]}' >"$work/group.json"
check "no run for the group" leave
echo '{"workflow_runs":[{"id":77}]}' >"$work/group.json"
rm "$work/jobs.json"
check "a job list that cannot be read" leave
[ "$status" != 0 ] || { echo "FAIL: an unreadable job list must exit non-zero"; failed=1; }

# Runs of replaced groups.
echo '{"workflow_runs":[{"id":1,"status":"queued","head_sha":"live"},{"id":2,"status":"in_progress","head_sha":"gone"},{"id":3,"status":"completed","head_sha":"gone"},{"id":4,"status":"queued","head_sha":"group"}]}' >"$work/runs.json"
jobs 1
run 5
[ "$(tr '\n' ' ' <"$work/cancelled")" = "2 4 " ] || { echo "FAIL: replaced groups' runs: $out"; failed=1; }
jobs 1 9
run 5
[ "$(tr '\n' ' ' <"$work/cancelled")" = "2 " ] || { echo "FAIL: an undecided group's run is left to finish: $out"; failed=1; }
rm "$work/queue.json"
run 5
[ ! -f "$work/cancelled" ] || { echo "FAIL: cancelled with an unreadable queue"; failed=1; }

[ "$failed" = 0 ] || exit 1
echo ok
