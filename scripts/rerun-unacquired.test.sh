#!/bin/sh
# Drives rerun-unacquired.sh against a stand-in gh that answers from JSON through the script's own -q
# filters: a run is rerun only when every job that is not green never got a runner, only while it is
# its branch's newest, and only twice.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
# A rerun fails while the refusals file counts down; a run named in "later" appears on the first one.
if [ "$1" != api ]; then
  echo "$*" >>"$here/reran"
  [ ! -f "$here/later" ] || mv "$here/later" "$here/runs.json"
  [ "$(wc -l <"$here/reran")" -gt "$(cat "$here/refusals" 2>/dev/null || echo 0)" ]
  exit
fi
path='' filter='' asked=''
while [ $# -gt 0 ]; do
  case $1 in
    repos/*) path=$1 ;;
    -q) filter=$2; shift ;;
    *) asked="$asked $1" ;;
  esac
  shift
done
case $path in
  */jobs*) reply=$here/jobs.json ;;
  */annotations*) id=${path%/annotations}; reply=$here/said.${id##*/} ;;
  */workflows/ci.yml/runs)
    for want in "-X GET" "-f event=$(jq -r .event "$here/run.json")" "-f branch=b"; do
      case $asked in *"$want"*) ;; *) exit 1 ;; esac
    done
    [ ! -f "$here/blind" ] || [ ! -f "$here/reran" ] || { rm "$here/blind"; exit 1; }
    reply=$here/runs.json ;;
  */actions/runs/77) reply=$here/run.json ;;
  *) exit 1 ;;
esac
jq -r "$filter" "$reply"
STUB
cat >"$work/sleep" <<'STUB'
#!/bin/sh
echo "$1" >>"$(dirname "$0")/slept"
STUB
chmod +x "$work/gh" "$work/sleep"

lost='The job was not acquired by Runner of type hosted even after multiple attempts'
printf '[{"message":"%s"}]' "$lost" >"$work/said.1"
printf '[{"message":"Due to capacity constraints, expect longer queues."},{"message":"%s"}]' "$lost" >"$work/said.2"
echo '[{"message":"Process completed with exit code 101."}]' >"$work/said.3"
echo '[]' >"$work/said.4"
printf '[{"message":"%s"}]' "$lost" >"$work/said.5"
printf '[{"message":"%s"}]' "$lost" >"$work/said.7"

# 1 and 2 lost their runner, 3 failed, 4 was cancelled unexplained, 5 ran and quotes the lost words.
job() {
  case $1 in
    1 | 2) echo "{\"id\":$1,\"conclusion\":\"cancelled\",\"runner_name\":\"\"}" ;;
    3) echo '{"id":3,"conclusion":"failure","runner_name":"r"}' ;;
    4) echo '{"id":4,"conclusion":"cancelled","runner_name":""}' ;;
    5) echo '{"id":5,"conclusion":"failure","runner_name":"r"}' ;;
    6) echo '{"id":6,"name":"pkg","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"]}' ;;
    7) echo '{"id":7,"name":"pkg","conclusion":"cancelled","runner_name":""}' ;;
    10) echo '{"id":10,"name":"pkg","conclusion":"failure","runner_name":"r","labels":["macos-15"]}' ;;
    11) echo '{"id":11,"name":"test (ubuntu-24.04)","conclusion":"failure","runner_name":"r","steps":[{"name":"Set up job"},{"name":"Every Linux shard passed"}]}' ;;
    12) echo '{"id":12,"name":"test (ubuntu-24.04)","conclusion":"failure","runner_name":"r","steps":[{"name":"Set up job"},{"name":"Toolchain"}]}' ;;
  esac
}
echo '{"event":"pull_request","head_branch":"b","head_repository":{"full_name":"o/r"}}' >"$work/run.json"
# newest <id> <repo>...: the branch's runs, newest first.
newest() {
  list=''
  while [ $# -gt 0 ]; do
    list="$list${list:+,}{\"id\":$1,\"run_attempt\":1,\"head_repository\":{\"full_name\":\"$2\"}}"
    shift 2
  done
  echo "{\"workflow_runs\":[$list]}" >"$work/runs.json"
}

# check <name> <attempt> <rerun|leave> <job id...>: the jobs beside one green and one skipped.
check() {
  name=$1 attempt=$2 want=$3
  shift 3
  list='{"id":8,"conclusion":"success","runner_name":"r"},{"id":9,"conclusion":"skipped","runner_name":""}'
  for id in "$@"; do list="$list,$(job "$id")"; done
  echo "{\"jobs\":[$list]}" >"$work/jobs.json"
  rm -f "$work/reran"
  jq --argjson at "$attempt" '.workflow_runs[].run_attempt = $at' "$work/runs.json" >"$work/at.json"
  mv "$work/at.json" "$work/runs.json"
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/rerun-unacquired.sh" 77 "$attempt" >/dev/null 2>&1 || true
  got=leave
  [ ! -f "$work/reran" ] || got=$(cat "$work/reran")
  [ "$want" = leave ] || want='run rerun 77 --failed -R o/r'
  [ "$got" = "$want" ] || { echo "FAIL: $name: expected $want, got $got"; failed=1; }
}

newest 77 o/r 70 o/r
check "every lost job lost its runner" 1 rerun 1 2
check "the second attempt still reruns" 2 rerun 1
check "the third attempt is the last" 3 leave 1
check "a real failure beside a lost job" 1 leave 1 3
check "a real failure first" 1 leave 3 1
check "a job cancelled with nothing said" 1 leave 1 4
check "a job that ran and quotes the lost words" 1 leave 5
check "a green run" 1 leave
# pkg only reports how the test matrix ended, so it goes red with a test job that lost its runner.
check "a lost job and the pkg report it turned red" 1 rerun 1 6
check "a real failure and its pkg report" 1 leave 3 6
check "the pkg report alone" 1 leave 6
# A branch from before the report still builds the package in pkg, so there its failure is its own.
check "a package build that failed beside a lost job" 1 leave 1 10
check "a pkg report that never got a runner itself" 1 rerun 7
# test (ubuntu-24.04) only waits for the Linux shards. On a branch from before them it is the tests.
check "a lost shard and the check that waits for it" 1 rerun 11 1
check "a failed shard and the check that waits for it" 1 leave 11 3
check "the waiting check alone" 1 leave 11
check "an older branch's Linux tests that failed beside a lost job" 1 leave 1 12
newest 90 o/r 77 o/r
check "a newer run of the branch, which a rerun would cancel" 1 leave 1
newest 90 fork/r 77 o/r
check "a fork's newer run on a branch of the same name" 1 rerun 1
newest 77 o/r
rm "$work/jobs.json"
rm -f "$work/reran"
PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/rerun-unacquired.sh" 77 1 >/dev/null 2>&1 || true
[ ! -f "$work/reran" ] || { echo "FAIL: a job list that cannot be read"; failed=1; }
# The queue drops the entry before a rerun could land, so its runs are left to it.
echo '{"event":"merge_group","head_branch":"b","head_repository":{"full_name":"o/r"}}' >"$work/run.json"
check "a merge queue run" 1 leave 1
rm "$work/run.json"
check "a run that cannot be read" 1 leave 1

# GitHub answers a rerun with a 500 for minutes at a time.
echo '{"event":"pull_request","head_branch":"b","head_repository":{"full_name":"o/r"}}' >"$work/run.json"
echo '{"jobs":[{"id":1,"conclusion":"cancelled","runner_name":""}]}' >"$work/jobs.json"
# refused <name> <refusals> <calls> <exit>
refused() {
  echo "$2" >"$work/refusals"
  rm -f "$work/reran"
  status=0
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/rerun-unacquired.sh" 77 1 >/dev/null 2>&1 || status=$?
  calls=$(($(wc -l <"$work/reran")))
  [ "$calls $status" = "$3 $4" ] || { echo "FAIL: $1: expected $3 calls and exit $4, got $calls and $status"; failed=1; }
}
newest 77 o/r
rm -f "$work/slept"
refused "a rerun refused twice is asked again" 2 3 0
[ "$(tr '\n' ' ' <"$work/slept")" = "60 60 " ] || { echo "FAIL: a minute between tries"; failed=1; }
touch "$work/blind"
refused "a lookup that fails once does not end the tries" 1 2 0
newest 77 o/r
jq '.workflow_runs[].run_attempt = 2' "$work/runs.json" >"$work/later"
refused "a rerun that landed although it reported failure" 99 1 0
newest 77 o/r
refused "a rerun always refused gives up and goes red" 99 5 1
newest 90 o/r 77 o/r
mv "$work/runs.json" "$work/later"
newest 77 o/r
refused "a newer run that arrived between tries" 99 1 0

[ "$failed" = 0 ] || exit 1
echo ok
