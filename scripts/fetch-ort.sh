#!/usr/bin/env bash
# Stage the ONNX Runtime library brain loads, from NuGet. GitHub's microsoft/onnxruntime releases
# have returned 404 since 2026-11-18, and ll-core's own download points there. macOS and Linux take
# theirs from Microsoft.ML.OnnxRuntime. Windows takes the DirectML build of the same version, and
# the DirectML.dll it is made for beside it: the one in System32 is whatever Windows shipped with.
# Every package's SHA-256 is pinned here. Beside each library go the licence and notices of the
# package it came from, named for what they cover, so the release archive carries them.
#
# Needs curl and python3.
#
# Usage: fetch-ort.sh <target triple> <dir>
# Prints the path of the staged ONNX Runtime; point ORT_DYLIB_PATH at it.
set -euo pipefail

cpu="microsoft.ml.onnxruntime 1.24.2 782564d3d68e87269ea1812cc94710ad06fe014faf093f01a6f89d0bd58719d3"
directml_ort="microsoft.ml.onnxruntime.directml 1.24.2 c9b8adb96dfb5578097bea42a7d9b7ff8f300fb3c3a6f3052fe5b702628ab681"
directml="microsoft.ai.directml 1.15.4 4e7cb7ddce8cf837a7a75dc029209b520ca0101470fcdf275c1f49736a3615b9"
target=${1:?usage: fetch-ort.sh <target> <dir>}
dir=${2:?usage: fetch-ort.sh <target> <dir>}

# "package version sha256 member[=staged name]...", ONNX Runtime first, its library first.
ort_notices="LICENSE=ONNXRuntime-LICENSE.txt ThirdPartyNotices.txt=ONNXRuntime-ThirdPartyNotices.txt"
directml_notices="LICENSE.txt=DirectML-LICENSE.txt ThirdPartyNotices.txt=DirectML-ThirdPartyNotices.txt"
case "$target" in
  aarch64-apple-darwin) files=("$cpu runtimes/osx-arm64/native/libonnxruntime.dylib $ort_notices") ;;
  x86_64-unknown-linux-gnu) files=("$cpu runtimes/linux-x64/native/libonnxruntime.so $ort_notices") ;;
  x86_64-pc-windows-msvc)
    files=("$directml_ort runtimes/win-x64/native/onnxruntime.dll $ort_notices"
      "$directml bin/x64-win/DirectML.dll $directml_notices") ;;
  *) echo "fetch-ort.sh: no ONNX Runtime for $target" >&2; exit 2 ;;
esac

mkdir -p "$dir"
pkg=$(mktemp)
trap 'rm -f "$pkg"' EXIT

for file in "${files[@]}"; do
  read -r id version sha256 members <<<"$file"
  curl --retry 5 --retry-all-errors --proto '=https' -fsSL -o "$pkg" \
    "https://api.nuget.org/v3-flatcontainer/$id/$version/$id.$version.nupkg"

  if command -v sha256sum >/dev/null; then got=$(sha256sum "$pkg" | cut -d' ' -f1); else got=$(shasum -a 256 "$pkg" | cut -d' ' -f1); fi
  if [ "$got" != "$sha256" ]; then
    echo "fetch-ort.sh: $id SHA-256 $got, expected $sha256" >&2
    exit 1
  fi

  for entry in $members; do
    member=${entry%%=*}
    name=${entry#*=}
    [ "$name" != "$entry" ] || name=$(basename "$member")
    out="$dir/$name"
    # Python reads the zip, since Git Bash on the 20261207 Windows runner image has no unzip.
    python3 -c 'import sys, zipfile; sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read(sys.argv[2]))' "$pkg" "$member" >"$out" ||
      { echo "fetch-ort.sh: $member missing from $id" >&2; exit 1; }
    [ -s "$out" ] || { echo "fetch-ort.sh: $member missing from $id" >&2; exit 1; }
  done
done

read -r _ _ _ member _ <<<"${files[0]}"
echo "$dir/$(basename "$member")"
