#!/usr/bin/env bash
# Tests for pack-release.sh in a made up checkout, with rustc and the scripts it calls stubbed.
# Runs on Linux and macOS.
#
# Usage: pack-release.test.sh
# The stubs are written with single quotes on purpose: their dollar signs are the stubs' own.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
export BOX=$box
mkdir -p "$box/bin" "$box/built" "$box/checkout/scripts" "$box/rust/share/doc/rust"
cp "$here/pack-release.sh" "$box/checkout/scripts/"
for notice in NOTICE LICENSE THIRD-PARTY-CRATES.txt; do echo "$notice" >"$box/checkout/$notice"; done
echo RUST >"$box/rust/share/doc/rust/COPYRIGHT-library.html"
echo BRAIN >"$box/built/brain"
echo BRAIN >"$box/built/brain.exe"
printf '#!/bin/sh\necho "$BOX/rust"\n' >"$box/bin/rustc"
printf '#!/bin/sh\necho "$1" >"$2/library"\n' >"$box/checkout/scripts/fetch-ort.sh"
for check in windows-runtime check-notices; do
  printf 'import os, sys\nopen(os.environ["BOX"] + "/calls", "a").write("%s\\n")\n' "$check" >"$box/checkout/scripts/$check.py"
done
chmod +x "$box/bin/rustc" "$box/checkout/scripts/fetch-ort.sh"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# pack <target> <binary's name> <folder>
pack() {
  : >"$box/calls"
  PATH="$box/bin:$PATH" "$box/checkout/scripts/pack-release.sh" "$1" "$box/built/$2" "$3" >"$box/listed" 2>"$box/said"
}

# refused <what> <why> <target> <binary's name> <folder>
refused() {
  if pack "$3" "$4" "$5"; then fail "$1 is packed"; fi
  grep -qF "$2" "$box/said" || fail "it does not say why $1 is refused: $(cat "$box/said")"
  echo "ok: $1 is refused"
}

pack x86_64-unknown-linux-gnu brain "$box/linux" || fail "it does not pack: $(cat "$box/said")"
[ "$(tr '\n' ' ' <"$box/listed")" = "./COPYRIGHT-library.html ./LICENSE ./NOTICE ./THIRD-PARTY-CRATES.txt ./brain ./lib/library " ] ||
  fail "it packs $(cat "$box/listed")"
[ "$(cat "$box/calls")" = check-notices ] || fail "the notices are not checked"
mkdir "$box/windows"
pack x86_64-pc-windows-msvc brain.exe "$box/windows" || fail "it does not pack into an empty folder: $(cat "$box/said")"
[ "$(cat "$box/calls")" = $'windows-runtime\ncheck-notices' ] || fail "what the Windows build loads is not checked"
echo "ok: a new folder and an empty one are packed and checked"

mkdir "$box/old"
echo STALE >"$box/old/kept"
refused "a folder an earlier run filled" "is not empty" x86_64-unknown-linux-gnu brain "$box/old"
[ "$(cat "$box/old/kept")" = STALE ] || fail "it changed a folder it refused"
refused "a Windows build that is not brain.exe" "is not named brain.exe" x86_64-pc-windows-msvc brain "$box/a"
refused "a Linux build named brain.exe" "is not named brain," x86_64-unknown-linux-gnu brain.exe "$box/b"
refused "a target no release is made for" "no release is made for" riscv64gc-unknown-linux-gnu brain "$box/c"
