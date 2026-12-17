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

# Job-level conditions sit at four spaces; step-level ones (the title check) are deeper. Two jobs may
# have one. meet is no required check and skips on a plain "false". pkg is one, so it can skip on a pull
# request alone and always runs for the queue. Both run when the changes job fails or gives no answer.
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
meet_if="    if: \${{ !cancelled() && needs.changes.outputs.meet != 'false' }}"
# shellcheck disable=SC2016
pkg_if="    if: \${{ !cancelled() && (github.event_name != 'pull_request' || needs.changes.outputs.pkg != 'false') }}"
# holds <job> <line>: the job carries exactly that condition.
holds() {
  awk -v job="  $1:" '$0 == job {on=1;next} /^  [a-z-]+:$/{on=0} on' "$ci" | grep -qxF "$2" \
    || { echo "$1 does not skip the one way it may" >&2; exit 1; }
}
holds meet "$meet_if"
holds pkg "$pkg_if"
if [ "$(grep -c '^    if:' "$ci")" != 2 ]; then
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
# The rule itself: a pkg condition that could skip on merge_group is refused.
if [ -z "${CI_YML:-}" ]; then
  planted=$(mktemp)
  trap 'rm -f "$planted"' EXIT
  for skips in "s/(github.event_name != 'pull_request' || needs.changes.outputs.pkg != 'false')/needs.changes.outputs.pkg == 'true'/" \
    "s/github.event_name != 'pull_request'/github.event_name == 'push'/"; do
    sed "$skips" "$ci" >"$planted"
    ! cmp -s "$ci" "$planted" || { echo "nothing to plant on: $skips" >&2; exit 1; }
    if CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null 2>&1; then
      echo "a pkg skip on merge_group passes: $skips" >&2
      exit 1
    fi
  done
fi
echo ok
