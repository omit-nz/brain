#!/usr/bin/env bash
# Tests for fetch-ort.sh with curl and the checksum tools stubbed, and a PATH that holds no working
# unzip: the Windows runner image of 7 Dec 2026 has none in Git Bash, and the script must stage the
# library without it. Runs on Linux and macOS.
#
# Usage: fetch-ort.test.sh
# The stubs are written with single quotes on purpose: their dollar signs are the stubs' own.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
mkdir -p "$box/bin" "$box/out"

# The one package every platform's library comes from, with a member in it.
python3 - "$box/pkg.nupkg" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    z.writestr("runtimes/osx-arm64/native/libonnxruntime.dylib", "LIBRARY-BYTES")
    z.writestr("LICENSE", "MIT\r\n")
    z.writestr("ThirdPartyNotices.txt", "THIRD\r\n")
PY

sha=$(grep '^sha256=' "$here/fetch-ort.sh" | cut -d= -f2)
for tool in mktemp rm mkdir basename cut cp python3; do ln -s "$(command -v "$tool")" "$box/bin/$tool"; done
printf '#!/bin/sh\nwhile [ $# -gt 0 ]; do [ "$1" = -o ] && out=$2; shift; done\ncp "%s" "$out"\n' "$box/pkg.nupkg" >"$box/bin/curl"
printf '#!/bin/sh\necho "%s  $1"\n' "$sha" >"$box/bin/sha256sum"
printf '#!/bin/sh\necho "unzip: command not found" >&2\nexit 127\n' >"$box/bin/unzip"
chmod +x "$box/bin/curl" "$box/bin/sha256sum" "$box/bin/unzip"

path=$(PATH="$box/bin" "$(command -v bash)" "$here/fetch-ort.sh" aarch64-apple-darwin "$box/out")
got=$(cat "$path")
if [ "$got" != "LIBRARY-BYTES" ]; then
  echo "FAIL: the staged library holds '$got'" >&2
  exit 1
fi
echo "ok: the library is staged with no working unzip"
if [ "$(cat "$box/out/LICENSE" "$box/out/ThirdPartyNotices.txt")" != $'MIT\r\nTHIRD\r' ]; then
  echo "FAIL: the package's LICENSE and ThirdPartyNotices.txt are not beside the library as packed" >&2
  exit 1
fi
echo "ok: the package's own notices are staged as they are"
