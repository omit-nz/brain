#!/usr/bin/env bash
# Tests for fetch-ort.sh with curl stubbed to serve packages made here, the script's pins rewritten
# to those packages' hashes, and a PATH that holds no working unzip: the Windows runner image of
# 7 Dec 2026 has none in Git Bash, and the script must stage the libraries without it. Runs on Linux
# and macOS.
#
# Usage: fetch-ort.test.sh
# The stubs are written with single quotes on purpose: their dollar signs are the stubs' own.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
mkdir -p "$box/bin" "$box/served"

# Each package is served under the file name its URL ends in.
python3 - "$box/served" <<'PY'
import sys, zipfile
packages = {
    "microsoft.ml.onnxruntime.1.24.2.nupkg": {
        "runtimes/osx-arm64/native/libonnxruntime.dylib": "MAC-BYTES",
        "runtimes/linux-x64/native/libonnxruntime.so": "LINUX-BYTES",
        "runtimes/win-x64/native/onnxruntime.dll": "WINDOWS-CPU-ONLY-BYTES",
    },
    "microsoft.ml.onnxruntime.directml.1.24.2.nupkg": {
        "runtimes/win-x64/native/onnxruntime.dll": "WINDOWS-DIRECTML-BUILD-BYTES",
    },
    "microsoft.ai.directml.1.15.4.nupkg": {
        "bin/x64-win/DirectML.dll": "DIRECTML-BYTES",
    },
}
for name, members in packages.items():
    with zipfile.ZipFile(f"{sys.argv[1]}/{name}", "w") as z:
        for member, text in members.items():
            z.writestr(member, text)
PY

# The script as it is, but for its pins: each is replaced by the hash of the package served.
python3 - "$here/fetch-ort.sh" "$box/fetch-ort.sh" "$box/served" <<'PY'
import hashlib, pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text()
pins = {
    "782564d3d68e87269ea1812cc94710ad06fe014faf093f01a6f89d0bd58719d3": "microsoft.ml.onnxruntime.1.24.2.nupkg",
    "c9b8adb96dfb5578097bea42a7d9b7ff8f300fb3c3a6f3052fe5b702628ab681": "microsoft.ml.onnxruntime.directml.1.24.2.nupkg",
    "4e7cb7ddce8cf837a7a75dc029209b520ca0101470fcdf275c1f49736a3615b9": "microsoft.ai.directml.1.15.4.nupkg",
}
for pin, name in pins.items():
    served = pathlib.Path(sys.argv[3], name).read_bytes()
    text = text.replace(pin, hashlib.sha256(served).hexdigest())
pathlib.Path(sys.argv[2]).write_text(text)
PY

for tool in mktemp rm mkdir basename cut cp python3 sha256sum shasum; do
  if found=$(command -v "$tool"); then ln -s "$found" "$box/bin/$tool"; fi
done
printf '#!/bin/sh\nwhile [ $# -gt 0 ]; do [ "$1" = -o ] && out=$2; url=$1; shift; done\ncp "%s/${url##*/}" "$out"\n' "$box/served" >"$box/bin/curl"
printf '#!/bin/sh\necho "unzip: command not found" >&2\nexit 127\n' >"$box/bin/unzip"
chmod +x "$box/bin/curl" "$box/bin/unzip"

fail() {
  echo "FAIL: $1" >&2
  exit 1
}

# stages <target> <library> <file=bytes>...: the directory holds exactly the files named, and the
# one path printed is the library's.
stages() {
  local target=$1 library=$2
  shift 2
  local out="$box/out-$target" printed
  printed=$(PATH="$box/bin" "$(command -v bash)" "$box/fetch-ort.sh" "$target" "$out") || fail "$target did not stage"
  [ "$printed" = "$out/$library" ] || fail "$target printed '$printed', expected $out/$library"
  local held want
  held=$(cd "$out" && for f in *; do echo "$f=$(cat "$f")"; done | LC_ALL=C sort)
  want=$(printf '%s\n' "$@" | LC_ALL=C sort)
  [ "$held" = "$want" ] || fail "$target staged '$held', expected '$want'"
  echo "ok: $target"
}

stages aarch64-apple-darwin libonnxruntime.dylib libonnxruntime.dylib=MAC-BYTES
stages x86_64-unknown-linux-gnu libonnxruntime.so libonnxruntime.so=LINUX-BYTES
stages x86_64-pc-windows-msvc onnxruntime.dll \
  onnxruntime.dll=WINDOWS-DIRECTML-BUILD-BYTES DirectML.dll=DIRECTML-BYTES

for name in microsoft.ml.onnxruntime.directml.1.24.2.nupkg microsoft.ai.directml.1.15.4.nupkg; do
  cp "$box/served/$name" "$box/kept"
  echo tampered >>"$box/served/$name"
  if PATH="$box/bin" "$(command -v bash)" "$box/fetch-ort.sh" x86_64-pc-windows-msvc "$box/bad" 2>/dev/null; then
    fail "a $name that is not the pinned one was staged"
  fi
  cp "$box/kept" "$box/served/$name"
  echo "ok: a changed $name is refused"
done
