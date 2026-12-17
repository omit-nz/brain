#!/usr/bin/env bash
# The merge queue waits for the main ruleset's nine checks on its merged result: ci must run on
# merge_group, and no required job may be skipped there or it never reports and the queue hangs.
set -euo pipefail
cd "$(dirname "$0")/.."
ci=.github/workflows/ci.yml

grep -qx '  pull_request:' "$ci" || { echo "ci.yml does not run on pull_request" >&2; exit 1; }
grep -qx '  merge_group:' "$ci" || { echo "ci.yml does not run on merge_group" >&2; exit 1; }

# A push to the queue's branch must not share a group with its merge_group run, or one cancels the other.
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
grep -qF 'group: ci-${{ github.event_name }}-${{ github.ref }}' "$ci" || { echo "the ci concurrency group does not name the event" >&2; exit 1; }

# Job-level conditions sit at four spaces; step-level ones (the title check) are deeper. meet alone has
# one, being no required check, and it skips only on a plain "false": no answer, or a failed
# meet-changed, builds meet.
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
meet_if="    if: \${{ !cancelled() && needs.meet-changed.outputs.meet != 'false' }}"
awk '/^  meet:$/{on=1;next} /^  [a-z-]+:$/{on=0} on' "$ci" | grep -qxF "$meet_if" \
  || { echo "meet does not skip on an explicit false alone" >&2; exit 1; }
if grep '^    if:' "$ci" | grep -vxF "$meet_if" || [ "$(grep -c '^    if:' "$ci")" != 1 ]; then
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
awk '/^on:/{on=1;next} /^[a-z]/{on=0} on' "$ci" | grep -A1 -x '  push:' | grep -qx '    branches: \[main\]' \
  || { echo "ci.yml runs on push to any branch, not main alone" >&2; exit 1; }
echo ok
