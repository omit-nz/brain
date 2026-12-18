#!/usr/bin/env bash
# Assembles Brain.app, unsigned, in a release folder that holds brain and lib/, and brain-tray once
# there is one. The root brain and lib/ stay: an installed brain that knows no bundle asks an
# update for them as plain files, so a folder without them is refused. scripts/sign-macos.sh signs
# what this makes; CI's pkg job installs it unsigned.
#
# Usage: scripts/bundle-macos.sh <release-folder> <version>
set -euo pipefail

if [ $# -ne 2 ]; then
  echo "usage: $0 <release-folder> <version>" >&2
  exit 2
fi
release=$1
version=$2
lib=lib/libonnxruntime.dylib
for file in brain "$lib"; do
  if [ ! -f "$release/$file" ] || [ -L "$release/$file" ] || [ -L "$release/lib" ]; then
    echo "$release/$file must be a plain file: the updaters already installed ask for it" >&2
    exit 1
  fi
done
test -x "$release/brain"

here=$(cd "$(dirname "$0")/.." && pwd)
contents="$release/Brain.app/Contents"
mkdir -p "$contents/MacOS" "$contents/Frameworks" "$contents/Resources"
cp "$release/$lib" "$contents/Frameworks/libonnxruntime.dylib"
cp "$release/brain" "$contents/MacOS/brain"
if [ -f "$release/brain-tray" ]; then
  mv "$release/brain-tray" "$contents/MacOS/brain-tray"
fi
sed "s/0\.0\.0/$version/g" "$here/pkg/Info.plist" >"$contents/Info.plist"
