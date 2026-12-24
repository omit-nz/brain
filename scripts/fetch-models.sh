#!/usr/bin/env bash
# Stage bge-small, the embedding model the tests run, where ll-core looks for it. ll-core fetches a
# missing file itself with one curl and no retry, and each test home that misses it fetches its own,
# so CI fetches it here once, with retries, before any test runs.
#
# The revision and the SHA-256s are ll-core's (src/models/bge_small.rs). A file already there with
# the right bytes is kept.
#
# Needs curl.
#
# Usage: fetch-models.sh <models dir> [retries], the folder LL_MODELS_DIR names and how often a failed
# download is tried again: 8 times unless given
set -euo pipefail

revision=ea104dacec62c0de699686887e3f920caeb4f3e3
dir=${1:?usage: fetch-models.sh <models dir> [retries]}/bge-small-en-v1.5
retries=${2:-8}

# This run's own download, so another run in the same folder cannot take it or write into it.
part=
trap '[ -z "$part" ] || rm -f "$part"' EXIT

sha_of() {
  if command -v sha256sum >/dev/null; then sha256sum <"$1" | cut -d' ' -f1; else shasum -a 256 <"$1" | cut -d' ' -f1; fi
}

# Whether a process is running, whoever started it. Where that cannot be told, it is.
running() {
  kill -0 "$1" 2>/dev/null || ! command -v ps >/dev/null || ps -p "$1" >/dev/null 2>&1
}

# A killed run leaves its download behind, so remove each whose run is gone.
sweep() {
  local left pid
  for left in "$dir"/*.part; do
    pid=${left%.part}
    pid=${pid##*.}
    case $pid in
      '' | *[!0-9]*) ;;
      *) running "$pid" || rm -f "$left" ;;
    esac
  done
}

place() {
  local remote=$1 sha256=$2 to got
  to="$dir/$(basename "$remote")"
  if [ -f "$to" ] && [ "$(sha_of "$to")" = "$sha256" ]; then
    return
  fi
  part="$to.$$.part"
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
sweep
place onnx/model_quantized.onnx 6c9c6101a956d62dfb5e7190c538226c0c5bb9cb27b651234b6df063ee7dbfe4
place tokenizer.json d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66
