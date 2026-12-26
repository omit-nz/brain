#!/usr/bin/env python3
"""eval-search.py against stand-in brains: what blocks a release, what it refuses to judge, what it
writes and what it prints."""

import importlib.util
import json
import os
import pathlib
import re
import sqlite3
import subprocess
import sys
import tempfile

SCRIPT = pathlib.Path(__file__).with_name("eval-search.py")

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("eval_search", SCRIPT)
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)

# A stand-in brain: `search` and `due` answer from the table written beside it, and `index` writes
# to its vault and index as a real one would.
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
    if (home / "data/brain.db").exists():
        if (home / "data/store.db").exists() or (home / "data/index-2.db").exists():
            sys.exit("a 999 stub was copied")
        if not (home / "data/cache.db").exists():
            sys.exit("cache.db was not copied")
        with sqlite3.connect(home / "data/brain.db") as db:
            held = db.execute("SELECT path FROM vaults UNION ALL SELECT path FROM sources")
            if held.fetchall() != [(os.path.realpath(vault),)] * 2:
                sys.exit("the store is of another vault")
            db.execute("INSERT INTO meta VALUES ('indexed', 'yes')")
    elif (home / "data/store.db").exists():
        with sqlite3.connect(home / "data/store.db") as db:
            held = db.execute("SELECT path FROM vaults UNION ALL SELECT path FROM sources")
            if held.fetchall() != [(os.path.realpath(vault),)] * 2:
                sys.exit("the store is of another vault")
            db.execute("INSERT INTO meta VALUES ('indexed', 'yes')")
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
    if isinstance(found, (str, dict)):
        print(found if isinstance(found, str) else json.dumps(found))
        sys.exit(0)
    near = [h for h in found if h.get("near")]
    hits = [h for h in found if not h.get("near")]
    gap = not hits or any(h.get("gap") for h in hits)
    print(json.dumps({"gap": gap, "hits": hits, **({"near": near} if near else {})}))
elif sys.argv[1] == "due" and sys.argv[2::2] == ["--within", "--json"]:
    if table["due"] is None:
        sys.exit("secret-note.md is due and could not be read")
    print(json.dumps(table["due"][sys.argv[3]]))
else:
    sys.exit("the stand-in was asked something else")
"""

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


def table(db, *statements):
    with sqlite3.connect(db) as conn:
        for statement in statements:
            conn.execute(statement)


def stub(db):
    table(db, "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)",
          "INSERT INTO meta VALUES ('schema_version', '999')")


def run(cases, last, candidate, index=INDEXED, runtime=True, args=None, due=({}, {}),
        store=False, layout=None, extra_args=()):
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
        if layout == "corrupt":
            (data / "store.db").write_bytes(b"not a sqlite file\n")
            names = ("store.db",)
        elif layout in ("brain", "brain_with_stubs"):
            vault = os.path.realpath(root / "vault")
            with sqlite3.connect(data / "brain.db") as db:
                db.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")
                db.execute("INSERT INTO meta VALUES ('schema_version', '1')")
                db.execute("CREATE TABLE vaults (id TEXT PRIMARY KEY, path TEXT)")
                db.execute("CREATE TABLE sources (vault TEXT, path TEXT)")
                db.execute("INSERT INTO vaults VALUES ('v', ?)", [vault])
                db.execute("INSERT INTO sources VALUES ('v', ?)", [vault])
            table(data / "cache.db", "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)",
                  "INSERT INTO meta VALUES ('vault', 'v')")
            names = ("brain.db", "cache.db")
            if layout == "brain_with_stubs":
                stub(data / "store.db")
                stub(data / "index-2.db")
                names += ("store.db", "index-2.db")
        elif store:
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
             "--candidate", bins[1], "--vault", str(root / "vault"), "--data", str(data),
             *extra_args],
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

def test_seeds_brain_and_cache_rebinds_paths():
    code, said, kept = run(one, good, good, layout="brain")
    check("brain.db and cache.db seed each release, moved to the copied vault",
          code == 0 and kept and "case 1: pass" in said, said)


def test_skips_999_sentinel_stubs_without_empty_files():
    code, said, kept = run(one, good, good, layout="brain_with_stubs")
    check("999 sentinel stubs are skipped without leaving destination files",
          code == 0 and kept and "case 1: pass" in said, said)
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        stub(root / "stub.db")
        table(root / "real.db", "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)",
              "INSERT INTO meta VALUES ('schema_version', '4')")
        sqlite3.connect(root / "empty.db").close()
        table(root / "int.db", "CREATE TABLE meta (key TEXT PRIMARY KEY, value)",
              "INSERT INTO meta VALUES ('schema_version', 999)")
        for name, expected, label in (
                ("stub.db", True, "999 stub"),
                ("int.db", True, "999 stored as an integer"),
                ("real.db", False, "normal schema_version"),
                ("empty.db", False, "empty sqlite without meta")):
            conn = sqlite3.connect(f"file:{root / name}?mode=ro", uri=True)
            try:
                check(f"is_sentinel_stub detects {label}", gate.is_sentinel_stub(conn) is expected)
            finally:
                conn.close()


def test_corrupt_seed_db_fails_loudly():
    code, said, kept = run(one, good, good, layout="corrupt")
    check("corrupt seed db fails loudly without traceback or private data",
          code != 0 and kept and "store.db could not be read" in said and
          "Traceback" not in said and "secret-note" not in said and QUESTION not in said, said)


PARITY = ["--check-ranking-parity"]
MARKED = dict(overtaken_by="new.md", older_than="old.md")


def test_parity_passes_identical_and_ignores_timing_fields():
    base = {QUESTION: [hit("secret-note.md", id="uuid-1", score=0.9),
                       hit("new.md", id="uuid-2", score=0.45)]}
    timed = {QUESTION: [hit("secret-note.md", id="uuid-1", score=0.9, elapsed_ms=99),
                        hit("new.md", id="uuid-2", score=0.45, elapsed_ms=12)]}
    code, said, kept = run(one, base, base, extra_args=PARITY)
    check("identical rankings pass parity with parity: 1/1",
          code == 0 and kept and "parity: pass" in said and "parity: 1/1" in said and
          "not blocked" in said, said)
    code, said, _ = run(one, base, timed, extra_args=PARITY)
    check("extra non-ranking timing fields still pass parity",
          code == 0 and "parity: 1/1" in said and "not blocked" in said, said)


def test_parity_keys_by_path_not_uuid():
    last = {QUESTION: [hit("secret-note.md", id="01930000-0000-7000-8000-000000000001", score=0.9)]}
    cand = {QUESTION: [hit("secret-note.md", id="01930000-0000-7000-8000-000000000002", score=0.9)]}
    code, said, _ = run(one, last, cand, extra_args=PARITY)
    check("fresh store-minted UUIDs on identical paths and scores pass parity",
          code == 0 and "parity: 1/1" in said and "not blocked" in said, said)


def test_parity_fails_on_order_count_score_gap_and_marks():
    first = hit("secret-note.md", id="uuid-1", score=0.90, **MARKED)
    second = hit("new.md", id="uuid-2", score=0.50)
    base = {QUESTION: [first, second]}
    divergences = (
        ("swapped rank order", [second, first]),
        ("dropped hit", [first]),
        ("exact f64 score drift (1e-9)",
         [hit("secret-note.md", id="uuid-1", score=0.900000001, **MARKED), second]),
        ("overtaken_by changed", [hit("secret-note.md", id="uuid-1", score=0.90,
                                      older_than="old.md"), second]),
        ("older_than changed", [hit("secret-note.md", id="uuid-1", score=0.90,
                                    overtaken_by="new.md"), second]),
        ("gap flip", [hit("secret-note.md", id="uuid-1", score=0.90, gap=True, **MARKED), second]),
        ("near hit divergence", [first, second, hit("old.md", id="uuid-3", score=0.10, near=True)]))
    for label, hits in divergences:
        code, said, _ = run(one, base, {QUESTION: hits}, extra_args=PARITY)
        check(f"parity fails on {label}",
              code == 1 and "parity: fail" in said and "parity: 0/1" in said and
              "BLOCKED by 1" in said, said)


def test_parity_blocks_even_when_both_pass_or_both_fail():
    a = {QUESTION: [hit("secret-note.md", id="u1", score=0.9), hit("new.md", id="u2", score=0.8)]}
    b = {QUESTION: [hit("new.md", id="u2", score=0.9), hit("secret-note.md", id="u1", score=0.8)]}
    code, said, _ = run(one, a, b)
    check("without the flag, swapped top-5 hits pass and no parity is printed",
          code == 0 and "parity:" not in said, said)
    code, said, _ = run(one, a, b, extra_args=PARITY)
    check("with the flag, swapped top-5 hits block even when both pass",
          code == 1 and "case 1: FAIL, blocks" in said and "0 of 1 measured cases pass" in said and
          "parity: fail" in said and "parity: 0/1" in said and "BLOCKED by 1" in said, said)
    old = {QUESTION: [hit("old.md", id="u3", score=0.4)]}
    new = {QUESTION: [hit("new.md", id="u2", score=0.4)]}
    code, said, _ = run(one, old, old, extra_args=PARITY)
    check("both failing identically passes parity",
          code == 0 and "parity: pass" in said and "parity: 1/1" in said, said)
    code, said, _ = run(one, old, new, extra_args=PARITY)
    check("both failing differently blocks under parity",
          code == 1 and "parity: fail" in said and "parity: 0/1" in said and
          "BLOCKED by 1" in said, said)


def test_parity_covers_due_cases():
    due_cases = [due_case(1, ["new.md"])]
    same = {"7": listed(["new.md", "old.md"], ["secret-note.md"])}
    reordered = {"7": listed(["old.md", "new.md"], ["secret-note.md"])}
    code, said, _ = run(due_cases, good, good, due=(same, same), extra_args=PARITY)
    check("identical due rankings pass parity",
          code == 0 and "parity: pass" in said and "parity: 1/1" in said and
          "not blocked" in said, said)
    code, said, _ = run(due_cases, good, good, due=(same, reordered), extra_args=PARITY)
    check("reordered due rankings fail parity without printing paths",
          code == 1 and "parity: fail" in said and "parity: 0/1" in said and
          "new.md" not in said and "old.md" not in said and "secret-note" not in said, said)


def test_parity_output_matches_strict_privacy_allowlist():
    a = {QUESTION: [hit("secret-note.md", id="secret-uuid-1", score=0.912345, **MARKED)]}
    b = {QUESTION: [hit("new.md", id="secret-uuid-2", score=0.234567)]}
    allowed = (
        re.compile(r"^case \d+: (pass|fail|FAIL, blocks) \(last release: (pass|fail)(, required)?, "
                   r"parity: (pass|fail)\)$"),
        re.compile(r"^case \d+: not measured( \([^)]+\))?$"),
        re.compile(r"^[0-9.]+ against [0-9.]+: \d+ of \d+ measured cases pass; parity: \d+/\d+; "
                   r"(not blocked|BLOCKED by \d+)$"))
    unmeasured = one + [case(2, [], ["old.md"], status="open_in_0.2.6")]
    for label, candidate in (("pass", a), ("fail", b)):
        code, said, _ = run(unmeasured, a, candidate, extra_args=PARITY)
        check(f"a case not measured is named beside parity: {label}",
              "case 2: not measured (open_in_0.2.6)" in said and "parity: " in said, said)
        lines = [line for line in said.splitlines() if line.strip()]
        check(f"parity {label} output matches strict privacy allowlist",
              bool(lines) and all(any(p.match(line) for p in allowed) for line in lines), said)


def test_parity_refuses_malformed_output_and_missing_scores():
    scored = {QUESTION: [hit("secret-note.md", id="u1", score=0.9)]}
    unscored = {QUESTION: [hit("secret-note.md", id="u1")]}
    code, said, _ = run(one, scored, unscored, extra_args=PARITY)
    check("missing score on candidate fails parity",
          code == 1 and "parity: fail" in said and "parity: 0/1" in said, said)
    for label, bad in (
            ("non-json stdout", "not json secret-note.md"),
            ("string hit element", {"gap": False, "hits": ["secret-note.md"]}),
            ("bad overtaken_by type",
             {"gap": False, "hits": [{"path": "secret-note.md", "overtaken_by": 123}]})):
        code, said, _ = run(one, scored, {QUESTION: bad}, extra_args=PARITY)
        check(f"malformed search output ({label}) exits cleanly without traceback or private data",
              code != 0 and "case 1: malformed search output" in said and
              "Traceback" not in said and "secret-note" not in said and QUESTION not in said, said)
    loose = {QUESTION: {"gap": False, "hits": [{"path": "secret-note.md", "overtaken_by": 123}]}}
    code, said, _ = run(one, scored, loose)
    check("without the flag, a non-string overtaken_by reads as before",
          code == 0 and "case 1: pass" in said and "parity:" not in said, said)
    for bad in (float("nan"), float("inf"), True, "0.9"):
        try:
            gate.score_of({"path": "secret-note.md", "score": bad})
            rejected = False
        except ValueError:
            rejected = True
        check(f"score_of rejects {bad!r}", rejected)


test_seeds_brain_and_cache_rebinds_paths()
test_skips_999_sentinel_stubs_without_empty_files()
test_corrupt_seed_db_fails_loudly()
test_parity_passes_identical_and_ignores_timing_fields()
test_parity_keys_by_path_not_uuid()
test_parity_fails_on_order_count_score_gap_and_marks()
test_parity_blocks_even_when_both_pass_or_both_fail()
test_parity_covers_due_cases()
test_parity_output_matches_strict_privacy_allowlist()
test_parity_refuses_malformed_output_and_missing_scores()


def slow(command, **_):
    raise subprocess.TimeoutExpired(command, 1)


real_run = gate.subprocess.run
gate.subprocess.run = slow
try:
    gate.run("brain", {}, "search", QUESTION)
    said = "returned"
except SystemExit as stopped:
    said = str(stopped)
except subprocess.TimeoutExpired as error:
    said = str(error)
finally:
    gate.subprocess.run = real_run
check("a search that never ends prints no question", "search did not finish" in said and
      QUESTION not in said, said)

rust = SCRIPT.parent.parent.joinpath("crates/brain/src/mcp.rs").read_text()
check("the gate reads as many due rows as the tool lists",
      f"const DUE_SHOWN: usize = {gate.DUE_SHOWN};" in rust)

done = subprocess.run([sys.executable, str(SCRIPT), "cases", "--candidate", "c", "--last", "l"],
                      capture_output=True, text=True, timeout=120)
check("no vault is assumed", done.returncode == 2 and "--vault" in done.stderr, done.stderr)

sys.exit(1 if Check.failed else 0)
