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
# skip on a draft: it leaves the Windows entry out, and the check over the macOS tests takes another name.
# The two required checks then never report, and nothing merges without them.
# shellcheck disable=SC2016
draft_exclude='        exclude: ${{ fromJSON(github.event.pull_request.draft && '"'"'[{"os":"windows-2025"}]'"'"' || '"'"'[]'"'"') }}'

# Job-level conditions sit at four spaces; step-level ones (the title check) are deeper. Nine jobs may
# have one. linux and mac always run. mac-first, mac-missed and mac-second are no required checks: mac reports
# for them. gitleaks is below. The other three skip on a draft. meet is no required check and otherwise skips on a plain "false".
# pkg is one, so it skips on a draft alone: it reports how the test matrix and mac ended, and the macOS test is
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
# shellcheck disable=SC2016
holds linux '    if: ${{ always() }}'
# The macOS test has a second try only when the first never got a runner. A cancelled run gets none: a job
# cancelled while it waited has no runner either.
# shellcheck disable=SC2016
holds mac '    if: ${{ always() }}'
holds mac-first "$windows_if"
# shellcheck disable=SC2016
holds mac-missed "    if: \${{ !cancelled() && needs.mac-first.result != 'success' && needs.mac-first.result != 'skipped' }}"
# shellcheck disable=SC2016
holds mac-second "    if: \${{ !cancelled() && !github.event.pull_request.draft && needs.mac-missed.outputs.missed == 'true' }}"
# Both tries run the test job's own steps, written once, so what is asked of those below holds for macOS too.
for job in mac-first mac-second; do
  # shellcheck disable=SC2016
  for line in 'runs-on: ${{ matrix.os }}' 'permissions: *test_permissions' 'defaults: *test_defaults' 'env: *test_env' 'steps: *test_steps'; do
    grep -qxF "    $line" <<<"$(section jobs "$job")" || { echo "$job does not take the test job's own $line" >&2; exit 1; }
  done
done
# Every job that names a macOS or Windows runner label, under any key but its name and its steps, which choose no
# runner, leaves a draft out one of those two ways. The exclude leaves out its own label only, from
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
  /^    name: / {next}
  /^    if: .*!github\.event\.pull_request\.draft/ {skips=1}
  $0 == on_matrix {matrixed=1}
  $0 == exclude {excludes=1; next}
  {
    line = tolower($0)
    sub(/^ ? ?[^ :]+:/, "", line)
    while (match(line, /(macos|windows)-([0-9]+|latest)[a-z0-9-]*/)) {
      label = substr(line, RSTART, RLENGTH)
      wants = 1
      if (label != "windows-2025") other = 1
      line = substr(line, RSTART + RLENGTH)
    }
  }
  /^ *(- )?["\047]?include["\047]? *:/ {other=1}
  END {close_job()}' "$ci" | tr -d '\n')
[ -z "$waits" ] || { echo "a draft would wait for a macOS or Windows runner: $waits" >&2; exit 1; }
# A job that needs another is skipped with it, so of the nine that carry a condition only pkg, meet, linux, mac
# and the two jobs of its second try may, and the shards linux asks about.
needing=$(awk '/^ ? ?[^ #]/{job=$1} /^    ["\047]?needs["\047]? *:/{print job}' "$ci" | tr -d '\n')
[ "$needing" = "linux-shard:linux:mac-missed:mac-second:mac:pkg:meet:" ] || { echo "a job other than the Linux shards, linux, macOS's second try, mac, pkg and meet needs another: $needing" >&2; exit 1; }
if section jobs pkg | grep -vxF "$pkg_if" | grep -E "^ {4,}(- )?[\"']?if[\"']? *:"; then
  echo "a pkg step has a condition: pkg would pass the queue without asking how the tests ended" >&2
  exit 1
fi
# A pull request's run checks out its merge commit, so the first parent is the base it was merged into. The event's
# base.sha stays where it was while main moves, and main's own changes would then count as the pull request's.
# shellcheck disable=SC2016
base_line="          BASE: \${{ github.event_name == 'pull_request' && 'HEAD^1' || github.event.merge_group.base_sha || github.event.before }}"
grep -qxF "$base_line" <<<"$(section jobs changes)" \
  || { echo "the changes job does not diff a pull request against HEAD^1" >&2; exit 1; }
# HEAD^1 is in the checkout only with its history: without it the diff cannot be made.
grep -qxF '          fetch-depth: 0' <<<"$(section jobs changes)" \
  || { echo "the changes job does not fetch the history HEAD^1 is in" >&2; exit 1; }

# A checkout's own ref, however the key is written.
own_ref="(^|[ {,])[\"']?ref[\"']? *:"
if grep -qE "$own_ref" <<<"$(section jobs changes)"; then
  echo "the changes job checks out a ref of its own: HEAD^1 would not be the base" >&2
  exit 1
fi

# shellcheck disable=SC2016
for line in '    needs: [test, mac]' '    runs-on: ubuntu-24.04' '      - run: test "${{ needs.test.result }} ${{ needs.mac.result }}" = "success success"'; do
  grep -qxF "$line" <<<"$(section jobs pkg)" || { echo "pkg does not report the test jobs: $line" >&2; exit 1; }
done
# mac is that job and nothing more: a step with a condition, or another answer, could turn it green alone.
gate=$(cat <<'JOB'
    name: ${{ github.event.pull_request.draft && 'no macOS on a draft' || 'test (macos-15)' }}
    needs: [mac-first, mac-missed, mac-second]
    if: ${{ always() }}
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09
      - name: The macOS test passed
        env:
          DRAFT: ${{ github.event.pull_request.draft }}
          FIRST: ${{ needs.mac-first.result }}
          MISSED: ${{ needs.mac-missed.outputs.missed }}
          SECOND: ${{ needs.mac-second.result }}
        run: sh scripts/mac-second-try.sh gate
JOB
)
[ "$(section jobs mac | grep -v '^ *$')" = "$gate" ] || { echo "test (macos-15) does not report the macOS test the one way it may" >&2; exit 1; }
gate=$(cat <<'JOB'
    needs: mac-first
    if: ${{ !cancelled() && needs.mac-first.result != 'success' && needs.mac-first.result != 'skipped' }}
    runs-on: ubuntu-24.04
    permissions:
      contents: read
      actions: read
    outputs:
      missed: ${{ steps.missed.outputs.missed }}
    steps:
      - uses: actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09
      - id: missed
        env:
          GH_TOKEN: ${{ github.token }}
        run: sh scripts/mac-second-try.sh missed | tee -a "$GITHUB_OUTPUT"
JOB
)
[ "$(section jobs mac-missed | grep -v '^ *$')" = "$gate" ] || { echo "mac-missed does not ask about the first macOS test the one way it may" >&2; exit 1; }
grep -qxF '    needs: mac-missed' <<<"$(section jobs mac-second)" || { echo "the second macOS test does not wait for the answer about the first" >&2; exit 1; }
# The package is built and installed by the macOS test, on every run of it: each of these steps,
# and nothing else about them, is conditioned on that system alone.
# shellcheck disable=SC2016
built=$(section jobs test | awk '/^    (  )?- /{on=0} $0 == "      - if: matrix.os == \047macos-15\047"{on=1} on')
# shellcheck disable=SC2016,SC1003  # the backslash is the workflow line's own
for line in '        run: cargo build --locked -p brain' \
  '          scripts/pack-release.sh aarch64-apple-darwin target/debug/brain "$release"' \
  '          scripts/build-pkg.sh "$release" 0.0.1 "$RUNNER_TEMP/brain.pkg"' \
  '          python3 -I scripts/check-notices.py files \' \
  '            "$RUNNER_TEMP/pkg/brain-component.pkg/Payload/Library/Application Support/nz.omit.brain/bin/brain-current"' \
  '          if lsbom "$RUNNER_TEMP/expanded/brain-component.pkg/Bom" | grep -q '"'"'/\._'"'"'; then' \
  '          installer -pkg "$RUNNER_TEMP/brain.pkg" -target CurrentUserHomeDirectory' \
  '          grep -q '"'"'added by brain.pkg'"'"' "$HOME/.zprofile"' \
  '          "$HOME/.local/bin/brain" --version' \
  '          test "$("$HOME/.local/bin/brain" install-dir)" = "$HOME/Library/Application Support/nz.omit.brain/bin/brain-current"' \
  '        run: bash scripts/sign-macos.test.sh'; do
  grep -qxF "$line" <<<"$built" || { echo "the macOS test does not run: $line" >&2; exit 1; }
done
# Team sync's tests leave their own brain in target/, so the build comes before the packaging.
if ! awk '/run: cargo build --locked -p brain$/{b=1} /scripts\/build-pkg.sh "\$release"/{exit !b}' <<<"$built"; then
  echo "brain.pkg is packaged before brain is built again" >&2
  exit 1
fi
# A --no-run line builds that brain too, so it may not come late either, but it tests nothing.
if ! awk '/nextest .*--features team-sync( |$)/{late=late||b; if (!/ --no-run( |$)/) t=1} /run: cargo build --locked -p brain$/{b=1} END{exit !(t && b && !late)}' <<<"$(section jobs test)"; then
  echo "brain is built for the package before team sync's tests replace it" >&2
  exit 1
fi
if { section jobs test; section jobs mac-first; section jobs mac-second; section jobs pkg; } | grep -E "^ +(- )?[\"']?continue-on-error[\"']? *:"; then
  echo "a failure in test, the macOS tests or pkg would not turn its check red" >&2
  exit 1
fi
# The answer reaches the condition unchanged.
# shellcheck disable=SC2016
if ! grep -qxF '      meet: ${{ steps.diff.outputs.meet }}' "$ci" ||
  ! grep -qF 'echo "meet=$(sh scripts/changed.sh "$BASE" meet)"' "$ci"; then
  echo "the changes job does not pass on changed.sh's answer for meet" >&2
  exit 1
fi
if [ "$(grep -cE "^    [\"']?if[\"']? *:" "$ci")" != 9 ]; then
  echo "a ci job has a job-level condition: skipped on merge_group, its check never reports" >&2
  exit 1
fi

# scans <file> <condition> <opens> <run> <line>...: that workflow's gitleaks job carries each line, checks out
# no ref of its own, and neither it nor a step of it can be skipped, but by that one condition line (empty
# for none), or fail unseen. The step that <opens> begins holds the <run> line, which may be the same one,
# and an env block at most: a more indented line would go on with the command. Both workflows scan through
# gitleaks.sh, which fetches the one pinned release.
scans() {
  local file=$1 allowed=$2 opens=$3 run=$4 body line
  shift 4
  body=$(section jobs gitleaks "$file")
  for line in '          fetch-depth: 0' "$@"; do
    grep -qxF "$line" <<<"$body" || { echo "the gitleaks job of $file does not say: $line" >&2; exit 1; }
  done
  if grep -vxF "$allowed" <<<"$body" | grep -E "^ +(- )?[\"']?(if|needs|continue-on-error)[\"']? *:"; then
    echo "the gitleaks job of $file can pass without a scan" >&2
    exit 1
  fi
  if grep -E "$own_ref" <<<"$body" >&2; then
    echo "the gitleaks job of $file checks out a ref of its own" >&2
    exit 1
  fi
  if ! awk -v opens="$opens" -v run="$run" '
    /^ *$/ {next}
    /^ ? ? ? ? ? ?[^ ]/ {on = $0 == opens; env = 0; if (on && $0 == run) runs++; next}
    !on {next}
    $0 == run {runs++; env = 0; next}
    /^        [^ ]/ {env = /^        env:( |$)/}
    !env {print; more = 1}
    END {exit runs != 1 || more}' <<<"$body" >&2; then
    echo "the scan step of $file holds more than its name, its run line and an env block" >&2
    exit 1
  fi
}
# shellcheck disable=SC2016
scans "$ci" "$gitleaks_if" '      - name: gitleaks' '        run: scripts/gitleaks.sh "$BASE" "$HEAD" "$PUSHED"' \
  "          BASE: \${{ github.event.merge_group.base_sha || 'HEAD^1' }}" \
  "          HEAD: \${{ github.event.merge_group.head_sha || 'HEAD^2' }}" \
  "          PUSHED: \${{ github.event.merge_group.head_sha || github.event.pull_request.head.sha }}"
scans "$history" '' '      - run: scripts/gitleaks.sh' '      - run: scripts/gitleaks.sh'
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

# A push to main carries the commit the queue tested, so the test job may ask the queue's run and leave
# the tests out. It asks on a push alone: on a pull request and in the queue there is no answer, and no
# answer runs every test. A step of the job carries a condition below or names a system. linux-build asks the
# same way for itself and the shards; brain-repo-rules holds the conditions of their steps.
test_job=$(section jobs test | grep -v '^ *$')
asks=$(cat <<'STEP'
      - id: queue
        if: github.event_name == 'push'
        env:
          GH_TOKEN: ${{ github.token }}
        run: echo "proved=$(sh scripts/queue-proved.sh "$GITHUB_SHA" "test (${{ matrix.os }})")" | tee -a "$GITHUB_OUTPUT"
STEP
)
# The next step starts straight after it, so nothing is added to the command.
[[ "$test_job" == *"$asks"$'\n      - '* ]] || { echo "the test job does not ask the queue the one way it may" >&2; exit 1; }
# shellcheck disable=SC2016
[[ "$(section jobs linux-build | grep -v '^ *$')" == *"${asks/'${{ matrix.os }}'/ubuntu-24.04}"$'\n      - '* ]] \
  || { echo "linux-build does not ask the queue the one way it may" >&2; exit 1; }
# A line that is a comment and nothing else answers nothing. One after a command is still counted: whether
# a # in a script starts a comment is not read here.
if [ "$(grep -v '^ *#' "$ci" | grep -c 'proved=')" != 2 ]; then
  echo "something else answers for the queue" >&2
  exit 1
fi
# steps_of <job>: each line of the job's steps as its step's condition, $sep and the line, a blank line before each step.
# $sep is a control character that no YAML line can hold, so neither side can hold it.
# The next key of the job ends them.
# The key may be quoted or spaced, and a condition that goes on over more lines is read whole. A step
# whose keys are written any other way (a flow mapping, an anchor, an escape) is marked, to be refused.
# An id below the step's own keys, an action's input or a script's line, is no step's id: marked as within.
sep=$'\037'
steps_of() {
  section jobs "$1" | awk -v sep="$sep" '
  function close_step(  i) {
    if (n) print ""
    for (i = 1; i <= n; i++) print cond sep lines[i]
    n = col = in_if = 0
    cond = ""
  }
  /^    steps:/ {on=1; next}
  /^    [^ -]/ {on=0}
  !on {next}
  /^ ? ? ? ? ? ?-( |$)/ {close_step(); sub(/-/, " ")}
  !match($0, /[^ ]/) {next}
  {
    if (!col) col = RSTART
    text = substr($0, RSTART)
    sub(/ +$/, "", text)
    if (RSTART <= col) in_if = 0
    if (RSTART <= col && text !~ /^["\047]?[a-z-]+["\047]? *:( |$)/) text = "unread: " text
    if (RSTART > col && text ~ /^["\047]?id["\047]? *:/) text = "within: " text
    if (RSTART == col && text ~ /^["\047]?if["\047]? *:/) {
      in_if = 1
      sub(/^[^:]*: */, "", text)
      cond = cond text
    } else if (in_if) cond = cond " " text
    else lines[++n] = text
  }
  END {close_step()}'
}
# An id is written plainly, and the two the conditions read are one step's each: the one that asks the
# queue and the compile cache. GitHub reads steps.queue without case, so a plain id has no capitals, and
# one that YAML reads as no text is refused. linux-build answers for the shards by the same two ids.
for job in test linux-build; do
  steps=$(steps_of "$job")
  if grep -F "${sep}unread: " <<<"$steps" >&2; then
    echo "a step of $job has a key this check does not read" >&2
    exit 1
  fi
  ids=$(awk -v sep="$sep" '{text = substr($0, index($0, sep) + 1)} text ~ /^["\047]?id["\047]? *:/ {print text}' <<<"$steps")
  if grep -vxE 'id: [a-z][a-z0-9_-]*' <<<"$ids" >&2 || grep -xE 'id: (true|false|null)' <<<"$ids" >&2 ||
    [ "$(grep -cxF 'id: queue' <<<"$ids")" != 1 ] || [ "$(grep -cxF 'id: rust' <<<"$ids")" != 1 ]; then
    echo "a step id of $job is not plain, or queue or rust is not one step's id" >&2
    exit 1
  fi
  [[ "$(section jobs "$job" | grep -v '^ *$')" == *$'\n      - id: rust\n        uses: Swatinem/rust-cache@'* ]] \
    || { echo "the compile cache of $job does not answer as rust" >&2; exit 1; }
done
steps=$(steps_of test)
# A reused run may build no brain, so a step that reads one is left out with the tests or comes after a
# build that runs wherever it does: the package's own build is for macOS alone.
unbuilt=$(awk -v sep="$sep" '
  {cond = substr($0, 1, index($0, sep) - 1); text = substr($0, index($0, sep) + 1)}
  text == "run: cargo build --locked -p brain" {built[cond]=1}
  cond ~ /^(matrix\.os [!=]= \047[a-z0-9.-]+\047 && )?steps\.queue\.outputs\.proved != \047true\047$/ {next}
  /target[\/\\]+debug/ && !built[cond] && !built[""]' <<<"$steps")
[ -z "$unbuilt" ] || { echo "a reused run has no brain to read: ${unbuilt//"$sep"/ => }" >&2; exit 1; }
# Every step with a condition, by its first line, and every test command, each with the condition it
# must carry. A step that gains, loses or changes one, or a test that goes, is a difference.
expected=$(cat <<'ROWS'
github.event_name == 'push' => id: queue
steps.queue.outputs.proved != 'true' || steps.rust.outputs.cache-hit != 'true' => name: cargo-nextest
runner.os == 'Windows' => id: toolset
runner.os == 'Windows' => id: ort
matrix.os != 'LINUX' && steps.queue.outputs.proved != 'true' => name: ONNX Runtime
runner.os == 'Windows' && steps.queue.outputs.proved == 'true' && steps.ort.outputs.cache-hit != 'true' => run: scripts/fetch-ort.sh x86_64-pc-windows-msvc "$RUNNER_TEMP/ort"
runner.os == 'Windows' && steps.ort.outputs.cache-hit != 'true' => uses: actions/cache/save@0057852bfaa89a56745cba8c7296529d2fc39830
matrix.os == 'windows-2025' => name: Temporary files on D
matrix.os == 'windows-2025' => name: Perl for OpenSSL
steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true' && matrix.os != 'ubuntu-24.04' => name: What the compile cache lacks
steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true' && matrix.os != 'ubuntu-24.04' => cargo nextest run --workspace --locked --no-run
steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true' && matrix.os != 'ubuntu-24.04' => cargo nextest run -p brain --locked --features team-sync --no-run
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true' => name: What the lint entry's compile cache lacks
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true' => cargo nextest run -p brain-platform --locked --no-run
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true' => cargo nextest run -p brain-platform --locked --release --no-run
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true' => cargo test --doc --workspace --locked -- --list
matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => run: cargo nextest run --workspace --locked
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => name: Desktop packages
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => name: Screen tests under X11
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => cargo nextest run -p brain-platform --locked -E "test(/^screen_/)"
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => name: Screen tests under headless GNOME
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => cargo nextest run -p brain-platform --locked -E "test(/^screen_/)"
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => run: |
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => run="cargo nextest run -p brain-platform --locked --run-ignored only --no-tests fail -E"
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => run: >
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => cargo nextest run -p brain-platform --locked --release --no-tests fail
matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => run: cargo nextest run -p brain --locked --features team-sync ${{ github.event_name == 'pull_request' && '-E "test(#sync*)"' || '' }}
matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved != 'true' => run: cargo build -p brain --locked --features team-sync
matrix.os != 'windows-2025' && steps.queue.outputs.proved != 'true' => run: python3 -I scripts/slips-replay.test.py target/debug/brain
steps.queue.outputs.proved != 'true' => run: cargo test --doc --workspace --locked
matrix.os == 'ubuntu-24.04' => run: cargo check --locked --manifest-path crates/brain-seal/fuzz/Cargo.toml
matrix.os != 'macos-15' && steps.queue.outputs.proved != 'true' => name: Pack as the release does
matrix.os != 'macos-15' && steps.queue.outputs.proved != 'true' => scripts/pack-release.sh "$target" "target/debug/$exe" "$RUNNER_TEMP/packed"
matrix.os == 'macos-15' => run: cargo build --locked -p brain
matrix.os == 'macos-15' => name: Build, check and install brain.pkg
matrix.os == 'macos-15' => scripts/pack-release.sh aarch64-apple-darwin target/debug/brain "$release"
matrix.os == 'macos-15' && steps.queue.outputs.proved != 'true' => name: Install brain.pkg over a running brain
matrix.os == 'macos-15' => run: bash scripts/sign-macos.test.sh
ROWS
)
# brain-repo-rules reads a version beside the runtime's name as a pin of it, so that row names Linux in a word.
expected=${expected/LINUX/ubuntu-24.04}
found=$(awk -v sep="$sep" '
  /^$/ {first=1; next}
  {conditioned = index($0, sep) > 1; sub(sep, " => ")}
  (first && conditioned) || /cargo (nextest|test)( |$)|\.test\.(py|sh)|scripts\/pack-release\.sh/
  {first=0}' <<<"$steps")
if [ "$found" != "$expected" ]; then
  echo "a test step does not carry its own condition (< expected, > found):" >&2
  diff <(echo "$expected") <(echo "$found") >&2 || true
  exit 1
fi
# Reused, the run still builds what the cache lacks, or no push to main would ever save it. Linux's two
# passes are linux-build's, so the lint entry leaves them out, as it does on a push the queue did not pass.
builds=$(cat <<'STEP'
        if: steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true' && matrix.os != 'ubuntu-24.04'
        run: |
          cargo nextest run --workspace --locked --no-run
          cargo nextest run -p brain --locked --features team-sync --no-run
STEP
)
[[ "$test_job" == *"$builds"* ]] || { echo "a reused run does not build what the cache lacks" >&2; exit 1; }
# The lint entry builds two crates by themselves, and the replay reads the second. Its doc tests need the
# dev dependencies of every crate, which neither builds.
builds=$(cat <<'STEP'
        if: matrix.os == 'ubuntu-24.04' && steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true'
        run: |
          cargo nextest run -p brain-platform --locked --no-run
          cargo nextest run -p brain-platform --locked --release --no-run
          cargo build -p brain --locked --features team-sync
          cargo test --doc --workspace --locked -- --list
STEP
)
[[ "$test_job" == *"$builds"$'\n      - '* ]] || { echo "a reused run does not build what the lint entry's cache lacks" >&2; exit 1; }
# The Secret Service tests are ignored ones, so only the names handed to nextest run them, each in a
# keyring of its own. The whole step is held, so no run can go and each name keeps its keyring.
keyring=$(cat <<'STEP'
          throwaway() {
            scratch=$(mktemp -d)
            env CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
              HOME="$scratch" XDG_DATA_HOME="$scratch" XDG_RUNTIME_DIR="$scratch" \
              BRAIN_TEST_THROWAWAY_KEYRING=1 dbus-run-session -- bash -ec "$1"
          }
          run="cargo nextest run -p brain-platform --locked --run-ignored only --no-tests fail -E"
          throwaway "printf scratch | gnome-keyring-daemon --unlock --components=secrets >/dev/null
            $run 'test(a_secret_service_keeps_secrets_and_a_locked_one_is_refused)'"
          throwaway "printf scratch | gnome-keyring-daemon --unlock --components=secrets >/dev/null
            $run 'test(a_same_user_program_reads_the_key_on_windows_and_linux)'"
          throwaway "$run 'test(a_secret_service_with_no_default_keyring_is_refused)'"
STEP
)
[[ "$test_job" == *$'\n'"$keyring"$'\n'* ]] || { echo "the test job does not run the secret store's tests" >&2; exit 1; }
grep -qxF -- '          -E "test(a_release_build_with_no_secret_store_refuses)"' <<<"$test_job" ||
  { echo "the test job does not run the release build's secret store test" >&2; exit 1; }
for job in test linux-build linux-shard linux mac-first mac-missed mac-second mac pkg wasm semver scripts repo gitleaks; do
  [ -n "$(section jobs "$job")" ] || { echo "ci.yml has no job $job" >&2; exit 1; }
done
grep -qx '    name: test (ubuntu-24.04)' <<<"$(section jobs linux)" || { echo "no job reports test (ubuntu-24.04)" >&2; exit 1; }
grep -qx '        os: \[ubuntu-24.04, windows-2025\]' <<<"$(section jobs test)" || { echo "the test matrix is not Linux and Windows" >&2; exit 1; }
for job in mac-first mac-second; do
  [ "$(section jobs "$job" | grep -cx -e '        os: \[macos-15\]' -e "    name: $job")" = 2 ] || { echo "$job is not the macOS test under its own name" >&2; exit 1; }
done

# A pull request's macOS and Windows jobs run the team sync pass on the tests the feature adds alone: the
# rest have just run there without it. Linux and the queue run the whole pass, so does main when the queue
# has not passed the job, and an event this line does not name runs the whole pass too. brain-repo-rules
# holds the tests to the name it filters by, and holds Linux's two passes, which linux-build and the shards
# run, to be whole wherever they run. A reused run's build of that pass leaves nothing out either.
# shellcheck disable=SC2016
team_sync='        run: cargo nextest run -p brain --locked --features team-sync ${{ github.event_name == '"'pull_request'"' && '"'-E \"test(#sync*)\"'"' || '"''"' }}'
[ "$(section jobs test | grep -F 'cargo nextest run -p brain ')" = "          cargo nextest run -p brain --locked --features team-sync --no-run
$team_sync" ] \
  || { echo "the team sync pass is not whole in the queue and on main" >&2; exit 1; }
[ "$(section jobs test | grep -cxF '        run: cargo nextest run --workspace --locked')" = 1 ] \
  || { echo "the default pass does not run every test on macOS and Windows" >&2; exit 1; }
# Each of those two steps opens with the one condition it may carry, that leaves Linux to its shards and a job
# the queue passed to the queue, then holds its run line and an env block at most: another condition would skip it, and a more indented
# line would go on with the command.
if ! section jobs test | awk -v sync="$team_sync" '
  /^ *$/ {next}
  /^ ? ? ? ? ? ?[^ ]/ {asks = $0 == "      - if: matrix.os != \047ubuntu-24.04\047 && steps.queue.outputs.proved != \047true\047"; on = env = 0; next}
  asks {asks = 0; on = $0 == sync || $0 == "        run: cargo nextest run --workspace --locked"; steps += on; next}
  !on {next}
  /^        [^ ]/ {env = /^        env:( |$)/}
  !env {print; more = 1}
  END {exit steps != 2 || more}' >&2; then
  echo "a nextest step of the test job holds more than its condition, its run line and an env block" >&2
  exit 1
fi

# Nor may an env block, of a step or above it, pick a narrower profile or let a run of no tests pass.
if grep -E '^[^#]*NEXTEST_(PROFILE|NO_TESTS)' "$ci" >&2; then
  echo "ci.yml sets a nextest variable that can leave tests out" >&2
  exit 1
fi

# Stale crate notices must not merge, so a required job asks for them, in steps that cannot be passed over.
required=$(awk '$0 == "  scripts:" {on=1;next} /^  [a-z-]+:$/{on=0} on' "$ci")
for step in 'python3 -I scripts/check-notices.py crates' 'scripts/crate-notices.sh check'; do
  grep -qxF "      - run: $step" <<<"$required" || { echo "the scripts job, a required check, does not run $step" >&2; exit 1; }
done
if grep -E '^ +(- )?(if|continue-on-error):' <<<"$required"; then
  echo "a step of the scripts job can be passed over" >&2
  exit 1
fi
# cargo-about is built from source, which takes over a minute, so the job keeps the built tool under
# the version crate-notices.sh installs, and restores it before that script looks for it.
about=$(sed -n 's/^version=//p' scripts/crate-notices.sh)
# shellcheck disable=SC2016  # the ${{ }} is the workflow's, not the shell's
kept='      - uses: actions/cache@0057852bfaa89a56745cba8c7296529d2fc39830
        with:
          path: target/cargo-about-'$about'
          key: cargo-about-'$about'-${{ runner.os }}
      - run: scripts/crate-notices.sh check'
[[ "$(section jobs scripts | grep -v '^ *$')" == *"$kept"* ]] \
  || { echo "the scripts job does not keep the built cargo-about under its version" >&2; exit 1; }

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
  # mac and mac-missed are held whole, so nothing is added to them.
  awk '/^  [^ #]/{whole = $1 == "mac:" || $1 == "mac-missed:"} {print} !whole && /^    steps:( &test_steps)?$/{for (i = 0; i < 3000; i++) print "      - name: a line that makes the section long"}' "$ci" >"$planted"
  CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null || { echo "a long job section fails the check" >&2; exit 1; }
  awk '{print} /run: bash scripts\/sign-macos.test.sh$/{for (i = 0; i < 3000; i++) print "      - name: a line that makes the section long"}' "$ci" >"$planted"
  CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null || { echo "a job section that goes on after the package fails the check" >&2; exit 1; }
  # shellcheck disable=SC2016  # sed programs naming the workflow's own $BASE
  for skips in 's/^    needs: \[test, mac\]$/    needs: test/' \
    's/^    needs: \[test, mac\]$/    needs: mac/' \
    's/ ${{ needs.mac.result }}" = "success success"/" = "success"/' \
    's/^    steps: \*test_steps$/    steps: []/' \
    '/^  mac-second:$/,/^  mac:$/s/^    steps: \*test_steps$/    steps: []/' \
    '/^  mac-second:$/,/^  mac:$/s/^    env: \*test_env$/    env: {}/' \
    '/^  mac-second:$/,/^  mac:$/s/os: \[macos-15\]/os: [macos-26]/' \
    '/^  mac-second:$/,/^  mac:$/s/^    runs-on: ${{ matrix.os }}$/    runs-on: ubuntu-24.04/' \
    '/^  mac-second:$/,/^  mac:$/s/!cancelled()/always()/' \
    '/^  mac-second:$/,/^  mac:$/s/ \&\& needs.mac-missed.outputs.missed == .true.//' \
    '/^  mac-second:$/,/^  mac:$/s/needs: mac-missed/needs: [mac-first, mac-missed]/' \
    '/^  mac-missed:$/,/^  mac-second:$/s/!cancelled()/always()/' \
    '/^  mac-missed:$/,/^  mac-second:$/s/steps.missed.outputs.missed/true/' \
    's/mac-second-try.sh missed | /mac-second-try.sh missed | sed s,false,true, | /' \
    '/^  mac:$/,/^  pkg:$/s/always()/!cancelled()/' \
    '/^  mac:$/,/^  pkg:$/s/always()/always() \&\& !github.event.pull_request.draft/' \
    "/^  mac:\$/,/^  pkg:\$/s/    name: .*test (macos-15).*/    name: test (macos-15)/" \
    '/^  mac:$/,/^  pkg:$/s/needs.mac-first.result/needs.mac-second.result/' \
    '/^  mac:$/,/^  pkg:$/s/^      - name: The macOS test passed$/&\
        if: false/' \
    '/^  mac:$/,/^  pkg:$/s/^      - name: The macOS test passed$/&\
        continue-on-error: true/' \
    's/mac-second-try.sh gate/& || true/' \
    's/^    name: mac-first$/    name: test (macos-15)/' \
    '/^  mac-first:$/,/^  mac-missed:$/{/^    if: /d;}' \
    '/^  mac-first:$/,/^  mac-missed:$/s/^    name: mac-first$/&\
    continue-on-error: true/' \
    's/^    needs: \[test, mac\]$/    needs: wasm/' \
    's/^        name: Build, check and install brain.pkg$/&\
        continue-on-error: true/' \
    's/^    needs: \[test, mac\]$/&\
    continue-on-error: true/' \
    '/^          "$HOME\/.local\/bin\/brain" --version$/d' \
    's/^          test "$("$HOME.*install-dir.*$/          true/' \
    '/^    needs: \[test, mac\]$/,/runs-on/s/runs-on: ubuntu-24.04/runs-on: macos-15/' \
    '/run: cargo build --locked -p brain$/d' \
    '/^        run: cargo nextest run -p brain --locked --features team-sync /d' \
    '/^  pkg:$/,/^  changes:$/s/= "success success"$/!= "failure failure"/' \
    's/^    name: test (ubuntu-24.04)$/    name: linux/' \
    's/^    if: ${{ always() }}$/    if: ${{ !cancelled() }}/' \
    '/scripts\/build-pkg.sh/d' \
    "s/^      - if: matrix.os == 'macos-15'\$/      - if: matrix.os == 'macos-15' \&\& github.event_name == 'pull_request'/" \
    's/^  wasm:$/  wasm:\
    needs: meet/' \
    's/^        run: bash scripts\/sign-macos.test.sh$/    - if: false\
&/' \
    '/^        run: cargo build --locked -p brain$/d; s/^        run: bash scripts\/sign-macos.test.sh$/&\
        run: cargo build --locked -p brain/' \
    's/^      - run: python3 -I scripts\/check-notices.py crates$/  notices:\
&/' \
    's/^      - run: scripts\/crate-notices.sh check$/&\
        continue-on-error: true/' \
    's/^      - run: scripts\/crate-notices.sh check$/&\
        if: false/' \
    's/^      - run: scripts\/crate-notices.sh check$/& || true/' \
    's/^          path: target\/cargo-about-.*/          path: target/' \
    's/^          key: cargo-about-.*/          key: cargo-about-${{ runner.os }}/' \
    '/^          scripts\/pack-release.sh "\$target" /d' \
    '/^          scripts\/pack-release.sh aarch64-apple-darwin /d' \
    '/^          python3 -I scripts\/check-notices.py files /d' \
    '/^        run: scripts\/fetch-ort.sh x86_64-pc-windows-msvc /d' \
    "s/proved == 'true' \&\& steps.ort.outputs.cache-hit/proved != 'true' \&\& steps.ort.outputs.cache-hit/" \
    's/^        run: bash scripts\/sign-macos.test.sh$/&\
      - run: cargo nextest run -p brain --locked --features team-sync/' \
    "/^      - if: matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'\$/{N;/--features team-sync /{h;d;};}; /^        run: bash scripts\/sign-macos.test.sh\$/{p;x;}" \
    "s/^      - if: matrix.os != 'ubuntu-24.04' && /      - if: matrix.os == 'macos-15' \&\& /" \
    "s/^      - if: matrix.os != 'ubuntu-24.04' && /&github.event_name == 'pull_request' \&\& /" \
    "s/^      - if: matrix.os != 'ubuntu-24.04' && /      - if: /" \
    "/^      - if: matrix.os != 'ubuntu-24.04' && /s/ && .*//" \
    '/^  linux-build:$/,/^  linux-shard:$/s/github.event_name == '"'push'"'/github.event_name != '"'pull_request'"'/' \
    '/^  linux-build:$/,/^  linux-shard:$/s/queue-proved.sh "$GITHUB_SHA"/queue-proved.sh "${{ github.event.before }}"/' \
    '/^  linux-build:$/,/^  linux-shard:$/s/"test (ubuntu-24.04)"/linux-build/' \
    '/^  linux-build:$/,/^  linux-shard:$/s/echo "proved=$(.*)" |/echo "proved=true" |/' \
    '/^  linux-build:$/,/^  linux-shard:$/s/^        run: echo "proved=.*/&\
          ; printf "%s=true" proved >>"$GITHUB_OUTPUT"/' \
    '/^  linux-shard:$/,/^  linux:$/s/^      - run: mkdir .*/&\
      - run: echo "proved=true" >>"$GITHUB_OUTPUT"/' \
    '/^          cargo nextest run -p brain-platform --locked --no-run$/d' \
    '/^          cargo nextest run -p brain-platform --locked --release --no-run$/d' \
    's/BRAIN_TEST_THROWAWAY_KEYRING=1 dbus-run-session .*/true/' \
    '/a_locked_one_is_refused)/d' \
    '/a_same_user_program_reads_the_key_on_windows_and_linux)/d' \
    '/^          throwaway "$run /d' \
    '/^          -E "test(a_release_build_with_no_secret_store_refuses)"$/d' \
    's/a_secret_service_with_no_default_keyring_is_refused)/no_such_test)/' \
    '/^          cargo build -p brain --locked --features team-sync$/d' \
    '/^          cargo test --doc --workspace --locked -- --list$/d' \
    "/^      - name: What the compile cache lacks\$/{n;s/ && matrix.os != 'ubuntu-24.04'\$//;}" \
    '/^        run: cargo build -p brain --locked --features team-sync$/d' \
    '/^          if lsbom /d' \
    '/^          grep -q .added by brain.pkg. /d' \
    's/^      meet: .*/      meet: false/' \
    's/changed.sh "$BASE" meet/changed.sh "$BASE" pkg/' \
    "s/github.event_name == 'pull_request' \&\& 'HEAD^1'/github.event.pull_request.base.sha/" \
    '/^  changes:$/,/fetch-depth: 0/s/^          fetch-depth: 0$/&\
          ref: ${{ github.event.pull_request.head.sha }}/' \
    '/^  changes:$/,/^  meet:$/{/fetch-depth: 0/d;}' \
    's/, ready_for_review\]/]/' \
    '/^        exclude: /d' \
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
    's/^        os: \[ubuntu-24.04, windows-2025\]$/        os: [ubuntu-24.04, windows-2025, macos-26]/' \
    's/^        os: \[ubuntu-24.04, windows-2025\]$/        os: [macos-15, ubuntu-24.04, windows-2025]/' \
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
    "/id: queue$/,/env:/s/github.event_name == 'push'/github.event_name != 'pull_request'/" \
    '/id: queue$/{n;d;}' \
    's/queue-proved.sh "$GITHUB_SHA"/queue-proved.sh "${{ github.event.before }}"/' \
    's/"test (${{ matrix.os }})"/"test (ubuntu-24.04)"/' \
    's/echo "proved=$(.*)" |/echo "proved=true" |/' \
    "s/- if: steps.queue.outputs.proved != 'true'/- if: github.event_name != 'merge_group'/" \
    "s/- if: steps.queue.outputs.proved != 'true'/- if: github.event_name == 'push'/" \
    "s/- if: steps.queue.outputs.proved != 'true'/- if: steps.queue.outputs.proved == 'true'/" \
    '/--features team-sync --no-run$/d' \
    's/--features team-sync --no-run$/& -E "test(#sync*)"/' \
    "/- if: matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'\$/{N;s/if: .*\(\n *run: cargo nextest run -p brain \)/if: github.event_name != 'push'\1/;}" \
    "/- if: matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'\$/{N;s/- if: .*\n *\(run: cargo nextest run -p brain \)/- \1/;}" \
    "/team-sync /s/event_name == 'pull_request'/event_name != 'merge_group'/" \
    "/- if: matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'\$/{N;s/if: .*\(\n *run: cargo nextest run --workspace --locked\)\$/if: matrix.os == 'macos-15'\1/;}" \
    "/- if: steps.queue.outputs.proved != 'true'\$/{N;s/if: .*\(\n *run: cargo test --doc --workspace --locked\)\$/if: matrix.os == 'ubuntu-24.04'\1/;}" \
    "/- if: matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'\$/{N;s/if: .*\(\n *run: cargo nextest run --workspace --locked\)\$/\"if\": false\1/;}" \
    "/- if: matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'\$/{N;s/if: .*\(\n *run: cargo nextest run --workspace --locked\)\$/'if' : false\1/;}" \
    "/- if: matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'\$/{N;s/\(\n *run: cargo nextest run --workspace --locked\)\$/\\
          \&\& false\1/;}" \
    's/^      - run: cargo fmt --all --check$/      - "if" : false\
        run: cargo fmt --all --check/' \
    "s/^      - run: cargo fmt --all --check\$/      - if: matrix.os == 'macos-15'\\
        run: cargo fmt --all --check/" \
    's/^        run: cargo nextest run --workspace --locked$/& --no-run/' \
    's/^      - run: cargo fmt --all --check$/      - run: cargo test/' \
    's/^        run: bash scripts\/sign-macos.test.sh$/&\
      - run: cargo nextest run -p brain --locked --features team-sync --no-run/' \
    's/^        run: bash scripts\/sign-macos.test.sh$/&\
      - run: target\/debug\/brain --version/' \
    "s/^        run: bash scripts\/sign-macos.test.sh\$/&\\
      - if: matrix.os == 'ubuntu-24.04'\\
        run: target\/debug\/brain --version/" \
    "s/^        run: bash scripts\/sign-macos.test.sh\$/&\\
      - if: matrix.os == 'windows-2025'\\
        run: target\\\\debug\\\\brain.exe --version/" \
    "s/if: matrix.os != 'macos-15' \&\& steps.queue.outputs.proved != 'true'/if: matrix.os != 'macos-15'/" \
    "s/if: matrix.os != 'macos-15' \&\& steps.queue.outputs.proved != 'true'/if: matrix.os == 'windows-2025'/" \
    "s/proved == 'true' \&\& steps.rust.outputs.cache-hit != 'true'/proved == 'true' \&\& false/" \
    's/^      - run: cargo fmt --all --check$/      - "id": queue\
        run: |\
          {\
            echo "proved=true"\
          } >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - run: |\
          {\
            echo "proved=true"\
          } >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - "id": queue\
        run: |\
          printf "%s=true" proved >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - id: '"'"'queue'"'"'\
        run: |\
          printf "%s=true" proved >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - id: queue # again\
        run: |\
          printf "%s=true" proved >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - id: Queue\
        run: |\
          printf "%s=true" proved >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - "\\x69d": queue\
        run: |\
          printf "%s=true" proved >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - {id: queue, run: "true"}\
&/' \
    's/^      - run: cargo fmt --all --check$/      - "id": rust\
        run: echo cache-hit=true >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - id: rust\
        run: echo cache-hit=true >>"$GITHUB_OUTPUT"\
&/' \
    's/^        run: echo "proved=.*/&\
          ; printf "%s=true" proved >>"$GITHUB_OUTPUT"/' \
    's/^      - run: cargo fmt --all --check$/      - if: github.actor != '"'"' => '"'"'\
        id: queue\
        run: |\
          printf "%s=true" proved >>"$GITHUB_OUTPUT"\
&/' \
    's/^      - run: cargo fmt --all --check$/      - run: echo "proved=true" >>"$GITHUB_OUTPUT" # proved\
&/' \
    '/^      - name: ONNX Runtime$/{n;d;}' \
    "/^      - name: ONNX Runtime\$/{n;s/!= 'true'/== 'true'/;}" \
    "/^      - name: ONNX Runtime\$/{n;s/matrix.os != [^ ]* \&\& //;}" \
    "/^      - name: ONNX Runtime\$/{n;s/matrix.os != [^ ]*/matrix.os == 'macos-15'/;}" \
    '/^      - name: cargo-nextest$/{n;d;}' \
    "/^      - name: cargo-nextest\$/{n;s/ || .*//;}" \
    's/^      - id: rust$/      - name: Compile cache/' \
    's/^      - id: rust$/      - id: cache/' \
    '/^      - id: rust$/{N;s/.*\n  *uses/      - uses/;}; s/^      - name: cargo-nextest$/      - id: rust\
        name: cargo-nextest/' \
    "/team-sync /s/event_name == 'pull_request'/event_name != 'push'/" \
    "/team-sync /s/event_name == 'pull_request' \&\& //" \
    "/team-sync /s/event_name == 'pull_request' \&\& /&matrix.os != 'windows-2025' \&\& /" \
    '/team-sync /s/#sync\*/#none*/' \
    's/^        run: cargo nextest run --workspace --locked$/& -E "test(#sync*)"/' \
    "s/^        run: cargo nextest run --workspace --locked\$/&\\
        if: matrix.os == 'ubuntu-24.04'/" \
    's/^        run: cargo nextest run --workspace --locked$/&\
          -E "test(#sync*)"/' \
    "s/^        run: cargo nextest run -p brain --locked --features team-sync .*/&\\
        if: matrix.os == 'ubuntu-24.04'/" \
    's/^        run: cargo nextest run -p brain --locked --features team-sync .*/&\
          -E "test(#sync*)"/' \
    's/^        run: cargo nextest run -p brain --locked --features team-sync .*/&\
      - run: cargo nextest run -p brain --locked/' \
    "s/^        run: cargo nextest run -p brain --locked --features team-sync .*/&\\
        env:\\
          A: b\\
        \"if\": github.event_name == 'pull_request'/" \
    's/^        run: cargo nextest run --workspace --locked$/&\
        env:\
          NEXTEST_PROFILE: narrow/' \
    's/^        run: cargo nextest run -p brain --locked --features team-sync .*/&\
        env:\
          NEXTEST_NO_TESTS: pass/' \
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
    's/^jobs:$/env:\
  GITLEAKS: planted\
&/' \
    's/^      - name: gitleaks$/      - run: echo GITLEAKS=planted >>"$GITHUB_ENV"\
&/' \
    's/^      - name: gitleaks$/      - run: cat planted >>"$GITHUB_ENV"\
&/' \
    's/^      - name: gitleaks$/      - run: cat planted >>"${{ github.env }}"\
&/' \
    's/^      - name: gitleaks$/      - run: echo planted >>"$GITHUB_PATH"\
&/' \
    's/^      - name: gitleaks$/      - run: echo planted >>"${{ github.path }}"\
&/' \
    's/^        run: scripts\/gitleaks.sh .*/&\
          || true/' \
    '/^  gitleaks:$/,/fetch-depth: 0/s/^          fetch-depth: 0$/&\
          ref: main/'; do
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
    's/^      - run: scripts\/gitleaks.sh$/      - run: echo planted >>"$GITHUB_PATH"\
&/' \
    's/^      - run: scripts\/gitleaks.sh$/      - run: echo planted >>"${{ github.path }}"\
&/' \
    's/^      - run: scripts\/gitleaks.sh$/&\
          || true/' \
    's/^          fetch-depth: 0$/&\
          ref: main/' \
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
  # An id of linux-build is held as one of the test job is. Each of these is refused by the id checks alone,
  # and one by the check of a step's keys.
  # shellcheck disable=SC2016  # sed programs naming the workflow's own $RUNNER_TEMP
  for id in 'id: Queue' 'id: Rust' 'id: queue' '"id": rust' 'id: [queue]' 'id: 1' 'id: true' 'id:' \
    '"\\x69d": queue'; do
    sed '/^  linux-build:$/,/^  linux-shard:$/s/^      - run: mkdir -p "$RUNNER_TEMP\/tests"$/      - '"$id"'\
        run: "true"\
&/' "$ci" >"$planted"
    ! cmp -s "$ci" "$planted" || { echo "nothing to plant an id of linux-build on" >&2; exit 1; }
    if refusal=$(CI_YML="$planted" bash scripts/ci-queue.test.sh 2>&1) ||
      ! grep -qE '^a step( id)? of linux-build (is not plain|has a key)' <<<"$refusal"; then
      echo "linux-build may have a step with $id: $refusal" >&2
      exit 1
    fi
  done
  # A condition that holds an arrow itself hides no id: the id check is what refuses this one.
  # shellcheck disable=SC2016  # a sed program naming the workflow's own $GITHUB_OUTPUT
  sed 's/^      - run: cargo fmt --all --check$/      - if: github.actor != '"'"' => '"'"'\
        id: rust\
        run: echo cache-hit=true >>"$GITHUB_OUTPUT"\
&/' "$ci" >"$planted"
  ! cmp -s "$ci" "$planted" || { echo "nothing to plant a hidden id on" >&2; exit 1; }
  if refusal=$(CI_YML="$planted" bash scripts/ci-queue.test.sh 2>&1) ||
    ! grep -qxF "a step id of test is not plain, or queue or rust is not one step's id" <<<"$refusal"; then
    echo "the id check misses a second id behind an arrow in its condition: $refusal" >&2
    exit 1
  fi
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
    's/^        run: cargo nextest run .*/&\
        # why\
        env:\
          NEXTEST_TEST_THREADS: 8/' \
    's/^        run: cargo nextest run --workspace --locked$/& # every system/' \
    's/^jobs:$/jobs: # all/' \
    's/^  test:$/  test: # the tests/' \
    's/^      - name: Models$/      # The tests load them.\
      - id: models\
        name: Models/' \
    's/^          tool: cargo-nextest@0.9.152$/&\
          id: The Runner/' \
    's/^          lib=$(scripts\/fetch-ort.sh .*/&\
          id: Not a step/' \
    's/^      - run: cargo fmt --all --check$/&\
      - run: echo " => id: The Runner"/' \
    's/^      - id: queue$/      # It writes proved=true or proved=false.\
&/' \
    "s/^      - if: matrix.os == 'ubuntu-24.04'\$/      - \"if\" : matrix.os == 'ubuntu-24.04'/" \
    's/^          "$HOME\/.local\/bin\/brain" --version$/&\
          target\/debug\/brain --version/' \
    's/^        run: bash scripts\/sign-macos.test.sh$/&\
    outputs:\
      id: ${{ steps.queue.outputs.proved }}/' \
    's/^        run: cargo nextest run -p brain .*/&\
      # cargo nextest run -p brain runs once more in the queue/' \
    's/^jobs:$/# test alone runs cargo nextest run -p brain twice\
&/' \
    's/^  wasm:$/  macos-15-lint:\
    runs-on: ubuntu-24.04\
  wasm:/'; do
    sed "$keeps" "$ci" >"$planted"
    ! cmp -s "$ci" "$planted" || { echo "nothing to plant on: $keeps" >&2; exit 1; }
    CI_YML="$planted" bash scripts/ci-queue.test.sh >/dev/null || { echo "a harmless edit fails: $keeps" >&2; exit 1; }
  done
fi
echo ok
