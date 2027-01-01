#!/usr/bin/env bash
# upgrade-check.sh with stub brains: it passes only when the candidate keeps what the release was told,
# keeps copies the release can open, and refuses a damaged folder by name without touching it. Each
# fault must fail for its own reason.
set -euo pipefail
# The cases set them themselves; a models folder inherited would stage a real model in every one.
unset LL_MODELS_DIR ORT_DYLIB_PATH

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# A stand-in for both brains, over SQLite files of the real ones' names, tables and columns where the
# check reads them. It is called as <kind> <fault> <argument>..., and has at most one fault.
cat >"$work/stub.py" <<'PY'
import os, pathlib, shutil, sqlite3, sys

kind, fault, *args = sys.argv[1:]
home = pathlib.Path(os.environ["BRAIN_HOME"])
data, archive = home / "data", home / "data/legacy-pre-brain-db"
vault = pathlib.Path((home / "config/config.toml").read_text().split('"')[1])
OLD = {
    "store.db": "CREATE TABLE notes(id, path, here, missed, gone_at)",
    "hours.db": "CREATE TABLE clients(id, name)",
    "transcripts.db": "CREATE TABLE meta(key, value)",
    "activity.db": "CREATE TABLE gaps(asked)",
    "work.db": "CREATE TABLE work_nodes(title)",
}


def sound(path):
    db = sqlite3.connect(path)
    try:
        return db.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
    except sqlite3.DatabaseError:
        return False
    finally:
        db.close()


def sql(file, statement, *values):
    if not (data / file).exists() or not sound(data / file):
        sys.exit(f"{file} cannot be read")
    with sqlite3.connect(data / file) as db:
        return db.execute(statement, values).fetchall()


def make(file, *tables):
    with sqlite3.connect(data / file) as db:
        for table in tables:
            db.execute(table)


def upgrade():
    damaged = [name for name in OLD if not sound(data / name)]
    if damaged and fault != "takes_damage":
        if fault == "sets_aside":
            (data / damaged[0]).rename(data / f"{damaged[0]}.aside")
        elif fault == "leaves_a_file":
            (data / "brain.db.building").touch()
        elif fault == "writes_a_note":
            (vault / "why.md").touch()
        elif fault == "crashes_on_damage":
            sys.exit(139)
        elif fault == "panics_on_damage":
            print(f"file-damaged in {damaged[0]}", file=sys.stderr)
            sys.exit(101)
        elif fault == "names_no_fault":
            sys.exit("something went wrong")
        elif fault == "names_another_file":
            sys.exit("file-damaged in store.db")
        sys.exit(f"file-damaged in {damaged[0]}")
    make("brain.db", OLD["store.db"], OLD["hours.db"], OLD["work.db"], "CREATE TABLE session_meta(key, value)")
    for file, table, to in [("store.db", "notes", "notes"), ("hours.db", "clients", "clients"),
                            ("transcripts.db", "meta", "session_meta"),
                            ("work.db", "work_nodes", "work_nodes")]:
        if file not in damaged:
            for row in sql(file, f"SELECT * FROM {table}"):
                sql("brain.db", f"INSERT INTO {to} VALUES ({', '.join('?' * len(row))})", *row)
    archive.mkdir()
    for file in OLD:
        # An older copy first: the newest is the one to open.
        (archive / f"{file}.1").touch()
        shutil.move(data / file, archive / f"{file}.10")
    once = {
        "anew": "UPDATE notes SET id = 'b' || id WHERE here = 1",
        "loses_client": "DELETE FROM clients",
        "forgets_switch": "DELETE FROM session_meta",
        "reads_sessions": "UPDATE session_meta SET value = 'on'",
        "drops_record": "DELETE FROM notes WHERE here = 0",
        "brings_back": "UPDATE notes SET here = 1, gone_at = NULL",
        "gone_anew": "UPDATE notes SET gone_at = 'later' WHERE here = 0",
        "loses_work": "DELETE FROM work_nodes",
    }
    if fault in once:
        sql("brain.db", once[fault])
    if fault == "clutters_copies":
        # Later numbers that are no copy: another name's, a folder's, and one in a folder.
        (archive / "store.db.old.97").touch()
        (archive / "store.db.98").mkdir()
        (archive / "store.db.98/store.db.99").touch()
    if fault == "no_copies":
        shutil.rmtree(archive)
    for file in OLD:
        if fault == f"bad_copy_{file}":
            (archive / f"{file}.10").write_bytes(b"no database" * 1000)


def index():
    if os.environ.get("ORT_DYLIB_PATH", "") != os.environ.get("NEEDS_ORT", ""):
        sys.exit("no runtime")
    model = os.environ.get("NEEDS_MODEL")
    if model and not (home / model).is_file():
        sys.exit("no model")
    if kind == "candidate" and fault == "refuses":
        sys.exit("awaits an upgrade")
    first = kind == "candidate" and not archive.exists()
    if kind == "release":
        for file, table in OLD.items():
            if not (data / file).exists():
                make(file, table)
    elif kind == "since":
        if not (data / "brain.db").exists():
            make("brain.db", OLD["store.db"], OLD["hours.db"], OLD["work.db"],
                 "CREATE TABLE session_meta(key, value)")
    elif (data / "store.db").exists():
        upgrade()
    elif fault == "starts_once":
        sys.exit("a second start fails")
    elif fault == "drops_later":
        sql("brain.db", "DELETE FROM notes WHERE here = 0")
    store = "store.db" if kind == "release" else "brain.db"
    new = 0
    for note in vault.glob("*.md"):
        if not sql(store, "SELECT 1 FROM notes WHERE path = ?", note.name):
            sql(store, "INSERT INTO notes VALUES (?, ?, 1, 0, NULL)", f"id-{note.stem}", note.name)
            new += 1
    for (path,) in sql(store, "SELECT path FROM notes WHERE here = 1"):
        if not (vault / path).exists():
            sql(store, "UPDATE notes SET missed = missed + 1 WHERE path = ?", path)
    if fault != "never_gone":
        sql(store, "UPDATE notes SET here = 0, gone_at = 'then' WHERE here = 1 AND missed = 2")
    if fault == "unembedded":
        print("embeddings skipped")
    elif kind == "candidate" and fault == "reembeds" and first:
        print("2 embedded, 0 failed, 0 pending")
    else:
        print(os.environ.get("HAD") if kind != "candidate" and os.environ.get("HAD") else
              f"{new} embedded, 0 failed, 0 pending")


files = {"release": ("store.db", "hours.db", "transcripts.db", "meta")}
store, clients, sessions, meta = files.get(kind, ("brain.db",) * 3 + ("session_meta",))
if args[0] == "index":
    index()
elif args[0] == "search":
    for id, path in sql(store, "SELECT id, path FROM notes WHERE here = 1 AND missed = 0"):
        if path.split(".")[0].split("-")[-1] in args[1] and fault != "forgets":
            print(f'  "id": "{id}",\n  "path": "{path}",')
    if fault == "crashes":
        sys.exit(139)
elif args[:2] == ["clients", "add"]:
    sql(clients, "INSERT INTO clients VALUES (?, ?)", *args[2:])
elif args[0] == "clients":
    for id, name in sql(clients, "SELECT * FROM clients"):
        print(f"{id}  {name}")
elif args == ["transcripts", "off"]:
    sql(sessions, f"INSERT INTO {meta} VALUES ('switch', 'off')")
elif args == ["transcripts", "status"]:
    said = sql(sessions, f"SELECT value FROM {meta} WHERE key = 'switch'")
    print(f"reading: {said[0][0] if said else 'off'}, from a folder")
elif args[:2] == ["work", "add"]:
    sql("work.db" if kind == "release" else "brain.db", "INSERT INTO work_nodes VALUES (?)", args[2])
elif args == ["work", "open", "--all"]:
    for (title,) in sql("work.db" if kind == "release" else "brain.db", "SELECT title FROM work_nodes"):
        print(title)
elif args[0] == "gaps":
    sql("activity.db", "SELECT * FROM gaps")
elif args[0] == "status" and fault == "no_status":
    sys.exit(1)
PY

# brain <name> <kind> <fault>
brain() {
  printf '#!/bin/sh\nexec python3 -I "%s" %s %s "$@"\n' "$work/stub.py" "$2" "$3" >"$work/$1"
  chmod +x "$work/$1"
}
brain released release none
brain since since none
brain undeleted release never_gone

opens="the candidate opens the release's data folder"
cases=0
# expect <what> <released> <candidate's fault> <what is said>: a run that says it opens must also end
# well, and any other must not. The cases run four at a time, each in a folder of its own.
expect() {
  local case
  cases=$((cases + 1))
  case=$work/case-$cases
  mkdir "$case"
  printf '%s' "$1" >"$case/what"
  # Its own candidate: one being written again is no program to the case that runs it.
  brain "candidate-$cases" candidate "$3"
  local released=$work/$2
  [[ "$2" != v* ]] || released=$2
  local candidate=$work/candidate-$cases
  (
    got=0
    bash "$here/upgrade-check.sh" "$released" "$candidate" >"$case/out" 2>&1 || got=1
    want=1
    [ "$4" != "$opens" ] || want=0
    if [ "$got" = "$want" ] && grep -qF -- "$4" "$case/out"; then touch "$case/ok"; fi
  ) &
  [ $((cases % 4)) != 0 ] || wait
}

expect "a candidate that opens the folder passes" released none "$opens"
HAD='0 embedded, 0 failed, 2 pending' expect "a release that did not embed its notes fails" released none "the release did not embed"
expect "a release that did not record the deletion fails" undeleted none "the release did not record the deletion"
expect "a candidate that embeds every note again passes" released reembeds "$opens"
expect "a candidate whose search prints and then crashes fails" released crashes "does not find the note"
expect "a candidate that refuses the folder fails" released refuses "does not open the release's data folder"
expect "a candidate that cannot embed fails" released unembedded "the candidate does not embed"
expect "a candidate that loses the note fails" released forgets "does not find the note"
expect "a candidate that reads the folder anew fails" released anew "did not keep the release's record"
expect "a candidate that loses the client fails" released loses_client "the candidate lost the client"
expect "a candidate that loses the work graph fails" released loses_work "the candidate lost the work node"
expect "a candidate that reads past sessions fails" released reads_sessions "the candidate reads past sessions"
expect "a candidate that drops the switch, though off is what it says, fails" released forgets_switch "past sessions: never told"
expect "a candidate that drops the deleted note's record fails" released drops_record "the deleted note: no record"
expect "a candidate that brings the deleted note back fails" released brings_back "the deleted note: here"
expect "a candidate that takes the note for deleted anew fails" released gone_anew "the deleted note: gone at later"
expect "a candidate that drops the record on its second pass fails" released drops_later "after a second pass, changed the record"
expect "a candidate that starts only once fails" released starts_once "does not start a second time"
expect "a candidate that keeps no copies fails" released no_copies "the candidate kept no copy of store.db"
expect "what is no copy beside the copies is passed over" released clutters_copies "$opens"
expect "a store copy the release cannot open fails" released bad_copy_store.db "does not open the copies"
expect "a clients copy the release cannot open fails" released bad_copy_hours.db "cannot list the clients"
expect "a sessions copy the release cannot open fails" released bad_copy_transcripts.db "cannot say whether past sessions are read"
expect "an activity copy the release cannot open fails" released bad_copy_activity.db "does not open the copy of activity.db"
expect "a work copy the release cannot open fails" released bad_copy_work.db "cannot list the work graph"
expect "a candidate that takes a damaged folder fails" released takes_damage "does not refuse a folder with a damaged file"
expect "a candidate that sets the damaged file aside fails" released sets_aside "changed the folder it refused"
expect "a candidate that leaves a file behind fails" released leaves_a_file "changed the folder it refused"
expect "a candidate that writes a note as it refuses fails" released writes_a_note "changed the notes of the folder it refused"
expect "a candidate that crashes on the damage fails" released crashes_on_damage "crashes on a folder with a damaged file"
expect "a candidate that panics on the damage fails" released panics_on_damage "crashes on a folder with a damaged file (exit 101)"
expect "a candidate that fails on the damage for another reason fails" released names_no_fault "does not name the fault"
expect "a candidate that names a file that is whole fails" released names_another_file "does not name the fault"
expect "a candidate whose status fails fails" released no_status "the candidate cannot say its status"
expect "a release with brain.db is asked for no old copies" since none "$opens"
expect "a release with brain.db is still asked for its record" since drops_later "no record"

mkdir -p "$work/models/bge-small-en-v1.5"
: >"$work/models/bge-small-en-v1.5/tokenizer.json"
model=data/models/bge-small-en-v1.5/tokenizer.json
NEEDS_MODEL="$model" expect "with nothing staged the home has no model" released none "no model"
LL_MODELS_DIR="$work/models" NEEDS_MODEL="$model" expect "a staged model is in every home" released none "$opens"
LL_MODELS_DIR="$work/nowhere" expect "a models folder that is not there yet is passed over" released none "$opens"
ORT_DYLIB_PATH="$work/a runtime" NEEDS_ORT="$work/a runtime" expect "the runtime the caller names reaches both brains" released none "$opens"

# macOS's mktemp puts a folder it is given no template for beside TMPDIR and not in it.
mkdir "$work/bin" "$work/tmp"
printf '#!/bin/sh\n[ "$*" != -d ] || set -- -d "%s/beside.XXXXXX"\nexec "%s" "$@"\n' "$work" "$(command -v mktemp)" >"$work/bin/mktemp"
chmod +x "$work/bin/mktemp"
PATH="$work/bin:$PATH" TMPDIR="$work/tmp" expect "a caller's own TMPDIR is where the check runs" released none "$opens"

# The pinned release: curl gives a stub packed as the release is, which only a stubbed sum takes for it.
mkdir -p "$work/pack/brain-0.14.1" "$work/net" "$work/sum" "$work/down"
cp "$work/released" "$work/pack/brain-0.14.1/brain"
tar -czf "$work/release.tgz" -C "$work/pack" brain-0.14.1
url=https://github.com/omit-nz/brain/releases/download/v0.14.1/brain-0.14.1-x86_64-unknown-linux-gnu.tar.gz
cat >"$work/net/curl" <<STUB
#!/bin/sh
while [ \$# -gt 1 ]; do
  [ "\$1" != -o ] || out=\$2
  shift
done
[ "\$1" = "$url" ] || { echo "another address: \$1" >&2; exit 1; }
cp "$work/release.tgz" "\$out"
STUB
printf '#!/bin/sh\necho "no network" >&2\nexit 6\n' >"$work/down/curl"
printf '#!/bin/sh\necho "%s  -"\n' "$(sed -n 's/^sha256=//p' "$here/upgrade-check.sh")" >"$work/sum/sha256sum"
chmod +x "$work/net/curl" "$work/down/curl" "$work/sum/sha256sum"
PATH="$work/sum:$work/net:$PATH" expect "the pinned release is downloaded and run" v0.14.1 none "$opens"
PATH="$work/net:$PATH" expect "other bytes than the pinned release's are refused" v0.14.1 none "expected 9577ceed3474b16d"
PATH="$work/sum:$work/down:$PATH" expect "a release that cannot be downloaded fails" v0.14.1 none "no network"

wait
failures=0
for at in $(seq "$cases"); do
  [ ! -e "$work/case-$at/ok" ] || continue
  echo "FAIL: $(cat "$work/case-$at/what")"
  sed 's/^/  /' "$work/case-$at/out"
  failures=1
done
[ "$failures" = 0 ] && echo "upgrade-check.test.sh: ok"
exit "$failures"
