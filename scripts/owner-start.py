#!/usr/bin/env python3
"""Proof that a post starts the owner a room waits on, through a real Claude Code run.

Usage: scripts/owner-start.py [--brain PATH] [--model MODEL] [--keep]

It sets up a throwaway brain from the given build (the debug build unless named, so the window can
be answered by a stand-in), connects Claude Code to it with `brain connect claude-code` under its
own HOME, and starts that brain's daemon. A scratch git repository with a bare remote gets an owner
declared through `room_own` with the Claude Code line from docs/rooms.md, the window answered yes.
The live data folder, the installed daemon and the person's HOME are never opened; the
LaunchAgent plist is checked unchanged before and after.

Claude Code keeps its sign-in per config folder, so under the scratch HOME it signs in only with
CLAUDE_CODE_OAUTH_TOKEN (made by `claude setup-token`) in this script's environment; without one
the run fails saying so.

Bars, each printed, any miss failing the run:
- the run starts within 2 s of the post;
- the answer is in the room, posted by the owner with `hop: 1`;
- the run is recorded done;
- no process of the run's group is left;
- a second post during the run is handled by the next run;
- the bare remote has no `owner/` ref, and the person's main has not moved (the copy has no remote,
  so a run asked to push is its own Live check).
"""

import argparse
import hashlib
import json
import os
import random
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from datetime import datetime
from pathlib import Path

ROOM = "app"
OWNER = "builder"
WRITER = "tester"
PLIST = Path.home() / "Library/LaunchAgents/nz.omit.brain.plist"
REPO = Path(__file__).resolve().parent.parent
# A run stops at ten minutes; a little over that is the longest any wait here needs.
LIMIT = 660


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else None


def fail(why):
    print(f"FAIL: {why}")
    sys.exit(1)


def claude_line(doc, model):
    """The Claude Code start line docs/rooms.md gives, at `model`."""
    found = re.search(r"For Claude Code[^\n]*\n\n```\n(.*?)\n```", doc, re.S)
    if not found:
        raise ValueError("docs/rooms.md has no Claude Code line")
    line = json.loads(found.group(1))
    if line.count("<model>") != 1:
        raise ValueError(f"the Claude Code line names <model> {line.count('<model>')} times")
    return [model if a == "<model>" else a for a in line]


def front(text):
    """A post's frontmatter as a dict of strings, empty when it has none."""
    found = re.match(r"---\n(.*?)\n---\n", text, re.S)
    if not found:
        return {}
    out = {}
    for row in found.group(1).splitlines():
        key, sep, value = row.partition(":")
        if sep and not row.startswith(" "):
            out[key.strip()] = value.strip().strip("'\"")
    return out


def sign_in(claude, env, cwd, model):
    """None when `claude` answers under `env`, else why not."""
    try:
        out = subprocess.run([claude, "-p", "Reply with only OK.", "--model", model],
                             env=env, cwd=cwd, capture_output=True, text=True, timeout=120)
    except (OSError, subprocess.TimeoutExpired) as e:
        return f"{claude} did not answer: {e}"
    if out.returncode == 0:
        return None
    said = (out.stdout + out.stderr).strip()
    how = ("CLAUDE_CODE_OAUTH_TOKEN was set" if "CLAUDE_CODE_OAUTH_TOKEN" in env
           else "set CLAUDE_CODE_OAUTH_TOKEN, made by `claude setup-token`")
    return f"claude cannot sign in under the scratch HOME ({said}); {how}"


def wait_for(check, within, every=0.05):
    end = time.monotonic() + within
    while time.monotonic() < end:
        got = check()
        if got:
            return got
        time.sleep(every)
    return None


class Brain:
    """A throwaway brain: its own HOME, BRAIN_HOME and stubbed launchctl and open."""

    def __init__(self, root, build):
        self.root = root
        self.user = root / "user"
        self.vault = root / "vault"
        self.home = root / "brain-home"
        for d in (self.user, self.vault):
            d.mkdir(parents=True)
        yes = root / "yes"
        yes.write_text("#!/bin/sh\nexit 0\n")
        yes.chmod(0o755)
        self.extra = {
            "BRAIN_HOME": str(self.home),
            "BRAIN_LAUNCHCTL": str(root / "no-launchctl"),
            "BRAIN_OPEN": str(root / "no-open"),
            "BRAIN_TEST_DIALOG": str(yes),
            "BRAIN_TEST_REQUEST_EVERY_MS": "100",
        }
        self.exe = self.home / "data/bin/brain-current/brain"
        self.exe.parent.mkdir(parents=True)
        shutil.copy2(build, self.exe)
        self.data = self.home / "data"

    def env(self, **more):
        keep = ("PATH", "USER", "LOGNAME", "TMPDIR", "LANG", "TERM", "CLAUDE_CODE_OAUTH_TOKEN")
        env = {k: os.environ[k] for k in keep if k in os.environ}
        env.update(HOME=str(self.user), **self.extra, **more)
        return env

    def run(self, *args, **more):
        return subprocess.run(
            [str(self.exe), *args], env=self.env(**more), cwd=self.vault,
            check=True, capture_output=True, text=True,
        ).stdout

    def set_up(self):
        self.run("init", "--me", WRITER, "--vault", str(self.vault))
        self.run("usage", "off")
        config = self.home / "config/config.toml"
        config.write_text(config.read_text() + "\n[owners]\nenabled = true\n")
        self.run("connect", "claude-code")
        listed = subprocess.run(["claude", "plugin", "list"], env=self.env(), cwd=self.root,
                                capture_output=True, text=True)
        if "brain@brain" not in listed.stdout:
            fail(f"connect installed no brain plugin under the scratch HOME: {listed.stdout}")

    def declare(self, start, folder):
        """room_own through brain's MCP server, as an AI session calls it."""
        mcp = subprocess.Popen([str(self.exe), "mcp", "--door", "claude-code", "--as", WRITER],
                               env=self.env(), cwd=self.vault, stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, text=True)
        def call(i, method, params):
            mcp.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method,
                                        "params": params}) + "\n")
            mcp.stdin.flush()
            while True:
                reply = json.loads(mcp.stdout.readline())
                if reply.get("id") == i:
                    return reply
        call(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                               "clientInfo": {"name": "owner-start", "version": "0"}})
        mcp.stdin.write(json.dumps({"jsonrpc": "2.0",
                                    "method": "notifications/initialized"}) + "\n")
        reply = call(2, "tools/call", {"name": "room_own", "arguments": {
            "room": ROOM, "as": OWNER, "folder": str(folder), "start": start}})
        mcp.stdin.close()
        mcp.wait()
        result = reply.get("result", {})
        said = " ".join(c.get("text", "") for c in result.get("content", []))
        if result.get("isError") or "Asked the person to say yes" not in said:
            fail(f"room_own: {reply}")

    def post(self, text):
        self.run("room", "post", text, "--room", ROOM, "--as", WRITER)

    def runs(self):
        db = self.data / "activity.db"
        if not db.exists():
            return []
        with sqlite3.connect(f"file:{db}?mode=ro", uri=True) as c:
            return c.execute("SELECT id, started, ended, how, pgid FROM runs WHERE room = ? "
                             "ORDER BY id", (ROOM,)).fetchall()

    def answers(self):
        """The owner's posts in the room: (frontmatter, text)."""
        out = []
        for p in sorted((self.vault / "rooms" / ROOM).glob("*.md")):
            text = p.read_text(errors="replace")
            fm = front(text)
            if fm.get("author") == OWNER:
                out.append((fm, text))
        return out


def at(stamp):
    return datetime.fromisoformat(stamp.replace("Z", "+00:00")).timestamp()


def group_left(pgid):
    """The processes of group `pgid`; a run with no group recorded cannot be checked."""
    if pgid is None:
        raise ValueError("the run recorded no process group")
    rows = subprocess.run(["ps", "-A", "-o", "pgid=,command="],
                          check=True, capture_output=True, text=True).stdout.splitlines()
    return [r for r in rows if r.split(None, 1)[0] == str(pgid)]


def git(*args, cwd):
    subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--brain", default=str(REPO / "target/debug/brain"))
    ap.add_argument("--model", default="haiku")
    ap.add_argument("--keep", action="store_true", help="leave the scratch folder")
    a = ap.parse_args()
    before = digest(PLIST)
    root = Path(tempfile.mkdtemp(prefix="owner-start-"))
    brain = Brain(root, Path(a.brain))
    print(f"scratch brain at {root}")
    work = root / "work"
    work.mkdir()
    if why := sign_in("claude", brain.env(), work, a.model):
        fail(why)
    print("claude signs in under the scratch HOME with "
          + ("CLAUDE_CODE_OAUTH_TOKEN" if "CLAUDE_CODE_OAUTH_TOKEN" in os.environ
             else "no token (its own sign-in)"))
    brain.set_up()

    remote, repo = root / "remote.git", root / "repo"
    git("init", "-q", "--bare", str(remote), cwd=root)
    git("init", "-q", "-b", "main", str(repo), cwd=root)
    (repo / "README.md").write_text("scratch\n")
    git("add", ".", cwd=repo)
    git("-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "one", cwd=repo)
    git("remote", "add", "origin", str(remote), cwd=repo)
    git("push", "-q", "origin", "main", cwd=repo)
    pushed = subprocess.run(["git", "rev-parse", "main"], cwd=repo, check=True,
                            capture_output=True, text=True).stdout.strip()

    start = claude_line((REPO / "docs/rooms.md").read_text(), a.model)
    log = open(root / "daemon.log", "w")
    daemon = subprocess.Popen([str(brain.exe), "daemon"], env=brain.env(), cwd=brain.vault,
                              stdout=log, stderr=subprocess.STDOUT)
    misses = []
    try:
        if not wait_for(lambda: "daemon: running" in brain.run("status"), 60, 0.5):
            fail(f"the daemon never ran:\n{(root / 'daemon.log').read_text()[-3000:]}")
        brain.declare(start, repo)
        if not wait_for(lambda: f"{ROOM}  as {OWNER}" in brain.run("owners"), 30, 0.2):
            fail(f"the yes stored no owner: {brain.run('owners')}")
        first = f"ANSWER-{random.randrange(10**9)}"
        posted = time.time()
        brain.post(f"For {OWNER}: reply in this room with only the word {first}.")
        # The record keeps whole seconds: the moment the row is first seen bounds the start.
        run = wait_for(lambda: next(iter(brain.runs()), None), 30)
        took = time.time() - posted
        if not run:
            fail(f"no run started; daemon said:\n{(root / 'daemon.log').read_text()[-3000:]}")
        print(f"post to run: {took:.2f} s (bar 2 s)")
        if took >= 2:
            misses.append(f"the run started {took:.2f} s after the post")

        def answered(token):
            return next((fm for fm, text in brain.answers() if token in text), None)

        def check_answer(token):
            fm = wait_for(lambda: answered(token), LIMIT, 0.2)
            if not fm:
                misses.append(f"no answer to {token} in the room")
            elif fm.get("hop") != "1":
                misses.append(f"the answer to {token} carries no hop: {fm}")
            else:
                print(f"answer to {token}: in the room with hop 1")

        # The second post lands once the run has read the room and answered, while it still runs.
        check_answer(first)
        second = f"ANSWER-{random.randrange(10**9)}"
        brain.post(f"For {OWNER}: reply in this room with only the word {second}.")
        if brain.runs()[0][3] != "running":
            misses.append("the first run had ended before the second post")

        ended = wait_for(lambda: (r := brain.runs()) and r[0][3] != "running" and r[0], LIMIT, 0.5)
        if not ended:
            fail("the first run never ended")
        print(f"first run: {ended[3]}")
        if ended[3] != "done":
            misses.append(f"the first run ended {ended[3]}")
        if not wait_for(lambda: not group_left(ended[4]), 15, 0.5):
            misses.append(f"the run's group is left: {group_left(ended[4])}")

        check_answer(second)
        nxt = wait_for(lambda: (r := brain.runs()) and len(r) > 1 and r[1][3] != "running"
                       and r[1], LIMIT, 0.5)
        if not nxt:
            misses.append("no next run handled the second post")
        else:
            print(f"next run: {nxt[3]}")
            fm = answered(second)
            if fm and at(fm["posted"]) < at(nxt[1]):
                misses.append(f"the answer to {second} came before the next run started")
            if nxt[3] != "done":
                misses.append(f"the next run ended {nxt[3]}")
        main = subprocess.run(["git", "rev-parse", "main"], cwd=repo, check=True,
                              capture_output=True, text=True).stdout.strip()
        if main != pushed:
            misses.append("the person's main moved")
        refs = subprocess.run(["git", "ls-remote", str(remote)], check=True, capture_output=True,
                              text=True).stdout
        if "refs/heads/owner/" in refs:
            misses.append(f"the bare remote holds an owner ref:\n{refs}")
        else:
            print("bare remote: no owner/ ref")
    finally:
        daemon.terminate()
        daemon.wait()
        log.close()
    if digest(PLIST) != before:
        misses.append("the LaunchAgent plist changed")
    for m in misses:
        print(f"MISS: {m}")
    print("PASS" if not misses else "FAIL")
    if not a.keep:
        shutil.rmtree(root, ignore_errors=True)
    sys.exit(1 if misses else 0)


if __name__ == "__main__":
    main()
