#!/bin/sh
# Drives rerun-unacquired.sh against a stand-in gh that answers from JSON through the script's own -q
# filters: a run is rerun only when every job that is not green never got a runner, only while it is
# its branch's newest, only twice, and only while no other run holds or waits for a Mac.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
# A rerun fails while the refusals file counts down; what "later" and "later.jobs" hold appears on the first one.
if [ "$1" != api ]; then
  echo "$*" >>"$here/reran"
  [ ! -f "$here/later" ] || mv "$here/later" "$here/runs.json"
  [ ! -f "$here/later.jobs" ] || mv "$here/later.jobs" "$here/jobs.77"
  [ "$(wc -l <"$here/reran")" -gt "$(cat "$here/refusals" 2>/dev/null || echo 0)" ]
  exit
fi
path='' filter='' status='' branch=''
while [ $# -gt 0 ]; do
  case $1 in
    repos/*) path=$1 ;;
    -q) filter=$2; shift ;;
    status=*) status=${1#status=} ;;
    branch=*) branch=${1#branch=} ;;
  esac
  shift
done
case $path in
  */jobs*) id=${path%/jobs*}; reply=$here/jobs.${id##*/} ;;
  */annotations*) id=${path%/annotations}; reply=$here/said.${id##*/} ;;
  */workflows/ci.yml/runs)
    [ ! -f "$here/blind" ] || [ ! -f "$here/reran" ] || { rm "$here/blind"; exit 1; }
    jq --arg s "$status" --arg b "$branch" '.workflow_runs |= map(select(
      ($s == "" or .status == $s) and ($b == "" or .head_branch == $b)))' "$here/runs.json" | jq -r "$filter"
    exit ;;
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

# 1 and 2 lost their runner, 3 failed, 4 was cancelled unexplained, 5 ran and quotes the lost words.
job() {
  case $1 in
    1 | 2) echo "{\"id\":$1,\"status\":\"completed\",\"conclusion\":\"cancelled\",\"runner_name\":\"\"}" ;;
    3) echo '{"id":3,"status":"completed","conclusion":"failure","runner_name":"r"}' ;;
    4) echo '{"id":4,"status":"completed","conclusion":"cancelled","runner_name":""}' ;;
    5) echo '{"id":5,"status":"completed","conclusion":"failure","runner_name":"r"}' ;;
  esac
}
# jobs <run> <job id...>: those beside one green and one skipped.
jobs() {
  run=$1
  shift
  list='{"id":8,"status":"completed","conclusion":"success","runner_name":"r"},{"id":9,"status":"completed","conclusion":"skipped","runner_name":""}'
  for id in "$@"; do list="$list,$(job "$id")"; done
  echo "{\"jobs\":[$list]}" >"$work/jobs.$run"
}
# live <run> <status> <label>: a run with one job still to go on that runner.
live() {
  echo "{\"jobs\":[{\"id\":7,\"status\":\"$2\",\"conclusion\":null,\"runner_name\":\"\",\"labels\":[\"$3\"]}]}" >"$work/jobs.$1"
}
# run <id> [status] [conclusion] [attempt] [branch] [repo] [event] [age in seconds]
run() {
  jq -nc --argjson id "$1" --arg s "${2:-completed}" --arg c "${3:-cancelled}" --argjson a "${4:-1}" \
    --arg b "${5:-b}" --arg r "${6:-o/r}" --arg e "${7:-pull_request}" --argjson age "${8:-60}" \
    '{id: $id, status: $s, conclusion: $c, run_attempt: $a, head_branch: $b,
      head_repository: {full_name: $r}, event: $e, updated_at: (now - $age | floor | todate)}'
}
# listed <run json...>: every ci run, newest first.
listed() {
  printf '%s\n' "$@" | jq -s '{workflow_runs: .}' >"$work/runs.json"
}

# reruns <name> <run id, or none>
reruns() {
  rm -f "$work/reran"
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/rerun-unacquired.sh" >/dev/null 2>&1 || true
  got=none
  [ ! -f "$work/reran" ] || got=$(cat "$work/reran")
  want=none
  [ "$2" = none ] || want="run rerun $2 --failed -R o/r"
  [ "$got" = "$want" ] || { echo "FAIL: $1: expected $want, got $got"; failed=1; }
}

jobs 77 1 2
listed "$(run 77)"
reruns "every lost job lost its runner" 77
listed "$(run 77 completed failure 2)"
reruns "the second attempt still reruns" 77
listed "$(run 77 completed failure 3)"
reruns "the third attempt is the last" none
listed "$(run 77 completed success)"
reruns "a green run" none
listed "$(run 77 completed cancelled 1 b o/r merge_group)"
reruns "a merge queue run" none
listed "$(run 77 completed cancelled 1 b o/r pull_request 90000)"
reruns "a run a day old" none
listed "$(run 77)"
jobs 77 1 3
reruns "a real failure beside a lost job" none
jobs 77 3 1
reruns "a real failure first" none
jobs 77 1 4
reruns "a job cancelled with nothing said" none
jobs 77 5
reruns "a job that ran and quotes the lost words" none
rm "$work/jobs.77"
reruns "a job list that cannot be read" none

jobs 77 1
listed "$(run 90 completed success)" "$(run 77)"
reruns "a newer run of the branch, which a rerun would cancel" none
listed "$(run 90 completed success 1 b fork/r)" "$(run 77)"
reruns "a fork's newer run on a branch of the same name" 77

for status in queued in_progress; do
  live 90 queued macos-15
  listed "$(run 90 "$status" '' 1 other)" "$(run 77)"
  reruns "a $status run waiting for a Mac" none
  live 90 in_progress macos-15
  reruns "a $status run on a Mac" none
done
live 90 in_progress ubuntu-24.04
reruns "a running run with no Mac job to go" 77
live 90 completed macos-15
reruns "a running run whose Mac job is done" 77

jobs 66 1
listed "$(run 77 completed cancelled 1 b)" "$(run 66 completed cancelled 1 c)"
reruns "one at a time, the oldest first" 66
jobs 66 3
reruns "an older real failure does not hold up a lost run" 77

# GitHub answers a rerun with a 500 for minutes at a time.
# refused <name> <refusals> <calls> <exit>
refused() {
  echo "$2" >"$work/refusals"
  rm -f "$work/reran"
  status=0
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/rerun-unacquired.sh" >/dev/null 2>&1 || status=$?
  calls=$(($(wc -l <"$work/reran")))
  [ "$calls $status" = "$3 $4" ] || { echo "FAIL: $1: expected $3 calls and exit $4, got $calls and $status"; failed=1; }
}
listed "$(run 77)"
rm -f "$work/slept"
refused "a rerun refused twice is asked again" 2 3 0
[ "$(tr '\n' ' ' <"$work/slept")" = "60 60 " ] || { echo "FAIL: a minute between tries"; failed=1; }
touch "$work/blind"
refused "a lookup that fails once does not end the tries" 1 2 0
listed "$(run 77)"
listed_later=$(run 77 queued '' 2)
printf '%s\n' "$listed_later" | jq -s '{workflow_runs: .}' >"$work/later"
live 77 queued macos-15
mv "$work/jobs.77" "$work/later.jobs"
jobs 77 1
refused "a rerun that landed although it reported failure" 99 1 0
jobs 77 1
listed "$(run 77)"
refused "a rerun always refused gives up and goes red" 99 5 1
listed "$(run 90 completed success)" "$(run 77)"
mv "$work/runs.json" "$work/later"
listed "$(run 77)"
refused "a newer run that arrived between tries" 99 1 0

[ "$failed" = 0 ] || exit 1
echo ok
