"""Asks one brain the same questions with two ONNX Runtime libraries and compares what it says.

compare.py <brain> <old library> <new library> <folder of notes>...

Each library embeds the notes from nothing into a home of its own. The old one runs twice, so what
differs between two runs of one library is known.
"""

import hashlib
import importlib.util
import json
import os
import pathlib
import re
import shutil
import sqlite3
import struct
import sys
import tempfile
from contextlib import closing

ROOT = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("gate", ROOT / "scripts/eval-search.py")
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)

NOTES = {
    "spare-key": "The spare key is under the blue pot by the back door.",
    "boiler": "The boiler manual is in the hall drawer. Reset it by holding the red button for ten seconds.",
    "tomatoes": "Tomato seedlings go out after the last frost, about forty centimetres apart.",
    "sourdough": "Feed the starter the night before. Bake at 230 degrees with a tray of water below.",
    "bike": "The rear tyre of the bicycle loses air. Patch kit and pump are in the shed.",
    "library": "Books are due back on the first Monday of each month.",
    "passport": "The passport expires in March. The renewal form asks for two photographs.",
    "pelicans": "The pelicans at the lake are fed at three in the afternoon.",
}
ASKED = """how do I get into the house when I am locked out
the heating stopped working
when should I plant vegetables outside
making bread at home
flat wheel
returning borrowed novels
travel document renewal
feeding time for the birds
what does a release hold
how is a release signed
where is the signing key kept
roll back a bad version
what happens when the daemon updates itself
who can read a shared note
how are rooms stored
schedule a post for later
what leaves my computer
consent before recording a call
how does search rank results
which model makes the embeddings
reranker
write guards for notes
notes tagged no-ai
connect brain to codex
hours per client
restore an archived note
moved vault folder
lost notes
usage counts sent
what must a pull request say""".splitlines()


def ask(brain, library, notes, box):
    vault, home = box / "vault", box / "home"
    shutil.copytree(notes, vault)
    (home / "config").mkdir(parents=True)
    (home / "config/config.toml").write_text(f'vault = "{vault.as_posix()}"\nme = "ci"\n\n[usage]\nsend = false\n')
    env = gate.scratch_env(home) | {"ORT_DYLIB_PATH": str(library)}
    said = gate.run(brain, env, "index")
    counts = re.search(r"^(\d+) embedded, 0 failed, 0 pending$", said, re.MULTILINE)
    if not counts or counts[1] == "0":
        sys.exit(f"{library} did not embed every note: {said}")
    # What brain says it loaded, so two runs of one library cannot pass for a comparison.
    loaded = re.search(r"^ONNX Runtime: (.+)$", gate.run(brain, env, "status"), re.MULTILINE)
    if not loaded or not os.path.samefile(loaded[1].strip(), library):
        sys.exit(f"brain loaded {loaded and loaded[1]}, not {library}")
    print("loaded", loaded[1].strip(), hashlib.sha256(pathlib.Path(library).read_bytes()).hexdigest())
    titles = [re.search(r"^# (.+)$", p.read_text("utf-8"), re.MULTILINE) for p in sorted(notes.rglob("*.md"))]
    questions = ASKED + [t[1] for t in titles if t]
    questions = questions[: int(os.environ.get("QUESTIONS", len(questions)))]
    # One at a time: ONNX Runtime's threads take every core.
    out = [gate.run(brain, env, "search", "--json", "--limit", "10", "--", q) for q in questions]
    answers = {q: json.loads(o[o.index("{"):]) for q, o in zip(questions, out)}
    return int(counts[1]), answers, vectors(home / "data")


def vectors(data):
    with closing(sqlite3.connect(data / "index-2.db")) as c:
        return {key: struct.unpack(f"<{len(v) // 4}f", v) for key, v in c.execute("SELECT text_hash, data FROM vectors")}


def bare(answer):
    """An answer without the ids and scores: each home gives a note its own id."""
    return [answer["gap"]] + [h["path"] for h in answer["hits"]] + [h["path"] for h in answer.get("near", [])]


def numbers(value, at=()):
    if isinstance(value, dict):
        for k, v in value.items():
            yield from numbers(v, (*at, k))
    elif isinstance(value, list):
        for i, v in enumerate(value):
            yield from numbers(v, (*at, i))
    elif isinstance(value, float):
        yield at, value


def compare(name, one, two):
    differ = [q for q in one[1] if bare(one[1][q]) != bare(two[1][q])]
    apart = 0.0
    for q in one[1]:
        if q not in differ:
            a, b = dict(numbers(one[1][q])), dict(numbers(two[1][q]))
            apart = max([apart, *(abs(a[k] - b[k]) for k in a.keys() & b.keys())])
    found = sum(bool(a["hits"]) for a in one[1].values())
    print(f"{found} of {len(one[1])} questions found notes")
    print(f"{name}: {one[0]} and {two[0]} notes or parts embedded, {len(one[1])} questions, "
          f"{len(one[1]) - len(differ)} with the same notes in the same order, "
          f"largest difference of a score {apart:.3g}")
    if one[2].keys() != two[2].keys():
        print("  the two embedded different texts")
        return False
    far = max(abs(a - b) for k in one[2] for a, b in zip(one[2][k], two[2][k]))
    same = sum(one[2][k] == two[2][k] for k in one[2])
    print(f"  {same} of {len(one[2])} embeddings the same to the bit, largest difference of a number in one {far:.3g}")
    for q in differ:
        print(f"  differs: {q}\n    {bare(one[1][q])}\n    {bare(two[1][q])}")
    return not differ


brain, old, new = (str(pathlib.Path(a).resolve()) for a in sys.argv[1:4])
with tempfile.TemporaryDirectory() as tmp:
    box = pathlib.Path(tmp).resolve()
    notes = box / "notes"
    notes.mkdir()
    for folder in sys.argv[4:]:
        for path in pathlib.Path(folder).glob("*.md"):
            shutil.copy2(path, notes / path.name)
    for name, text in NOTES.items():
        (notes / f"{name}.md").write_text(f"---\ndate: 2026-01-01\n---\n# {name}\n\n{text}\n", "utf-8")
    runs = [ask(brain, library, notes, box / name) for name, library in (("a", old), ("b", old), ("c", new))]
    print("one question as asked:", json.dumps(runs[2][1][ASKED[0]])[:900])
    same = compare("old library against itself", runs[0], runs[1])
    same = compare("old library against new", runs[0], runs[2]) and same
sys.exit(0 if same else 1)
