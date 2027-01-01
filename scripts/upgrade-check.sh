#!/usr/bin/env bash
# Starts a candidate on a data folder the last release made, and fails when it does not: a release
# that cannot open what installs already hold stops every one of them when they update.
#   upgrade-check.sh <released brain> <candidate brain>
# Writes only under a temporary folder. It writes the config itself, so no login item is made.
set -euo pipefail

old=${1:?usage: upgrade-check.sh <released brain> <candidate brain>}
new=${2:?usage: upgrade-check.sh <released brain> <candidate brain>}
work=$(mktemp -d "${TMPDIR:-/tmp}/brain-upgrade.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/brain/config" "$work/vault"
printf 'vault = "%s"\nme = "ci"\n' "$work/vault" >"$work/brain/config/config.toml"
printf -- '---\ndate: 2026-01-01\n---\nThe spare key is under the blue pot.\n' >"$work/vault/spare-key.md"

# Both brains read their models from the home: one already staged is put there, so neither fetches it.
if [ -d "${LL_MODELS_DIR:-}" ]; then
  mkdir -p "$work/brain/data/models"
  cp -R "$LL_MODELS_DIR/." "$work/brain/data/models"
fi

here=$(cd "$(dirname "$0")" && pwd)
# throwaway.py drops the caller's ONNX Runtime, and a build with no lib folder beside it has no other.
run() {
  python3 -I "$here/throwaway.py" "$work/brain" "$work/home" \
    ${ORT_DYLIB_PATH:+env "ORT_DYLIB_PATH=$ORT_DYLIB_PATH"} "$@"
}

fail() {
  echo "$*" >&2
  exit 1
}

# The id brain gave the note: a brain that drops the release's record and reads the folder anew
# still finds the note, under another id.
note_id() {
  local found
  found=$(run "$1" search "spare key" --json) || return
  grep -o '"id": *"[^"]*"' <<<"$found" | head -n1
}

had=$(run "$old" index)
echo "$had"
# Without a vector from the release there is nothing for the candidate to carry over.
grep -q '^1 embedded, 0 failed, 0 pending$' <<<"$had" || fail "the release did not embed its note: run the job again"
before=$(note_id "$old") || fail "the release does not find the note it indexed"

# A second note for the candidate to embed: one that cannot load its model still exits 0.
printf 'The boiler manual is in the hall drawer.\n' >"$work/vault/boiler.md"
made=$(run "$new" index)
echo "$made"
grep -q '^[1-9][0-9]* embedded, 0 failed, 0 pending$' <<<"$made" || fail "the candidate does not embed"
run "$new" status
after=$(note_id "$new") || fail "the candidate does not find the note the release indexed"
[ "$after" = "$before" ] || fail "the candidate did not keep the release's record"
echo "upgrade check: the candidate opens the last release's data folder"
