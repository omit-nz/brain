#!/usr/bin/env bash
# Tests for fetch-embedder.sh with cargo and curl stubbed: cargo names an ll-core whose source pins
# two files the way ll-core 0.2.3 lays its pins out, and curl serves them. Runs on Linux and macOS.
#
# Usage: fetch-embedder.test.sh
# The stubs are written with single quotes on purpose: their dollar signs are the stubs' own.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
mkdir -p "$box/bin" "$box/served" "$box/ll-core/src/models" "$box/out"

sha() { if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

printf 'MODEL-BYTES' >"$box/served/model_quantized.onnx"
printf 'TOKENIZER-BYTES' >"$box/served/tokenizer.json"
cat >"$box/ll-core/src/models/bge_small.rs" <<EOF
const BGE_SMALL_MODEL_URL: &str =
    "https://example.test/onnx/model_quantized.onnx";
const BGE_SMALL_TOKENIZER_URL: &str =
    "https://example.test/tokenizer.json";
const BGE_SMALL_MODEL_SHA256: &str =
    "$(sha "$box/served/model_quantized.onnx")";
const BGE_SMALL_TOKENIZER_SHA256: &str =
    "$(sha "$box/served/tokenizer.json")";
EOF

printf '#!/bin/sh\necho %s\n' "'{\"packages\":[{\"name\":\"ll-core\",\"manifest_path\":\"$box/ll-core/Cargo.toml\"}]}'" >"$box/bin/cargo"
# Serves the file the URL names, and keeps each call's arguments.
printf '#!/bin/sh\necho "$*" >>"%s"\nfor a; do case $a in -o) next=out ;; *) [ "${next:-}" = out ] && out=$a; next= ; url=$a ;; esac; done\ncp "%s/${url##*/}" "$out"\n' \
  "$box/calls" "$box/served" >"$box/bin/curl"
chmod +x "$box/bin/cargo" "$box/bin/curl"

fail() { echo "FAIL: $*" >&2; exit 1; }
run() { PATH="$box/bin:$PATH" bash "$here/fetch-embedder.sh" "$box/out"; }

run >/dev/null
to=$box/out/bge-small-en-v1.5
[ "$(cat "$to/model_quantized.onnx")" = MODEL-BYTES ] || fail "the model holds $(cat "$to/model_quantized.onnx")"
[ "$(cat "$to/tokenizer.json")" = TOKENIZER-BYTES ] || fail "the tokenizer holds $(cat "$to/tokenizer.json")"
[ "$(wc -l <"$box/calls")" -eq 2 ] || fail "curl ran $(wc -l <"$box/calls") times on a cold folder"
grep -q -- '--retry 8 --retry-all-errors' "$box/calls" || fail "curl does not wait out a refusal: $(cat "$box/calls")"
echo "ok: a cold folder gets both pinned files, fetched with retries"

run >/dev/null
[ "$(wc -l <"$box/calls")" -eq 2 ] || fail "a folder already holding the pinned files was fetched again"
echo "ok: a folder already holding the pinned files is left alone"

printf 'OTHER-BYTES' >"$box/served/tokenizer.json"
rm "$to/tokenizer.json"
if run >/dev/null 2>&1; then fail "a file that is not the pinned one was taken"; fi
[ ! -e "$to/tokenizer.json" ] || fail "a file that is not the pinned one was kept"
[ -z "$(find "$to" -name '*.part')" ] || fail "a refused download was left behind"
echo "ok: a file that is not the pinned one is refused and removed"
