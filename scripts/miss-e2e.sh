#!/bin/bash
# Reports one search miss into a throwaway brain over a copy of the notes, folds it into a copy of a
# cases file, and runs the search gate on that copy, so the new case's result shows end to end.
#
#   scripts/miss-e2e.sh --cases <cases.jsonl> --query <q> --source <note path in the vault>
#       [--expected <e>] [--truth <t>] [--vault <dir>] [--binary <path>]
#
# It writes nothing outside its own temporary folder: the vault and the installed index are only
# read (SQLite backups of the index), and the cases file is copied. The query and the note are
# arguments, so the script holds no one's notes. It needs a real vault, its index and ONNX Runtime,
# so it has no CI test.
set -euo pipefail
cd "$(dirname "$0")/.."

cases='' query='' source='' expected="what the search missed" truth="see the source"
binary=''
data="$HOME/Library/Application Support/nz.omit.brain"
# The vault the installed brain is set up over, unless --vault names one.
vault=$(sed -n 's/^vault = "\(.*\)"$/\1/p' "$data/config.toml" 2>/dev/null || true)
while [ $# -gt 0 ]; do
  case "$1" in
    --cases) cases=$2 ;;
    --query) query=$2 ;;
    --source) source=$2 ;;
    --expected) expected=$2 ;;
    --truth) truth=$2 ;;
    --vault) vault=$2 ;;
    --binary) binary=$2 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
  shift 2
done
if [ -z "$cases" ] || [ -z "$query" ] || [ -z "$source" ] || [ -z "$vault" ]; then
  echo "--cases, --query and --source are needed, and --vault when brain is not installed" >&2
  exit 2
fi
if [ -z "$binary" ]; then
  cargo build --release -p brain >&2
  binary=target/release/brain
fi
binary=$(cd "$(dirname "$binary")" && pwd)/$(basename "$binary")
vault=$(cd "$vault" && pwd -P)
if [ -z "${ORT_DYLIB_PATH:-}" ]; then
  export ORT_DYLIB_PATH="$data/bin/brain-current/lib/libonnxruntime.dylib"
fi

scratch=$(mktemp -d "${TMPDIR:-/tmp}/brain-miss-e2e.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
copy="$scratch/vault"
cp -R "$vault" "$copy"
rm -rf "$copy/.git"
home="$scratch/home"
mkdir -p "$home/config" "$home/data" "$scratch/user"
ln -s "$data/models" "$home/data/models"
printf 'vault = "%s"\nme = "e2e"\n\n[setup]\nran = "2026-01-01"\n\n[usage]\nsend = false\n' \
  "$copy" >"$home/config/config.toml"
# The installed index, moved to the copy, so only what changed is read again.
for name in store.db index-2.db index.db; do
  [ -f "$data/$name" ] || continue
  sqlite3 "file:$data/$name?mode=ro" ".backup '$home/data/$name'"
  case $name in
    store.db) sqlite3 "$home/data/$name" \
      "UPDATE vaults SET path = '$copy' WHERE path = '$vault'; UPDATE sources SET path = '$copy' WHERE path = '$vault';" ;;
    index.db) sqlite3 "$home/data/$name" "UPDATE meta SET value = '$copy' WHERE key = 'vault';" ;;
  esac
done

brain() {
  env -u BRAIN_HOME HOME="$scratch/user" BRAIN_HOME="$home" "$binary" "$@"
}
brain index >/dev/null
brain misses report --query "$query" --kind missing --expected "$expected" --truth "$truth" \
  --source "$source" >/dev/null
cp "$cases" "$scratch/cases.jsonl"
brain misses cases --into "$scratch/cases.jsonl" >/dev/null
added=$(tail -n 1 "$scratch/cases.jsonl" | python3 -c 'import json, sys; c = json.load(sys.stdin); print(c["id"], "measured" if c["expect"] else "not measured")')
echo "added case $added"
python3 scripts/eval-search.py "$scratch/cases.jsonl" --candidate "$binary" --last "$binary" --vault "$vault" \
  || true
