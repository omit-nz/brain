#!/usr/bin/env bash
# Builds the ONNX Runtime library the Windows release packs, with the Visual C++ runtime linked in:
# the one Microsoft packs loads four DLLs a clean Windows does not have. fetch-ort.sh calls this for
# Windows and takes the other platforms' library from NuGet.
#
# The source is pinned by commit, the one NuGet's package says it was built from, and must be the
# version fetch-ort.sh names; each library it builds in is pinned by SHA-1 in its cmake/deps.txt.
# The flags are the ones upstream packs with (tools/ci_build/github/azure-pipelines/templates/
# win-ci.yml), without its telemetry and tests, and with --enable_msvc_static_runtime.
#
# Needs git, python and Visual Studio 2026 with the MSVC 14.44 toolset, the one upstream uses. It
# takes about an hour, so it keeps what it built in $ORT_BUILT, when that is set, and copies it from
# there as long as this script has not changed. CI keeps that folder in its cache.
#
# Usage: build-ort.sh <dir>
# Prints the path of the staged library, with its LICENSE and ThirdPartyNotices.txt beside it.
set -euo pipefail

commit=058787ceead760166e3c50a0a4cba8a833a6f53f
dir=${1:?usage: build-ort.sh <dir>}
here=$(cd "$(dirname "$0")" && pwd)
version=$(sed -n 's/^version=//p' "$here/fetch-ort.sh")
made_by="$version $(sha256sum "$here/build-ort.sh" | cut -d' ' -f1)"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
built=${ORT_BUILT:-$work/built}

if [ "$(cat "$built/made-by" 2>/dev/null)" != "$made_by" ]; then
  src=$work/src
  git init -q "$src"
  git -C "$src" config core.longpaths true
  git -C "$src" config core.autocrlf false
  git -C "$src" fetch -q --depth 1 https://github.com/microsoft/onnxruntime "$commit"
  git -C "$src" checkout -q FETCH_HEAD
  if [ "$(cat "$src/VERSION_NUMBER")" != "$version" ]; then
    echo "build-ort.sh: $commit is not ONNX Runtime $version, the version fetch-ort.sh names" >&2
    exit 1
  fi
  # Everything the build says goes to stderr: stdout is the library's path.
  python "$src/tools/ci_build/build.py" --build_dir "$src/build" --config RelWithDebInfo \
    --update --build --parallel --skip_submodule_sync --build_shared_lib \
    --cmake_generator "Visual Studio 18 2026" --msvc_toolset 14.44 \
    --enable_msvc_static_runtime --use_binskim_compliant_compile_flags --enable_lto --disable_rtti \
    --compile_no_warning_as_error --skip_tests \
    --cmake_extra_defines onnxruntime_BUILD_UNIT_TESTS=OFF >&2
  rm -rf "$built"
  mkdir -p "$built"
  cp "$src/build/RelWithDebInfo/RelWithDebInfo/onnxruntime.dll" "$src/LICENSE" "$src/ThirdPartyNotices.txt" "$built/"
  echo "$made_by" >"$built/made-by"
fi

mkdir -p "$dir"
cp "$built/onnxruntime.dll" "$built/LICENSE" "$built/ThirdPartyNotices.txt" "$dir/"
echo "$dir/onnxruntime.dll"
