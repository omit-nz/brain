#!/usr/bin/env bash
# The merge queue waits for the main ruleset's nine checks on its merged result: ci must run on
# merge_group, and no required job may be skipped there or it never reports and the queue hangs.
set -euo pipefail
cd "$(dirname "$0")/.."
ci=${CI_YML:-.github/workflows/ci.yml}
history=${HISTORY_YML:-.github/workflows/gitleaks-history.yml}

grep -qx '  pull_request:' "$ci" || { echo "ci.yml does not run on pull_request" >&2; exit 1; }
grep -qx '  merge_group:' "$ci" || { echo "ci.yml does not run on merge_group" >&2; exit 1; }

# A push to the queue's branch must not share a group with its merge_group run, or one cancels the other.
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
grep -qF 'group: ci-${{ github.event_name }}-${{ github.ref }}' "$ci" || { echo "the ci concurrency group does not name the event" >&2; exit 1; }

# section <top> <key> [<file>]: the lines under that key of that top-level mapping, of ci.yml unless another
# file is named. A key at two spaces or fewer
# ends them, however its line goes on. Comments are dropped.
section() {
  awk -v top="$1:" -v key="  $2:" '{sub(/(^| +)#.*/, "")} /^[^ #]/{at=$0} /^ ? ?[^ #]/{on = at == top && $0 == key; next} on' "${3:-$ci}"
}

# under <top> <file>: the lines under that top-level key of the file. Comments are dropped.
under() {
  awk -v top="$1:" '{sub(/(^| +)#.*/, "")} /^[^ ]/{on = $0 == top; next} on' "$2"
}

# A draft runs Linux alone, and marking it ready is the event that runs the rest.
grep -qxF '    types: [opened, synchronize, reopened, ready_for_review]' \
  <<<"$(section on pull_request)" \
  || { echo "marking a draft ready does not run ci" >&2; exit 1; }
# GitHub counts a job skipped by its condition as a passed required check, so the test matrix does not
# skip on a draft: it leaves the macOS and Windows entries out. Their two required checks then never
# report, and nothing merges without them.
# shellcheck disable=SC2016
draft_exclude='        exclude: ${{ fromJSON(github.event.pull_request.draft && '"'"'[{"os":"macos-15"},{"os":"windows-2025"}]'"'"' || '"'"'[]'"'"') }}'

# Job-level conditions sit at four spaces; step-level ones (the title check) are deeper. Four jobs may
# have one, and three of them skip on a draft. meet is no required check and otherwise skips on a plain "false".
# pkg is one, so it skips on a draft alone: it reports how the test matrix ended, and the macOS entry is
# what builds and installs brain.pkg. meet runs when the changes job fails or gives no answer.
# gitleaks scans a pull request's or the queue's own commits, so it skips on a push to main alone, where
# gitleaks-history.yml scans them all.
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
meet_if="    if: \${{ !cancelled() && !github.event.pull_request.draft && needs.changes.outputs.meet != 'false' }}"
# shellcheck disable=SC2016
pkg_if="    if: \${{ always() && !github.event.pull_request.draft }}"
# shellcheck disable=SC2016
windows_if="    if: \${{ !github.event.pull_request.draft }}"
gitleaks_if="    if: github.event_name != 'push'"
# holds <job> <line>: the job carries exactly that condition.
holds() {
  grep -qxF "$2" <<<"$(section jobs "$1")" \
    || { echo "$1 does not skip the one way it may" >&2; exit 1; }
}
holds meet "$meet_if"
holds pkg "$pkg_if"
holds install-windows "$windows_if"
holds gitleaks "$gitleaks_if"
holds test "$draft_exclude"
# Every job that names a macOS or Windows runner label, under any key but its steps, which choose no
# runner, leaves a draft out one of those two ways. The exclude leaves out its own two labels only, from
# a job that runs on the matrix, and an include would put one back.
# shellcheck disable=SC2016
waits=$(awk -v exclude="$draft_exclude" -v on_matrix='    runs-on: ${{ matrix.os }}' '
  function close_job() {
    if (!skips && (excludes && matrixed ? other : wants)) print job
    wants = other = skips = excludes = matrixed = steps = 0
  }
  {sub(/(^| +)#.*/, "")}
  /^ ? ?[^ #]/ {close_job(); job=$1}
  /^[^ ]/ {jobs = $0 == "jobs:"}
  !jobs {next}
  /^    [^ -]/ {steps = /^    steps:/}
  steps {next}
  /^    if: .*!github\.event\.pull_request\.draft/ {skips=1}
  $0 == on_matrix {matrixed=1}
  $0 == exclude {excludes=1; next}
  {
    line = tolower($0)
    sub(/^ ? ?[^ :]+:/, "", line)
    while (match(line, /(macos|windows)-([0-9]+|latest)[a-z0-9-]*/)) {
      label = substr(line, RSTART, RLENGTH)
      wants = 1
      if (label != "macos-15" && label != "windows-2025") other = 1
      line = substr(line, RSTART + RLENGTH)
    }
  }
  /^ *(- )?["\047]?include["\047]? *:/ {other=1}
  END {close_job()}' "$ci" | tr -d '\n')
[ -z "$waits" ] || { echo "a draft would wait for a macOS or Windows runner: $waits" >&2; exit 1; }
# A job that needs another is skipped with it, so of the four that carry a condition only pkg and meet may.
needing=$(awk '/^ ? ?[^ #]/{job=$1} /^    ["\047]?needs["\047]? *:/{print job}' "$ci" | tr -d '\n')
[ "$needing" = "pkg:meet:" ] || { echo "a job other than pkg and meet needs another: $needing" >&2; exit 1; }
if section jobs pkg | grep -vxF "$pkg_if" | grep -E "^ {4,}(- )?[\"']?if[\"']? *:"; then
  echo "a pkg step has a condition: pkg would pass the queue without asking how the tests ended" >&2
  exit 1
fi
# shellcheck disable=SC2016
for line in '    needs: test' '    runs-on: ubuntu-24.04' '      - run: test "${{ needs.test.result }}" = success'; do
  grep -qxF "$line" <<<"$(section jobs pkg)" || { echo "pkg does not report the test matrix: $line" >&2; exit 1; }
done
# The package is built and installed by the macOS test entry, on every run of it: each of these steps,
# and nothing else about them, is conditioned on that system alone.
# shellcheck disable=SC2016
built=$(section jobs test | awk '/^    (  )?- /{on=0} $0 == "      - if: matrix.os == \047macos-15\047"{on=1} on')
# shellcheck disable=SC2016
for line in '        run: cargo build --locked -p brain' \
  '          scripts/build-pkg.sh "$release" 0.0.1 "$RUNNER_TEMP/brain.pkg"' \
  '          if lsbom "$RUNNER_TEMP/expanded/brain-component.pkg/Bom" | grep -q '"'"'/\._'"'"'; then' \
  '          installer -pkg "$RUNNER_TEMP/brain.pkg" -target CurrentUserHomeDirectory' \
  '          grep -q '"'"'added by brain.pkg'"'"' "$HOME/.zprofile"' \
  '          "$HOME/.local/bin/brain" --version' \
  '          test "$("$HOME/.local/bin/brain" install-dir)" = "$HOME/Library/Application Support/nz.omit.brain/bin/brain-current"' \
  '        run: bash scripts/sign-macos.test.sh'; do
  grep -qxF "$line" <<<"$built" || { echo "the macOS test entry does not run: $line" >&2; exit 1; }
done
# Team sync's tests leave their own brain in target/, so the build comes before the packaging.
if ! awk '/run: cargo build --locked -p brain$/{b=1} /scripts\/build-pkg.sh "\$release"/{exit !b}' <<<"$built"; then
  echo "brain.pkg is packaged before brain is built again" >&2
  exit 1
fi
if ! awk '/nextest .*--features team-sync( |$)/{t=1; late=late||b} /run: cargo build --locked -p brain$/{b=1} END{exit !(t && b && !late)}' <<<"$(section jobs test)"; then
  echo "brain is built for the package before team sync's tests replace it" >&2
  exit 1
fi
if { section jobs test; section jobs pkg; } | grep -E "^ +(- )?[\"']?continue-on-error[\"']? *:"; then
  echo "a failure in test or pkg would not turn its check red" >&2
  exit 1
fi
# The answer reaches the condition unchanged.
# shellcheck disable=SC2016
if ! grep -qxF '      meet: ${{ steps.diff.outputs.meet }}' "$ci" ||
  ! grep -qF 'echo "meet=$(sh scripts/changed.sh "$BASE" meet)"' "$ci"; then
  echo "the changes job does not pass on changed.sh's answer for meet" >&2
  exit 1
fi
if [ "$(grep -cE "^    [\"']?if[\"']? *:" "$ci")" != 4 ]; then
  echo "a ci job has a job-level condition: skipped on merge_group, its check never reports" >&2
  exit 1
fi

# scans <file> <condition> <line>...: that workflow's gitleaks job carries each line, and neither it nor a
# step of it can be skipped, but by that one condition line (empty for none), or fail unseen. Both
# workflows scan through gitleaks.sh, which fetches the one pinned release.
scans() {
  local file=$1 allowed=$2 body line
  shift 2
  body=$(section jobs gitleaks "$file")
  for line in '          fetch-depth: 0' "$@"; do
    grep -qxF "$line" <<<"$body" || { echo "the gitleaks job of $file does not say: $line" >&2; exit 1; }
  done
  if grep -vxF "$allowed" <<<"$body" | grep -E "^ +(- )?[\"']?(if|needs|continue-on-error)[\"']? *:"; then
    echo "the gitleaks job of $file can pass without a scan" >&2
    exit 1
  fi
}
# shellcheck disable=SC2016
scans "$ci" "$gitleaks_if" "          BASE: \${{ github.event.merge_group.base_sha || 'HEAD^1' }}" \
  "          HEAD: \${{ github.event.merge_group.head_sha || 'HEAD^2' }}" \
  "          PUSHED: \${{ github.event.merge_group.head_sha || github.event.pull_request.head.sha }}" \
  '        run: scripts/gitleaks.sh "$BASE" "$HEAD" "$PUSHED"'
scans "$history" '' '      - run: scripts/gitleaks.sh'
# gitleaks.sh runs the scanner GITLEAKS names, so neither workflow names it or any setting of gitleaks's
# own, at any level, and no step of the gitleaks job sets the environment of the next. Whole lines are
# read, comments too.
for file in "$ci" "$history"; do
  if grep -n 'GITLEAKS' "$file"; then
    echo "$file sets the scanner's environment" >&2
    exit 1
  fi
  if awk '/^ ? ?[^ #]/{on = /^  ["\047]?gitleaks["\047]? *:/} on' "$file" |
    grep -iE 'github_(env|path)|github\.(env|path)([^a-z_]|$)'; then
    echo "a step of the gitleaks job of $file sets the environment of the next" >&2
    exit 1
  fi
done
# Every push to main, whatever it changes: the branch is the one filter.
[ "$(section on push "$history" | grep -v '^ *$')" = '    branches: [main]' ] \
  || { echo "the whole history is not scanned on every push to main" >&2; exit 1; }
grep -qE "^    - cron: '[0-9]+ [0-9]+ \* \* \*'$" <<<"$(section on schedule "$history")" \
  || { echo "the whole history is not scanned nightly" >&2; exit 1; }
grep -qx '  workflow_dispatch:' <<<"$(under on "$history")" || { echo "the whole history cannot be scanned on demand" >&2; exit 1; }
# A newer push does not stop a scan already running, or a busy main would never finish one.
# shellcheck disable=SC2016
for line in '  group: gitleaks-history-${{ github.ref }}' '  cancel-in-progress: false'; do
  grep -qxF "$line" <<<"$(under concurrency "$history")" || { echo "history scans overlap, or a push stops one that is running: $line" >&2; exit 1; }
done

for job in test pkg wasm semver scripts repo gitleaks; do
  grep -qx "  $job:" "$ci" || { echo "ci.yml has no job $job" >&2; exit 1; }
done
grep -q 'os: \[macos-15, ubuntu-24.04, windows-2025\]' "$ci" || { echo "the test matrix is not the three required systems" >&2; exit 1; }

# The title check needs a pull request's title, so it is that event's alone.
grep -q "if: github.event_name == 'pull_request'" "$ci" || { echo "the title check is not held to pull_request" >&2; exit 1; }

# A bare `push:` runs the whole matrix a second time for every commit on a pull request's branch
# and for the queue's own branch; the pull_request and merge_group runs already cover them.
grep -qx '    branches: \[main\]' <<<"$(section on push)" \
  || { echo "ci.yml runs on push to any branch, not main alone" >&2; exit 1; }
# The rule itself: each planted way to lose a required check in the queue is refused.
if [ -z "${CI_YML:-}${HISTORY_YML:-}" ]; then
  planted=$(mktemp)
  trap 'rm -f "$planted"' EXIT
  # A job's section longer than a pipe holds still passes: no check may stop reading early.
  awk '{print} /^    steps:$/{for (i = 0; i < 3000; i++) print "      - name: a line that makes the section long"}' "$ci" >"$planted"
  CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null || { echo "a long job section fails the check" >&2; exit 1; }
  awk '{print} /run: bash scripts\/sign-macos.test.sh$/{for (i = 0; i < 3000; i++) print "      - name: a line that makes the section long"}' "$ci" >"$planted"
  CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null || { echo "a job section that goes on after the package fails the check" >&2; exit 1; }
  # shellcheck disable=SC2016  # sed programs naming the workflow's own $BASE
  for skips in 's/^    needs: test$/    needs: wasm/' \
    's/^        name: Build, check and install brain.pkg$/&\
        continue-on-error: true/' \
    's/^    needs: test$/&\
    continue-on-error: true/' \
    '/^          "$HOME\/.local\/bin\/brain" --version$/d' \
    's/^          test "$("$HOME.*install-dir.*$/          true/' \
    '/^    needs: test$/,/runs-on/s/runs-on: ubuntu-24.04/runs-on: macos-15/' \
    '/run: cargo build --locked -p brain$/d' \
    '/^      - run: cargo nextest run -p brain --locked --features team-sync$/d' \
    's/= success$/!= failure/' \
    '/scripts\/build-pkg.sh/d' \
    "s/^      - if: matrix.os == 'macos-15'\$/      - if: matrix.os == 'macos-15' \&\& github.event_name == 'pull_request'/" \
    's/^  wasm:$/  wasm:\
    needs: meet/' \
    's/^        run: bash scripts\/sign-macos.test.sh$/    - if: false\
&/' \
    '/^        run: cargo build --locked -p brain$/d; s/^        run: bash scripts\/sign-macos.test.sh$/&\
        run: cargo build --locked -p brain/' \
    's/^        run: bash scripts\/sign-macos.test.sh$/&\
      - run: cargo nextest run -p brain --locked --features team-sync/' \
    '/^          if lsbom /d' \
    '/^          grep -q .added by brain.pkg. /d' \
    's/^      meet: .*/      meet: false/' \
    's/changed.sh "$BASE" meet/changed.sh "$BASE" pkg/' \
    's/, ready_for_review\]/]/' \
    '/^        exclude: /d' \
    's/{"os":"macos-15"},//' \
    's/{"os":"windows-2025"}/{"os":"ubuntu-24.04"}/' \
    "s/github.event.pull_request.draft \&\& '/github.event.pull_request.merged \&\& '/" \
    's/!github.event.pull_request.draft \&\& needs.changes.outputs.meet/needs.changes.outputs.meet/' \
    's/^    if: ${{ always() \&\& !github.event.pull_request.draft }}$/    if: ${{ !cancelled() \&\& !github.event.pull_request.draft }}/' \
    's/^    if: ${{ always() \&\& !github.event.pull_request.draft }}$/    if: ${{ always() }}/' \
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
    's/^        exclude: .*/&\
        "include": [{os: macos-15}]/' \
    's/^        exclude: .*/&\
        '"'"'include'"'"' : [{os: macos-15}]/' \
    's/^        exclude: .*/&\
    container: macos-26/' \
    '/^    types: /{h;d;}; /^  merge_group:$/{p;x;}' \
    's/^  wasm:$/  extra: # a comment\
    runs-on: macos-15\
  wasm:/' \
    's/^  wasm:$/  extra: {runs-on: macos-15, steps: []}\
  wasm:/' \
    's/^    if: .*outputs.meet != .*/  extra_2:\
&/' \
    '/^  meet:$/{n;d;}; s/^  wasm:$/  extra_2:\
    needs: changes\
  wasm:/' \
    's/^    runs-on: ${{ matrix.os }}$/    runs-on: macos-15/' \
    's/^      - run: test "/    - if: false\
      run: test "/' \
    's/^      - run: test "/      - "if": false\
        run: test "/' \
    's/^  wasm:$/  extra:\
    runs-on: macOS-latest\
  wasm:/' \
    's/^  wasm:$/  wasm:\
    "if": false/' \
    's/^  wasm:$/  wasm:\
    "needs": meet/' \
    's/^    branches: \[main\]$/    branches: ["**"]/; s/^  wasm:$/  push:\
    branches: [main]\
  wasm:/' \
    "s/^    if: github.event_name != 'push'$/    if: github.event_name == 'pull_request'/" \
    's/^      - name: gitleaks$/&\
        if: false/' \
    's/^      - name: gitleaks$/&\
        continue-on-error: true/' \
    's/^          fetch-depth: 0$/          fetch-depth: 2/' \
    's/^          BASE: .*merge_group.base_sha .*/          BASE: ${{ github.event.merge_group.base_sha }}/' \
    's/^          BASE: .*merge_group.base_sha .*/          BASE: ${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha }}/' \
    's/^          BASE: .*merge_group.base_sha .*/          BASE: ${{ github.event.pull_request.head.sha || github.event.merge_group.head_sha }}/' \
    's/^          HEAD: .*merge_group.head_sha .*/          HEAD: ${{ github.event.pull_request.head.sha }}/' \
    's/^          PUSHED: .*/          PUSHED: HEAD^2/' \
    's/^\(        run: scripts\/gitleaks.sh .*\) "$PUSHED"$/\1/' \
    's/^        run: scripts\/gitleaks.sh .*/& || true/' \
    's/^          BASE: .*merge_group.base_sha .*/&\
          GITLEAKS: planted/' \
    's/^  gitleaks:$/&\
    env:\
      GITLEAKS: planted/' \
    's/^  gitleaks:$/&\
    env: {"GITLEAKS": planted}/' \
    's/^env:$/&\
  GITLEAKS: planted/' \
    's/^      - name: gitleaks$/      - run: echo GITLEAKS=planted >>"$GITHUB_ENV"\
&/' \
    's/^      - name: gitleaks$/      - run: cat planted >>"$GITHUB_ENV"\
&/' \
    's/^      - name: gitleaks$/      - run: cat planted >>"${{ github.env }}"\
&/'; do
    sed "$skips" "$ci" >"$planted"
    ! cmp -s "$ci" "$planted" || { echo "nothing to plant on: $skips" >&2; exit 1; }
    if CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null 2>&1; then
      echo "a planted fault passes: $skips" >&2
      exit 1
    fi
  done
  # The same for the workflow that scans the whole history.
  # shellcheck disable=SC2016  # sed programs
  for skips in 's/^    branches: \[main\]$/    branches: [release]/' \
    '/^  push:$/,/branches/d' \
    '/^  schedule:$/,/cron/d' \
    's/^          fetch-depth: 0$/          fetch-depth: 50/' \
    's/^      - run: scripts\/gitleaks.sh$/& HEAD~1 HEAD/' \
    's/^      - run: scripts\/gitleaks.sh$/&\
        if: false/' \
    's/^      - run: scripts\/gitleaks.sh$/&\
        continue-on-error: true/' \
    's/^  gitleaks:$/&\
    if: false/' \
    "s/^  gitleaks:\$/&\\
    if: github.event_name != 'push'/" \
    's/^  gitleaks:$/&\
    needs: other/' \
    '/^  workflow_dispatch:$/d' \
    '/^  workflow_dispatch:$/d; s/^jobs:$/env:\
  workflow_dispatch:\
&/' \
    's/^concurrency:$/env:/' \
    '/^concurrency:$/,/cancel-in-progress/d' \
    's/^  cancel-in-progress: false$/  cancel-in-progress: true/' \
    's/^      - run: scripts\/gitleaks.sh$/&\
        env:\
          GITLEAKS: planted/' \
    's/^  gitleaks:$/&\
    env:\
      GITLEAKS: planted/' \
    's/^jobs:$/env:\
  GITLEAKS: planted\
&/' \
    's/^      - run: scripts\/gitleaks.sh$/      - run: echo GITLEAKS=planted >>"$GITHUB_ENV"\
&/' \
    's/^      - run: scripts\/gitleaks.sh$/      - run: cat planted >>"$GITHUB_ENV"\
&/' \
    's/^  push:$/&\
    paths: [crates\/**]/' \
    's/^  push:$/&\
    paths-ignore:\
      - docs\/**/' \
    's/^    branches: \[main\]$/&\
    paths-ignore: [docs\/**]/'; do
    sed "$skips" "$history" >"$planted"
    ! cmp -s "$history" "$planted" || { echo "nothing to plant on: $skips" >&2; exit 1; }
    if HISTORY_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null 2>&1; then
      echo "a planted fault in the history scan passes: $skips" >&2
      exit 1
    fi
  done
  # And an edit that loses no check is let through.
  # shellcheck disable=SC2016  # a sed program on the last line
  for keeps in 's/^  changes:$/  extra_2:\
    runs-on: ubuntu-24.04\
    steps:\
      - if: always()\
        run: true\
  changes:/' \
    's/^  wasm:$/  extra:\
    runs-on: ubuntu-24.04\
    steps:\
    - run: echo macos-15\
  wasm:/' \
    's/^    runs-on: ubuntu-24.04$/& # not macos-15/' \
    '$s/$/\
defaults:\
  run:\
    working-directory: macos-15/' \
    's/^  push:$/&\
    # main alone/' \
    's/^jobs:$/jobs: # all/' \
    's/^  wasm:$/  macos-15-lint:\
    runs-on: ubuntu-24.04\
  wasm:/'; do
    sed "$keeps" "$ci" >"$planted"
    ! cmp -s "$ci" "$planted" || { echo "nothing to plant on: $keeps" >&2; exit 1; }
    CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null || { echo "a harmless edit fails: $keeps" >&2; exit 1; }
  done
fi
echo ok
