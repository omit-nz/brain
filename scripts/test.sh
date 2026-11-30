#!/bin/sh
# Tests the checkout this script is in, wherever it is run from. Arguments go to cargo nextest.
set -eu
cd "$(dirname "$0")/.."

# The ONNX Runtime of an installed brain, unless one is already named.
installed="$HOME/Library/Application Support/nz.omit.brain/bin/brain-current/lib/libonnxruntime.dylib"
if [ -z "${ORT_DYLIB_PATH:-}" ] && [ -f "$installed" ]; then
  export ORT_DYLIB_PATH="$installed"
fi

exec cargo nextest run "$@"
