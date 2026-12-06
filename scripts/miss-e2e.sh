#!/bin/bash
# Reports one search miss into a throwaway brain over a copy of the notes, folds it into a copy of a
# cases file, and runs the search gate on that copy, so the new case's result shows end to end.
#
#   scripts/miss-e2e.sh --cases <cases.jsonl> --query <q> --source <note path in the vault>
#       [--expected <e>] [--truth <t>] [--vault <dir>] [--binary <path>]
#
# Besides `target/` when it builds brain, it writes nothing outside its own temporary folder: the
# vault, the installed index and its models are only read, and the cases file is copied. It exits
# as the gate does: 1 when the gate is blocked. The query and the note are
# arguments, so the script holds no one's notes. It needs a real vault, its index and ONNX Runtime,
# so it has no CI test.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)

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
  cargo build --release -p brain --manifest-path "$repo/Cargo.toml" >&2
  binary="$repo/target/release/brain"
fi
binary=$(cd "$(dirname "$binary")" && pwd)/$(basename "$binary")
cases=$(cd "$(dirname "$cases")" && pwd)/$(basename "$cases")
vault=$(cd "$vault" && pwd -P)
if [ -z "${ORT_DYLIB_PATH:-}" ]; then
  export ORT_DYLIB_PATH="$data/bin/brain-current/lib/libonnxruntime.dylib"
fi

scratch=$(mktemp -d "${TMPDIR:-/tmp}/brain-miss-e2e.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
# The store names a vault by its canonical path: on macOS the temporary folder is behind a link.
scratch=$(cd "$scratch" && pwd -P)
copy="$scratch/vault"
cp -R "$vault" "$copy"
rm -rf "$copy/.git"
home="$scratch/home"
mkdir -p "$home/config" "$home/data" "$scratch/user"
[ -d "$data/models" ] && cp -R "$data/models" "$home/data/models"
printf 'vault = "%s"\nme = "e2e"\n\n[setup]\nran = "2026-01-01"\n\n[usage]\nsend = false\n' \
  "$copy" >"$home/config/config.toml"
# The installed index, moved to the copy, so only what changed is read again.
python3 - "$data" "$home/data" "$vault" "$copy" <<'EOF'
import sqlite3, sys
data, into, vault, copy = sys.argv[1:]
for name in ("store.db", "index-2.db", "index.db"):
    try:
        source = sqlite3.connect(f"file:{data}/{name}?mode=ro", uri=True)
    except sqlite3.OperationalError:
        continue
    with source, sqlite3.connect(f"{into}/{name}") as seeded:
        source.backup(seeded)
        if name == "store.db":
            seeded.execute("UPDATE vaults SET path = ? WHERE path = ?", [copy, vault])
            seeded.execute("UPDATE sources SET path = ? WHERE path = ?", [copy, vault])
        elif name == "index.db":
            seeded.execute("UPDATE meta SET value = ? WHERE key = 'vault'", [copy])
EOF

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
python3 "$repo/scripts/eval-search.py" "$scratch/cases.jsonl" --candidate "$binary" --last "$binary" \
  --vault "$vault"
