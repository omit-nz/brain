#!/usr/bin/env python3
"""Replays stuck work's fixtures and cases through a built brain in a throwaway home.

    scripts/stuck-replay.py [--binary <path>]
    scripts/stuck-replay.py --cases <cases file> [--binary <path>]

With no other argument it runs variants 1 and 8 of the stuck work spec for every case in every
domain's fixture file (crates/brain/tests/fixtures/stuck): 1, the case's events through the
binary raise exactly one stall under the row's reason, to the row's party, with the row's action,
at its due time and not a second before; 8, for a row raised to a session, a stall whose posting
mark was lost after the post is not posted again. What a row's limit, party and action are comes
from `brain stuck rules`, never from the fixture.

With --cases it replays a JSON-lines file, a case a line:
{"id", "keys", "events": [Event], "expected": {"reason", "at"}}, an Event being the fixture's
(`{"at", "put" | "post" | "need" | "read"}`), its `at` hours from 2026-12-01T00:00:00Z or a
timestamp. It exits 1 on a case not open under its reason once ticked at its time (so a stall raised
earlier passes: the case proves the reason, the fixtures prove the time), and on a malformed
line or event, or an event the binary refuses, naming the line.

Every run has its own HOME and BRAIN_HOME and no launchd, so nothing of whoever runs it is read
or changed, and it refuses a --cases file inside the real data folder. Without --binary it builds
brain.
"""

import argparse
import json
import os
import pathlib
import re
import sqlite3
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone

HERE = pathlib.Path(__file__).resolve().parent
FIXTURES = HERE.parent / "crates/brain/tests/fixtures/stuck"
ZERO = datetime(2026, 12, 1, tzinfo=timezone.utc)
SECOND = timedelta(seconds=1)
SLIPS = "slips-inbox"


def stamp(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def parse(t):
    return datetime.strptime(t, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)


def when(at):
    """An event's time: hours from ZERO, or a timestamp."""
    if isinstance(at, bool):
        raise ValueError(f"an event time is hours or a timestamp, not {at!r}")
    if isinstance(at, (int, float)):
        return ZERO + timedelta(seconds=round(at * 3600))
    return parse(at)


def real_data():
    """Where the brain of whoever runs this keeps its data."""
    home = pathlib.Path.home()
    found = []
    if os.environ.get("BRAIN_HOME"):
        found.append(pathlib.Path(os.environ["BRAIN_HOME"]) / "data")
    if sys.platform == "darwin":
        found.append(home / "Library/Application Support/nz.omit.brain")
    elif os.name == "nt":
        found.append(pathlib.Path(os.environ.get("LOCALAPPDATA", home)) / "omit/brain/data")
    else:
        found.append(pathlib.Path(os.environ.get("XDG_DATA_HOME", home / ".local/share")) / "brain")
    return [p.resolve() for p in found]


def refuse_real(*paths):
    for path in paths:
        if path is None:
            continue
        given = path.resolve()
        for real in real_data():
            if given == real or given.is_relative_to(real):
                sys.exit(f"stuck-replay: {path} is inside brain's real data folder {real}; "
                         "copy it somewhere else and give the copy")


class Brain:
    """A brain set up in `root`, sharing nothing with the person running this."""

    def __init__(self, binary, root, me="replay"):
        self.binary = binary
        user = root / "user"
        user.mkdir(parents=True)
        self.vault = root / "vault"
        self.vault.mkdir()
        self.home = root / "home"
        self.db = self.home / "data/activity.db"
        keep = {k: v for k, v in os.environ.items() if not k.startswith(("BRAIN", "ORT_", "LL_"))}
        # saw reads a need's days in the system zone.
        self.env = {**keep, "HOME": str(user), "USERPROFILE": str(user), "TZ": "UTC",
                    "BRAIN_HOME": str(self.home), "BRAIN_LAUNCHCTL": str(user / "no-launchctl"),
                    "BRAIN_OPEN": str(user / "no-open")}
        self.ok(None, "init", "--me", me, "--vault", str(self.vault))
        self.ok(None, "usage", "off")
        config = self.home / "config/config.toml"
        config.write_text(f"{config.read_text()}\n[rooms]\nslips = \"{SLIPS}\"\n")

    def run(self, now, *args, stdin=None):
        clock = ["--now", stamp(now)] if now else []
        return subprocess.run([self.binary, *clock, *args], env=self.env, capture_output=True,
                              text=True, input=stdin, timeout=300)

    def ok(self, now, *args, stdin=None):
        done = self.run(now, *args, stdin=stdin)
        if done.returncode != 0:
            raise RuntimeError(f"brain {' '.join(args)} failed: {done.stderr.strip()}")
        return done.stdout

    def apply(self, event):
        """Takes one event at its time, as the daemon would, then ticks at that time."""
        at = when(event["at"])
        if "put" in event:
            self.ok(at, "stuck", "put", stdin=json.dumps(event["put"]) + "\n")
        elif "need" in event:
            need = dict(event["need"])
            stem = need.pop("stem")
            text = need.pop("text")
            folder = self.vault / "needs"
            folder.mkdir(exist_ok=True)
            front = "".join(f"{k}: {v}\n" for k, v in need.items())
            (folder / f"{stem}.md").write_text(f"---\n{front}title: {text}\n---\n")
            self.ok(at, "stuck", "saw", f"needs/{stem}.md")
        elif "post" in event:
            post = event["post"]
            author = post["author"].removeprefix("session:")
            self.ok(at, "room", "post", "--room", post["room"], "--as", author, post["text"])
            folder = self.vault / "rooms" / post["room"]
            newest = max(p.name for p in folder.iterdir() if p.suffix == ".md")
            self.ok(at, "stuck", "saw", f"rooms/{post['room']}/{newest}")
        elif "read" in event:
            room = f"lane-{event['read']}"
            self.ok(at, "room", "post", "--room", room, "--as", event["read"], "up")
            self.ok(at, "room", "new", "--room", room, "--as", event["read"])
        else:
            raise ValueError(f"an event is one of put, post, need or read: {event}")
        self.ok(at, "stuck", "tick")

    def play(self, events):
        for event in sorted(events, key=lambda e: when(e["at"])):
            self.apply(event)

    def tick(self, now):
        self.ok(now, "stuck", "tick")

    def open_stalls(self):
        """The open stalls as `(id, at, reason, raised_to, action, holds)`."""
        con = sqlite3.connect(self.db)
        try:
            rows = con.execute("SELECT id, at, reason, raised_to, action, holds FROM stuck "
                               "WHERE cleared IS NULL ORDER BY id").fetchall()
        finally:
            con.close()
        return [(i, datetime.fromtimestamp(at / 1000, timezone.utc), reason, to, action,
                 json.loads(holds)) for i, at, reason, to, action, holds in rows]

    def posting(self, stall_id):
        """The room a stall is to be posted in; none when no session hears it."""
        con = sqlite3.connect(self.db)
        try:
            return con.execute("SELECT posting FROM stuck WHERE id = ?", (stall_id,)).fetchone()[0]
        finally:
            con.close()

    def lose_posted_mark(self):
        con = sqlite3.connect(self.db)
        try:
            with con:
                con.execute("UPDATE stuck SET posted = NULL WHERE cleared IS NULL")
        finally:
            con.close()

    def posts_of(self, stall_id):
        folder = self.vault / "rooms" / SLIPS
        if not folder.is_dir():
            return 0
        mark = re.compile(rf'^stuck_of: "?{stall_id}"?$', re.MULTILINE)
        return sum(bool(mark.search(p.read_text())) for p in folder.iterdir())


failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


def rules_of(binary):
    """The rule table as the binary prints it, by reason."""
    done = subprocess.run([binary, "stuck", "rules"], capture_output=True, text=True, check=True,
                          env={k: v for k, v in os.environ.items() if not k.startswith("BRAIN")})
    return {r["reason"]: r for r in json.loads(done.stdout)}


def due_of(case, rule):
    """When a fixture case's row is due: its start plus its floor, or `due_at` for a row raised at
    its start."""
    if rule["limit"]["kind"] == "at":
        return when(case["due_at"])
    return when(case["due_from"]) + timedelta(seconds=rule["limit"]["secs"])


def fixture_cases():
    for path in sorted(FIXTURES.glob("*.json")):
        for case in json.loads(path.read_text()):
            yield path.stem, case


def run_fixture(binary, root, rules, domain, n, case):
    rule = rules[case["row"]]
    due = due_of(case, rule)
    name = f"{domain}/{case['row']}"
    b = Brain(binary, root / f"{domain}-{n}")
    b.play(case["setup"])
    # A row due at its last setup event is raised by the setup's own tick: nothing to check before.
    early = []
    if all(when(e["at"]) < due for e in case["setup"]):
        b.tick(due - SECOND)
        early = b.open_stalls()
    b.tick(due)
    stalls = b.open_stalls()
    want = (due, case["row"], rule["raised_to"], rule["action"])
    got = [(s[1], s[2], s[3], s[4]) for s in stalls]
    check(f"{name} variant 1", not early and got == [want],
          f"before due {early}; raised {got}, want {[want]}")
    # Only a stall that goes to a session's room has a post to lose the mark of.
    if rule["raised_to"] == "owner" and stalls and b.posting(stalls[0][0]):
        stall_id = stalls[0][0]
        b.lose_posted_mark()
        b.tick(due + SECOND)
        posts = b.posts_of(stall_id)
        check(f"{name} variant 8", posts == 1, f"{posts} posts of stall {stall_id}")


def run_cases(binary, root, rules, path):
    lines = [(n, line) for n, line in enumerate(pathlib.Path(path).read_text().splitlines(), 1)
             if line.strip()]
    cases = []
    for n, line in lines:
        try:
            case = json.loads(line)
            for field in ("id", "keys", "events", "expected"):
                if field not in case:
                    raise ValueError(f"no {field}")
            if case["expected"].get("reason") not in rules:
                raise ValueError(f"no reason {case['expected'].get('reason')!r}")
            expected_at = when(case["expected"]["at"])
            for event in case["events"]:
                when(event["at"])
                if not any(k in event for k in ("put", "post", "need", "read")):
                    raise ValueError(f"an event is one of put, post, need or read: {event}")
        except (ValueError, KeyError, TypeError) as e:
            print(f"FAIL line {n}: {e}")
            return 1
        cases.append((n, case, expected_at))
    for i, (n, case, expected_at) in enumerate(cases):
        want = case["expected"]["reason"]
        b = Brain(binary, root / f"case-{i}")
        try:
            b.play(case["events"])
            b.tick(expected_at)
        except (RuntimeError, KeyError, ValueError) as e:
            print(f"FAIL line {n}: {e}")
            return 1
        under = [s[2] for s in b.open_stalls() if any(k in case["keys"] for k in
                                                       (h[1] for h in s[5]))]
        check(case["id"], want in under, f"raised under {under or 'nothing'}, want {want}")
    return 1 if failed else 0


def main():
    args = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    args.add_argument("--binary")
    args.add_argument("--cases", type=pathlib.Path)
    args = args.parse_args()
    refuse_real(args.cases)
    binary = args.binary
    if not binary:
        # The brain cargo built, wherever CARGO_TARGET_DIR puts it.
        built = subprocess.run(["cargo", "build", "-p", "brain", "--message-format=json"],
                               cwd=HERE.parent, check=True, stdout=subprocess.PIPE, text=True)
        binary = next(m["executable"] for m in map(json.loads, built.stdout.splitlines())
                      if m.get("reason") == "compiler-artifact" and m.get("executable")
                      and m["target"]["name"] == "brain")
    binary = str(pathlib.Path(binary).resolve())
    rules = rules_of(binary)
    with tempfile.TemporaryDirectory(prefix="brain-stuck-replay-") as tmp:
        root = pathlib.Path(tmp).resolve()
        if args.cases:
            sys.exit(run_cases(binary, root, rules, args.cases))
        for n, (domain, case) in enumerate(fixture_cases()):
            run_fixture(binary, root, rules, domain, n, case)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
