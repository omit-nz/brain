#!/bin/sh
# Drives rerun-unacquired.sh against a stand-in gh that answers from JSON through the script's own -q
# filters: a run is rerun only when every job that is not green never got a runner, only while it is
# its branch's newest, only twice, and only while no other run holds or waits for a Mac.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
# shellcheck source=scripts/ci-names.sh
. "$here/ci-names.sh"
first=$(ci_name mac-first) second=$(ci_name mac-second)
second_skipped=$(ci_name mac-second skipped)

cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
echo "$*" >>"$here/calls"
# A call whose words match the broken file fails.
[ ! -f "$here/broken" ] || case $* in *"$(cat "$here/broken")"*) exit 1 ;; esac
# A rerun fails while the refusals file counts down; what "later", "later.jobs", "later.closed" and
# "later.broken" hold appears on the first one. A run named in "stuck" is always refused.
if [ "$1" != api ]; then
  echo "$*" >>"$here/reran"
  [ ! -f "$here/later" ] || mv "$here/later" "$here/runs.json"
  [ ! -f "$here/later.jobs" ] || mv "$here/later.jobs" "$here/jobs.77"
  [ ! -f "$here/later.closed" ] || mv "$here/later.closed" "$here/closed"
  [ ! -f "$here/later.broken" ] || mv "$here/later.broken" "$here/broken"
  [ ! -f "$here/stuck" ] || [ "$3" != "$(cat "$here/stuck")" ] || exit 1
  [ "$(wc -l <"$here/reran")" -gt "$(cat "$here/refusals" 2>/dev/null || echo 0)" ]
  exit
fi
path='' filter='' status='' branch='' event='' created='' head='' get='' fields='' paged=''
while [ $# -gt 0 ]; do
  case $1 in
    repos/*) path=$1 ;;
    -q) filter=$2; shift ;;
    -X) get=$2; shift ;;
    -f) fields=1 ;;
    --paginate) paged=1 ;;
    status=*) status=${1#status=} ;;
    branch=*) branch=${1#branch=} ;;
    event=*) event=${1#event=} ;;
    created=*) created=${1#created=>=} ;;
    head=*) head=${1#head=} ;;
  esac
  shift
done
# gh posts whatever carries a field unless told to get.
[ -z "$fields" ] || [ "$get" = GET ] || exit 1
listing() {
  jq -s --arg s "$status" --arg b "$branch" --arg e "$event" --arg c "$created" '
    {workflow_runs: [.[].workflow_runs[] | select(($s == "" or .status == $s) and ($b == "" or .head_branch == $b)
      and ($e == "" or .event == $e) and ($c == "" or .created_at >= $c))]}' "$@" | jq -r "$filter"
}
case $path in
  */jobs\?filter=all*)
    # A run with many attempts holds more than a page of jobs.
    [ -n "$paged" ] || exit 1
    id=${path%/jobs*}; reply=$here/all.${id##*/} ;;
  */jobs*) id=${path%/jobs*}; reply=$here/jobs.${id##*/} ;;
  */annotations*) id=${path%/annotations}; reply=$here/said.${id##*/} ;;
  */workflows/ci.yml/runs)
    # One page holds a day only if the script asks for the rest.
    [ -z "$created" ] || [ -n "$paged" ] || exit 1
    listing "$here/runs.json"; exit ;;
  */actions/runs) listing "$here/runs.json" "$here/other.json"; exit ;;
  */pulls)
    pulls='[{"draft":false}]'
    ! grep -qx "$head" "$here/drafts" 2>/dev/null || pulls='[{"draft":true}]'
    ! grep -qx "$head" "$here/closed" 2>/dev/null || pulls='[]'
    echo "$pulls" | jq -r "$filter"; exit ;;
  *) exit 1 ;;
esac
jq -r "$filter" "$reply"
STUB
# What "late" holds appears after the fifth sleep: a rerun that lands after the last try.
cat >"$work/sleep" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
echo "$1" >>"$here/slept"
[ ! -f "$here/late" ] || [ "$(wc -l <"$here/slept")" -lt 5 ] || mv "$here/late" "$here/runs.json"
STUB
chmod +x "$work/gh" "$work/sleep"

lost='The job was not acquired by Runner of type hosted even after multiple attempts'
printf '[{"message":"%s"}]' "$lost" >"$work/said.1"
printf '[{"message":"Due to capacity constraints, expect longer queues."},{"message":"%s"}]' "$lost" >"$work/said.2"
echo '[{"message":"Process completed with exit code 101."}]' >"$work/said.3"
echo '[]' >"$work/said.4"
printf '[{"message":"%s"}]' "$lost" >"$work/said.5"
printf '[{"message":"%s"}]' "$lost" >"$work/said.6"
printf '[{"message":"%s"}]' "$lost" >"$work/said.7"
printf '[{"message":"%s"}]' "$lost" >"$work/said.12"
printf '[{"message":"%s"}]' "$lost" >"$work/said.13"
printf '[{"message":"%s"}]' "$lost" >"$work/said.16"
printf '[{"message":"%s"}]' "$lost" >"$work/said.17"
echo '[]' >"$work/said.18"
for id in 20 22 26; do printf '[{"message":"%s"}]' "$lost" >"$work/said.$id"; done

# 1, 2, 6, 7, 12, 13, 16 and 17 lost their runner, 3 failed, 4 was cancelled unexplained, 5 ran and quotes the lost words.
# 18 and 19 carry the waiting check's step: 18 had no runner and was cancelled unexplained, 19 is another job.
# macOS: 20 is a first test that lost its runner and 27 one that failed, 21 is a second that passed, 22 one that lost
# its runner, 23 one that failed and 28 one that was skipped, 24 is the check over them, 26 that check when it lost
# its runner itself, 25 an older branch's macOS tests, which failed. 29 and 30 are first tests that ran a step with
# no runner's name, and 31 one that timed out with neither. 32 is a first test that lost its runner and ended failed.
job() {
  case $1 in
    1 | 2) echo "{\"id\":$1,\"status\":\"completed\",\"conclusion\":\"cancelled\",\"runner_name\":\"\"}" ;;
    3) echo '{"id":3,"status":"completed","conclusion":"failure","runner_name":"r"}' ;;
    12) echo '{"id":12,"status":"completed","conclusion":"cancelled","runner_name":null}' ;;
    13) echo '{"id":13,"status":"completed","name":"pkg","conclusion":"cancelled","runner_name":null,"labels":["ubuntu-24.04"]}' ;;
    4) echo '{"id":4,"status":"completed","conclusion":"cancelled","runner_name":""}' ;;
    5) echo '{"id":5,"status":"completed","conclusion":"failure","runner_name":"r"}' ;;
    6) echo '{"id":6,"status":"completed","conclusion":"failure","runner_name":""}' ;;
    7) echo '{"id":7,"status":"completed","name":"pkg","conclusion":"cancelled","runner_name":"","labels":["ubuntu-24.04"]}' ;;
    10) echo '{"id":10,"status":"completed","name":"pkg","conclusion":"failure","runner_name":"r","labels":["macos-15"]}' ;;
    11) echo '{"id":11,"status":"completed","name":"pkg","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"]}' ;;
    14) echo '{"id":14,"status":"completed","name":"test (ubuntu-24.04)","conclusion":"failure","runner_name":"r","steps":[{"name":"Set up job"},{"name":"Every Linux shard passed"}]}' ;;
    15) echo '{"id":15,"status":"completed","name":"test (ubuntu-24.04)","conclusion":"failure","runner_name":"r","steps":[{"name":"Set up job"},{"name":"Toolchain"}]}' ;;
    16) echo '{"id":16,"status":"completed","name":"test (ubuntu-24.04)","conclusion":"cancelled","runner_name":"","steps":[]}' ;;
    18) echo '{"id":18,"status":"completed","name":"test (ubuntu-24.04)","conclusion":"cancelled","runner_name":"","steps":[{"name":"Every Linux shard passed"}]}' ;;
    19) echo '{"id":19,"status":"completed","name":"another","conclusion":"failure","runner_name":"r","steps":[{"name":"Every Linux shard passed"}]}' ;;
    20) echo "{\"id\":20,\"status\":\"completed\",\"name\":\"$first\",\"conclusion\":\"cancelled\",\"runner_name\":\"\",\"labels\":[\"macos-15\"],\"steps\":[]}" ;;
    21) echo "{\"id\":21,\"status\":\"completed\",\"name\":\"$second\",\"conclusion\":\"success\",\"runner_name\":\"r\",\"labels\":[\"macos-15\"]}" ;;
    22) echo "{\"id\":22,\"status\":\"completed\",\"name\":\"$second\",\"conclusion\":\"cancelled\",\"runner_name\":\"\",\"labels\":[\"macos-15\"],\"steps\":[]}" ;;
    23) echo "{\"id\":23,\"status\":\"completed\",\"name\":\"$second\",\"conclusion\":\"failure\",\"runner_name\":\"r\",\"labels\":[\"macos-15\"]}" ;;
    24) echo '{"id":24,"status":"completed","name":"test (macos-15)","conclusion":"failure","runner_name":"r","labels":["ubuntu-24.04"],"steps":[{"name":"Set up job"},{"name":"The macOS test passed"}]}' ;;
    25) echo '{"id":25,"status":"completed","name":"test (macos-15)","conclusion":"failure","runner_name":"r","labels":["macos-15"],"steps":[{"name":"Set up job"},{"name":"Toolchain"}]}' ;;
    26) echo '{"id":26,"status":"completed","name":"test (macos-15)","conclusion":"cancelled","runner_name":"","labels":["ubuntu-24.04"],"steps":[]}' ;;
    27) echo "{\"id\":27,\"status\":\"completed\",\"name\":\"$first\",\"conclusion\":\"failure\",\"runner_name\":\"r\",\"labels\":[\"macos-15\"]}" ;;
    28) echo "{\"id\":28,\"status\":\"completed\",\"name\":\"$second_skipped\",\"conclusion\":\"skipped\",\"runner_name\":\"\",\"labels\":[],\"steps\":[]}" ;;
    29) echo "{\"id\":29,\"status\":\"completed\",\"name\":\"$first\",\"conclusion\":\"cancelled\",\"runner_name\":\"\",\"labels\":[\"macos-15\"],\"steps\":[{\"name\":\"Set up job\"}]}" ;;
    30) echo "{\"id\":30,\"status\":\"completed\",\"name\":\"$first\",\"conclusion\":\"failure\",\"runner_name\":\"\",\"labels\":[\"macos-15\"],\"steps\":[{\"name\":\"Set up job\"}]}" ;;
    31) echo "{\"id\":31,\"status\":\"completed\",\"name\":\"$first\",\"conclusion\":\"timed_out\",\"runner_name\":\"\",\"labels\":[\"macos-15\"],\"steps\":[]}" ;;
    32) echo "{\"id\":32,\"status\":\"completed\",\"name\":\"$first\",\"conclusion\":\"failure\",\"runner_name\":\"\",\"labels\":[\"macos-15\"],\"steps\":[]}" ;;
    17) echo '{"id":17,"status":"completed","name":"test (ubuntu-24.04)","conclusion":"cancelled","runner_name":null,"steps":[]}' ;;
  esac
}
# jobs <run> <job id...>: those beside one green and one skipped.
jobs() {
  of=$1
  shift
  list='{"id":8,"status":"completed","conclusion":"success","runner_name":"r"},{"id":9,"status":"completed","conclusion":"skipped","runner_name":""}'
  for id in "$@"; do list="$list,$(job "$id")"; done
  echo "{\"jobs\":[$list]}" >"$work/jobs.$of"
}
# history <run> <attempt:job id>...: every unsuccessful job of every attempt.
history() {
  of=$1
  shift
  list=''
  for h in "$@"; do list="$list${list:+,}$(job "${h#*:}" | jq -c --argjson a "${h%:*}" '. + {run_attempt: $a}')"; done
  echo "{\"jobs\":[$list]}" >"$work/all.$of"
}
# live <run> <status> <label>: a run with one job still to go on that runner.
live() {
  echo "{\"jobs\":[{\"id\":7,\"status\":\"$2\",\"conclusion\":null,\"runner_name\":null,\"labels\":[\"$3\"]}]}" >"$work/jobs.$1"
}
# ci_run <id> [status] [conclusion] [attempt] [branch] [repo] [event] [age in seconds]
ci_run() {
  jq -nc --argjson id "$1" --arg s "${2:-completed}" --arg c "${3:-cancelled}" --argjson a "${4:-1}" \
    --arg b "${5:-b}" --arg r "${6:-o/r}" --arg e "${7:-pull_request}" --argjson age "${8:-60}" \
    '{id: $id, status: $s, conclusion: $c, run_attempt: $a, head_branch: $b,
      head_repository: {full_name: $r}, event: $e, created_at: (now - $age | floor | todate)}'
}
# release_run <id> <status>: a run of the release workflow.
release_run() { ci_run "$1" "$2" '' 1 v1 o/r push | jq -c '.path = ".github/workflows/release.yml"'; }
# listed <run json...>: every ci run, newest first. others: the runs of other workflows.
listed() { printf '%s\n' "$@" | jq -s '{workflow_runs: .}' >"$work/runs.json"; }
others() { printf '%s\n' "$@" | jq -s '{workflow_runs: .}' >"$work/other.json"; }
others

# ask: one run of the script; sets got (the reruns asked) and status.
ask() {
  rm -f "$work/reran" "$work/calls" "$work/slept"
  status=0
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/rerun-unacquired.sh" >/dev/null 2>&1 || status=$?
  got=''
  [ ! -f "$work/reran" ] || got=$(sed -e 's/^run rerun \([0-9]*\) --failed -R o\/r$/\1/' \
    -e 's/^run rerun --job \([0-9]*\) -R o\/r$/job-\1/' "$work/reran" | tr '\n' ' ')
  got=${got% }
}
# reruns <name> <run id, job-<job id> for one job alone, or none> [exit]
reruns() {
  ask
  [ "${got:-none} $status" = "$2 ${3:-0}" ] || { echo "FAIL: $1: expected $2 and exit ${3:-0}, got ${got:-none} and $status"; failed=1; }
}

jobs 77 1 2
listed "$(ci_run 77)"
reruns "every lost job lost its runner" 77
listed "$(ci_run 77 completed failure 2)"
reruns "the second attempt still reruns" 77
listed "$(ci_run 77 completed failure 3)"
history 77 1:1 2:1 3:1
reruns "the third lost runner is the last" none
history 77 1:1 1:11 2:1 2:11 3:1 3:11
reruns "pkg reports do not hide the losses" none
history 77 1:1 1:14 2:1 2:14 3:1 3:14
reruns "waiting checks do not hide the losses" none
history 77 1:4 2:4 3:1
reruns "attempts that someone cancelled spend no rerun" 77
history 77 1:1 1:2 2:4 3:1
reruns "two jobs lost in one attempt are one loss" 77
history 77 1:1 1:4 2:1 3:1
reruns "an attempt that lost a runner and was then cancelled spends no rerun" 77
history 77 1:6 2:6 3:6
reruns "a lost job spends a rerun however it is concluded" none
listed "$(ci_run 77 completed failure 4)"
history 77 1:4 2:1 3:1 4:1
reruns "a cancelled attempt does not hide the losses beside it" none
listed "$(ci_run 77 completed failure 3)"
history 77 1:6 2:4 3:1
echo check-runs/6/ >"$work/broken"
reruns "an earlier attempt whose lost job cannot be read" none 1
rm "$work/broken" "$work/all.77"
reruns "a history that cannot be read" none 1
listed "$(ci_run 77 completed success)"
reruns "a green run" none
listed "$(ci_run 77 completed cancelled 1 b o/r merge_group)"
reruns "a merge queue run" none
listed "$(ci_run 77 completed cancelled 1 b o/r pull_request 90000)"
reruns "a run made over a day ago" none
listed "$(ci_run 77)"
jobs 77 1 3
reruns "a real failure beside a lost job" none
jobs 77 3 1
reruns "a real failure first" none
jobs 77 1 4
reruns "a job cancelled with nothing said" none
jobs 77 5
reruns "a job that ran and quotes the lost words" none
# pkg only reports how the test matrix ended, so it goes red with a test job that lost its runner.
jobs 77 1 11
reruns "a lost job and the pkg report it turned red" 77
jobs 77 3 11
reruns "a real failure and its pkg report" none
jobs 77 11
reruns "the pkg report alone" none
# A branch from before the report still builds the package in pkg, so there its failure is its own.
jobs 77 1 10
reruns "a package build that failed beside a lost job" none
jobs 77 7
reruns "a pkg report that never got a runner itself" 77
jobs 77
reruns "no job ended badly" none
jobs 77 12
reruns "a lost job with a null runner name" 77
jobs 77 13
reruns "a lost pkg report with a null runner name" 77
# test (ubuntu-24.04) only waits for the Linux shards. On a branch from before them it is the tests.
jobs 77 14 1
reruns "a lost shard and the check that waits for it" 77
jobs 77 14 3
reruns "a failed shard and the check that waits for it" none
jobs 77 14
reruns "the waiting check alone" none
jobs 77 16
reruns "a waiting check that never got a runner itself" 77
jobs 77 17
reruns "a lost waiting check with a null runner name" 77
jobs 77 1 18
reruns "a waiting check with no runner is asked why, whatever steps it lists" none
jobs 77 1 19
reruns "another job with a step of that name" none
jobs 77 1 15
reruns "an older branch's Linux tests that failed beside a lost job" none
# test (macos-15) only waits for the two macOS tests. On a branch from before them it is the tests.
jobs 77 20 22 24 11
reruns "both macOS tests lost their runners" 77
jobs 77 20 21
reruns "a first macOS test that lost its runner, made good by the second" none
jobs 77 20 21 1
reruns "a macOS loss made good beside another lost job, which is rerun alone" job-1
jobs 77 20 23 24 11
reruns "a second macOS test that failed" none
jobs 77 27 28 24 11
reruns "a first macOS test that failed" none
jobs 77 20 28 24 11
reruns "a lost macOS test whose second try never came" 77
jobs 77 24
reruns "the check over the macOS tests alone" none
jobs 77 21 26
reruns "a check over the macOS tests that never got a runner itself is rerun alone" job-26
jobs 77 1 25
reruns "an older branch's macOS tests that failed beside a lost job" none
history 77 1:20 1:22 1:24 2:20 2:22 2:24 3:20 3:22 3:24
jobs 77 20 22 24
listed "$(ci_run 77 completed failure 3)"
reruns "two macOS losses in one attempt are one loss, and the third is the last" none
history 77 1:20 1:21 2:20 2:22 2:24 3:20 3:22 3:24
reruns "an attempt whose macOS loss was made good spends no rerun" 77
history 77 1:20 1:24 2:20 2:21 2:1 3:1
reruns "a macOS loss is not made good by a second try that passed in the next attempt" none
rm "$work/all.77"
listed "$(ci_run 77)"

# Run 52494727168, attempt 1, with GitHub's ids and times: mac-first and meet got no runner, all else was green.
# entry <id> <attempt> <name> <conclusion> <runner> <label> [completed]
entry() {
  jq -nc --argjson id "$1" --argjson a "$2" --arg n "$3" --arg c "$4" --arg r "$5" --arg l "$6" --arg e "${7:-10:20}" \
    '{id: $id, run_attempt: $a, name: $n, status: "completed", conclusion: $c, runner_name: $r, labels: [$l],
      completed_at: "2026-12-29T\($e):00Z", steps: (if $r == "" then [] else [{name: "Set up job"}] end)}'
}
# green <attempt> <id's first digits> <name>...: the Linux and Windows jobs of the run that passed.
green() {
  of=$1 digits=$2 n=100
  shift 2
  for name in "$@"; do
    n=$((n + 1))
    entry "$digits$n" "$of" "$name" success "r$n" ubuntu-24.04
  done
}
# made_good <attempt> <id's first digits>: what the run's green jobs are in that attempt.
made_good() {
  green "$1" "$2" changes linux-build semver "lint (ubuntu-24.04)" install-windows wasm gitleaks repo \
    "linux-shard (1)" "linux-shard (2)" "linux-shard (3)" "test (ubuntu-24.04)" mac-missed "test (macos-15)"
  entry "${2}200" "$1" "$second" success r macos-15 10:19
}
as_jobs() { jq -s '{jobs: .}'; }
meet=$(ci_name meet)
one=$({
  made_good 1 1
  entry 162401443272 1 "$first" cancelled '' macos-15 09:51
  entry 162401526844 1 "$meet" cancelled '' macos-26 09:52
})
windows_and_scripts=$(green 1 2 "test (windows-2025)" scripts pkg)
for id in 162401443272 162401526844 301 302 306 307 401 404 501; do printf '[{"message":"%s"}]' "$lost" >"$work/said.$id"; done
printf '%s\n' "$one" "$windows_and_scripts" | as_jobs >"$work/jobs.77"
reruns "a macOS loss made good beside a lost meet, which no required check needs" none

# The same run with a required job lost too. pkg reported it.
windows_lost=$({
  printf '%s\n' "$one"
  entry 301 1 "test (windows-2025)" cancelled '' windows-2025 09:53
  entry 303 1 pkg failure r ubuntu-24.04 10:20
})
printf '%s\n' "$windows_lost" "$(green 1 2 scripts)" | as_jobs >"$work/jobs.77"
reruns "a required job lost beside a macOS loss made good is rerun alone" job-301
# Two required jobs lost: one an ask.
two_lost=$(printf '%s\n' "$windows_lost" "$(entry 302 1 scripts cancelled '' ubuntu-24.04 09:54)")
printf '%s\n' "$two_lost" | as_jobs >"$work/jobs.77"
reruns "two required jobs lost beside a macOS loss made good are rerun one at a time" job-301
# What waits for another job is rerun after it, wherever GitHub lists it.
printf '%s\n' "$(entry 304 1 pkg cancelled '' ubuntu-24.04)" "$two_lost" | jq -c 'select(.id != 303)' | as_jobs >"$work/jobs.77"
echo "[{\"message\":\"$lost\"}]" >"$work/said.304"
reruns "a lost pkg waits for the lost job before it" job-301
printf '%s\n' "$(entry 306 1 "test (ubuntu-24.04)" cancelled '' ubuntu-24.04)" "$one" "$(entry 307 1 "linux-shard (1)" cancelled '' ubuntu-24.04)" |
  jq -c 'select((.name | IN("test (ubuntu-24.04)", "linux-shard (1)") | not) or .id == 306 or .id == 307)' | as_jobs >"$work/jobs.77"
reruns "a lost waiting check waits for the lost shard before it" job-307
printf '%s\n' "$one" "$(green 1 2 "test (windows-2025)" scripts)" "$(entry 304 1 pkg cancelled '' ubuntu-24.04)" | as_jobs >"$work/jobs.77"
reruns "a pkg that alone never got a runner is rerun alone" job-304
printf '%s\n' "$windows_lost" "$(entry 305 1 scripts failure r ubuntu-24.04)" | as_jobs >"$work/jobs.77"
reruns "a real failure beside a macOS loss made good" none

# The next attempt lists what was not rerun under new ids, with its end as it was and nothing said of it, as
# attempt 3 of run 52212048890 did.
copies() {
  made_good "$1" "$1"
  entry "${1}901" "$1" "$first" cancelled '' macos-15 09:51
  entry "${1}902" "$1" "$meet" cancelled '' macos-26 09:52
}
for id in 2901 2902 3901 3902 402 502; do echo '[]' >"$work/said.$id"; done
listed "$(ci_run 77 completed cancelled 2)"
printf '%s\n' "$two_lost" "$(copies 2)" "$(green 2 4 "test (windows-2025)")" >"$work/both"
{
  cat "$work/both"
  entry 402 2 scripts cancelled '' ubuntu-24.04 09:54
  entry 403 2 pkg success r ubuntu-24.04 11:00
} | as_jobs >"$work/all.77"
jq '.jobs |= map(select(.run_attempt == 2))' "$work/all.77" >"$work/jobs.77"
reruns "the lost job that was left is rerun in the next ask" job-402
echo filter=all >"$work/broken"
reruns "a job that is a copy whose first listing cannot be read" none 1
rm "$work/broken"
{
  cat "$work/both"
  entry 402 2 scripts success r ubuntu-24.04
} | as_jobs >"$work/all.77"
jq '.jobs |= map(select(.run_attempt == 2))' "$work/all.77" >"$work/jobs.77"
reruns "nothing is rerun once only meet is left" none
{
  printf '%s\n' "$windows_lost" "$(copies 2)"
  entry 401 2 "test (windows-2025)" cancelled '' windows-2025 11:00
} | as_jobs >"$work/all.77"
jq '.jobs |= map(select(.run_attempt == 2))' "$work/all.77" >"$work/jobs.77"
reruns "a job lost again when rerun alone is rerun once more" job-401
# At the third attempt the cap holds, counting an attempt whose losses are copies.
{
  printf '%s\n' "$two_lost" "$(copies 2)" "$(copies 3)" "$(green 2 4 "test (windows-2025)")" "$(green 3 5 "test (windows-2025)")"
  entry 402 2 scripts cancelled '' ubuntu-24.04 09:54
  entry 501 3 scripts cancelled '' ubuntu-24.04 11:30
} | as_jobs >"$work/all.77"
jq '.jobs |= map(select(.run_attempt == 3))' "$work/all.77" >"$work/jobs.77"
listed "$(ci_run 77 completed cancelled 3)"
reruns "two reruns of one job alone are the most a run gets" none
rm "$work/all.77" "$work/both"
listed "$(ci_run 77)"

jobs 77 1
echo o:b >"$work/closed"
reruns "a closed pull request" none
listed "$(ci_run 77 completed cancelled 1 b o/r push)"
reruns "a push has no pull request to close" 77
rm "$work/closed"
listed "$(ci_run 77)"
echo o:b >"$work/drafts"
reruns "a pull request moved back to draft" none
rm "$work/drafts"

jobs 77 1
listed "$(ci_run 90 completed success)" "$(ci_run 77)"
reruns "a newer run of the branch, which a rerun would cancel" none
[ "$(grep -c annotations "$work/calls" || true)" = 0 ] || { echo "FAIL: a superseded run is not read"; failed=1; }
listed "$(ci_run 90 completed success 1 b fork/r)" "$(ci_run 77)"
reruns "a fork's newer run on a branch of the same name" 77
listed "$(ci_run 90 completed success 1 b o/r push)" "$(ci_run 77)"
reruns "a newer run of another event on the branch" 77

for status_of in queued in_progress; do
  for label in macos-15 macos-26; do
    live 90 queued "$label"
    listed "$(ci_run 90 "$status_of" '' 1 other)" "$(ci_run 77)"
    reruns "a $status_of run waiting for $label" none
  done
done
[ "$(grep -c annotations "$work/calls" || true)" = 0 ] || { echo "FAIL: a held Mac ends the ask before any run is read"; failed=1; }
live 90 queued ubuntu-24.04
reruns "a running run with no Mac job to go" 77
live 90 completed macos-15
reruns "a running run whose Mac job is done" 77
jobs 90 20
reruns "a running run that lost its Mac and has not asked again yet" none
jobs 90 32
reruns "a running run that lost its Mac, ended failed and has not asked again yet" none
jobs 90 20 28
reruns "a running run whose second macOS test was skipped" 77
jobs 90 20 21
reruns "a running run whose second macOS test is done" 77
jobs 90 27
reruns "a running run whose first macOS test failed" 77
# mac-missed gives none of these a second try, so the run asks for no Mac again.
for id in 29 30 31; do
  jobs 90 "$id"
  reruns "a running run whose first macOS test gets no second try: job $id" 77
done
live 90 completed macos-15
listed "$(ci_run 90 pending '' 1 other)" "$(ci_run 77)"
reruns "a pending ci run, which has no job yet" none
listed "$(ci_run 77)"
# A run just asked for, or just rerun, lists no job yet, or only its last attempt's.
for status_of in requested queued; do
  echo '{"jobs":[]}' >"$work/jobs.90"
  listed "$(ci_run 90 "$status_of" '' 1 other)" "$(ci_run 77)"
  reruns "a $status_of ci run with no job listed" none
  live 90 completed macos-15
  reruns "a $status_of ci run that lists only finished jobs" none
done
listed "$(ci_run 77)"
# A job behind needs: is not listed until what it needs is done: here macos-sign, which waits for Windows.
for status_of in queued in_progress; do
  others "$(release_run 91 "$status_of")"
  echo '{"jobs":[{"id":7,"status":"completed","conclusion":"success","labels":["macos-15"]},{"id":6,"status":"in_progress","conclusion":null,"labels":["windows-2025"]}]}' >"$work/jobs.91"
  reruns "a $status_of release between its Mac jobs" none
done
others
live 90 completed macos-15
listed "$(ci_run 90 in_progress '' 1 gh-readonly-queue o/r merge_group)" "$(ci_run 77)"
reruns "a merge queue run still going, its Mac jobs done" none

jobs 66 1
listed "$(ci_run 77)" "$(ci_run 66 completed cancelled 1 c)"
reruns "one at a time, the oldest first" 66
jobs 66 3
reruns "an older real failure does not hold up a lost run" 77
listed "$(ci_run 90 completed success 1 c)" "$(ci_run 77)" "$(ci_run 66 completed cancelled 1 c)"
jobs 66 1
reruns "an older superseded run does not hold up a lost run" 77

# A read that fails never counts as a free Mac or a newest run, and it turns the ask red.
listed "$(ci_run 77)"
for word in status=pending status=requested status=queued status=in_progress created= annotations jobs /pulls event=pull_request; do
  echo "$word" >"$work/broken"
  reruns "$word cannot be read" none 1
done
live 90 queued macos-15
listed "$(ci_run 90 in_progress '' 1 other)" "$(ci_run 77)"
echo actions/runs/90/jobs >"$work/broken"
reruns "a running run's jobs cannot be read" none 1
jobs 66 1
listed "$(ci_run 77)" "$(ci_run 66 completed cancelled 1 c)"
echo actions/runs/66/jobs >"$work/broken"
reruns "an unreadable run does not hold up a lost run" 77 1
rm "$work/broken"

# GitHub answers a rerun with a 500 for minutes at a time.
# refused <name> <refusals> <reruns> <exit>
refused() {
  echo "$2" >"$work/refusals"
  ask
  [ "$got $status" = "$3 $4" ] || { echo "FAIL: $1: expected $3 and exit $4, got $got and $status"; failed=1; }
}
listed "$(ci_run 77)"
refused "a rerun refused twice is asked again" 2 "77 77 77" 0
[ "$(tr '\n' ' ' <"$work/slept")" = "60 60 " ] || { echo "FAIL: a minute between tries"; failed=1; }
refused "a rerun always refused gives up and goes red" 99 "77 77 77 77 77" 1

listed "$(ci_run 77)"
printf '%s\n' "$(ci_run 77 queued '' 2)" | jq -s '{workflow_runs: .}' >"$work/later"
live 77 queued macos-15
mv "$work/jobs.77" "$work/later.jobs"
jobs 77 1
refused "a rerun that landed although it reported failure" 99 77 0

# The new attempt has listed no job yet, so only its number says the rerun landed.
jobs 66 1
jobs 77 1
listed "$(ci_run 77)" "$(ci_run 66 completed cancelled 1 c)"
printf '%s\n' "$(ci_run 77)" "$(ci_run 66 completed cancelled 2 c)" | jq -s '{workflow_runs: .}' >"$work/later"
refused "a landed rerun with no job yet ends the ask" 99 66 0

jobs 77 1
listed "$(ci_run 77)"
printf '%s\n' "$(ci_run 90 completed success)" "$(ci_run 77)" | jq -s '{workflow_runs: .}' >"$work/later"
refused "a newer run that arrived between tries" 99 77 0

listed "$(ci_run 77)"
echo o:b >"$work/later.closed"
refused "a pull request closed between tries" 99 77 0
rm "$work/closed"

live 90 queued macos-15
printf '%s\n' "$(ci_run 90 queued '' 1 other)" "$(ci_run 77)" | jq -s '{workflow_runs: .}' >"$work/later"
refused "a Mac taken between tries ends the ask" 99 77 0

listed "$(ci_run 77)"
echo status=queued >"$work/later.broken"
refused "a Mac that cannot be read between tries is not free" 99 77 1
rm "$work/broken"

listed "$(ci_run 77)" "$(ci_run 66 completed cancelled 1 c)"
printf '%s\n' "$(ci_run 90 completed success 1 c)" "$(ci_run 77)" "$(ci_run 66 completed cancelled 1 c)" | jq -s '{workflow_runs: .}' >"$work/later"
echo 1 >"$work/refusals"
ask
[ "$got $status" = "66 77 0" ] || { echo "FAIL: a run superseded between tries gives way to the next: got $got and $status"; failed=1; }

rm "$work/refusals"
listed "$(ci_run 77)" "$(ci_run 66 completed cancelled 1 c)"
echo 66 >"$work/stuck"
reruns "a run GitHub always refuses does not block the next" "66 66 66 66 66 77" 1
printf '%s\n' "$(ci_run 77)" "$(ci_run 66 queued '' 2 c)" | jq -s '{workflow_runs: .}' >"$work/late"
reruns "a rerun that lands after the last try holds the next" "66 66 66 66 66" 1

[ "$failed" = 0 ] || exit 1
echo ok
