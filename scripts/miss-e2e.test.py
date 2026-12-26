#!/usr/bin/env python3
"""miss-e2e.py against a stand-in brain: the report lands as a case in a copy of the cases file, the
gate asks it, and the vault, the installed index and the cases file are left as they were."""

import json
import os
import pathlib
import sqlite3
import subprocess
import sys
import tempfile

SCRIPT = pathlib.Path(__file__).with_name("miss-e2e.py")

# A stand-in brain: `misses report` keeps the source in its home, `misses cases` folds it as a case
# expecting that note, and `search` finds nothing, so the case fails.
STUB = """#!/usr/bin/env python3
import json, os, pathlib, sys
home = pathlib.Path(os.environ["BRAIN_HOME"])
if sys.argv[1] == "--version":
    print("brain 0.2.6 (protocol 1)")
elif sys.argv[1] == "index":
    print("1 embedded, 0 failed, 0 pending")
elif sys.argv[1:3] == ["misses", "report"]:
    (home / "reported").write_text(sys.argv[sys.argv.index("--source") + 1])
elif sys.argv[1:3] == ["misses", "cases"]:
    into = pathlib.Path(sys.argv[-1])
    ids = [json.loads(l)["id"] for l in into.read_text().splitlines() if l.strip()]
    case = {"id": max(ids, default=0) + 1, "question": "q", "report": "s/1",
            "expect": [], "must_not_present_as_current": []}
    # As brain does, a path outside its own vault, the copy, names no note.
    source = (home / "reported").read_text()
    if not source.startswith("/"):
        case["expect"] = [source]
    with into.open("a") as f:
        f.write(json.dumps(case) + "\\n")
elif sys.argv[1] == "search":
    print(json.dumps({"gap": True, "hits": []}))
"""


def run(source, cases):
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp).resolve()
        vault = root / "vault"
        (vault / "notes").mkdir(parents=True)
        (vault / "notes/a.md").write_text("words\n")
        data = root / "data"
        (data / "models").mkdir(parents=True)
        with sqlite3.connect(data / "index.db") as db:
            db.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")
            db.execute("INSERT INTO meta VALUES ('vault', 'elsewhere')")
        installed = (data / "index.db").read_bytes()
        held = root / "cases.jsonl"
        held.write_text("".join(json.dumps(c) + "\n" for c in cases))
        brain = root / "brain"
        brain.write_text(STUB)
        brain.chmod(0o755)
        given = str(vault) + source if source.startswith("/") else source
        done = subprocess.run(
            [sys.executable, str(SCRIPT), "--cases", str(held), "--query", "q", "--source",
             given, "--vault", str(vault), "--data", str(data),
             "--binary", str(brain)],
            capture_output=True, text=True, timeout=120,
            env={**{k: v for k, v in os.environ.items() if not k.startswith(("BRAIN", "ORT_"))},
                 "ORT_DYLIB_PATH": "runtime"})
        kept = (vault / "notes/a.md").read_text() == "words\n" and \
            sorted(p.name for p in vault.iterdir()) == ["notes"] and \
            (data / "index.db").read_bytes() == installed and \
            held.read_text() == "".join(json.dumps(c) + "\n" for c in cases)
        return done.returncode, done.stdout + done.stderr, kept


failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name)
    if not ok:
        print(said)
        failed += 1


old = [{"id": 1, "question": "q", "expect": ["notes/a.md"], "must_not_present_as_current": []}]
code, said, kept = run("notes/a.md", old)
check("the report is added, measured and asked", code == 0 and "added case 2 measured" in said and
      "case 2: fail" in said, said)
check("nothing outside its folder is written", kept, said)
code, said, _ = run("/notes/a.md", old)
check("a path into the vault names the note in the copy", "added case 2 measured" in said and
      "case 2: fail" in said, said)
code, said, _ = run("notes/a.md", old + old)
check("a refused cases file fails the script", code != 0 and "id used twice" in said, said)
done = subprocess.run([sys.executable, str(SCRIPT), "--cases", "c", "--query", "q", "--source", "s",
                       "--binary", "none", "--data", "none"],  # a default vault must not reach a build
                      capture_output=True, text=True, timeout=120)
check("no vault is assumed", done.returncode == 2 and "--vault" in done.stderr, done.stderr)

sys.exit(1 if failed else 0)
