#!/usr/bin/env bash
# Tests for build-ort.sh, asked through fetch-ort.sh as the release asks, with git, cmd, cygpath and
# vswhere stubbed: nothing is downloaded and nothing is built. Runs on Linux and macOS.
#
# Usage: build-ort.test.sh
# The stubs are written with single quotes on purpose: their dollar signs are the stubs' own.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
export BOX=$box PROGRAMFILES="$box/pf"
installer="$box/pf (x86)/Microsoft Visual Studio/Installer"
mkdir -p "$box/bin" "$installer"
sed -n 's/^version=//p' "$here/fetch-ort.sh" >"$box/version"

# A checkout holds what build-ort.sh reads. Every call of git and cmd is written down.
cat >"$box/bin/git" <<'STUB'
#!/bin/sh
echo "git $*" >>"$BOX/calls"
case "$1 $3" in
  init*) mkdir -p "$3" ;;
  "-C checkout")
    cp "$BOX/version" "$2/VERSION_NUMBER"
    echo MIT >"$2/LICENSE"
    echo THIRD >"$2/ThirdPartyNotices.txt"
    ;;
esac
STUB
cat >"$box/bin/cmd" <<'STUB'
#!/bin/sh
cat "$2" >>"$BOX/calls"
mkdir -p "${2%/*}/src/build/RelWithDebInfo"
echo "what the build says"
echo BUILT >"${2%/*}/src/build/RelWithDebInfo/onnxruntime.dll"
STUB
printf '#!/bin/sh\necho "$2"\n' >"$box/bin/cygpath"
printf '#!/bin/sh\necho "curl $*" >>"$BOX/calls"\nexit 1\n' >"$box/bin/curl"
printf '#!/bin/sh\nprintf "C:\\\\\\\\VS\\r\\n"\n' >"$installer/vswhere.exe"
chmod +x "$box/bin/"* "$installer/vswhere.exe"
mkdir -p "$box/C:\VS/VC/Tools/MSVC/14.39.33519"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# fetch <folder>: stages the Windows library there and prints what fetch-ort.sh prints.
fetch() {
  : >"$box/calls"
  PATH="$box/bin:$PATH" ORT_BUILT="$box/built" "$here/fetch-ort.sh" x86_64-pc-windows-msvc "$1" 2>"$box/said"
}

path=$(fetch "$box/a") || fail "the Windows library is not staged: $(cat "$box/said")"
[ "$path" = "$box/a/onnxruntime.dll" ] || fail "it prints '$path', not the library's path alone"
[ "$(cat "$box/a/onnxruntime.dll" "$box/a/LICENSE" "$box/a/ThirdPartyNotices.txt")" = $'BUILT\nMIT\nTHIRD' ] ||
  fail "the built library and the source's own notices are not staged"
grep -q '^curl' "$box/calls" && fail "it asks NuGet for the Windows library"
echo "ok: the Windows library is built, and staged with its source's notices"

commit=$(sed -n 's/^commit=//p' "$here/build-ort.sh")
grep -qE '^[0-9a-f]{40}$' <<<"$commit" || fail "'$commit' is not a whole commit id"
grep -q "fetch .* https://github.com/microsoft/onnxruntime $commit$" "$box/calls" || fail "it does not fetch the pinned commit"
grep -q -- '--enable_msvc_static_runtime' "$box/calls" || fail "the runtime is not linked in"
grep -qF 'call "C:\VS\VC\Auxiliary\Build\vcvarsall.bat" x64' "$box/calls" || fail "it does not call the Visual Studio vswhere names: $(grep -a vcvarsall "$box/calls" | cat -v)"
grep -qF "https://github.com/microsoft/onnxruntime/tree/$commit" "$here/../NOTICE" || fail "NOTICE does not name $commit"
echo "ok: the source is the pinned commit, and NOTICE names it"

fetch "$box/b" >/dev/null || fail "a kept build is not staged"
[ -s "$box/calls" ] && fail "a kept build is built again"
[ "$(cat "$box/b/onnxruntime.dll")" = BUILT ] || fail "a kept build is not the library staged"
echo "ok: a kept build is used again"

# A stock Mac has shasum and no sha256sum: every bash that fetch() starts reads this first.
cat >"$box/mac" <<'MAC'
command() { [ "$*" != "-v sha256sum" ] && builtin command "$@"; }
sha256sum() { echo "sha256sum: command not found" >&2; return 127; }
MAC
BASH_ENV="$box/mac" fetch "$box/m" >/dev/null ||
  fail "it needs sha256sum: $(cat "$box/said")"
[ ! -s "$box/calls" ] || fail "shasum and sha256sum name a kept build apart"
echo "ok: with shasum in place of sha256sum it finds the same build"

echo "$(cat "$box/version") another-script" >"$box/built/made-by"
fetch "$box/c" >/dev/null || fail "a stale build is not replaced: $(cat "$box/said")"
grep -q '^git' "$box/calls" || fail "what another build-ort.sh built is used"
echo "ok: what another build-ort.sh built is built again"

# As release.yml runs it: with no folder named, nothing is kept and nothing kept is used.
for again in e f; do
  : >"$box/calls"
  env -u ORT_BUILT PATH="$box/bin:$PATH" "$here/fetch-ort.sh" x86_64-pc-windows-msvc "$box/$again" >/dev/null 2>"$box/said" ||
    fail "it does not build with no ORT_BUILT: $(cat "$box/said")"
  grep -q '^git' "$box/calls" || fail "with no ORT_BUILT it does not build from source"
done
echo "ok: with no ORT_BUILT it builds from source each time"

# CI names the build it keeps by the toolset, so a runner without it cannot go on with a kept one.
toolset() { (cd "$box" && PATH="$box/bin:$PATH" "$here/build-ort.sh" toolset 2>"$box/said"); }
if toolset >/dev/null; then fail "a Visual Studio with no 14.44 toolset passes"; fi
grep -q 'no MSVC 14.44 toolset' "$box/said" || fail "it does not say why: $(cat "$box/said")"
mkdir -p "$box/C:\VS/VC/Tools/MSVC/14.44.35207" "$box/C:\VS/VC/Tools/MSVC/14.50.35717"
[ "$(toolset)" = 14.44.35207 ] || fail "it names the toolset '$(toolset)'"
echo "ok: the toolset is named, and one that is missing is refused"

rm -rf "$box/built"
echo 0.0.1 >"$box/version"
if fetch "$box/d" >/dev/null; then fail "another version's source is built"; fi
grep -q 'is not ONNX Runtime' "$box/said" || fail "it does not say why: $(cat "$box/said")"
[ ! -e "$box/d/onnxruntime.dll" ] || fail "a library is staged after a refusal"
echo "ok: a commit of another version is refused"
