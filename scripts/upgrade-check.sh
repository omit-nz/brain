#!/usr/bin/env bash
# Starts a candidate on a data folder a release made, and fails when it does not: a release that
# cannot open what installs already hold stops every one of them when they update.
#   upgrade-check.sh <released brain> <candidate brain>
#   upgrade-check.sh v0.14.1 <candidate brain>
# The second form downloads that release for Linux and checks it against the SHA-256 pinned here.
#
# The release indexes two notes, loses one, is given a client and a work node, and is told to read no
# past session. The candidate must keep all of it over two passes. Of a release from before brain.db
# two more things are asked: the copies the candidate keeps of its files open in it again, and a
# folder with one damaged file is refused by that file's fault and left as it was, byte for byte.
# Writes only under a temporary folder. It writes the config itself, so no login item is made.
# Needs python3, and curl for the second form.
set -euo pipefail

old=${1:?usage: upgrade-check.sh <released brain | v0.14.1> <candidate brain>}
new=${2:?usage: upgrade-check.sh <released brain | v0.14.1> <candidate brain>}
pinned=0.14.1
sha256=9577ceed3474b16d968bb83b43bef9297846b13c0f4967d38141edb51dfb1042
work=$(mktemp -d "${TMPDIR:-/tmp}/brain-upgrade.XXXXXX")
trap 'rm -rf "$work"' EXIT
here=$(cd "$(dirname "$0")" && pwd)

fail() {
  echo "$*" >&2
  exit 1
}

if [ "$old" = "v$pinned" ]; then
  name=brain-$pinned-x86_64-unknown-linux-gnu.tar.gz
  curl --retry 8 --retry-all-errors --connect-timeout 30 --speed-limit 1000 --speed-time 60 --proto '=https' -fsSL \
    -o "$work/$name" "https://github.com/omit-nz/brain/releases/download/v$pinned/$name"
  if command -v sha256sum >/dev/null; then got=$(sha256sum <"$work/$name" | cut -d' ' -f1); else got=$(shasum -a 256 <"$work/$name" | cut -d' ' -f1); fi
  [ "$got" = "$sha256" ] || fail "$name has SHA-256 $got, expected $sha256"
  mkdir "$work/release"
  tar -xzf "$work/$name" -C "$work/release"
  old=$work/release/brain-$pinned/brain
fi

# new_home <name>: a brain home over the one vault, with any model already staged put where both
# brains read theirs, so neither fetches it.
new_home() {
  mkdir -p "$work/$1/config" "$work/$1/data"
  printf 'vault = "%s"\nme = "ci"\n' "$work/vault" >"$work/$1/config/config.toml"
  if [ -d "${LL_MODELS_DIR:-}" ]; then
    mkdir "$work/$1/data/models"
    cp -R "$LL_MODELS_DIR/." "$work/$1/data/models"
  fi
}

# run <home> <brain> <argument>...
# throwaway.py drops the caller's ONNX Runtime, and a build with no lib folder beside it has no other.
run() {
  local home=$1
  shift
  python3 -I "$here/throwaway.py" "$work/$home" "$work/user" \
    ${ORT_DYLIB_PATH:+env "ORT_DYLIB_PATH=$ORT_DYLIB_PATH"} "$@"
}

# The id brain gave the note the words find: a brain that drops the release's record and reads the
# folder anew still finds the note, under another id.
note_id() {
  local found
  found=$(run "$1" "$2" search "$3" --json) || return
  grep -o '"id": *"[^"]*"' <<<"$found" | head -n1 | cut -d'"' -f4
}

# What the record itself says of the deleted note and of the switch. Search cannot tell: a note whose
# file is gone is not found whether its record was kept or dropped, and a brain told nothing reads no
# past session either. Read from a copy, so that looking leaves nothing in the folder.
told() {
  python3 -I - "$work/$1/data" "$deleted" <<'PY'
import pathlib, shutil, sqlite3, sys, tempfile

data, note = pathlib.Path(sys.argv[1]), sys.argv[2]
since_brain_db = (data / "brain.db").exists()


def ask(file, sql, *values):
    with tempfile.TemporaryDirectory() as scratch:
        for part in data.glob(f"{file}*"):
            if part.name in (file, f"{file}-wal"):
                shutil.copy(part, scratch)
        db = sqlite3.connect(pathlib.Path(scratch, file))
        row = db.execute(sql, values).fetchone()
        db.close()
        return row


store, sessions, meta = (("brain.db", "brain.db", "session_meta") if since_brain_db
                         else ("store.db", "transcripts.db", "meta"))
record = ask(store, "SELECT here, gone_at FROM notes WHERE id = ?", note)
switch = ask(sessions, f"SELECT value FROM {meta} WHERE key = 'switch'")
print("the deleted note:", "no record" if record is None else
      "here" if record[0] or not record[1] else f"gone at {record[1]}")
print("past sessions:", "never told" if switch is None else switch[0])
PY
}

# kept <home> <brain> <which brain, and when>: everything the release was told is there.
kept() {
  local id clients nodes said
  id=$(note_id "$1" "$2" "spare key") || fail "$3 does not find the note the release indexed"
  [ "$id" = "$before" ] || fail "$3 did not keep the release's record"
  clients=$(run "$1" "$2" clients) || fail "$3 cannot list the clients"
  grep -q '^kiln  *Kiln Works$' <<<"$clients" || fail "$3 lost the client"
  nodes=$(run "$1" "$2" work open --all) || fail "$3 cannot list the work graph"
  grep -q 'Mend the fence' <<<"$nodes" || fail "$3 lost the work node"
  said=$(run "$1" "$2" transcripts status) || fail "$3 cannot say whether past sessions are read"
  grep -q '^reading: off' <<<"$said" || fail "$3 reads past sessions, which were turned off"
  said=$(told "$1") || fail "$3 left a record that cannot be read"
  [ "$said" = "$record" ] || fail "$3 changed the record
it was:
$record
it is:
$said"
}

mkdir "$work/vault"
printf -- '---\ndate: 2026-01-01\n---\nThe spare key is under the blue pot.\n' >"$work/vault/spare-key.md"
printf 'The old ladder is in the shed.\n' >"$work/vault/ladder.md"
new_home brain

had=$(run brain "$old" index)
echo "$had"
# Without a vector from the release there is nothing for the candidate to carry over.
grep -q '^2 embedded, 0 failed, 0 pending$' <<<"$had" || fail "the release did not embed its notes: run the job again"
before=$(note_id brain "$old" "spare key") || fail "the release does not find the note it indexed"
deleted=$(note_id brain "$old" "old ladder") || fail "the release does not find the note to delete"
[ "$before" != "$deleted" ] || fail "the release finds one note for both"
run brain "$old" clients add kiln "Kiln Works"
run brain "$old" work add "Mend the fence"
run brain "$old" transcripts off
rm "$work/vault/ladder.md"
# A note missed once may be back: the second pass is what says it is gone.
run brain "$old" index
run brain "$old" index
record=$(told brain)
echo "$record"
[[ "$record" == "the deleted note: gone at "*$'\npast sessions: off' ]] || fail "the release did not record the deletion and the switch"
kept brain "$old" "the release"
before_brain_db=
if [ ! -e "$work/brain/data/brain.db" ]; then
  before_brain_db=1
  cp -R "$work/brain" "$work/damaged"
fi

# A second note for the candidate to embed: one that cannot load its model still exits 0.
printf 'The boiler manual is in the hall drawer.\n' >"$work/vault/boiler.md"
made=$(run brain "$new" index) || fail "the candidate does not open the release's data folder"
echo "$made"
grep -q '^[1-9][0-9]* embedded, 0 failed, 0 pending$' <<<"$made" || fail "the candidate does not embed"
run brain "$new" status || fail "the candidate cannot say its status"
kept brain "$new" "the candidate"
run brain "$new" index || fail "the candidate does not start a second time"
kept brain "$new" "the candidate, after a second pass,"

if [ -n "$before_brain_db" ]; then
  # Going back: the newest copy of each file under its old name, in a folder of its own.
  new_home back
  for file in store.db hours.db transcripts.db activity.db work.db; do
    # No folder at all is no copy, which the next line says.
    number=$(find "$work/brain/data/legacy-pre-brain-db" -maxdepth 1 -type f -name "$file.*" 2>/dev/null |
      sed -n "s/.*\/$file\.\([0-9][0-9]*\)\$/\1/p" | sort -n | tail -n1) || true
    [ -n "$number" ] || fail "the candidate kept no copy of $file"
    cp "$work/brain/data/legacy-pre-brain-db/$file.$number" "$work/back/data/$file"
  done
  run back "$old" index || fail "the release does not open the copies the candidate kept"
  run back "$old" gaps || fail "the release does not open the copy of activity.db"
  kept back "$old" "the release, on the copies the candidate kept,"

  # One damaged page in the file that holds the clients. The same folder whole was opened above, so
  # the damage is the one thing there is to refuse. SQLite must find it, or nothing is tried here.
  python3 -I - "$work/damaged/data/hours.db" <<'PY'
import pathlib, sqlite3, sys, tempfile

path = pathlib.Path(sys.argv[1])
whole = path.read_bytes()
with tempfile.TemporaryDirectory() as scratch:
    copy = pathlib.Path(scratch, "copy.db")

    def ask(content, sql):
        copy.write_bytes(content)
        db = sqlite3.connect(copy)
        try:
            return db.execute(sql).fetchone()[0]
        finally:
            db.close()

    size = ask(whole, "PRAGMA page_size")
    at = (ask(whole, "SELECT rootpage FROM sqlite_master WHERE name = 'clients'") - 1) * size
    damaged = whole[:at] + b"\xab" * size + whole[at + size:]
    try:
        found = ask(damaged, "PRAGMA integrity_check") != "ok"
    except sqlite3.DatabaseError:
        found = True
    if not found or ask(whole, "PRAGMA integrity_check") != "ok":
        sys.exit("hours.db was not damaged")
path.write_bytes(damaged)
PY
  cp -R "$work/damaged" "$work/as-it-was"
  cp -R "$work/vault" "$work/vault-as-it-was"
  refused=0
  said=$(run damaged "$new" index 2>&1) || refused=$?
  echo "$said"
  [ "$refused" != 0 ] || fail "the candidate does not refuse a folder with a damaged file"
  # A refusal is a plain failure, 1: a panic is 101, and a signal is 128 or more.
  [ "$refused" = 1 ] || fail "the candidate crashes on a folder with a damaged file (exit $refused)"
  grep -qF "file-damaged in hours.db" <<<"$said" || fail "the candidate fails on a damaged file and does not name the fault"
  diff -r "$work/as-it-was" "$work/damaged" || fail "the candidate changed the folder it refused"
  diff -r "$work/vault-as-it-was" "$work/vault" || fail "the candidate changed the notes of the folder it refused"
fi
echo "upgrade check: the candidate opens the release's data folder"
