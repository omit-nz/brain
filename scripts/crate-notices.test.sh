#!/usr/bin/env bash
# Tests for crate-notices.sh in a made up checkout, with cargo, cargo-about and check-notices.py
# stubbed. Runs on Linux and macOS.
#
# Usage: crate-notices.test.sh
# The stubs are written with single quotes on purpose: their dollar signs are the stubs' own.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
root=$box/checkout
version=$(sed -n 's/^version=//p' "$here/crate-notices.sh")
mkdir -p "$box/bin" "$box/tmp" "$root/scripts" "$root/target/cargo-about-$version/bin"
cp "$here/crate-notices.sh" "$root/scripts/"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

printf '#!/bin/sh\n' >"$box/bin/cargo"
# What the script did not make with mktemp may be someone else's: one such file lies beside each. The
# folder is named here because macOS's mktemp does not read TMPDIR.
cat >"$box/bin/mktemp" <<STUB
#!/bin/sh
made=\$("$(command -v mktemp)" "\$@" "$box/tmp/made.XXXXXX")
echo theirs >"\$made.lf"
echo "\$made"
STUB
# A line that ends as Windows does, and one with each long dash.
cat >"$root/target/cargo-about-$version/bin/cargo-about" <<'STUB'
#!/bin/sh
while [ $# -gt 0 ]; do [ "$1" = --output-file ] && out=$2; shift; done
printf 'a crate\r\n\342\200\223 \342\200\224\n' >"$out"
STUB
printf 'import sys\nopen(sys.argv[2], "a").write("what it leaves out\\n")\n' >"$root/scripts/check-notices.py"
chmod +x "$box/bin/"* "$root/target/cargo-about-$version/bin/cargo-about"

notices() { PATH="$box/bin:$PATH" "$root/scripts/crate-notices.sh" "$@" >"$box/said" 2>&1; }

notices || fail "it does not write: $(cat "$box/said")"
[ "$(cat "$root/THIRD-PARTY-CRATES.txt")" = $'a crate\n- -\nwhat it leaves out' ] ||
  fail "it writes $(cat "$root/THIRD-PARTY-CRATES.txt")"
echo "ok: what cargo-about makes and what it leaves out are written, with plain line ends and dashes"

[ "$(cat "$box/tmp/"*.lf)" = theirs ] || fail "it writes to a file mktemp did not make"
[ "$(find "$box/tmp" -mindepth 1 | wc -l | tr -d ' ')" = 1 ] || fail "it leaves files behind"
echo "ok: it writes only where mktemp made room, and leaves nothing there"

notices check || fail "what it wrote is out of date: $(cat "$box/said")"
echo changed >>"$root/THIRD-PARTY-CRATES.txt"
if notices check; then fail "another file passes the check"; fi
grep -q 'is out of date' "$box/said" || fail "it does not say why: $(cat "$box/said")"
echo "ok: the check passes what it wrote and nothing else"
