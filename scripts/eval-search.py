#!/usr/bin/env python3
"""The release gate over search: asks every case of the last release and of the candidate, each over
its own copy of one vault and its index, and exits 1 when the release is blocked.

    scripts/eval-search.py <cases.jsonl> --vault <vault> --candidate target/release/brain --last 0.2.5

With --check-ranking-parity it also compares, in memory, what each release ranked for every measured
case: the path, score, overtaken_by and older_than of each hit and close note, whether the reply was
a gap, and the paths a `due` case lists. A score must be exactly equal, and a note is known by
its path, since each scratch store mints its own ids. Any difference blocks the release, whether or
not the case passes. It prints a line of parity: pass or fail per case and parity: M/N, never a rank,
a score or a count.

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
import contextlib
import json
import math
import os
import pathlib
import platform
import re
import shutil
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import throwaway  # noqa: E402

TOP = 5
ASKED = 10
# As many review rows as the `due` tool's reply lists; `due --json` prints them all.
DUE_SHOWN = 20
HOME = pathlib.Path.home()
DATA = HOME / "Library/Application Support/nz.omit.brain"
# brain.db and cache.db, or a release before them: the store and its index, or the index alone.
SEED_DBS = ("brain.db", "cache.db", "store.db", "index-2.db", "index.db")


def run(binary, env, *args):
    try:
        done = subprocess.run([binary, *args], env=env, capture_output=True, text=True, timeout=3600)
    except subprocess.TimeoutExpired:
        sys.exit(f"{args[0]} did not finish in an hour")
    if done.returncode:
        sys.exit(f"{args[0]} failed ({done.returncode})")
    return done.stdout


def scratch_env(home):
    """The environment with nothing of the installed brain in it, `home` as its brain home and an
    empty home folder beside it."""
    return throwaway.env(home, home.parent / "user")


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


def is_sentinel_stub(conn):
    """Whether the database holds only the schema_version 999 an upgrade leaves in its old place."""
    if not conn.execute("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta'").fetchone():
        return False
    row = conn.execute("SELECT value FROM meta WHERE key = 'schema_version'").fetchone()
    return row is not None and str(row[0]) == "999"


def home(binary, root, vault, data, runtime):
    """A scratch brain home for `binary` over its own copy of the vault, seeded from the installed
    index so only what this binary reads differently is read again."""
    copy = root / "vault"
    shutil.copytree(vault, copy, symlinks=True, ignore=shutil.ignore_patterns(".git"))
    scratch = root / "home"
    (scratch / "config").mkdir(parents=True)
    (scratch / "data").mkdir()
    if (data / "models").is_dir():
        shutil.copytree(data / "models", scratch / "data/models")
    (scratch / "config/config.toml").write_text(
        f'vault = "{copy}"\nme = "{me(data)}"\n\n[usage]\nsend = false\n')
    # Each database moved to the copy: brain.db and the store name a vault by its canonical path,
    # the old index by the path it was given. A 999 stub, which an upgrade leaves where a database
    # was, is no seed and leaves no file.
    for name in SEED_DBS:
        seed = data / name
        if not seed.exists():
            continue
        try:
            with contextlib.closing(sqlite3.connect(f"file:{seed}?mode=ro", uri=True)) as source:
                if is_sentinel_stub(source):
                    continue
                with contextlib.closing(sqlite3.connect(scratch / "data" / name)) as copied:
                    source.backup(copied)
                    with copied:
                        if name in ("brain.db", "store.db"):
                            moved = [os.path.realpath(copy), os.path.realpath(vault)]
                            copied.execute("UPDATE vaults SET path = ? WHERE path = ?", moved)
                            copied.execute("UPDATE sources SET path = ? WHERE path = ?", moved)
                        elif name == "index.db":
                            copied.execute("UPDATE meta SET value = ? WHERE key = 'vault'", [str(copy)])
        except sqlite3.DatabaseError:
            sys.exit(f"{name} could not be read")
    env = scratch_env(scratch)
    env["ORT_DYLIB_PATH"] = runtime
    said = run(binary, env, "index")
    # Without every embedding one release would search by words and the other by meaning.
    counts = re.search(r"^\d+ embedded, \d+ failed, (\d+) pending$", said, re.MULTILINE)
    if not counts or counts[1] != "0" or "embedding stopped" in said:
        sys.exit("index left notes without embeddings, so the releases would not search alike")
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


def note_path(row):
    """A note is known by its path: each scratch store mints its own ids."""
    if not isinstance(row, dict) or not isinstance(row["path"], str) or not row["path"]:
        raise ValueError("a row without a path")
    return row["path"]


def score_of(row):
    score = row.get("score")
    if score is None:
        return None
    if isinstance(score, bool) or not isinstance(score, (int, float)) or not math.isfinite(score):
        raise ValueError("a score that is no number")
    return float(score)


def optional_str(row, key):
    value = row.get(key)
    if value is not None and not isinstance(value, str):
        raise ValueError(f"{key} is no string")
    return value


def ranked(rows):
    return [(note_path(r), score_of(r), optional_str(r, "overtaken_by"), optional_str(r, "older_than"))
            for r in rows]


def search_ranking(found):
    if not isinstance(found["gap"], bool) or not isinstance(found["hits"], list):
        raise ValueError("a search reply of the wrong shape")
    near = found.get("near", [])
    if not isinstance(near, list):
        raise ValueError("a search reply of the wrong shape")
    return {"kind": "search", "gap": found["gap"], "hits": ranked(found["hits"]), "near": ranked(near)}


def due_ranking(said):
    rows = {"due": said, "open": []} if isinstance(said, list) else said
    if not isinstance(rows["due"], list) or not isinstance(rows["open"], list):
        raise ValueError("a due reply of the wrong shape")
    return {"kind": "due", "due": [note_path(r) for r in rows["due"][:DUE_SHOWN]],
            "open": [note_path(r) for r in rows["open"]]}


def rankings_match(expected, actual):
    """Exact: the same notes in the same order, every score exactly equal."""
    return expected == actual


def answers(binary, env, cases, collect_ranking=False):
    """Whether each measured case passes, and with `collect_ranking` what was ranked for it."""
    out, rankings = {}, {}
    for case in filter(measured, cases):
        due = due_call(case)
        if due:
            within = str(due.get("within_days", 14))
            said = run(binary, env, "due", "--within", within, "--json")
        else:
            said = run(binary, env, "search", "--json", "--limit", str(ASKED), case["question"])
        try:
            if due:
                reply = json.loads(said)
                out[case["id"]] = due_passes(case, reply)
                if collect_ranking:
                    rankings[case["id"]] = due_ranking(reply)
            else:
                reply = json.loads(said[said.index("{"):])
                out[case["id"]] = passes(case, reply)
                if collect_ranking:
                    rankings[case["id"]] = search_ranking(reply)
        except (ValueError, KeyError, TypeError, AttributeError, IndexError):
            if not collect_ranking:
                raise
            sys.exit(f"case {case['id']}: malformed {'due' if due else 'search'} output")
    return out, rankings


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
    args.add_argument("--vault", type=pathlib.Path, required=True)
    args.add_argument("--data", type=pathlib.Path, default=data)
    args.add_argument("--check-ranking-parity", action="store_true",
                      help="also block on any difference in what the two releases ranked")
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
        versions, results, rankings = {}, {}, {}
        for name, binary in (("last", last), ("candidate", candidate)):
            versions[name] = run(binary, scratch_env(root / "tool"), "--version").split()[1]
            env = home(binary, root / name, args.vault, args.data, found)
            results[name], rankings[name] = answers(binary, env, cases, args.check_ranking_parity)
    version = versions["candidate"]
    blocked = matched = passed_all = 0
    for case in cases:
        n = case["id"]
        if n not in results["candidate"]:
            status = f" ({case['status']})" if "status" in case else ""
            print(f"case {n}: not measured{status}")
            continue
        passed = results["candidate"][n]
        required = case.get("required_for") == version
        same = not args.check_ranking_parity or rankings_match(rankings["last"][n], rankings["candidate"][n])
        blocks = (not passed and (required or results["last"][n])) or not same
        blocked += blocks
        matched += same
        passed_all += passed and same
        word = "pass" if passed and same else "FAIL, blocks" if blocks else "fail"
        parity = f", parity: {'pass' if same else 'fail'}" if args.check_ranking_parity else ""
        print(f"case {n}: {word} (last release: {'pass' if results['last'][n] else 'fail'}"
              f"{', required' if required else ''}{parity})")
    tried = results["candidate"]
    parity = f"parity: {matched}/{len(tried)}; " if args.check_ranking_parity else ""
    print(f"{version} against {versions['last']}: "
          f"{passed_all} of {len(tried)} measured cases pass; {parity}"
          f"{'BLOCKED by ' + str(blocked) if blocked else 'not blocked'}")
    sys.exit(1 if blocked else 0)


if __name__ == "__main__":
    main()
