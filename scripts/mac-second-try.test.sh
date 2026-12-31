#!/bin/sh
# Drives mac-second-try.sh against a stand-in gh that answers from JSON through the script's own -q filter,
# and then ci.yml's jobs in order, as GitHub would start them: which tries start, and what the gate says.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
# shellcheck source=scripts/ci-names.sh
. "$here/ci-names.sh"
mac_first=$(ci_name mac-first) mac_first_skipped=$(ci_name mac-first skipped)

cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
echo asked >>"$here/asked"
[ "$1 $2 $3" = "api repos/o/r/actions/runs/7/jobs?per_page=100 -q" ] || exit 1
# What "later" holds is GitHub's answer from the third time on.
[ ! -f "$here/later" ] || [ "$(wc -l <"$here/asked")" -lt 3 ] || mv "$here/later" "$here/jobs.json"
jq -r "$4" "$here/jobs.json"
STUB
printf '#!/bin/sh\n' >"$work/sleep"
chmod +x "$work/gh" "$work/sleep"

# job <conclusion, or none while it runs> <runner> [step]: the first macOS test, beside a job that is not asked about.
job() {
  name=$mac_first
  [ "$1" != skipped ] || name=$mac_first_skipped
  jq -n --arg n "$name" --arg c "$1" --arg r "$2" --arg s "${3:-}" '{jobs: [{name: "test (windows-2025)", status: "completed",
      conclusion: "cancelled", runner_name: "", steps: []}, {name: $n,
      status: (if $c == "none" then "in_progress" else "completed" end), conclusion: (if $c == "none" then null else $c end),
      runner_name: $r, steps: (if $s == "" then [] else [{name: $s}] end)}]}'
}
missed() {
  rm -f "$work/asked"
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r GITHUB_RUN_ID=7 sh "$here/mac-second-try.sh" missed 2>/dev/null
}
# asks <name> <true|false> [times asked]
asks() {
  got=$(missed) || got="exit $?"
  [ "$got" = "missed=$2" ] || { echo "FAIL: $1: expected $2, got $got"; failed=1; }
  times=$(wc -l <"$work/asked" | tr -d ' ')
  [ "$times" = "${3:-1}" ] || { echo "FAIL: $1: asked $times times, not ${3:-1}"; failed=1; }
}

job cancelled '' >"$work/jobs.json"
asks "a job GitHub cancelled with no runner" true
job failure '' >"$work/jobs.json"
asks "a job with no runner that is called a failure" true
jq '(.jobs[] | .runner_name) = null | del(.jobs[].steps)' "$work/jobs.json" >"$work/null" && mv "$work/null" "$work/jobs.json"
asks "a job whose runner is null and whose steps are not named" true
job failure r 'Set up job' >"$work/jobs.json"
asks "a red test" false
job cancelled r 'Set up job' >"$work/jobs.json"
asks "a test that hung or was cancelled on its runner" false
job cancelled r >"$work/jobs.json"
asks "a job cancelled on its runner before a step was listed" false
job timed_out r >"$work/jobs.json"
asks "a test that timed out" false
job timed_out '' >"$work/jobs.json"
asks "a test that timed out, its runner not named" false
job failure '' 'Set up job' >"$work/jobs.json"
asks "a job with steps and no runner's name" false
job success r >"$work/jobs.json"
asks "a green test" false
job skipped '' >"$work/jobs.json"
asks "a skipped test" false
job none '' >"$work/jobs.json"
asks "a job that never ends in GitHub's list" false 6
job cancelled '' >"$work/later"
asks "a list that lags behind the job" true 3
echo '{"jobs":[]}' >"$work/jobs.json"
asks "a list without the job" false 6
job cancelled '' | jq '.jobs += [.jobs[1]]' >"$work/jobs.json"
asks "two jobs of that name" false 6
rm "$work/jobs.json"
asks "a list that cannot be read" false 6

# One run of ci.yml's macOS jobs. As GitHub does, a job that does not start is "skipped" and gives no output;
# the conditions here are ci.yml's, which ci-queue.test.sh holds word for word.
# run <name> <pass|red> <first> <runner of the first> <second, if it starts> <second starts: yes|no> [cancelled|draft]
# The word cancelled stops the run before the second could start. One stopped during the second needs no word:
# the second has started, and its result is cancelled.
run() {
  first=$3 second=skipped said='' started=no draft=false over=no
  case ${7:-} in cancelled) over=yes ;; draft) draft=true ;; esac
  if [ "$draft" = false ]; then
    step=''
    [ -z "$4" ] || step='Set up job'
    # A later job sees a job GitHub never gave a runner as abandoned, where GitHub's list says cancelled.
    listed=$first
    [ "$listed" != abandoned ] || listed=cancelled
    job "$listed" "$4" "$step" >"$work/jobs.json"
    case $over$first in yes* | nosuccess | noskipped) ;; *) said=$(missed) ;; esac
    [ "$said" != missed=true ] || { started=yes second=$5; }
  fi
  got=pass
  DRAFT=$draft FIRST=$first MISSED=${said#missed=} SECOND=$second sh "$here/mac-second-try.sh" gate >/dev/null 2>&1 || got=red
  [ "$got $started" = "$2 $6" ] || { echo "FAIL: $1: expected $2 and second $6, got $got and $started"; failed=1; }
}
run "first green" pass success r success no
run "first red" red failure r success no
run "first hung and stopped by GitHub" red cancelled r success no
run "first cancelled by hand as it ran" red cancelled r success no cancelled
run "first without a runner, as GitHub tells a later job, second green" pass abandoned '' success yes
run "first without a runner, as GitHub tells a later job, second red" red abandoned '' failure yes
run "first without a runner, second green" pass cancelled '' success yes
run "first without a runner, called a failure, second green" pass failure '' success yes
run "first without a runner, second red" red cancelled '' failure yes
run "both without a runner" red cancelled '' cancelled yes
run "the run cancelled by hand while the first waited" red cancelled '' success no cancelled
run "the run cancelled by hand during the second" red cancelled '' cancelled yes
run "a draft, where the gate has another name" pass skipped '' success no draft

# Everything else a job's result can be, and no answer at all, is red unless the first passed.
for first in abandoned failure cancelled skipped ''; do
  for missed in true false ''; do
    for second in success failure cancelled skipped ''; do
      for draft in false ''; do
        want=red
        case "$first $missed $second" in "abandoned true success" | "failure true success" | "cancelled true success") want=pass ;; esac
        got=pass
        DRAFT=$draft FIRST=$first MISSED=$missed SECOND=$second sh "$here/mac-second-try.sh" gate >/dev/null 2>&1 || got=red
        [ "$got" = "$want" ] || { echo "FAIL: gate '$first' '$missed' '$second': expected $want, got $got"; failed=1; }
      done
    done
  done
done
# The stand-ins take a job's names from ci-names.sh, which refuses what it cannot read. It looks for ci.yml from
# the script that sources it, so this one is run in a repository of its own.
mkdir -p "$work/names/scripts" "$work/names/.github/workflows"
printf '. "%s/ci-names.sh"\nci_name a\n' "$here" >"$work/names/scripts/ask.sh"
# named <name> <the name, or refused> [id]: ci.yml's one job is on stdin, under the id a or the one given.
named() {
  { printf 'jobs:\n  %s:\n' "${3:-a}"; cat; } >"$work/names/.github/workflows/ci.yml"
  got=$(sh "$work/names/scripts/ask.sh" 2>/dev/null) || got=refused
  [ "$got" = "$2" ] || { echo "FAIL: $1: expected $2, got $got"; failed=1; }
}
named "a matrix of one value" "a (x)" <<'YML'
    strategy:
      matrix:
        os: [x]
YML
named "a matrix of two keys" refused <<'YML'
    strategy:
      matrix:
        os: [x]
        arch: [y]
YML
named "a matrix of two values" refused <<'YML'
    strategy:
      matrix:
        os: [x, y]
YML
named "a name that is worked out" refused <<'YML'
    name: ${{ github.job }}
YML
named "a job that is not there" refused b <<'YML'
    runs-on: x
YML
! sh "$here/mac-second-try.sh" 2>/dev/null || { echo "FAIL: no word is no question"; failed=1; }
! (unset DRAFT FIRST MISSED SECOND; sh "$here/mac-second-try.sh" gate 2>/dev/null) || { echo "FAIL: a gate told nothing passed"; failed=1; }

[ "$failed" = 0 ] || exit 1
echo ok
