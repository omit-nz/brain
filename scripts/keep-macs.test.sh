#!/bin/sh
# Drives keep-macs.sh against a stand-in gh that answers from JSON through the script's own -q filters:
# while the queue has an entry, a pull request's ci run still waiting for a macOS runner is cancelled
# and noted; once the queue is empty, the noted runs are rerun.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
if [ "$1" = run ]; then
  [ ! -f "$here/refuse.$3" ] || exit 1
  echo "$3" >>"$here/$2"
  exit
fi
path='' filter='' method=GET
shift
while [ $# -gt 0 ]; do
  case $1 in
    -q) filter=$2; shift ;;
    -X) method=$2; shift ;;
    -f | -F) shift ;;
    *) path=$1 ;;
  esac
  shift
done
if [ "$method" = DELETE ]; then echo "${path##*/}" >>"$here/deleted"; exit; fi
case $path in
  graphql) reply=$here/queue.json ;;
  */actions/artifacts*) reply=$here/artifacts.json ;;
  */workflows/ci.yml/runs\?event=pull_request\&per_page*) reply=$here/runs.json ;;
  */workflows/ci.yml/runs) reply=$here/newest.json ;;
  */jobs*) id=${path%/jobs*}; reply=$here/jobs.${id##*/} ;;
  */actions/runs/*) reply=$here/run.${path##*/} ;;
  *) exit 1 ;;
esac
[ -f "$reply" ] || exit 1
jq -r "$filter" "$reply"
STUB
chmod +x "$work/gh"

reset() { rm -f "$work"/cancel "$work"/rerun "$work"/deleted "$work"/out "$work"/jobs.* "$work"/run.* "$work"/refuse.*; }
queue() { echo "{\"data\":{\"repository\":{\"mergeQueue\":{\"entries\":{\"totalCount\":$1}}}}}" >"$work/queue.json"; }
# job <label> <status>
job() { echo "{\"status\":\"$2\",\"labels\":[\"$1\"]}"; }
# jobs <run> <job>...
jobs() {
  id=$1
  shift
  list=''
  for j in "$@"; do list="$list${list:+,}$j"; done
  echo "{\"jobs\":[$list]}" >"$work/jobs.$id"
}
# runs <id:status>...
runs() {
  list=''
  for r in "$@"; do list="$list${list:+,}{\"id\":${r%:*},\"status\":\"${r#*:}\"}"; done
  echo "{\"workflow_runs\":[$list]}" >"$work/runs.json"
}
# noted <name>...: the artifacts, numbered from 100.
noted() {
  list='' n=100
  for name in "$@"; do
    list="$list${list:+,}{\"id\":$n,\"name\":\"$name\",\"expired\":false}"
    n=$((n + 1))
  done
  echo "{\"artifacts\":[$list]}" >"$work/artifacts.json"
}
# run <id> <status> <conclusion> [event]
run() {
  echo "{\"id\":$1,\"status\":\"$2\",\"conclusion\":\"$3\",\"event\":\"${4:-pull_request}\",\"path\":\".github/workflows/ci.yml\",\"head_branch\":\"b\",\"head_repository\":{\"full_name\":\"o/r\"}}" >"$work/run.$1"
}
newest() { echo "{\"workflow_runs\":[{\"id\":$1,\"head_repository\":{\"full_name\":\"o/r\"}}]}" >"$work/newest.json"; }

# check <name> <status> <cancelled> <rerun> <deleted> <noted name>
check() {
  status=0
  : >"$work/out"
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r GITHUB_OUTPUT="$work/out" sh "$here/keep-macs.sh" >"$work/log" 2>&1 || status=$?
  got="$status|$(cat "$work/cancel" 2>/dev/null | xargs)|$(cat "$work/rerun" 2>/dev/null | xargs)|$(cat "$work/deleted" 2>/dev/null | xargs)|$(sed -n 's/^name=//p' "$work/out")"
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
runs 1:queued 2:in_progress 3:in_progress 4:queued 5:completed
jobs 1 "$(job ubuntu-24.04 in_progress)" "$(job macos-15 queued)"
jobs 2 "$(job macos-15 in_progress)" "$(job macos-26 queued)"
jobs 3 "$(job macos-15 completed)" "$(job macos-26 queued)"
jobs 4 "$(job ubuntu-24.04 queued)"
check "only a run waiting for a Mac and holding none is cancelled" 0 "1 3" "" "" keep-macs-1-3

reset
queue 1
runs 1:queued 3:queued
jobs 1 "$(job macos-15 queued)"
jobs 3 "$(job macos-15 queued)"
: >"$work/refuse.1"
check "a refused cancel is not noted and the next run is still cancelled" 1 "3" "" "" keep-macs-3

reset
queue 1
runs 3:queued 1:queued
jobs 1 "$(job macos-15 queued)"
check "a run whose jobs cannot be read does not stop the others" 1 "1" "" "" keep-macs-1

reset
queue 1
noted keep-macs-1
run 1 completed cancelled
newest 1
runs
check "nothing is rerun while the queue has an entry" 0 "" "" "" ""

reset
queue 0
noted keep-macs-1-3 something-else
run 1 completed cancelled
run 3 completed cancelled
newest 1
check "an empty queue reruns what is still its branch's newest, and drops the note" 0 "" "1" "100" ""

reset
queue 0
noted keep-macs-1
run 1 in_progress ""
check "a run still being cancelled keeps its note" 0 "" "" "" ""

reset
queue 0
noted keep-macs-1 keep-macs-3
run 1 completed cancelled
run 3 completed success
newest 1
: >"$work/refuse.1"
check "a refused rerun keeps its note and fails" 1 "" "" "101" ""

reset
queue 0
noted keep-macs-7-x
run 7 completed cancelled push
newest 7
check "a note cannot rerun anything but a pull request's ci run" 0 "" "" "100" ""

exit "$failed"
