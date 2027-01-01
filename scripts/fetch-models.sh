#!/usr/bin/env bash
# Stage bge-small, the embedding model the tests run, where ll-core looks for it. ll-core fetches a
# missing file itself with one curl and no retry, and the tests give brain no way to: a test home that
# misses it searches by words only. So it is fetched here once, before any test runs.
#
# The revision and the SHA-256s are ll-core's (src/models/bge_small.rs). A file already there with
# the right bytes is kept.
#
# Needs curl, and sha256sum or shasum.
#
# Usage: fetch-models.sh <models dir> [retries], the folder LL_MODELS_DIR names and how often a failed
# download is tried again: 8 times unless given
set -euo pipefail

revision=ea104dacec62c0de699686887e3f920caeb4f3e3
dir=${1:?usage: fetch-models.sh <models dir> [retries]}/bge-small-en-v1.5
retries=${2:-8}

sha_of() {
  if command -v sha256sum >/dev/null; then sha256sum <"$1" | cut -d' ' -f1; else shasum -a 256 <"$1" | cut -d' ' -f1; fi
}

# A download not moved into place is removed, however the script ends. Its name is this run's own.
part=
trap 'rm -f "$part"' EXIT

place() {
  local remote=$1 sha256=$2 to got
  to="$dir/$(basename "$remote")"
  if [ -f "$to" ] && [ "$(sha_of "$to")" = "$sha256" ]; then
    return
  fi
  part="$to.$$.$RANDOM.part"
  curl --retry "$retries" --retry-all-errors --connect-timeout 30 --speed-limit 1000 --speed-time 60 --proto '=https' -fsSL -o "$part" \
    "https://huggingface.co/Xenova/bge-small-en-v1.5/resolve/$revision/$remote"
  got=$(sha_of "$part")
  if [ "$got" != "$sha256" ]; then
    echo "fetch-models.sh: $remote has SHA-256 $got, expected $sha256" >&2
    exit 1
  fi
  mv -f "$part" "$to"
}

mkdir -p "$dir"
# A killed run leaves its download behind. One nothing has written to for an hour is no run's: a stalled
# download gives up after a minute. A process number would not tell, as a container has its own.
# Another run may move its own away meanwhile, which find calls a failure. This script once put the
# process number last.
find "$dir" \( -name '*.part' -o -name '*.part.*' \) -mmin +60 -exec rm -f {} + 2>/dev/null || true
place onnx/model_quantized.onnx 6c9c6101a956d62dfb5e7190c538226c0c5bb9cb27b651234b6df063ee7dbfe4
place tokenizer.json d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66
