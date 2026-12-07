#!/usr/bin/env python3
"""Replays dropped asks through a built brain in a throwaway home, and checks what brain does.

    scripts/slips-replay.py [--binary <path>]
    scripts/slips-replay.py --week --rooms <copy of rooms/> --data <copy of brain's data folder>
        [--now <time>] [--binary <path>]
    scripts/slips-replay.py --cases <slips cases file> [--binary <path>]

With no other argument it lays down a hand-written case (two asks for ana posted into lane-bo, a
room ana does not read) on a fixed clock and checks each proof of the dropped-asks spec, exiting
nonzero on any miss. With --week it copies the rooms and the data folder's reader files into the
throwaway home, raises the last seven days' slips and prints their counts: a report, never a
failure. With --cases it posts each case's ask again over its reader times and prints what brain
does with it now.

Every run has its own HOME and BRAIN_HOME and no launchd, so nothing of whoever runs it is read or
changed, and it refuses a --rooms or --data inside the real data folder: give it a copy. Without
--binary it builds brain.
"""

import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import threading
from datetime import datetime, timedelta, timezone

HERE = pathlib.Path(__file__).resolve().parent

ANA_READ = "2026-12-06T04:44:29Z"
ASKS = [
    ("2026-12-06T05:13:42Z", "For ana, from bo: the export is in."),
    ("2026-12-06T05:14:59Z", "For ana, from bo: next job, the spring catalogue laid out for print."),
]


def stamp(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def parse(t):
    return datetime.strptime(t, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)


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
                sys.exit(f"slips-replay: {path} is inside brain's real data folder {real}; "
                         "copy it somewhere else and give the copy")


class Brain:
    """A brain set up in `root`, sharing nothing with the person running this."""

    def __init__(self, binary, root):
        self.binary = binary
        user = root / "user"
        user.mkdir(parents=True)
        self.vault = root / "vault"
        self.vault.mkdir()
        self.home = root / "home"
        self.data = self.home / "data"
        keep = {k: v for k, v in os.environ.items() if not k.startswith(("BRAIN", "ORT_", "LL_"))}
        self.env = {**keep, "HOME": str(user), "USERPROFILE": str(user),
                    "BRAIN_HOME": str(self.home), "BRAIN_LAUNCHCTL": str(user / "no-launchctl"),
                    "BRAIN_OPEN": str(user / "no-open")}
        self.ok(None, "init", "--me", "replay", "--vault", str(self.vault))
        self.ok(None, "usage", "off")

    def run(self, now, *args):
        clock = ["--now", now] if now else []
        return subprocess.run([self.binary, *clock, *args], env=self.env, capture_output=True,
                              text=True, timeout=300)

    def ok(self, now, *args):
        done = self.run(now, *args)
        if done.returncode != 0:
            sys.exit(f"slips-replay: brain {' '.join(args)} failed: {done.stderr}")
        return done.stdout

    def reads(self, room, reader, now):
        """`reader` reads `room`, which holds a post so its folder is there."""
        self.ok(now, "room", "post", "--room", room, "--as", reader, "up")
        self.ok(now, "room", "new", "--room", room, "--as", reader)

    def slips(self, room):
        folder = self.vault / "rooms" / room
        if not folder.is_dir():
            return 0
        return sum("slip_of: " in p.read_text() for p in folder.iterdir())


failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


def fixture(binary, root):
    live = Brain(binary, root / "live")
    live.ok("2026-12-06T04:52:36Z", "slips", "tick")
    live.reads("lane-ana", "ana", ANA_READ)
    said = [live.ok(at, "room", "post", "--room", "lane-bo", "--as", "bo [c4e2a9]", text)
            for at, text in ASKS]
    copied = sum("copied to lane-ana" in s for s in said)
    print(f"copied {copied}")
    check("both asks are copied into the room ana reads", copied == 2, said)

    # The daemon's ticks, ten minutes apart: none before two hours, both at the first after.
    ticks = {}
    t = parse("2026-12-06T05:02:36Z")
    while t <= parse("2026-12-06T07:52:36Z"):
        ticks[stamp(t)] = live.ok(stamp(t), "slips", "tick").strip()
        t += timedelta(minutes=10)
    print(f"slips {live.slips('lane-bo')}")
    posted = {at: said for at, said in ticks.items() if said != "0 slips posted"}
    check("two slips within two hours and one tick of each ask, and no tick after posts again",
          posted == {"2026-12-06T07:22:36Z": "2 slips posted"} and live.slips("lane-bo") == 2,
          ticks)

    gone = Brain(binary, root / "gone")
    gone.reads("lane-ana", "ana", "2026-12-06T02:13:42Z")
    refused = [gone.run(at, "room", "post", "--room", "lane-bo", "--as", "bo", text)
               for at, text in ASKS]
    print(f"refused {sum(r.returncode != 0 for r in refused)}")
    check("with ana's last read three hours before, both are refused naming the room it reads",
          all(r.returncode != 0 and "it reads lane-ana" in r.stderr for r in refused),
          [r.stderr for r in refused])
    check("a refused ask writes nothing", not (gone.vault / "rooms/lane-bo").exists())

    watched = Brain(binary, root / "watched")
    five_ago = stamp(datetime.now(timezone.utc) - timedelta(hours=5))
    watched.reads("lane-carol", "carol", five_ago)
    watched.ok(five_ago, "room", "new", "--room", "other", "--as", "carol")
    watch = subprocess.Popen([binary, "room", "watch", "--room", "lane-carol", "--as", "carol"],
                             env=watched.env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                             text=True)
    ready = threading.Event()

    def listen():
        for line in watch.stderr:
            if line.startswith("watching"):
                ready.set()

    threading.Thread(target=listen, daemon=True).start()
    try:
        check("the watch starts", ready.wait(60))
        post = watched.run(None, "room", "post", "--room", "lane-bo", "--as", "bo",
                           "For carol: the export is in.")
    finally:
        watch.kill()
        watch.wait()
    check("a reader silent five hours with an open watch is not refused",
          post.returncode == 0 and "copied to lane-carol" in post.stdout, post.stdout + post.stderr)

    here = live.run("2026-12-06T05:22:36Z", "room", "post", "--room", "lane-ana", "--as", "bo",
                    "For ana: here.")
    check("an ask in a room its addressee reads is neither copied nor refused",
          here.returncode == 0 and "copied" not in here.stdout, here.stdout + here.stderr)
    every = live.run("2026-12-06T05:23:36Z", "room", "post", "--room", "lane-bo", "--as", "bo",
                     "For every lane: hello.")
    check("For every lane is taken as today",
          every.returncode == 0 and "copied" not in every.stdout, every.stdout + every.stderr)


def reads(readers, room):
    """Whether the readers read `room` as brain counts it: read there within two hours of their
    last read anywhere, or, with no stamp, holding a lock there."""
    def at(r):
        return datetime.strptime(r["last"], "%Y-%m-%dT%H:%M:%SZ")
    newest = max((at(r) for r in readers if r["last"]), default=None)
    return any(r["room"] == room and (not r["last"] or newest - at(r) <= timedelta(hours=2))
               for r in readers)


def week(binary, root, rooms, data, now):
    b = Brain(binary, root / "week")
    shutil.copytree(rooms, b.vault / "rooms")
    # Each reader's stamps and locks, and the seen sets, which live in a folder named as rooms.
    for sub in ("room-readers", "rooms"):
        if (data / sub).is_dir():
            shutil.copytree(data / sub, b.data / sub, dirs_exist_ok=True)
    # What the counts stand on: with no stamps every reader is on a brain that kept none, and
    # an ask counts only where a reader's lock is found under the name it was addressed to.
    stamps = len(list((b.data / "room-readers").glob("*.read")))
    since = (now - timedelta(days=7)).strftime("%Y%m%dT%H%M%SZ")
    addressed = 0
    for post in (b.vault / "rooms").glob("*/*.md"):
        if post.name[:16] < since:
            continue
        text = post.read_text(errors="replace")
        if "\ncopy_of: " in text.split("\n---\n", 1)[0]:
            continue
        body = text.split("\n---\n", 1)[1] if text.startswith("---\n") and "\n---\n" in text else text
        first = next((line.strip() for line in body.splitlines() if line.strip()), "")
        addressed += first.lower().startswith("for ")
    print(f"reader stamps: {stamps}{' (none: nothing below is measured)' if not stamps else ''}")
    print(f"posts opening For in the week: {addressed}")
    b.ok(stamp(now - timedelta(days=7)), "slips", "tick")
    b.ok(stamp(now), "slips", "tick")
    cases = [json.loads(line) for line in b.ok(None, "slips", "cases").splitlines() if line]
    unshown = [c for c in cases if c["kind"] == "unshown"]
    elsewhere = [c for c in unshown if not reads(c["readers"], c["room"])]
    # Seen sets keep no times, so an ask shown after its two hours counts as shown here, though
    # the daemon would have raised it: the count is a floor under the slips it would post.
    print(f"asks not shown by the end of the week: {len(unshown)}")
    print("  a floor on unshown slips: an ask shown late counts as shown")
    print(f"  posted where the addressee does not read: {len(elsewhere)}")
    print(f"  never shown, in a room it reads: {len(unshown) - len(elsewhere)}")
    print(f"shown and unanswered for twelve hours (shadow): "
          f"{sum(c['kind'] == 'unanswered' for c in cases)}")


def replay_cases(binary, root, path):
    for n, line in enumerate(pathlib.Path(path).read_text().splitlines()):
        if not line.strip():
            continue
        case = json.loads(line)
        ask = case.get("ask")
        if not ask:
            print(f"case {case['slip']}: its ask is gone")
            continue
        b = Brain(binary, root / f"case-{n}")
        for r in case["readers"]:
            if r["last"]:
                b.reads(r["room"], r["reader"], r["last"])
        done = b.run(ask["posted"], "room", "post", "--room", ask["room"], "--as", ask["author"],
                     ask["title"])
        if done.returncode != 0:
            print(f"case {case['slip']}: refused: {done.stderr.strip()}")
        else:
            copies = [line for line in done.stdout.splitlines() if "copied to" in line]
            print(f"case {case['slip']}: {'; '.join(copies) or 'taken in its room'}")


def main():
    args = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    args.add_argument("--binary")
    args.add_argument("--week", action="store_true")
    args.add_argument("--rooms", type=pathlib.Path)
    args.add_argument("--data", type=pathlib.Path)
    args.add_argument("--now")
    args.add_argument("--cases", type=pathlib.Path)
    args = args.parse_args()
    refuse_real(args.rooms, args.data)
    if args.week and not (args.rooms and args.data):
        sys.exit("slips-replay: --week needs --rooms and --data")
    binary = args.binary
    if not binary:
        # The brain cargo built, wherever CARGO_TARGET_DIR puts it.
        built = subprocess.run(["cargo", "build", "-p", "brain", "--message-format=json"],
                               cwd=HERE.parent, check=True, stdout=subprocess.PIPE, text=True)
        binary = next(m["executable"] for m in map(json.loads, built.stdout.splitlines())
                      if m.get("reason") == "compiler-artifact" and m.get("executable")
                      and m["target"]["name"] == "brain")
    binary = str(pathlib.Path(binary).resolve())
    with tempfile.TemporaryDirectory(prefix="brain-slips-replay-") as tmp:
        root = pathlib.Path(tmp).resolve()
        if args.week:
            now = parse(args.now) if args.now else datetime.now(timezone.utc)
            week(binary, root, args.rooms, args.data, now)
        elif args.cases:
            replay_cases(binary, root, args.cases)
        else:
            fixture(binary, root)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
