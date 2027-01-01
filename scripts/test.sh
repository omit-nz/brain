#!/bin/sh
# Tests the checkout this script is in, wherever it is run from. Arguments go to cargo nextest.
set -eu
cd "$(dirname "$0")/.."

# The ONNX Runtime of an installed brain, unless one is already named.
installed="$HOME/Library/Application Support/nz.omit.brain/bin/brain-current/lib/libonnxruntime.dylib"
if [ -z "${ORT_DYLIB_PATH:-}" ] && [ -f "$installed" ]; then
  export ORT_DYLIB_PATH="$installed"
fi

# The embedding model the tests link into their homes, unless its folder is already named. Fetched
# once: a good copy is kept. Tests that need no model still run where it cannot be fetched, after one
# try with no retry: at once where the network refuses, or after the 30 s curl waits to connect where it
# drops everything. The next run tries again. The folder is the one .cargo/config.toml names.
if [ -z "${LL_MODELS_DIR:-}" ]; then
  export LL_MODELS_DIR="$PWD/target/test-models"
  scripts/fetch-models.sh "$LL_MODELS_DIR" 0 ||
    echo "test.sh: no embedding model, so the tests that need it will fail" >&2
fi

exec cargo nextest run "$@"
