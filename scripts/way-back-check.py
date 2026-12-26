#!/usr/bin/env python3
"""Whether a person can go back to an earlier release after using the work graph.

An earlier brain refuses a file that a newer one has migrated, so the graph keeps to work.db and
room-scheduled, which that brain does not know. This has a released brain set up a data folder, has
the candidate use the graph in it, and then has the released brain use the folder again: it must
start, index, search and read rooms with no error, and find each of its own files as it left it. It
then goes forward once more, and the post held meanwhile is made once. It takes about half a minute.

    scripts/way-back-check.py <released brain> <candidate brain>
    scripts/way-back-check.py --fetch <version> <target> <folder>

The second form downloads a release, checks it against the SHA-256 pinned here and prints the path of
its brain. Everything else is written under a temporary folder.
"""

import contextlib
import datetime
import hashlib
import json
import os
import pathlib
import re
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request

PINNED = {
    ("0.13.2", "aarch64-apple-darwin"): "fab0d65a7dfd120cc1a5921f1192cfea309a977b34b56f80a9c5ecb155651f56",
    ("0.13.2", "x86_64-pc-windows-msvc"): "c851d05c789439d3004efa1ab2c84899d2b52091bdfc6673b512146c050b2f46",
    ("0.13.2", "x86_64-unknown-linux-gnu"): "fb6605bb7adb77021f79ede0746e14c69a64f7a0a67d0dbc05c746e66f27b7cb",
}
# The graph's own, which an earlier brain has never seen.
OURS = re.compile(r"work\.db(-wal|-shm)?|room-scheduled(\.lock|/.*)?|work-copies/.*")
# On Windows each daemon writes a new random pipe name here, and one that is killed leaves its own.
PIPE = "data/infer.pipe"
# Rows that say when brain last ran, or which brain did: any release writes these anew.
RUNS = {
    "transcripts.db": {"meta": lambda row: row[0] == "brain"},
}
WAIT = 60


def fail(why):
    sys.exit(f"way back check: {why}")


def fetch(version, target, into):
    into = pathlib.Path(into)
    into.mkdir(parents=True, exist_ok=True)
    name = f"brain-{version}-{target}.tar.gz"
    archive = into / name
    url = f"https://github.com/omit-nz/brain/releases/download/v{version}/{name}"
    for tried in range(5):
        try:
            urllib.request.urlretrieve(url, archive)
            break
        except OSError as error:
            if tried == 4:
                fail(f"{name} was not downloaded: {error}")
            time.sleep(2**tried)
    got = hashlib.sha256(archive.read_bytes()).hexdigest()
    if got != PINNED[version, target]:
        fail(f"{name} has SHA-256 {got}, not the one pinned")
    with tarfile.open(archive) as packed:
        packed.extractall(into, filter="data")
    return into / f"brain-{version}" / ("brain.exe" if "windows" in target else "brain")


class Folder:
    """One person's brain: a data folder and a vault, used by whichever brain is named."""

    def __init__(self, root):
        self.root = root
        self.data = root / "brain/data"
        self.vault = root / "vault"
        for folder in (root / "brain/config", self.vault, root / "home"):
            folder.mkdir(parents=True)
        config = f"vault = '{self.vault}'\nme = \"riley\"\n\n[usage]\nsend = false\n"
        (root / "brain/config/config.toml").write_text(config, encoding="utf-8")
        keep = {k: v for k, v in os.environ.items() if not k.startswith(("BRAIN", "CLAUDE"))}
        home = str(root / "home")
        self.env = keep | {
            "HOME": home,
            "USERPROFILE": home,
            "BRAIN_HOME": str(root / "brain"),
            "BRAIN_TEST_SCHEDULED_EVERY_MS": "500",
        }

    def note(self, name, text):
        (self.vault / name).write_text(text, encoding="utf-8")

    def run(self, brain, *args):
        """What `brain args` printed; it must exit 0 and complain of no file."""
        done = subprocess.run([brain, *args], env=self.env, capture_output=True, encoding="utf-8")
        shown = f"{pathlib.Path(brain).parent.name}: brain {' '.join(args)}"
        print(f"  {shown}: exit {done.returncode}", flush=True)
        if done.returncode:
            fail(f"{shown} exited {done.returncode}:\n{done.stdout}{done.stderr}")
        unhappy(shown, done.stderr)
        return done.stdout

    @contextlib.contextmanager
    def daemon(self, brain):
        """`brain daemon`, stopped at the end, as a function that waits for a line of its log."""
        shown = f"{pathlib.Path(brain).parent.name}: brain daemon"
        lines = []
        child = subprocess.Popen(
            [brain, "daemon"], env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
            encoding="utf-8",
        )
        reader = threading.Thread(target=lambda: [lines.append(line) for line in child.stderr])
        reader.start()

        def until(what, held):
            end = time.monotonic() + WAIT
            while not held(lines):
                if child.poll() is not None:
                    fail(f"{shown} stopped with {child.returncode}:\n{''.join(lines)}")
                if time.monotonic() > end:
                    fail(f"{shown}: no {what} in {WAIT} s:\n{''.join(lines)}")
                time.sleep(0.1)

        try:
            yield until
            if child.poll() is not None:
                fail(f"{shown} stopped with {child.returncode}:\n{''.join(lines)}")
        finally:
            child.kill()
            child.wait()
            reader.join()
        print(f"  {shown}: ran", flush=True)
        unhappy(shown, "".join(lines))

    def held(self):
        """Every held post, by file name."""
        folder = self.data / "room-scheduled"
        return {p.name: p.read_bytes() for p in folder.glob("*.json")} if folder.is_dir() else {}

    def posts(self, word):
        return [p for p in self.vault.glob("rooms/*/*.md") if word in p.read_text(encoding="utf-8")]

    def files(self):
        """What each file but the graph's own holds: a database by its tables' text and rows, any
        other by its bytes. A log beside a database is part of it, and a lock holds nothing."""
        out = {}
        for path in sorted(p for p in self.root.joinpath("brain").rglob("*") if p.is_file()):
            name = path.relative_to(self.root / "brain").as_posix()
            if name == PIPE or OURS.fullmatch(name.removeprefix("data/")) or name.endswith(("-wal", "-shm", ".lock")):
                continue
            out[name] = rows(path) if path.suffix == ".db" else path.read_bytes()
        return out


def unhappy(who, said):
    """An earlier brain that trips on a file says so on stderr and may still exit 0."""
    for line in said.splitlines():
        # The model is fetched where it is not staged, which says nothing of the folder.
        if re.search(r"huggingface|curl|embeddings|could not use its models", line):
            continue
        if re.search(r"newer than this brain|schema|failed|error|cannot|corrupt|malformed", line, re.I):
            fail(f"{who} said: {line}")


def rows(path):
    """The text and rows of each table, but for those of `RUNS`."""
    with contextlib.closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        tables = db.execute("SELECT name, sql FROM sqlite_master ORDER BY name").fetchall()
        held = {"(tables)": tables}
        for name, sql in tables:
            if sql and sql.startswith("CREATE TABLE"):
                skip = RUNS.get(path.name, {}).get(name, lambda row: False)
                every = db.execute(f'SELECT * FROM "{name}"').fetchall()
                held[name] = sorted((r for r in every if not skip(r)), key=repr)
    return held


def same(what, before, after):
    """Fails unless every file of `before` is in `after` as it was, and nothing was added."""
    for name in before.keys() | after.keys():
        was, now = before.get(name), after.get(name)
        if was == now:
            continue
        if isinstance(was, dict) and isinstance(now, dict):
            tables = [t for t in was.keys() | now.keys() if was.get(t) != now.get(t)]
            gone = [r for t in tables for r in was.get(t, []) if r not in now.get(t, [])]
            new = [r for t in tables for r in now.get(t, []) if r not in was.get(t, [])]
            fail(f"{what} changed {name}, {tables}:\n  was {gone}\n  now {new}")
        # A daemon that starts on the next day, UTC, makes that day's copy.
        if was is None and name.startswith("data/store-copies/"):
            continue
        did = "added" if was is None else "removed" if now is None else "changed"
        fail(f"{what} {did} {name}")


def node_of(said):
    """The node a change printed, and the version it left it at."""
    words = said.split()
    return words[0], words[2]


def check(old, new, folder):
    def id_of(brain, words, path):
        hits = json.loads(folder.run(brain, "search", words, "--json"))["hits"]
        found = [h["id"] for h in hits if h["path"] == path]
        if not found:
            fail(f"a search for {words!r} does not find {path}")
        return found[0]

    print("the released brain sets the folder up", flush=True)
    folder.note("spare-key.md", "---\ndate: 2026-01-01\n---\nThe spare key is under the blue pot.\n")
    embeds = "embeddings skipped" not in folder.run(old, "index")
    staged = pathlib.Path(os.environ.get("LL_MODELS_DIR", ""), "bge-small-en-v1.5/model_quantized.onnx")
    if staged.is_file() and not embeds:
        fail("the released brain did not embed its note with the model staged for it")
    folder.run(old, "clients", "add", "bakery", "The Bakery")
    folder.run(old, "room", "post", "--room", "ops", "--as", "ana", "the kiln is hot")
    folder.run(old, "room", "new", "--room", "ops", "--as", "bo")
    with folder.daemon(old) as until:
        until("pass", lambda said: any(line.startswith("pass ") for line in said))
        until("recheck", lambda said: any(line.startswith("recheck: ") for line in said))
    folder.run(old, "index")
    key = id_of(old, "spare key", "spare-key.md")
    before = folder.files()
    for name in ("store.db", "index-2.db", "activity.db", "hours.db", "transcripts.db"):
        if f"data/{name}" not in before:
            fail(f"the released brain made no {name}, so nothing is known of it")

    print("the candidate opens it, and leaves every file as it was", flush=True)
    folder.run(new, "index")
    if not (folder.data / "work.db").is_file():
        fail("the candidate made no work.db")
    same("opening the folder", before, folder.files())
    with folder.daemon(new) as until:
        # Said once a day, after the first pass, the usage and the copies.
        until("look for an update", lambda said: any(line.startswith("update: ") for line in said))
        time.sleep(2)
    same("its daemon", before, folder.files())

    print("the candidate uses the graph", flush=True)
    asks = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=8)
    claim = ("--owner", "sam", "--target", "the menu", "--target-date", "2027-01-30T17:00:00Z",
             "--done-check", "the menu is printed")
    waits, at = node_of(folder.run(new, "work", "add", "print the menu", *claim))
    _, at = node_of(folder.run(new, "work", "start", waits, "--version", at))
    folder.run(new, "work", "block", waits, "--version", at, "--class", "tooling_access",
               "--by", "no printer", "--follow-up", asks.strftime("%Y-%m-%dT%H:%M:%SZ"),
               "--follow-up-room", "ops")
    done, at = node_of(folder.run(new, "work", "add", "order the flour", *claim))
    _, at = node_of(folder.run(new, "work", "lock", done, "--version", at))
    folder.run(new, "work", "done", done, "--version", at)
    held = folder.held()
    if len(held) != 1:
        fail(f"{len(held)} posts are held, not one")
    same("the work graph", before, folder.files())
    work = rows(folder.data / "work.db")

    print("the released brain opens it again", flush=True)
    folder.run(old, "status")
    folder.run(old, "index")
    same("opening it in the released brain", before, folder.files())
    folder.run(new, "room", "post", "--room", "ops", "--as", "ana", "the oven is warm")
    if not any("written_by: " in post.read_text() for post in folder.posts("the oven is warm")):
        fail("the candidate's post does not say how it was written")
    if id_of(old, "spare key", "spare-key.md") != key:
        fail("the released brain lost its record of a note")
    if "the kiln is hot" not in folder.run(old, "room", "read", "--room", "ops"):
        fail("the released brain does not read the room")
    if "the oven is warm" not in folder.run(old, "room", "read", "--room", "ops"):
        fail("the released brain does not read the candidate's post")
    with folder.daemon(old) as until:
        until("pass", lambda said: any(line.startswith("pass ") for line in said))
        folder.note("boiler.md", "The boiler manual is in the hall drawer.\n")
        until("new note", lambda said: any(re.match(r"pass \d+: 1 added", line) for line in said))
        # Its slips and its look for past sessions run on their own clocks, and the held post is due.
        left = (asks - datetime.datetime.now(datetime.timezone.utc)).total_seconds()
        time.sleep(max(left, 0) + 4)
    id_of(old, "boiler manual", "boiler.md")
    folder.run(old, "room", "post", "--room", "ops", "--as", "ana", "the kiln is cold")
    if "the kiln is cold" not in folder.run(old, "room", "new", "--room", "ops", "--as", "bo"):
        fail("the released brain does not show a new post")
    folder.run(old, "clients", "list")
    if folder.held() != held or folder.posts("ask again about"):
        fail("the released brain touched a held post")
    if rows(folder.data / "work.db") != work:
        fail("the released brain touched work.db")
    print("  the released brain left the held post and work.db alone", flush=True)

    print("the candidate comes back, and makes the held post once", flush=True)
    with folder.daemon(new) as until:
        until("held post", lambda _: folder.posts("ask again about") and not folder.held())
        time.sleep(2)
    if len(folder.posts("ask again about")) != 1:
        fail("the held post was made more than once")
    if waits not in folder.run(new, "work", "open", "--owner", "sam"):
        fail("the blocked node is gone")
    folder.run(old, "index")
    if "ask again about" not in folder.run(old, "room", "read", "--room", "ops"):
        fail("the released brain does not read a post that was held")

    print("the released brain meets the post that says a node is free", flush=True)
    first, at = node_of(folder.run(new, "work", "add", "order the paper", *claim))
    _, at = node_of(folder.run(new, "work", "lock", first, "--version", at))
    then, on = node_of(folder.run(new, "work", "add", "print the flyer", *claim))
    _, on = node_of(folder.run(new, "work", "start", then, "--version", on))
    later = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(days=1)
    folder.run(new, "work", "block", then, "--version", on, "--class", "dependency", "--by", first,
               "--follow-up", later.strftime("%Y-%m-%dT%H:%M:%SZ"), "--follow-up-room", "ops")
    # The block wrote the blocking node too.
    folder.run(new, "work", "done", first, "--version", str(int(at) + 1))
    with folder.daemon(new) as until:
        until("wake", lambda _: folder.posts("is free because"))
    with folder.daemon(old) as until:
        until("pass", lambda said: any(line.startswith("pass ") for line in said))
    if "is free because" not in folder.run(old, "room", "read", "--room", "ops"):
        fail("the released brain does not read a wake")
    if not embeds:
        print("  the released brain had no embedding model here, so its search used words alone")
    print("way back check: the released brain uses the folder as if the graph were not there")


def main():
    if len(sys.argv) == 5 and sys.argv[1] == "--fetch":
        print(fetch(*sys.argv[2:]))
    elif len(sys.argv) == 3:
        old, new = (str(pathlib.Path(brain).resolve()) for brain in sys.argv[1:])
        # Windows keeps a file a stopped process held for a moment longer.
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as root:
            check(old, new, Folder(pathlib.Path(root).resolve()))
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
