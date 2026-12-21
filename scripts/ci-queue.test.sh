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

# Job-level conditions sit at four spaces; step-level ones (the title check) are deeper. Three jobs may
# have one. meet is no required check and skips on a plain "false". pkg is one, so it can skip on a pull
# request alone and always runs for the queue. Both run when the changes job fails or gives no answer.
# gitleaks scans a pull request's or the queue's own commits, so it skips on a push to main alone.
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
meet_if="    if: \${{ !cancelled() && needs.changes.outputs.meet != 'false' }}"
# shellcheck disable=SC2016
pkg_if="    if: \${{ !cancelled() && (github.event_name != 'pull_request' || needs.changes.outputs.pkg != 'false') }}"
gitleaks_if="    if: github.event_name != 'push'"
# holds <job> <line>: the job carries exactly that condition.
holds() {
  awk -v job="  $1:" '$0 == job {on=1;next} /^  [a-z-]+:$/{on=0} on' "$ci" | grep -qxF "$2" \
    || { echo "$1 does not skip the one way it may" >&2; exit 1; }
}
holds meet "$meet_if"
holds pkg "$pkg_if"
holds gitleaks "$gitleaks_if"
# A job that needs another is skipped with it, so only the two that carry a condition may.
needing=$(awk '/^  [a-z-]+:$/{job=$1} /^    needs:/{print job}' "$ci" | tr -d '\n')
[ "$needing" = "pkg:meet:" ] || { echo "a job other than pkg and meet needs another: $needing" >&2; exit 1; }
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
if [ "$(grep -c '^    if:' "$ci")" != 3 ]; then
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
# The rule itself: each planted way to lose a required check in the queue is refused.
if [ -z "${CI_YML:-}" ]; then
  planted=$(mktemp)
  trap 'rm -f "$planted"' EXIT
  # shellcheck disable=SC2016  # sed programs naming the workflow's own $BASE
  for skips in "s/(github.event_name != 'pull_request' || needs.changes.outputs.pkg != 'false')/needs.changes.outputs.pkg == 'true'/" \
    "s/github.event_name != 'pull_request'/github.event_name == 'push'/" \
    's/^  wasm:$/  wasm:\
    needs: meet/' \
    's/^      - run: cargo build --locked -p brain$/      - if: github.event_name == '"'"'pull_request'"'"'\
        run: cargo build --locked -p brain/' \
    's/^      pkg: .*/      pkg: false/' \
    's/changed.sh "$BASE" pkg/changed.sh "$BASE" meet/' \
    "s/^    if: github.event_name != 'push'$/    if: github.event_name == 'pull_request'/"; do
    sed "$skips" "$ci" >"$planted"
    ! cmp -s "$ci" "$planted" || { echo "nothing to plant on: $skips" >&2; exit 1; }
    if CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null 2>&1; then
      echo "a planted fault passes: $skips" >&2
      exit 1
    fi
  done
fi
echo ok
