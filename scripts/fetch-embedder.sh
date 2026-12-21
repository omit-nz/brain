#!/usr/bin/env bash
# Stage the bge-small embedder ll-core loads at run time, in <dir>/bge-small-en-v1.5, where ll-core
# looks when LL_MODELS_DIR is <dir>. ll-core fetches a missing file itself with a curl that does not
# retry, so a 429 from Hugging Face fails the load and a search falls back to matching words. Here
# curl waits a refusal out, as crates/brain-index/build.rs does for the reranker.
#
# The URLs and SHA-256s are ll-core's own, read from the ll-core source Cargo.lock names, so a new
# ll-core brings its pins with it. A file already holding the pinned bytes is not fetched again.
#
# Needs cargo, curl and python3.
#
# Usage: fetch-embedder.sh <dir>
set -euo pipefail

dir=${1:?usage: fetch-embedder.sh <dir>}
here=$(cd "$(dirname "$0")" && pwd)

# One line each: model URL, model SHA-256, tokenizer URL, tokenizer SHA-256.
pins=$(cargo metadata --locked --format-version 1 --manifest-path "$here/../Cargo.toml" | python3 -I -c '
import json, os, re, sys
meta = json.load(sys.stdin)
crate = next(p for p in meta["packages"] if p["name"] == "ll-core")
src = os.path.join(os.path.dirname(crate["manifest_path"]), "src", "models", "bge_small.rs")
text = open(src, encoding="utf-8").read()
names = ["MODEL_URL", "MODEL_SHA256", "TOKENIZER_URL", "TOKENIZER_SHA256"]
pins = [re.search(r"const BGE_SMALL_%s: &str =\s*\"([^\"]+)\";" % n, text) for n in names]
missing = [n for n, p in zip(names, pins) if p is None]
if missing:
    sys.exit("fetch-embedder.sh: no BGE_SMALL_%s in %s" % (missing[0], src))
sys.stdout.buffer.write("".join(p.group(1) + "\n" for p in pins).encode())
')
{ read -r model_url; read -r model_sha; read -r tokens_url; read -r tokens_sha; } <<<"$pins"

sum() {
  [ -f "$1" ] || return 0
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

to=$dir/bge-small-en-v1.5
mkdir -p "$to"

# Puts the pinned file at `url` in `$to/name`, by way of a name ll-core and the tests pass over.
fetch() {
  local url=$1 sha=$2 name=$3
  if [ "$(sum "$to/$name")" = "$sha" ]; then
    echo "fetch-embedder.sh: $name is already the pinned file"
    return
  fi
  local part="$to/$name.part"
  curl --retry 8 --retry-all-errors --proto '=https' -fsSL -o "$part" "$url"
  local got
  got=$(sum "$part")
  if [ "$got" != "$sha" ]; then
    rm -f "$part"
    echo "fetch-embedder.sh: $url has SHA-256 $got, expected $sha" >&2
    exit 1
  fi
  mv -f "$part" "$to/$name"
  echo "fetch-embedder.sh: fetched $name"
}

fetch "$model_url" "$model_sha" model_quantized.onnx
fetch "$tokens_url" "$tokens_sha" tokenizer.json
