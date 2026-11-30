#!/usr/bin/env bash
# Builds brain-meet and installs it where `brain meet` looks for it: brain's data folder, which an
# update leaves alone. macOS 26 on Apple Silicon, from a checkout of this repository.
set -euo pipefail

cd "$(dirname "$0")/.."
build=(swift build -c release --package-path plugins/meet --scratch-path target/meet)
"${build[@]}"
built="$("${build[@]}" --show-bin-path)/brain-meet"

if [ -n "${BRAIN_HOME:-}" ]; then
  data="$BRAIN_HOME/data"
else
  data="$HOME/Library/Application Support/nz.omit.brain"
fi
folder="$data/plugins/meet"
(umask 077 && mkdir -p "$folder")

# A Developer ID signature stays the same from build to build, so macOS keeps the permissions it
# was given; without one the program is signed ad hoc.
identity=$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: .*\)"/\1/p' | head -n 1)
cp "$built" "$folder/brain-meet.new"
codesign --force --sign "${identity:--}" --identifier nz.omit.brain.meet "$folder/brain-meet.new"
mv -f "$folder/brain-meet.new" "$folder/brain-meet"
echo "$folder/brain-meet"
