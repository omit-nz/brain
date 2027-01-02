#!/bin/sh
# Drives queue-proved.sh against a stand-in gh that answers from JSON through the script's own -q
# filters: a commit is proved only by the merge queue's own ci run of that very commit, and only for
# the job that passed there. Whatever cannot be read is not proved.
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
path='' filter=''
while [ $# -gt 0 ]; do
  case $1 in
    repos/*) path=$1 ;;
    -q) filter=$2; shift ;;
  esac
  shift
done
echo "$path" >>"$here/asked"
case $path in
  "repos/o/r/actions/workflows/ci.yml/runs?event=merge_group&head_sha=$ASKED_SHA&per_page=100")
    reply=$here/runs.json ;;
  "repos/o/r/actions/runs/7/jobs?filter=all&per_page=100") reply=$here/jobs.json ;;
  "repos/o/r/actions/runs/8/jobs?filter=all&per_page=100") reply=$here/jobs8.json ;;
  *) exit 1 ;;
esac
jq -r "$filter" "$reply"
STUB
chmod +x "$work/gh"

sha=1111111111111111111111111111111111111111
# run <id> <jq edit>: a queue run of the commit, changed in one place.
run() {
  jq -nc --arg sha "$sha" --argjson id "$1" '{id: $id, event: "merge_group", head_sha: $sha,
    path: ".github/workflows/ci.yml", head_branch: "gh-readonly-queue/main/pr-1-2",
    head_repository: {full_name: "o/r"}} | '"$2"
}
runs() { printf '%s\n' "$@" | jq -s '{total_count: length, workflow_runs: .}' >"$work/runs.json"; }
# jobs <macOS conclusion> <Linux conclusion>: one attempt, with every Linux job ending alike.
jobs() {
  jq -n --arg first "$first" --arg mac "$1" --arg linux "$2" '{jobs: [{name: $first, conclusion: $mac},
    ({name: ("lint (ubuntu-24.04)", "linux-build", "linux-shard (\(1, 2, 3))", "upgrade", "test (ubuntu-24.04)"),
      conclusion: $linux}), {name: "meet", conclusion: "failure"}]}
    | .jobs[] |= (.runner_name = "r" | .steps = [{name: "Set up job"}]) | .total_count = (.jobs | length)'
}
# linux <jq edit>: a queue run whose Linux jobs all passed, its list of jobs changed by the edit.
linux() { jobs failure success | jq ".jobs |= ($1) | .total_count = (.jobs | length)" >"$work/jobs.json"; }
# attempts <conclusion:runner[:steps]>...: every attempt at the first macOS job, a runner left empty if it never got
# one, and null with no colon either. An attempt ran a step if it had a runner or its steps are named.
attempts() {
  printf '%s\n' "$@" | jq -R --arg first "$first" 'split(":") | {name: $first, conclusion: .[0], runner_name: .[1],
    steps: [if (.[1] // "") + (.[2] // "") == "" then empty else {name: "Set up job", conclusion: .[0]} end]}' |
    jq -s '{total_count: length, jobs: .}' >"$work/jobs.json"
}
# check <name> <true|false> [job] [sha] [repository]
check() {
  got=$(PATH="$work:$PATH" ASKED_SHA=$sha GITHUB_REPOSITORY="${5-o/r}" \
    "$here/queue-proved.sh" "${4-$sha}" "${3-test (macos-15)}" 2>/dev/null) || got="exit $?"
  [ "$got" = "$2" ] || { echo "FAIL: $1: expected $2, got $got"; failed=1; }
}

jobs success failure >"$work/jobs.json"
jobs success success >"$work/jobs8.json"
runs "$(run 7 .)"
check "the queue passed this job on this commit" true
check "the queue failed this job" false "test (ubuntu-24.04)"
check "a job the queue never ran" false "test (windows-2025)"
check "a part of a job's name" false test
check "a job's name read as a filter" false "x\" or .name == \"$first"
runs "$(run 7 .)" "$(run 8 .)"
check "one of two queue runs failed it" false "test (ubuntu-24.04)"
check "both queue runs passed it" true
runs "$(run 8 .)" "$(run 7 .)"
check "the queue run after a passed one failed it" false "test (ubuntu-24.04)"
runs "$(run 9 '.head_branch = null')" "$(run 7 .)"
check "a run with no branch beside the queue's own" true
mkdir "$work/names"
: >"$work/names/7"
runs "$(run '"[7]"' .)"
cd "$work/names"
check "a run id that matches a file's name" false
cd "$here"
runs "$(run '"7/x"' .)"
rm -f "$work/asked"
check "a run id that is not a number" false
! grep -q 7/x "$work/asked" || { echo "FAIL: GitHub was asked about a run that is no number"; failed=1; }
runs "$(run 7 .)"
jq '.total_count = 101' "$work/runs.json" >"$work/more" && mv "$work/more" "$work/runs.json"
check "more queue runs than one page holds" false
runs
check "the queue never saw the commit" false
for edit in '.event = "pull_request"' '.event = "push"' '.head_sha = "2"' \
  '.path = ".github/workflows/other.yml"' '.head_branch = "main"' '.head_branch = "x/gh-readonly-queue/main/pr-1"' \
  '.head_repository.full_name = "fork/r"' '.head_repository = null' \
  '.head_branch = null'; do
  runs "$(run 7 "$edit")"
  check "a run that is not the queue's own: $edit" false
done
runs "$(run 7 .)"
for conclusion in skipped cancelled neutral ''; do
  jobs "$conclusion" success >"$work/jobs.json"
  check "a job that was '$conclusion'" false
done
jobs '' success | jq '.jobs[0].conclusion = null' >"$work/jobs.json"
check "a job that has not finished" false
attempts failure:r success:r
check "a failure that a rerun turned green" false
attempts success:r failure:r
check "a pass that a rerun turned red" false
attempts cancelled:r success:r
check "an attempt cancelled while it ran, beside a pass" false
attempts cancelled: success:r
check "a rerun that passed after no runner was acquired" true
attempts cancelled success:r
check "a rerun that passed after an attempt whose runner is null" true
attempts failure: success:r
check "a rerun that passed after a lost runner was called a failure" true
attempts failure::ran success:r
check "a failed attempt with no runner's name that ran steps, beside a pass" false
attempts cancelled: cancelled:
check "a job that never got a runner" false
attempts success:r success:r
check "a pass carried into a rerun of another job" true
attempts success:r skipped:
check "a pass beside a skipped job of the same name" false
attempts success:r
jq '.jobs += [.jobs[0] | .conclusion = null | .runner_name = ""] | .total_count = 2' "$work/jobs.json" >"$work/more"
mv "$work/more" "$work/jobs.json"
check "a pass beside an attempt still waiting" false
# tries <jq edit>: one attempt whose first macOS job got no runner and whose second passed, changed by the edit.
tries() {
  jq -n --arg first "$first" --arg second "$second" --arg skipped "$second_skipped" '[{name: $first, conclusion: "cancelled", runner_name: "", steps: []},
    {name: $second, conclusion: "success", runner_name: "r", steps: [{name: "Set up job"}]},
    {name: "test (macos-15)", conclusion: "success", runner_name: "r", steps: [{name: "The macOS test passed"}]}]
    | '"$1"' | map(if .name == $second and .conclusion == "skipped" then .name = $skipped else . end)
    | {total_count: length, jobs: .}' >"$work/jobs.json"
}
tries .
check "the first macOS test never got a runner and the second passed" true
tries '.[0].runner_name = "r" | .[0].conclusion = "success" | .[1].conclusion = "skipped" | .[1].runner_name = "" | .[1].steps = []'
check "the first macOS test passed and the second was skipped" true
jq --arg second "$second" '.jobs[1].name = $second' "$work/jobs.json" >"$work/more" && mv "$work/more" "$work/jobs.json"
check "the first macOS test passed and the second was skipped under the name of one that started" true
tries '.[0].runner_name = "r" | .[0].conclusion = "failure" | .[1].conclusion = "skipped"'
check "the first macOS test failed, beside a check that passed" false
tries '.[0].runner_name = "r"'
check "the first macOS test was cancelled as it ran" false
tries '.[1].conclusion = "failure"'
check "the second macOS test failed, beside a check that passed" false
tries '.[1].conclusion = "cancelled" | .[1].runner_name = "" | .[1].steps = []'
check "neither macOS test got a runner" false
tries '.[1].conclusion = "skipped"'
check "the first macOS test never got a runner and the second was skipped" false
tries '.[1].conclusion = null'
check "the second macOS test has not finished" false
tries '[.[2]]'
check "the check over the two macOS tests alone" false
# test (ubuntu-24.04) only waits: the jobs behind it say whether Linux passed.
linux .
check "every Linux job passed" true "test (ubuntu-24.04)"
for job in "lint (ubuntu-24.04)" linux-build "linux-shard (1)" "linux-shard (2)" "linux-shard (3)" upgrade; do
  for conclusion in failure cancelled skipped neutral; do
    linux "map(if .name == \"$job\" then .conclusion = \"$conclusion\" else . end)"
    check "$job was $conclusion, beside a check that passed" false "test (ubuntu-24.04)"
  done
  linux "map(select(.name != \"$job\"))"
  check "$job is not in the run" false "test (ubuntu-24.04)"
  linux "map(if .name == \"$job\" then .conclusion = null else . end)"
  check "$job has not finished" false "test (ubuntu-24.04)"
  linux "map(if .name == \"$job\" then ., .conclusion = \"failure\" else . end)"
  check "$job failed once and passed on a rerun" false "test (ubuntu-24.04)"
  linux "map(if .name == \"$job\" then .conclusion = \"cancelled\" | .runner_name = \"\" | .steps = [] else . end)"
  check "$job never got a runner" false "test (ubuntu-24.04)"
  linux "map(if .name == \"$job\" then ., (.conclusion = \"cancelled\" | .runner_name = \"\" | .steps = []) else . end)"
  check "$job lost its runner and passed on a rerun" true "test (ubuntu-24.04)"
done
linux 'map(select(.name | startswith("linux-shard") | not)) + [{name: "linux-shard", conclusion: "skipped", steps: []}]'
check "the shards were skipped before there were three" false "test (ubuntu-24.04)"
linux '. + [{name: "test (ubuntu-24.04)", conclusion: "failure", runner_name: "r", steps: [{name: "Every Linux shard passed"}]}]'
check "the waiting check failed with a shard that lost its runner, and all passed on a rerun" true "test (ubuntu-24.04)"
linux 'map(select(.name == "test (ubuntu-24.04)"))'
check "the waiting check alone" false "test (ubuntu-24.04)"
jobs success success | jq '.total_count = 101' >"$work/jobs.json"
check "more jobs than one page holds" false
jobs success success >"$work/jobs.json"
rm -f "$work/asked"
check "no commit" false "test (macos-15)" ""
check "a short commit id" false "test (macos-15)" 1111111
check "a commit id that is not hex" false "test (macos-15)" "${sha%1}g"
check "no job" false ""
for repository in '' r o/ /r o/r/s 'o/r?x' 'o/r x' ../r o/.. ./r o/.; do
  check "a repository that is '$repository'" false "test (macos-15)" "$sha" "$repository"
done
[ ! -e "$work/asked" ] || { echo "FAIL: GitHub was asked about nothing in particular"; failed=1; }
rm "$work/jobs.json"
check "a job list that cannot be read" false
rm "$work/runs.json"
check "runs that cannot be read" false

[ "$failed" = 0 ] || exit 1
echo ok
