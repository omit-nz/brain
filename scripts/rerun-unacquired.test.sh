#!/bin/sh
# Drives rerun-unacquired.sh against a stand-in gh: a run is rerun only when every job that is not green
# never got a runner, and only twice.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

# The stub: $work/jobs lists the ids of the jobs that are not green, $work/said.<id> what each one says.
cat >"$work/gh" <<'STUB'
#!/bin/sh
here=$(dirname "$0")
case "$*" in
  "api "*/jobs*) [ ! -f "$here/broken" ] || exit 1; cat "$here/jobs" ;;
  "api "*/annotations*) id=${2%/annotations}; cat "$here/said.${id##*/}" ;;
  "run rerun "*) echo "$*" >>"$here/reran" ;;
  *) echo "stub: $*" >&2; exit 1 ;;
esac
STUB
chmod +x "$work/gh"

lost='The job was not acquired by Runner of type hosted even after multiple attempts'
printf '%s\n' "$lost" >"$work/said.1"
printf '%s\n' 'Due to capacity constraints, jobs may experience longer queue times.' "$lost" >"$work/said.2"
echo 'Process completed with exit code 101.' >"$work/said.3"
: >"$work/said.4"

# check <name> <attempt> <rerun|leave> <job id...>
check() {
  name=$1 attempt=$2 want=$3
  shift 3
  : >"$work/jobs"
  [ $# -eq 0 ] || printf '%s\n' "$@" >"$work/jobs"
  rm -f "$work/reran"
  PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/rerun-unacquired.sh" 77 "$attempt" >/dev/null 2>&1 || true
  got=leave
  [ ! -f "$work/reran" ] || got=rerun
  [ "$got" = "$want" ] || { echo "FAIL: $name: expected $want, got $got"; failed=1; }
}

check "every lost job lost its runner" 1 rerun 1 2
check "the second attempt still reruns" 2 rerun 1
check "the third attempt is the last" 3 leave 1
check "a real failure beside a lost job" 1 leave 1 3
check "a real failure first" 1 leave 3 1
check "a job cancelled with nothing said" 1 leave 1 4
check "a green run" 1 leave
touch "$work/broken"
check "a job list that cannot be read" 1 leave 1

rm "$work/broken"
: >"$work/jobs"
printf '1\n' >"$work/jobs"
PATH="$work:$PATH" GITHUB_REPOSITORY=o/r sh "$here/rerun-unacquired.sh" 77 1 >/dev/null
[ "$(cat "$work/reran")" = "run rerun 77 --failed -R o/r" ] ||
  { echo "FAIL: it reruns the failed jobs of that run: $(cat "$work/reran")"; failed=1; }

[ "$failed" = 0 ] || exit 1
echo ok
