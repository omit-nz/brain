#!/usr/bin/env bash
# Lays out a release folder: brain, its runtime libraries, and the notice of everything in them.
# release.yml packs every archive from it, brain.pkg and the .mcpb are made from the macOS one, and
# ci.yml runs it on all three systems. A file with no notice is refused (scripts/check-notices.py).
#
# Usage: pack-release.sh <target triple> <brain binary> <folder>
set -euo pipefail

target=${1:?usage: pack-release.sh <target> <binary> <folder>}
binary=${2:?usage: pack-release.sh <target> <binary> <folder>}
dir=${3:?usage: pack-release.sh <target> <binary> <folder>}
here=$(cd "$(dirname "$0")/.." && pwd)

mkdir -p "$dir/lib"
cp "$binary" "$dir/"
cp "$here/NOTICE" "$here/LICENSE" "$here/THIRD-PARTY-CRATES.txt" "$dir/"
# The standard library's notices come with the toolchain that built it in, the same on each system.
sysroot=$(cd "$here" && rustc --print sysroot)
cp "$sysroot/share/doc/rust/COPYRIGHT-library.html" "$dir/"
"$here/scripts/fetch-ort.sh" "$target" "$dir/lib" >/dev/null
# A clean Windows has no Visual C++ runtime, so nothing here may ask for it.
if [ "$target" = x86_64-pc-windows-msvc ]; then
  python3 -I "$here/scripts/windows-runtime.py" "$dir"
fi
python3 -I "$here/scripts/check-notices.py" files "$dir"
(cd "$dir" && find . -type f | LC_ALL=C sort)
