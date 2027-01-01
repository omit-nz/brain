#!/bin/sh
# Drives install-strace.sh with stand-ins for sudo and sleep: a failure of either apt-get step is
# tried again, five times at most, and a computer that has strace asks for nothing.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sh=$(command -v sh)
failed=0

# Fails while "refusals" counts down, for the step "step" names.
cat >"$work/sudo" <<STUB
#!$sh
echo "\$*" >>"$work/calls"
read -r step <"$work/step"
read -r left <"$work/refusals"
case "\$*" in *"apt-get \$step"*) ;; *) exit 0 ;; esac
[ "\$left" -gt 0 ] || exit 0
echo \$((left - 1)) >"$work/refusals"
exit 1
STUB
printf '#!%s\n' "$sh" >"$work/sleep"
chmod +x "$work/sudo" "$work/sleep"

# check <what> <step that fails> <how often> <exit wanted> <installs asked for>
check() {
  echo "$2" >"$work/step"
  echo "$3" >"$work/refusals"
  : >"$work/calls"
  got=0
  PATH="$work" "$sh" "$here/install-strace.sh" >/dev/null 2>&1 || got=$?
  asked=0
  while read -r call; do
    case $call in *"apt-get install"*) asked=$((asked + 1)) ;; esac
  done <"$work/calls"
  if [ "$got" != "$4" ] || [ "$asked" != "$5" ]; then
    echo "FAIL: $1: exit $got, wanted $4; $asked installs, wanted $5"
    failed=1
  fi
}

check "it installs at once" install 0 0 1
check "a failed install is tried again" install 4 0 5
check "a failed update is tried again" update 4 0 1
check "it gives up after five" install 5 1 5
cp "$work/sleep" "$work/strace"
check "strace is there" install 0 0 0

[ "$failed" = 0 ] && echo "install-strace.sh: ok"
exit "$failed"
