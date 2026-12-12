#!/usr/bin/env bash
# Starts a candidate on a data folder the last release made, and fails when it does not: a release
# that cannot open what installs already hold stops every one of them when they update.
#   upgrade-check.sh <released brain> <candidate brain>
# Writes only under a temporary folder. It writes the config itself, so no login item is made.
set -euo pipefail

old=${1:?usage: upgrade-check.sh <released brain> <candidate brain>}
new=${2:?usage: upgrade-check.sh <released brain> <candidate brain>}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/brain/config" "$work/vault" "$work/home"
printf 'vault = "%s"\nme = "ci"\n' "$work/vault" >"$work/brain/config/config.toml"
printf -- '---\ndate: 2026-01-01\n---\nThe spare key is under the blue pot.\n' >"$work/vault/spare-key.md"

run() { HOME="$work/home" BRAIN_HOME="$work/brain" "$@"; }

run "$old" index
run "$new" index
run "$new" status
found=$(run "$new" search "spare key")
grep -q spare-key <<<"$found" || { echo "the candidate does not find the note the release indexed" >&2; exit 1; }
echo "upgrade check: the candidate opens the last release's data folder"
