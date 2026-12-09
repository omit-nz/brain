#!/usr/bin/env python3
"""The release gate over search: asks every case of the last release and of the candidate, each over
its own copy of one vault and its index, and exits 1 when the release is blocked.

    scripts/eval-search.py <cases.jsonl> --candidate target/release/brain --last 0.2.5

The cases are private, so this runs on the maintainer's machine before a tag, never in CI. It prints
case ids, versions and results only, never a question, a note or what brain said of either. It
refuses to judge when a case names a note that is not there, when no case can be measured, or when
either release could not search with embeddings.

A case is one JSON object a line: id, question, expect (paths, all of which must be in the top 5),
must_not_present_as_current (paths each absent, below every expected one, or marked overtaken; with
none expected, absent or marked overtaken), and optionally required_for (a version it must pass in),
status and must_not_be_gap (a search must not reply with a gap, whichever notes it picks).
The notes a gap names as close count as shown, below the hits: the reader of the reply sees them.
One counts as an expected note only on a case with "close": true, one a gap is an honest reply to,
so an answer that turns into a gap still fails.

A case `brain misses cases` folded from a session's report carries `report`, which no two cases
share. When its expected note has moved since, it is not measured and the gate goes on; a must-not
note that moved is dropped from it alone. A hand-written or required case naming a missing note
still stops the gate.

A case whose real_path.brain_calls holds a call of `due` is asked as that call, not as a search: the
expected notes must each be among the oldest 20 due or the notes listed as left open, and no
must_not_present_as_current note may be there.
"""

import argparse
import datetime
import json
import os
import pathlib
import platform
import re
import shutil
import sqlite3
import stat
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

TOP = 5
ASKED = 10
# What a record may hold: a title of at most 120 characters, a gist of at most 60 words.
TITLE_CHARS = 120
GIST_WORDS = 60
FIXTURE = "search-gate"
# As many review rows as the `due` tool's reply lists; `due --json` prints them all.
DUE_SHOWN = 20
HOME = pathlib.Path.home()
DATA = HOME / "Library/Application Support/nz.omit.brain"


def run(binary, env, *args):
    try:
        done = subprocess.run([binary, *args], env=env, capture_output=True, text=True, timeout=3600)
    except subprocess.TimeoutExpired:
        sys.exit(f"{args[0]} did not finish in an hour")
    if done.returncode:
        sys.exit(f"{args[0]} failed ({done.returncode})")
    return done.stdout


def scratch_env(home):
    """The environment with nothing of the installed brain in it, and `home` as its brain home."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("BRAIN", "ORT_"))}
    env["BRAIN_HOME"] = str(home)
    return env


def release(version, candidate, into):
    """The released binary of `version`, downloaded and checked against the release key."""
    target = {"Darwin": "aarch64-apple-darwin", "Linux": "x86_64-unknown-linux-gnu"}[platform.system()]
    name = f"brain-{version}-{target}.tar.gz"
    archive = into / name
    url = f"https://github.com/omit-nz/brain/releases/download/v{version}/{name}"
    urllib.request.urlretrieve(url, archive)
    run(candidate, scratch_env(into / "home"), "release-verify", str(archive))
    with tarfile.open(archive) as packed:
        packed.extractall(into, filter="data")
    return str(into / f"brain-{version}" / "brain")


def has_table(path, table):
    """Whether the database at `path` exists and holds `table`."""
    if not path.exists():
        return False
    with sqlite3.connect(path) as db:
        return db.execute("SELECT 1 FROM sqlite_master WHERE name = ?", [table]).fetchone() is not None


def has_feeds(store):
    """Whether `store` exists and is of a brain with sources."""
    return has_table(store, "feeds")


def drop_sources(store):
    """Deletes the person's own sources, what they read and the purges they were owed from the
    scratch store, and the words of their items from its index (the index's triggers take the words
    from the search table), so none runs or is searched in the gate."""
    if not has_feeds(store):
        return
    with sqlite3.connect(store) as db:
        for table in ("item_keys", "item_measures", "items", "item_purges", "feeds"):
            db.execute(f"DELETE FROM {table}")
    index = store.with_name("index-2.db")
    if has_table(index, "item_words"):
        with sqlite3.connect(index) as db:
            db.execute("DELETE FROM item_words")


def seed_items(store, root, cases):
    """A source of one record per case, written under `root`, and its feed row in the scratch
    `store`, so the next `brain index` takes a run of it. A case that names a note is about it."""
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    with sqlite3.connect(store.with_name("index-2.db")) as index:
        notes = {path: id for path, id in index.execute("SELECT path, note FROM notes")}
    lines = []
    for case in cases:
        record = {"id": str(case["id"]), "rev": 1, "at": now,
                  "title": case["question"][:TITLE_CHARS],
                  "gist": " ".join(case["question"].split()[:GIST_WORDS])}
        if case["expect"] and case["expect"][0] in notes:
            record["about"] = [{"note": notes[case["expect"][0]]}]
        lines.append(json.dumps(record))
    lines.append(json.dumps({"cursor": "seed"}))
    script = root / "source.sh"
    script.write_text("#!/bin/sh\ncat <<'EOF'\n" + "\n".join(lines) + "\nEOF\n")
    script.chmod(script.stat().st_mode | stat.S_IXUSR)
    with sqlite3.connect(store) as db:
        db.execute("INSERT INTO feeds(name, command, every_mins, added_at) VALUES (?, ?, 5, ?)",
                   [FIXTURE, json.dumps([str(script)]), now])


def home(binary, root, vault, data, runtime, cases):
    """A scratch brain home for `binary` over its own copy of the vault, seeded from the installed
    index so only what this binary reads differently is read again, and from the cases' subjects
    when the binary reads sources."""
    copy = root / "vault"
    shutil.copytree(vault, copy, symlinks=True, ignore=shutil.ignore_patterns(".git"))
    scratch = root / "home"
    (scratch / "config").mkdir(parents=True)
    (scratch / "data").mkdir()
    if (data / "models").is_dir():
        shutil.copytree(data / "models", scratch / "data/models")
    (scratch / "config/config.toml").write_text(
        f'vault = "{copy}"\nme = "{me(data)}"\n\n[usage]\nsend = false\n')
    # The store and its index, or a release before the store's index, each moved to the copy: the
    # store names a vault by its canonical path, the old index by the path it was given.
    for name in ("store.db", "index-2.db", "index.db"):
        seed = data / name
        if not seed.exists():
            continue
        with sqlite3.connect(f"file:{seed}?mode=ro", uri=True) as source, \
                sqlite3.connect(scratch / "data" / name) as copied:
            source.backup(copied)
            if name == "store.db":
                moved = [os.path.realpath(copy), os.path.realpath(vault)]
                copied.execute("UPDATE vaults SET path = ? WHERE path = ?", moved)
                copied.execute("UPDATE sources SET path = ? WHERE path = ?", moved)
            elif name == "index.db":
                copied.execute("UPDATE meta SET value = ? WHERE key = 'vault'", [str(copy)])
    store = scratch / "data/store.db"
    drop_sources(store)
    env = scratch_env(scratch)
    env["ORT_DYLIB_PATH"] = runtime
    said = run(binary, env, "index")
    # Without every embedding one release would search by words and the other by meaning.
    counts = re.search(r"^\d+ embedded, \d+ failed, (\d+) pending$", said, re.MULTILINE)
    if not counts or counts[1] != "0" or "embedding stopped" in said:
        sys.exit("index left notes without embeddings, so the releases would not search alike")
    if has_feeds(store):
        seed_items(store, root, cases)
        run(binary, env, "index")
    return env


def me(data):
    config = data / "config.toml"
    lines = config.read_text().splitlines() if config.exists() else []
    return next((l.split('"')[1] for l in lines if l.startswith("me ")), "me")


def due_call(case):
    """The recorded `due` call a case is asked as, if it has one."""
    calls = case.get("real_path", {}).get("brain_calls", [])
    return next((c for c in calls if c.get("tool") == "due"), None)


def measured(case):
    if due_call(case):
        return bool(case["expect"] or case["must_not_present_as_current"])
    return bool(case["expect"] or case.get("must_not_be_gap"))


def check(cases, vault):
    """Exits on cases that would let the gate pass having measured nothing or the wrong thing."""
    ids = [case["id"] for case in cases]
    reports = [case["report"] for case in cases if "report" in case]
    for case in cases:
        n, named = case["id"], case["expect"] + case["must_not_present_as_current"]
        if ids.count(n) > 1:
            sys.exit(f"case {n}: id used twice")
        if reports.count(case.get("report")) > 1:
            sys.exit(f"case {n}: report used twice")
        if case.get("required_for") and not measured(case):
            sys.exit(f"case {n}: required, and expects no note")
        if not all((vault / path).is_file() for path in named):
            # A reported case names the note as it was then; a hand-written or required one is
            # kept current.
            if "report" not in case or case.get("required_for"):
                sys.exit(f"case {n}: names a note that is not in the vault")
            gone = [p for p in case["must_not_present_as_current"] if not (vault / p).is_file()]
            case["must_not_present_as_current"] = [
                p for p in case["must_not_present_as_current"] if p not in gone]
            if not all((vault / path).is_file() for path in case["expect"]):
                case.update(expect=[], must_not_present_as_current=[], status="its note has moved")
    if not any(measured(case) for case in cases):
        sys.exit("no case can be measured")


def passes(case, found):
    hits = found["hits"] + found.get("near", [])
    paths = [h["path"] for h in hits]
    answered = [] if found["gap"] else [h["path"] for h in found["hits"]]
    if any(p not in (paths if case.get("close") else answered)[:TOP] for p in case["expect"]):
        return False
    if case.get("must_not_be_gap") and found["gap"]:
        return False
    # With no note expected there is nothing for a must-not note to be below.
    lowest = max((paths.index(p) for p in case["expect"]), default=len(paths))
    return all(
        path not in paths or paths.index(path) > lowest or hits[paths.index(path)].get("overtaken_by")
        for path in case["must_not_present_as_current"])


def due_passes(case, said):
    # A release before the open list printed the review rows alone.
    rows = {"due": said, "open": []} if isinstance(said, list) else said
    paths = {row["path"] for row in rows["due"][:DUE_SHOWN] + rows["open"]}
    return paths.issuperset(case["expect"]) and paths.isdisjoint(case["must_not_present_as_current"])


def items_in_top_five(found):
    """How many of the first TOP things a search shows are items: item keys it lists, or hits that
    are an `<item`."""
    shown = found.get("items", []) + [h for h in found["hits"][:TOP] if "<item" in json.dumps(h)]
    return min(len(shown), TOP)


def answers(binary, env, cases):
    """Whether each measured case passes, and how many items its searches put in their top five."""
    out, items = {}, 0
    for case in filter(measured, cases):
        if call := due_call(case):
            within = str(call.get("within_days", 14))
            said = run(binary, env, "due", "--within", within, "--json")
            out[case["id"]] = due_passes(case, json.loads(said))
        else:
            said = run(binary, env, "search", "--json", "--limit", str(ASKED), case["question"])
            found = json.loads(said[said.index("{"):])
            out[case["id"]] = passes(case, found)
            items += items_in_top_five(found)
    return out, items


def runtime(data):
    """The ONNX Runtime embeddings need: the one named, else the installed brain's."""
    found = os.environ.get("ORT_DYLIB_PATH") or next(
        (str(p) for p in data.glob("bin/brain-current/lib/*onnxruntime*")), None)
    if not found:
        sys.exit("no ONNX Runtime: install brain or set ORT_DYLIB_PATH")
    return found


def main():
    data = DATA
    args = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    args.add_argument("cases", type=pathlib.Path)
    args.add_argument("--candidate", required=True, help="the binary to be released")
    args.add_argument("--last", required=True, help="the last release's version, or its binary")
    args.add_argument("--vault", type=pathlib.Path, default=HOME / "omit-brain")
    args.add_argument("--data", type=pathlib.Path, default=data)
    args = args.parse_args()
    cases = [json.loads(line) for line in args.cases.read_text().splitlines() if line.strip()]
    check(cases, args.vault)
    candidate = str(pathlib.Path(args.candidate).resolve())
    found = runtime(args.data)
    with tempfile.TemporaryDirectory(prefix="brain-eval-") as tmp:
        root = pathlib.Path(tmp).resolve()
        last = args.last
        if not pathlib.Path(last).exists():
            (root / "release").mkdir()
            last = release(last, candidate, root / "release")
        last = str(pathlib.Path(last).resolve())
        versions, results, items = {}, {}, {}
        for name, binary in (("last", last), ("candidate", candidate)):
            versions[name] = run(binary, scratch_env(root / "tool"), "--version").split()[1]
            env = home(binary, root / name, args.vault, args.data, found, cases)
            results[name], items[name] = answers(binary, env, cases)
    version = versions["candidate"]
    blocked = 0
    for case in cases:
        n = case["id"]
        if n not in results["candidate"]:
            status = f" ({case['status']})" if "status" in case else ""
            print(f"case {n}: not measured{status}")
            continue
        passed = results["candidate"][n]
        required = case.get("required_for") == version
        blocks = not passed and (required or results["last"][n])
        blocked += blocks
        word = "pass" if passed else "FAIL, blocks" if blocks else "fail"
        print(f"case {n}: {word} (last release: {'pass' if results['last'][n] else 'fail'}"
              f"{', required' if required else ''})")
    tried = results["candidate"]
    print(f"items in top five: {items['candidate']}")
    print(f"{version} against {versions['last']}: "
          f"{sum(tried.values())} of {len(tried)} measured cases pass; "
          f"{'BLOCKED by ' + str(blocked) if blocked else 'not blocked'}")
    sys.exit(1 if blocked else 0)


if __name__ == "__main__":
    main()
