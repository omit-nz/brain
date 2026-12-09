#!/usr/bin/env python3
"""eval-search.py against stand-in brains: what blocks a release, what it refuses to judge, what it
writes and what it prints."""

import importlib.util
import json
import os
import pathlib
import sqlite3
import subprocess
import sys
import tempfile

SCRIPT = pathlib.Path(__file__).with_name("eval-search.py")

# The tables of a brain with sources that the gate empties or fills, as far as it reads them.
SOURCES_SQL = (
    "CREATE TABLE IF NOT EXISTS feeds (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT, "
    "command TEXT, every_mins INTEGER, added_at TEXT);"
    "CREATE TABLE IF NOT EXISTS items (id INTEGER PRIMARY KEY, feed INTEGER);"
    "CREATE TABLE IF NOT EXISTS item_keys (item INTEGER);"
    "CREATE TABLE IF NOT EXISTS item_measures (item INTEGER);"
    "CREATE TABLE IF NOT EXISTS item_purges (source TEXT PRIMARY KEY, prefix INTEGER);")

# A stand-in brain: `search` and `due` answer from the table written beside it, and `index` writes
# to its vault and index as a real one would. With "sources" in the table, `index` makes the
# tables of sources; each `index` appends the names of the feeds it found, null for no table, to
# the home's calls.log.
STUB = """#!/usr/bin/env python3
import json, os, pathlib, sqlite3, sys
table = json.loads(pathlib.Path(__file__ + ".json").read_text())
if sys.argv[1] == "--version":
    print("brain " + table["version"] + " (protocol 1)")
elif sys.argv[1] == "index":
    home = pathlib.Path(os.environ["BRAIN_HOME"])
    vault = pathlib.Path((home / "config/config.toml").read_text().split('"')[1])
    with (vault / "secret-note.md").open("a") as note:
        note.write("an id\\\\n")
    if (home / "data/store.db").exists():
        with sqlite3.connect(home / "data/store.db") as db:
            held = db.execute("SELECT path FROM vaults UNION ALL SELECT path FROM sources")
            if held.fetchall() != [(os.path.realpath(vault),)] * 2:
                sys.exit("the store is of another vault")
            db.execute("INSERT OR REPLACE INTO meta VALUES ('indexed', 'yes')")
            has = db.execute("SELECT 1 FROM sqlite_master WHERE name = 'feeds'").fetchone()
            names = [n for (n,) in db.execute("SELECT name FROM feeds ORDER BY name")] if has else None
            with (home / "calls.log").open("a") as calls:
                calls.write(json.dumps(names) + "\\n")
            if table.get("sources"):
                db.executescript("@SOURCES@")
    else:
        with sqlite3.connect(home / "data/index.db") as db:
            if db.execute("SELECT value FROM meta WHERE key = 'vault'").fetchone() != (str(vault),):
                sys.exit("the index is of another vault")
            db.execute("INSERT INTO meta VALUES ('indexed', 'yes')")
    if (home / "data/models/embedder").is_file():
        print(table["index"])
    else:
        print("embeddings skipped, search uses words and links: no model")
elif sys.argv[1] == "search":
    if table["answers"] is None:
        sys.exit("secret-note.md could not answer " + sys.argv[-1])
    found = table["answers"].get(sys.argv[-1], [])
    items = [h["item"] for h in found if "item" in h]
    found = [h for h in found if "item" not in h]
    near = [h for h in found if h.get("near")]
    hits = [h for h in found if not h.get("near")]
    gap = not hits or any(h.get("gap") for h in hits)
    print(json.dumps({"gap": gap, "hits": hits, **({"near": near} if near else {}),
                      **({"items": items} if items else {})}))
elif sys.argv[1] == "due" and sys.argv[2::2] == ["--within", "--json"]:
    if table["due"] is None:
        sys.exit("secret-note.md is due and could not be read")
    print(json.dumps(table["due"][sys.argv[3]]))
else:
    sys.exit("the stand-in was asked something else")
""".replace("@SOURCES@", SOURCES_SQL)

INDEXED = "0 added, 1 changed\n1 embedded, 0 failed, 0 pending"
QUESTION = "a private question"


def hit(path, **extra):
    return {"path": path, **extra}


def case(n, expect, must_not=(), **extra):
    return {"id": n, "question": QUESTION, "expect": expect,
            "must_not_present_as_current": list(must_not), **extra}


def due_case(n, expect, must_not=(), within=7, **extra):
    call = {"tool": "due"} if within is None else {"tool": "due", "within_days": within}
    return case(n, expect, must_not, real_path={"brain_calls": [call]}, **extra)


def listed(due=(), left_open=()):
    """What a candidate's `due --json` prints; the last release printed the due rows alone."""
    return {"due": [hit(p) for p in due], "open": [hit(p) for p in left_open], "open_more": 0}


def run(cases, last, candidate, index=INDEXED, runtime=True, args=None, due=({}, {}),
        store=False):
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        (root / "vault").mkdir()
        for name in ("secret-note.md", "new.md", "old.md"):
            (root / "vault" / name).write_text("words\n")
        data = root / "data"
        (data / "models").mkdir(parents=True)
        (data / "models/embedder").write_text("model\n")
        if runtime:
            (data / "bin/brain-current/lib").mkdir(parents=True)
            (data / "bin/brain-current/lib/libonnxruntime.dylib").write_text("runtime\n")
        if store:
            # As a release with its own record leaves it: the store names the vault by its path.
            with sqlite3.connect(data / "store.db") as db:
                db.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")
                db.execute("CREATE TABLE vaults (id TEXT PRIMARY KEY, path TEXT)")
                db.execute("CREATE TABLE sources (vault TEXT, path TEXT)")
                db.execute("INSERT INTO vaults VALUES ('v', ?)", [os.path.realpath(root / "vault")])
                db.execute("INSERT INTO sources VALUES ('v', ?)", [os.path.realpath(root / "vault")])
            with sqlite3.connect(data / "index-2.db") as db:
                db.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")
                db.execute("INSERT INTO meta VALUES ('vault', 'v')")
            names = ("store.db", "index-2.db")
        else:
            with sqlite3.connect(data / "index.db") as db:
                db.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")
                db.execute("INSERT INTO meta VALUES ('vault', 'elsewhere')")
            names = ("index.db",)
        installed = [(data / name).read_bytes() for name in names]
        (root / "cases.jsonl").write_text("".join(json.dumps(c) + "\n" for c in cases))
        bins = []
        for name, version, answers, dues in (("last", "0.2.5", last, due[0]),
                                             ("candidate", "0.2.6", candidate, due[1])):
            path = root / name
            path.write_text(STUB)
            path.chmod(0o755)
            pathlib.Path(f"{path}.json").write_text(
                json.dumps({"version": version, "answers": answers, "index": index, "due": dues}))
            bins.append(str(path))
        given = ["--last", bins[0]] if args is None else args
        done = subprocess.run(
            [sys.executable, str(SCRIPT), str(root / "cases.jsonl"), *given,
             "--candidate", bins[1], "--vault", str(root / "vault"), "--data", str(data)],
            capture_output=True, text=True, timeout=120,
            env={k: v for k, v in os.environ.items() if not k.startswith(("BRAIN", "ORT_"))})
        kept = (root / "vault/secret-note.md").read_text() == "words\n" and \
            [(data / name).read_bytes() for name in names] == installed
        return done.returncode, done.stdout + done.stderr, kept


class Check:
    failed = 0

    def __call__(self, name, ok, said=""):
        print(("ok   " if ok else "FAIL ") + name)
        if not ok:
            print(said)
            Check.failed += 1


check = Check()
good = {QUESTION: [hit("secret-note.md")]}
one = [case(1, ["secret-note.md"])]

code, said, kept = run(one, good, good)
check("a case both pass does not block", code == 0 and "case 1: pass" in said, said)
check("the gate never touches the vault or index", kept, said)
check("the output names both versions", "0.2.6 against 0.2.5" in said, said)
code, said, kept = run(one, good, good, store=True)
check("a store seeds each release, moved to the copied vault", code == 0 and kept, said)
code, said, _ = run(one, good, {})
check("a case that passed and now fails blocks", code == 1 and "case 1: FAIL, blocks" in said, said)
code, said, _ = run(one, {}, {})
check("a case both fail does not block", code == 0 and "case 1: fail" in said, said)
code, said, _ = run([case(1, ["secret-note.md"], required_for="0.2.6")], {}, {})
check("a required case blocks whatever the last release did", code == 1, said)
code, said, _ = run([case(1, ["secret-note.md"], required_for="0.2.7")], {}, {})
check("another release's requirement does not", code == 0, said)

two = [case(1, ["new.md"], ["old.md"], required_for="0.2.6")]
code, said, _ = run(two, {}, {QUESTION: [hit("old.md"), hit("new.md")]})
check("a must-not note above an expected one fails", code == 1 and "case 1: FAIL" in said, said)
code, said, _ = run(two, {}, {QUESTION: [hit("new.md"), hit("old.md")]})
check("below every expected one it passes", code == 0, said)
code, said, _ = run(two, {}, {QUESTION: [hit("old.md", overtaken_by="new.md"), hit("new.md")]})
check("marked overtaken it passes", code == 0, said)
code, said, _ = run(two, {}, {QUESTION: [hit(f"n{i}.md") for i in range(5)] + [hit("new.md")]})
check("an expected note sixth fails", code == 1 and "case 1: FAIL" in said, said)

close = {QUESTION: [hit("secret-note.md", near=True)]}
code, said, _ = run(one, good, close)
check("an answer turned into a gap blocks", code == 1 and "case 1: FAIL, blocks" in said, said)
code, said, _ = run(one, good, {QUESTION: [hit("secret-note.md", gap=True)]})
check("so is an expected note listed on a gap", code == 1 and "case 1: FAIL, blocks" in said, said)
code, said, _ = run([case(1, ["secret-note.md"], close=True)], {}, close)
check("a case that allows a close note passes on one", "case 1: pass" in said, said)
code, said, _ = run([case(1, ["new.md"], ["old.md"], close=True, required_for="0.2.6")], {},
                    {QUESTION: [hit("old.md", near=True), hit("new.md", near=True)]})
check("a must-not note above it among the close ones fails", "case 1: FAIL" in said, said)

no_gap = [case(1, [], ["old.md"], must_not_be_gap=True)]
code, said, _ = run(no_gap, good, good)
check("a case that must not be a gap passes on any hit", code == 0 and "case 1: pass" in said, said)
code, said, _ = run(no_gap, good, {})
check("an empty answer to it blocks", code == 1 and "case 1: FAIL, blocks" in said, said)
code, said, _ = run(no_gap, good, close)
check("close notes do not make it an answer", code == 1 and "case 1: FAIL, blocks" in said, said)
code, said, _ = run(no_gap, good, {QUESTION: [hit("secret-note.md", gap=True)]})
check("a gap that still lists notes is a gap", code == 1 and "case 1: FAIL, blocks" in said, said)
code, said, _ = run(one + [due_case(2, [], must_not_be_gap=True)], good, good)
check("the mark does not make a due case measured", "case 2: not measured" in said, said)
code, said, _ = run(no_gap, good, {QUESTION: [hit("secret-note.md"), hit("old.md")]})
check("with nothing expected, a must-not note anywhere fails it", "case 1: FAIL" in said, said)
code, said, _ = run(no_gap, good, {QUESTION: [hit("old.md", overtaken_by="new.md")]})
check("marked overtaken it still passes", "case 1: pass" in said, said)

code, said, _ = run(one + [case(2, [], ["old.md"], status="open_in_0.2.6")], good, good)
check("a case with nothing expected is not measured", code == 0 and
      "case 2: not measured (open_in_0.2.6)" in said, said)

stale = [due_case(1, [], ["old.md"], required_for="0.2.6")]
nothing = {"7": []}
code, said, _ = run(stale, good, good, due=(nothing, {"7": listed(left_open=["old.md"])}))
check("a due case fails on a note listed as left open",
      code == 1 and "case 1: FAIL, blocks (last release: pass" in said, said)
code, said, _ = run(stale, good, good, due=(nothing, {"7": listed(["new.md"], ["new.md"])}))
check("it passes when the note is not listed", code == 0 and "case 1: pass" in said, said)
others = [f"n{i}.md" for i in range(20)]
code, said, _ = run(stale, good, good, due=(nothing, {"7": listed(others[:19] + ["old.md"])}))
check("a note twentieth in the review list is seen", code == 1 and "case 1: FAIL" in said, said)
code, said, _ = run(stale, good, good, due=(nothing, {"7": listed(others + ["old.md"])}))
check("a note after the twentieth is not", code == 0, said)
code, said, _ = run(stale, good, good, due=({"7": [hit("old.md")]}, {"7": listed()}))
check("the last release's array is read too", "(last release: fail" in said, said)
wanted = [due_case(1, ["new.md"])]
for where, rows in (("left open", listed(left_open=["new.md"])), ("due", listed(["new.md"]))):
    code, said, _ = run(wanted, good, good, due=(nothing, {"7": rows}))
    check(f"an expected note listed as {where} passes", "case 1: pass" in said, said)
code, said, _ = run(wanted, good, good, due=(nothing, {"7": listed()}))
check("an expected note due does not list fails", "case 1: fail" in said, said)
code, said, _ = run([due_case(1, [], ["old.md"], within=None)], good, good,
                    due=({"14": []}, {"14": listed()}))
check("a call that named no window gets the tool's 14 days", code == 0 and "case 1: pass" in said,
      said)
code, said, _ = run(one + [due_case(2, [])], good, good)
check("a due case naming no note is not measured", "case 2: not measured" in said, said)
code, said, _ = run(stale, good, good, due=(nothing, None))
check("a failing due prints no note path", code != 0 and "due failed (1)" in said and
      "secret-note" not in said, said)

for name, cases, why in (
        ("no cases", [], "no case can be measured"),
        ("no measurable case", [case(2, [])], "no case can be measured"),
        ("two cases under one id", [case(1, ["new.md"]), case(1, ["old.md"])], "case 1: id used twice"),
        ("an expected note that is not there", [case(1, ["gone.md"])], "case 1: names a note"),
        ("a must-not note that is not there", [case(1, ["new.md"], ["gone.md"])], "case 1: names a note"),
        ("a required case expecting nothing", one + [case(2, [], required_for="0.2.6")],
         "case 2: required")):
    code, said, _ = run(cases, good, good)
    check(f"{name} is refused", code != 0 and why in said and "gone.md" not in said, said)

code, said, _ = run([case(1, ["new.md"], report="s/1"), case(2, ["old.md"], report="s/1")],
                    good, good)
check("one report folded twice is refused", code != 0 and "case 1: report used twice" in said, said)
moved = one + [case(2, ["gone.md"], report="s/1")]
code, said, _ = run(moved, good, good)
check("a reported case whose note moved is not measured and the gate goes on",
      code == 0 and "case 1: pass" in said and "gone.md" not in said and
      "case 2: not measured (its note has moved)" in said, said)

code, said, _ = run(one + [case(2, ["gone.md"], report="s/1", required_for="0.2.6")], good, good)
check("a required reported case whose note moved stops the gate",
      code != 0 and "case 2: names a note" in said and "gone.md" not in said, said)
code, said, _ = run([case(1, ["secret-note.md"], ["gone.md"], report="s/1")], good, good)
check("a reported case whose shown note moved is still measured on its expected one",
      code == 0 and "case 1: pass" in said, said)

for name, index in (
        ("skipped embeddings", "1 added\nembeddings skipped, search uses words and links: x"),
        ("pending embeddings", "1 added\n3 embedded, 0 failed, 5 pending"),
        ("stopped embeddings", "1 added\n0 embedded, 0 failed, 0 pending\nembedding stopped: x"),
        ("a writer holding the index", "another brain command is updating it now")):
    code, said, _ = run(one, good, good, index=index)
    check(f"{name} stop the gate", code != 0 and "embeddings" in said and "case 1" not in said, said)

code, said, _ = run(one, good, good, runtime=False)
check("no ONNX Runtime stops the gate", code != 0 and "ONNX Runtime" in said, said)
code, said, _ = run(one, good, good, args=[])
check("the last release must be named", code == 2 and "--last" in said, said)

code, said, _ = run(one, good, good)
check("no note path or question is printed", "secret-note" not in said and QUESTION not in said, said)
code, said, _ = run(one, good, None)
check("a failing search prints neither", code != 0 and "search failed (1)" in said and
      "secret-note" not in said and QUESTION not in said, said)

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("eval_search", SCRIPT)
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)

NOTE = "0b3f6e8e-4f0a-4c53-9b1e-6a1d2f3c4b5a"
LONG = "why does the checkout fail for some people " * 5


def vault_data(tmp, feeds, sources, note_path="new.md", item_words=True):
    """A data folder with its store, its index with one note and the stand-in binaries, as
    `gate.home` is given them; `feeds` is a feed name the store already holds, if any."""
    vault = tmp / "vault"
    vault.mkdir()
    (vault / "new.md").write_text("words\n")
    data = tmp / "data"
    (data / "models").mkdir(parents=True)
    (data / "models/embedder").write_text("model\n")
    with sqlite3.connect(data / "store.db") as db:
        db.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")
        db.execute("CREATE TABLE vaults (id TEXT PRIMARY KEY, path TEXT)")
        db.execute("CREATE TABLE sources (vault TEXT, path TEXT)")
        db.execute("INSERT INTO vaults VALUES ('v', ?)", [os.path.realpath(vault)])
        db.execute("INSERT INTO sources VALUES ('v', ?)", [os.path.realpath(vault)])
        if feeds:
            db.executescript(SOURCES_SQL)
            db.execute("INSERT INTO feeds(name, command, every_mins, added_at) VALUES (?, '[]', 5, 'x')",
                       [feeds])
            db.execute("INSERT INTO items(feed) VALUES (1)")
            db.execute("INSERT INTO item_keys(item) VALUES (1)")
            db.execute("INSERT INTO item_measures(item) VALUES (1)")
            db.execute("INSERT INTO item_purges VALUES ('item:mine:', 1)")
    with sqlite3.connect(data / "index-2.db") as db:
        db.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")
        db.execute("CREATE TABLE notes (path TEXT, note TEXT)")
        db.execute("INSERT INTO notes VALUES (?, ?)", [note_path, NOTE])
        if feeds and item_words:
            # The index's own table of item words, with its search table and the triggers between.
            db.executescript((SCRIPT.parent.parent /
                              "crates/brain-index/migrations/index2/0003_items.sql").read_text())
            db.execute("INSERT INTO item_words VALUES ('mine:1', 1, 'checkout fails', x'00', 0)")
    binary = tmp / "brain"
    binary.write_text(STUB)
    binary.chmod(0o755)
    pathlib.Path(f"{binary}.json").write_text(
        json.dumps({"version": "0.2.6", "answers": {}, "index": INDEXED, "due": {},
                    "sources": sources}))
    return vault, data, binary


def gate_home(feeds=None, sources=False, item_words=True):
    """What `gate.home` leaves for a stand-in binary: the calls its `index` saw, and the store."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp).resolve()
        vault, data, binary = vault_data(tmp, feeds, sources, item_words=item_words)
        cases = [case(1, ["new.md"])]
        gate.home(str(binary), tmp / "scratch", vault, data, "runtime", cases)
        calls = [json.loads(l) for l in (tmp / "scratch/home/data/../calls.log").read_text().splitlines()]
        with sqlite3.connect(tmp / "scratch/home/data/store.db") as db:
            fed = (db.execute("SELECT name FROM feeds ORDER BY name").fetchall()
                   if db.execute("SELECT 1 FROM sqlite_master WHERE name = 'feeds'").fetchone() else None)
            kept = [db.execute(f"SELECT count(*) FROM {t}").fetchone()[0]
                    for t in ("items", "item_keys", "item_measures", "item_purges")
                    ] if fed is not None else None
        with sqlite3.connect(tmp / "scratch/home/data/index-2.db") as db:
            words = [db.execute(f"SELECT count(*) FROM {t}").fetchone()[0]
                     for t in ("item_words", "item_words_fts_docsize")] if feeds and item_words else None
        return calls, fed, kept, words


def seeded(cases):
    """The feed row and the lines of the source `gate.seed_items` writes for `cases`."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp).resolve()
        _, data, _ = vault_data(tmp, "unused", False)
        with sqlite3.connect(data / "store.db") as db:
            db.execute("DELETE FROM feeds")
        gate.seed_items(data / "store.db", tmp, cases)
        with sqlite3.connect(data / "store.db") as db:
            feeds = db.execute("SELECT name, command, every_mins FROM feeds").fetchall()
        script = json.loads(feeds[0][1])[0]
        out = subprocess.run([script], capture_output=True, text=True, env={"PATH": "/usr/bin:/bin"})
        inside = pathlib.Path(script).resolve().is_relative_to(tmp)
        return feeds, out, inside


cases = [case(1, ["new.md"]), case(2, ["gone.md"]), case(3, [], must_not_be_gap=True),
         {**case(4, ["new.md"]), "question": LONG}]
feeds, out, inside = seeded([cases[0], cases[3]])
lines = [json.loads(l) for l in out.stdout.splitlines()]
check("seed_items writes one feed row for a source under the temporary folder",
      len(feeds) == 1 and feeds[0][0] == "search-gate" and feeds[0][2] == 5 and inside, str(feeds))
check("the source prints one record per case and then a cursor",
      out.returncode == 0 and [l.get("id") for l in lines[:-1]] == ["1", "4"] and
      lines[-1] == {"cursor": "seed"} and all(l["rev"] == 1 and "at" in l for l in lines[:-1]),
      out.stdout + out.stderr)
check("a case's record is about the note it expects", lines[0]["about"] == [{"note": NOTE}],
      out.stdout)


def about_nothing(case):
    """Whether the record of `case` alone is about nothing, or what stopped `seed_items`."""
    try:
        record = json.loads(seeded([case])[1].stdout.splitlines()[0])
    except Exception as stopped:
        return f"seed_items stopped: {stopped!r}"
    return "about" not in record or f"about: {record['about']}"


check("a case whose note has no row is about nothing", about_nothing(cases[1]) is True,
      str(about_nothing(cases[1])))
check("a case that expects no note is about nothing", about_nothing(cases[2]) is True,
      str(about_nothing(cases[2])))
wordy = seeded([{**case(5, ["new.md"]), "question": " ".join(["w"] * 90)}])[1]
check("a title is cut to 120 characters and a gist to 60 words",
      len(lines[1]["title"]) == 120 and
      len(json.loads(wordy.stdout.splitlines()[0])["gist"].split()) == 60, out.stdout)

binary = pathlib.Path(__file__).resolve().parent.parent / "target/debug/brain"
if binary.exists():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp).resolve()
        _, data, _ = vault_data(tmp, "unused", False)
        with sqlite3.connect(data / "store.db") as db:
            db.execute("DELETE FROM feeds")
        gate.seed_items(data / "store.db", tmp, [cases[0], cases[3]])
        script = json.loads(sqlite3.connect(data / "store.db")
                            .execute("SELECT command FROM feeds").fetchone()[0])[0]
        (tmp / "brain-home").mkdir()
        (tmp / "user").mkdir()
        checked = subprocess.run(
            [str(binary), "source", "check", script], capture_output=True, text=True, timeout=120,
            env={"HOME": str(tmp / "user"), "BRAIN_HOME": str(tmp / "brain-home"),
                 "PATH": "/usr/bin:/bin"})
    check("the seeded lines pass the record reader, a 200 character question too",
          checked.returncode == 0 and "line " not in checked.stdout and
          checked.stdout.count("record ") == 2 and "cursor seed" in checked.stdout,
          checked.stdout + checked.stderr)
else:
    print("skip the seeded lines pass the record reader: no target/debug/brain")

calls, fed, _, _ = gate_home()
check("a store with no feeds table seeds nothing and runs index once",
      calls == [None] and fed is None, str((calls, fed)))
calls, fed, _, _ = gate_home(sources=True)
check("one whose index makes the table is seeded and runs index twice",
      calls == [None, ["search-gate"]] and fed == [("search-gate",)], str((calls, fed)))
calls, fed, kept, words = gate_home("mine", sources=True)
check("the copied sources are dropped before the first index, with what they read",
      calls == [[], ["search-gate"]] and fed == [("search-gate",)] and kept[:3] == [0, 0, 0],
      str((calls, fed, kept)))
check("so are the purges they were owed", kept[3] == 0, str(kept))
check("and the words of their items, with the search rows of them", words == [0, 0], str(words))
try:
    calls, fed, kept, _ = gate_home("mine", sources=True, item_words=False)
    said = str((calls, kept))
except Exception as stopped:
    calls, kept, said = None, None, f"home stopped: {stopped!r}"
check("an index with no item words is no reason to keep the sources",
      calls == [[], ["search-gate"]] and kept == [0, 0, 0, 0], said)

item = {"item": "item:search-gate:1"}
for name, said_by, count in (
        ("none when search lists none", good, 0),
        ("each item key a search lists", {QUESTION: [hit("secret-note.md"), item, item]}, 2),
        ("a hit that is an item", {QUESTION: [hit("secret-note.md", text="<item id=\"x\">")]}, 1),
        ("no more than five a case", {QUESTION: [hit("secret-note.md")] + [item] * 7}, 5),
        ("not a sixth hit", {QUESTION: [hit(f"n{i}.md") for i in range(5)] +
                            [hit("secret-note.md", text="<item id=\"x\">")]}, 0)):
    code, said, _ = run(one, good, said_by)
    check(f"the report counts items in the top five: {name}",
          f"items in top five: {count}\n" in said, said)



def slow(command, **_):
    raise subprocess.TimeoutExpired(command, 1)


gate.subprocess.run = slow
try:
    gate.run("brain", {}, "search", QUESTION)
    said = "returned"
except SystemExit as stopped:
    said = str(stopped)
except subprocess.TimeoutExpired as error:
    said = str(error)
check("a search that never ends prints no question", "search did not finish" in said and
      QUESTION not in said, said)

rust = SCRIPT.parent.parent.joinpath("crates/brain/src/mcp.rs").read_text()
check("the gate reads as many due rows as the tool lists",
      f"const DUE_SHOWN: usize = {gate.DUE_SHOWN};" in rust)


sys.exit(1 if Check.failed else 0)
