#!/bin/sh
# Drives queue-proved.sh against a stand-in gh that answers from JSON through the script's own -q
# filters: a commit is proved only by the merge queue's own ci run of that very commit, and only for
# the job that passed there. Whatever cannot be read is not proved.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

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
case $path in
  repos/o/r/actions/workflows/ci.yml/runs*) reply=$here/runs.json ;;
  repos/o/r/actions/runs/7/jobs*) reply=$here/jobs.json ;;
  repos/o/r/actions/runs/8/jobs*) reply=$here/jobs8.json ;;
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
runs() { printf '%s\n' "$@" | jq -s '{workflow_runs: .}' >"$work/runs.json"; }
jobs() {
  jq -n --arg mac "$1" --arg linux "$2" '{jobs: [{name: "test (macos-15)", conclusion: $mac},
    {name: "test (ubuntu-24.04)", conclusion: $linux}, {name: "meet", conclusion: "failure"}]}'
}
# check <name> <true|false> [job]
check() {
  got=$(PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/queue-proved.sh" "$sha" "${3-test (macos-15)}" 2>/dev/null) ||
    got="exit $?"
  [ "$got" = "$2" ] || { echo "FAIL: $1: expected $2, got $got"; failed=1; }
}

jobs success failure >"$work/jobs.json"
jobs success success >"$work/jobs8.json"
runs "$(run 7 .)"
check "the queue passed this job on this commit" true
check "the queue failed this job" false "test (ubuntu-24.04)"
check "a job the queue never ran" false "test (windows-2025)"
check "a part of a job's name" false test
check "no job named" false ""
runs "$(run 7 .)" "$(run 8 .)"
check "one of two queue runs failed it" false "test (ubuntu-24.04)"
check "both queue runs passed it" true
runs
check "the queue never saw the commit" false
for edit in '.event = "pull_request"' '.event = "push"' '.head_sha = "2"' \
  '.path = ".github/workflows/other.yml"' '.head_branch = "main"' '.head_branch = "x/gh-readonly-queue/main/pr-1"' \
  '.head_repository.full_name = "fork/r"' '.head_repository = null'; do
  runs "$(run 7 "$edit")"
  check "a run that is not the queue's own: $edit" false
done
runs "$(run 7 .)"
for conclusion in skipped cancelled neutral ''; do
  jobs "$conclusion" success >"$work/jobs.json"
  check "a job that was '$conclusion'" false
done
rm "$work/jobs.json"
check "a job list that cannot be read" false
rm "$work/runs.json"
check "runs that cannot be read" false

[ "$failed" = 0 ] || exit 1
echo ok
