#!/usr/bin/env bash
# The merge queue waits for the main ruleset's nine checks on its merged result: ci must run on
# merge_group, and no required job may be skipped there or it never reports and the queue hangs.
set -euo pipefail
cd "$(dirname "$0")/.."
ci=${CI_YML:-.github/workflows/ci.yml}

grep -qx '  pull_request:' "$ci" || { echo "ci.yml does not run on pull_request" >&2; exit 1; }
grep -qx '  merge_group:' "$ci" || { echo "ci.yml does not run on merge_group" >&2; exit 1; }

# A push to the queue's branch must not share a group with its merge_group run, or one cancels the other.
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
grep -qF 'group: ci-${{ github.event_name }}-${{ github.ref }}' "$ci" || { echo "the ci concurrency group does not name the event" >&2; exit 1; }

# A draft runs Linux alone, and marking it ready is the event that runs the rest.
# shellcheck disable=SC2016
grep -qxF '    types: [opened, synchronize, reopened, ready_for_review]' \
  <<<"$(awk '/^  pull_request:$/{on=1;next} /^ ? ?[^ #]/{on=0} on' "$ci")" \
  || { echo "marking a draft ready does not run ci" >&2; exit 1; }
# GitHub counts a job skipped by its condition as a passed required check, so the test matrix does not
# skip on a draft: it leaves the macOS and Windows entries out. Their two required checks then never
# report, and nothing merges without them.
# shellcheck disable=SC2016
draft_exclude='        exclude: ${{ fromJSON(github.event.pull_request.draft && '"'"'[{"os":"macos-15"},{"os":"windows-2025"}]'"'"' || '"'"'[]'"'"') }}'

# The test job runs its two builds on runners of their own, under other names, so the three checks the
# ruleset requires of it come from the verdict job: it waits for every build and fails unless all
# passed. It runs always(), for a skipped check reads as passed. The whole job is held, line for line.
# shellcheck disable=SC2016
verdict='  verdict:
    name: test (${{ matrix.os }})
    needs: test
    if: ${{ always() }}
    strategy:
      fail-fast: false
      matrix:
        os: [macos-15, ubuntu-24.04, windows-2025]
'"$draft_exclude"'
    runs-on: ubuntu-24.04
    steps:
      - run: test "${{ needs.test.result }}" = success'
[ "$(awk '/^  verdict:$/{on=1;print;next} /^  [a-z-]+:$/{on=0} on && !/^ *(#|$)/' "$ci")" = "$verdict" ] \
  || { echo "the verdict job does not fail closed on the test job" >&2; exit 1; }
# shellcheck disable=SC2016
[ "$(grep -c '^    name: test (' "$ci")" = 1 ] || { echo "a job other than verdict takes a required test name" >&2; exit 1; }
# A failure let through reads as success to the verdict job.
! grep -q 'continue-on-error' "$ci" || { echo "a ci job or step lets a failure through" >&2; exit 1; }

# Job-level conditions sit at four spaces; step-level ones (the title check) are deeper. Three jobs may
# have one besides verdict, and each skips on a draft. meet is no required check and otherwise skips on a plain "false".
# pkg is one, so besides a draft it can skip on a pull request alone and always runs for the queue. Both
# run when the changes job fails or gives no answer.
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
meet_if="    if: \${{ !cancelled() && !github.event.pull_request.draft && needs.changes.outputs.meet != 'false' }}"
# shellcheck disable=SC2016
pkg_if="    if: \${{ !cancelled() && !github.event.pull_request.draft && (github.event_name != 'pull_request' || needs.changes.outputs.pkg != 'false') }}"
# shellcheck disable=SC2016
windows_if="    if: \${{ !github.event.pull_request.draft }}"
# holds <job> <line>: the job carries exactly that condition.
holds() {
  grep -qxF "$2" <<<"$(awk -v job="  $1:" '$0 == job {on=1;next} /^  [a-z-]+:$/{on=0} on' "$ci")" \
    || { echo "$1 does not skip the one way it may" >&2; exit 1; }
}
holds meet "$meet_if"
holds pkg "$pkg_if"
holds install-windows "$windows_if"
holds test "$draft_exclude"
# Every job that names a macOS or Windows runner label, under any key, leaves a draft out one of those
# two ways. The exclude leaves out its own two labels only, and an include would put one back.
waits=$(awk -v exclude="$draft_exclude" '
  function close_job() {
    if (job != "" && !skips && (excludes ? other : wants)) print job
    wants = other = skips = excludes = 0
  }
  /^jobs:$/ {jobs=1; next}
  !jobs || /^ *#/ {next}
  /^  [^ ]/ {close_job(); job=$1}
  /^    if: .*!github\.event\.pull_request\.draft/ {skips=1}
  $0 == exclude {excludes=1; next}
  {
    line = $0
    while (match(line, /(macos|windows)-([0-9]+|latest)[a-z0-9-]*/)) {
      label = substr(line, RSTART, RLENGTH)
      wants = 1
      if (label != "macos-15" && label != "windows-2025") other = 1
      line = substr(line, RSTART + RLENGTH)
    }
  }
  /^ *(- )?include:/ {other=1}
  END {close_job()}' "$ci" | tr -d '\n')
[ -z "$waits" ] || { echo "a draft would wait for a macOS or Windows runner: $waits" >&2; exit 1; }
# A job that needs another is skipped with it, so only verdict, which never skips, and pkg and meet may.
needing=$(awk '/^  [a-z-]+:$/{job=$1} /^    needs:/{print job}' "$ci" | tr -d '\n')
[ "$needing" = "verdict:pkg:meet:" ] || { echo "a job other than verdict, pkg and meet needs another: $needing" >&2; exit 1; }
if awk '/^  pkg:$/{on=1;next} /^  [a-z-]+:$/{on=0} on' "$ci" | grep -E '^ {6,}(- )?if:'; then
  echo "a pkg step has a condition: pkg would pass the queue without building" >&2
  exit 1
fi
# The answers reach the conditions unchanged.
for job in meet pkg; do
  # shellcheck disable=SC2016
  if ! grep -qxF "      $job: \${{ steps.diff.outputs.$job }}" "$ci" ||
    ! grep -qF "echo \"$job=\$(sh scripts/changed.sh \"\$BASE\" $job)\"" "$ci"; then
    echo "the changes job does not pass on changed.sh's answer for $job" >&2
    exit 1
  fi
done
if [ "$(grep -c '^    if:' "$ci")" != 4 ]; then
  echo "a ci job has a job-level condition: skipped on merge_group, its check never reports" >&2
  exit 1
fi

for job in test pkg wasm semver scripts repo gitleaks; do
  grep -qx "  $job:" "$ci" || { echo "ci.yml has no job $job" >&2; exit 1; }
done
grep -q 'os: \[macos-15, ubuntu-24.04, windows-2025\]' "$ci" || { echo "the test matrix is not the three required systems" >&2; exit 1; }

# The title check needs a pull request's title, so it is that event's alone.
grep -q "if: github.event_name == 'pull_request'" "$ci" || { echo "the title check is not held to pull_request" >&2; exit 1; }

# A bare `push:` runs the whole matrix a second time for every commit on a pull request's branch
# and for the queue's own branch; the pull_request and merge_group runs already cover them.
grep -qx '    branches: \[main\]' <<<"$(awk '/^  push:$/{getline; print}' "$ci")" \
  || { echo "ci.yml runs on push to any branch, not main alone" >&2; exit 1; }
# The rule itself: each planted way to lose a required check in the queue is refused.
if [ -z "${CI_YML:-}" ]; then
  planted=$(mktemp)
  trap 'rm -f "$planted"' EXIT
  # A job's section longer than a pipe holds still passes: no check may stop reading early.
  awk '{print} /^        exclude: /{for (i = 0; i < 3000; i++) print "        # a line that makes the section long"}' "$ci" >"$planted"
  CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null || { echo "a long job section fails the check" >&2; exit 1; }
  # shellcheck disable=SC2016  # sed programs naming the workflow's own $BASE
  for skips in "s/(github.event_name != 'pull_request' || needs.changes.outputs.pkg != 'false')/needs.changes.outputs.pkg == 'true'/" \
    "s/github.event_name != 'pull_request'/github.event_name == 'push'/" \
    's/^  wasm:$/  wasm:\
    needs: meet/' \
    's/^      - run: cargo build --locked -p brain$/      - if: github.event_name == '"'"'pull_request'"'"'\
        run: cargo build --locked -p brain/' \
    's/^      pkg: .*/      pkg: false/' \
    's/changed.sh "$BASE" pkg/changed.sh "$BASE" meet/' \
    's/, ready_for_review\]/]/' \
    '/^        exclude: /d' \
    's/{"os":"macos-15"},//' \
    's/{"os":"windows-2025"}/{"os":"ubuntu-24.04"}/' \
    "s/github.event.pull_request.draft \&\& '/github.event.pull_request.merged \&\& '/" \
    's/!github.event.pull_request.draft \&\& needs.changes.outputs.meet/needs.changes.outputs.meet/' \
    's/!github.event.pull_request.draft \&\& (/(/' \
    '/^    if: ${{ !github.event.pull_request.draft }}$/d' \
    's/^  wasm:$/  extra:\
    runs-on: macos-15\
  wasm:/' \
    's/^  wasm:$/  extra_2:\
    runs-on: "macos-latest"\
  wasm:/' \
    's/^        os: \[macos-15, ubuntu-24.04, windows-2025\]$/        os: [macos-15, ubuntu-24.04, windows-2025, macos-26]/' \
    's/^        exclude: .*/&\
        include: [{os: macos-15}]/' \
    '/^    types: /{h;d;}; /^  merge_group:$/{p;x;}' \
    's/^  wasm:$/  extra: # a comment\
    runs-on: macos-15\
  wasm:/' \
    's/^  wasm:$/  extra: {runs-on: macos-15, steps: []}\
  wasm:/' \
    's/^    needs: test$/    needs: wasm/' \
    's/^    if: ${{ always() }}$/    if: ${{ !cancelled() }}/' \
    '/^    if: ${{ always() }}$/d' \
    's/needs.test.result }}" = success/needs.test.result }}" != failure/' \
    's/^    name: test (${{ matrix.os }})$/    name: verdict (${{ matrix.os }})/' \
    's/^  wasm:$/  extra:\
    name: test (ubuntu-24.04)\
    runs-on: ubuntu-24.04\
  wasm:/' \
    's/^  test:$/  test:\
    continue-on-error: true/'; do
    sed "$skips" "$ci" >"$planted"
    ! cmp -s "$ci" "$planted" || { echo "nothing to plant on: $skips" >&2; exit 1; }
    if CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null 2>&1; then
      echo "a planted fault passes: $skips" >&2
      exit 1
    fi
  done
fi
echo ok
