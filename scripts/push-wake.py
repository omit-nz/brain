#!/usr/bin/env python3
"""Proof that a room post wakes an idle Claude Code session through brain's plugin monitor, and
that nothing wakes it while the room is quiet.

Usage: scripts/push-wake.py [--brain PATH] [--idle SECONDS] [--posts N]

It sets up a throwaway brain from the given build (the debug build unless named), writes brain's
Claude Code plugin with `brain connect claude-code` against a stub `claude`, and starts real
interactive Claude Code sessions (haiku) in a pty it owns. Each session loads only that plugin and
the branch build's MCP server: the installed brain plugin is turned off and no other MCP server is
read, and the scratch BRAIN_HOME rides in each session's environment so the monitor it starts
reads the scratch brain. The live data folder and the installed daemon are never opened; the
LaunchAgent plist is checked unchanged before and after.

Bars, each printed, any miss failing the run:
- zero assistant records over the idle window, and the listener alive at its end;
- each post starts the session: median under 2 s, worst under 5 s, post to first new record;
- a post during a running turn reaches the session by that turn's end;
- a post after /clear still arrives;
- a second session joining under the same name takes the room: the next post reaches only it;
- a session waiting on the person reads `waiting` in `claude agents`.
"""

import argparse
import hashlib
import json
import os
import pty
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOM = "wake"
NAME = "tester"
PLIST = Path.home() / "Library/LaunchAgents/nz.omit.brain.plist"
REPO = Path(__file__).resolve().parent.parent

# A release build reads no systemctl stub, so nothing this script starts gets a user bus to reach
# the person's login items through.
for bus in ("DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"):
    os.environ.pop(bus, None)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else None


def fail(why):
    print(f"FAIL: {why}")
    sys.exit(1)


class Brain:
    """A throwaway brain: its own HOME for brain, BRAIN_HOME and stubbed system tools and open."""

    def __init__(self, root, build):
        self.root = root
        self.user = root / "user"
        self.vault = root / "vault"
        self.home = root / "brain-home"
        for d in (self.user, self.vault):
            d.mkdir(parents=True)
        self.extra = {
            "BRAIN_HOME": str(self.home),
            "BRAIN_LAUNCHCTL": str(root / "no-launchctl"),
            "BRAIN_SYSTEMCTL": str(root / "no-systemctl"),
            "BRAIN_OPEN": str(root / "no-open"),
        }
        self.exe = self.home / "data/bin/brain-current/brain"
        self.exe.parent.mkdir(parents=True)
        shutil.copy2(build, self.exe)

    def env(self, **more):
        env = dict(os.environ, HOME=str(self.user), **self.extra, **more)
        env.pop("ORT_DYLIB_PATH", None)
        env.pop("CLAUDE_CODE_SESSION_ID", None)
        return env

    def run(self, *args, **more):
        return subprocess.run(
            [str(self.exe), *args], env=self.env(**more), cwd=self.vault,
            check=True, capture_output=True, text=True,
        ).stdout

    def set_up(self):
        self.run("init", "--me", NAME, "--vault", str(self.vault))
        self.run("usage", "off")
        stub = self.root / "stub"
        stub.mkdir()
        (stub / "claude").write_text("#!/bin/sh\nexit 0\n")
        (stub / "claude").chmod(0o755)
        self.run("connect", "claude-code", PATH=f"{stub}:/usr/bin:/bin")
        self.plugin = self.home / "data/claude-plugin/brain"
        if not (self.plugin / "monitors/monitors.json").exists():
            fail("connect wrote no monitor into the plugin")
        out = subprocess.run(["claude", "plugin", "validate", str(self.plugin)],
                             capture_output=True, text=True)
        if "Validation passed" not in out.stdout + out.stderr:
            fail(f"claude plugin validate: {out.stdout}{out.stderr}")
        self.mcp = self.root / "mcp.json"
        self.mcp.write_text(json.dumps({"mcpServers": {"brain": {
            "command": str(self.exe),
            "args": ["mcp", "--door", "claude-code", "--as", NAME],
            "env": {"HOME": str(self.user), **self.extra},
        }}}))

    def post(self, text):
        self.run("room", "post", text, "--room", ROOM, "--as", "writer")

    def sessions(self):
        """Session ids with a follows file: each session that joined."""
        return sorted(p.stem for p in (self.home / "data/push").glob("*.json"))


class Session:
    """An interactive Claude Code session in a pty, reading only the scratch brain."""

    def __init__(self, brain, work, prompt):
        self.brain = brain
        self.work = work
        settings = json.dumps({"enabledPlugins": {"brain@brain": False}})
        argv = ["claude", "--model", "haiku", "--strict-mcp-config", "--mcp-config",
                str(brain.mcp), "--settings", settings, "--plugin-dir", str(brain.plugin),
                "--allowedTools", "Bash(sleep:*)", "--", prompt]
        env = dict(os.environ, **brain.extra)
        env.pop("CLAUDE_CODE_SESSION_ID", None)
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(work)
            os.execvpe("claude", argv, env)
        self.screen = ""
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        # Where the screen stood when Down was sent on the trust question, then whether Enter was.
        asked, trusted = None, False
        while True:
            try:
                chunk = os.read(self.fd, 65536).decode(errors="replace")
            except OSError:
                return
            if not chunk:
                return
            self.screen = (self.screen + chunk)[-20000:]
            # Claude Code places each word with a cursor move, so the words are matched bare.
            bare = "".join(re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", self.screen).split())
            if asked is None and "trustthisfolder" in bare:
                asked = len(bare)
                time.sleep(1)
                os.write(self.fd, b"\x1b[B")
            elif asked is not None and not trusted and "\u276fYes,Itrust" in bare[asked:]:
                trusted = True
                os.write(self.fd, b"\r")

    def type(self, text):
        os.write(self.fd, text.encode())
        time.sleep(0.3)
        os.write(self.fd, b"\r")

    def close(self):
        try:
            os.kill(self.pid, 15)
            os.waitpid(self.pid, 0)
        except OSError:
            pass


def config_dir():
    return Path(os.environ.get("CLAUDE_CONFIG_DIR", Path.home() / ".claude"))


def transcripts(work):
    folder = config_dir() / "projects" / str(work.resolve()).replace("/", "-").replace(".", "-")
    return sorted(folder.glob("*.jsonl")) if folder.exists() else []


def records(path):
    out = []
    for line in path.read_text(errors="replace").splitlines():
        try:
            out.append(json.loads(line))
        except ValueError:
            pass
    return out


def assistant_count(path):
    return sum(1 for r in records(path) if r.get("type") == "assistant")


def holding(work, token):
    """Transcripts in `work` that hold `token`."""
    return [p for p in transcripts(work) if token in p.read_text(errors="replace")]


def live_brains(root, build):
    """Commands under `root`'s process tree that run a brain other than `build`."""
    rows = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,command="],
                          capture_output=True, text=True).stdout.splitlines()
    kids, command = {}, {}
    for row in rows:
        pid, ppid, cmd = row.split(None, 2)
        kids.setdefault(int(ppid), []).append(int(pid))
        command[int(pid)] = cmd
    found, todo = [], [root]
    while todo:
        pid = todo.pop()
        cmd = command.get(pid, "")
        exe = cmd.split(" ", 1)[0].strip("'")
        if "brain" in Path(exe).name and Path(exe).resolve() != build.resolve():
            found.append(cmd)
        todo.extend(kids.get(pid, []))
    return found


def wait_for(check, within, every=0.05):
    end = time.monotonic() + within
    while time.monotonic() < end:
        got = check()
        if got:
            return got
        time.sleep(every)
    return None


def listener_alive(brain, session):
    out = subprocess.run(["pgrep", "-f", f"{brain.exe} listen"], capture_output=True, text=True)
    pids = out.stdout.split()
    return any(session in subprocess.run(["ps", "eww", "-o", "command=", "-p", p],
                                         capture_output=True, text=True).stdout for p in pids)


def idle_turns(transcript):
    """Assistant records once the session has settled: the count waits out a turn in flight."""
    last = None
    while True:
        n = assistant_count(transcript)
        if n == last:
            return n
        last = n
        time.sleep(5)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--brain", default=str(REPO / "target/debug/brain"))
    ap.add_argument("--idle", type=int, default=2400)
    ap.add_argument("--posts", type=int, default=10)
    a = ap.parse_args()
    before = digest(PLIST)
    root = Path(tempfile.mkdtemp(prefix="push-wake-"))
    brain = Brain(root, Path(a.brain))
    brain.set_up()
    print(f"scratch brain at {root}")
    work = root / "work"
    work.mkdir()
    join = (f"Call the brain tool room_join with room {ROOM}. Then stop and wait. Whenever an "
            "event with a post arrives, reply with only: GOT and the post's text. Use no other "
            "tools unless asked.")
    first = Session(brain, work, join)
    sessions = [first]
    misses = []
    try:
        ids = wait_for(brain.sessions, 120, 1)
        if not ids:
            fail(f"the session never joined; screen:\n{first.screen[-2000:]}")
        sid = ids[0]
        if not wait_for(lambda: listener_alive(brain, sid), 30, 1):
            fail("no listener runs for the session")
        if live := live_brains(first.pid, brain.exe):
            fail(f"the session runs a brain other than the branch build: {live}")
        transcript = wait_for(lambda: next((p for p in transcripts(work) if sid in p.name), None), 60, 1)
        if not transcript:
            fail("no transcript for the session")

        settled = idle_turns(transcript)
        print(f"idle window: {a.idle} s from {time.strftime('%H:%M:%S')}")
        time.sleep(a.idle)
        woke = assistant_count(transcript) - settled
        print(f"idle: {woke} assistant records in {a.idle} s (bar 0)")
        if woke:
            misses.append(f"{woke} assistant records while idle")
        if not listener_alive(brain, sid):
            misses.append("the listener was not alive at the end of the idle window")

        took = []
        for i in range(a.posts):
            time.sleep(random.uniform(5, 20))
            idle_turns(transcript)
            token = f"post-{i}-{random.randrange(10**9)}"
            size = transcript.stat().st_size
            t0 = time.monotonic()
            brain.post(token)
            if not wait_for(lambda: transcript.stat().st_size > size, 60):
                misses.append(f"{token} never reached the session")
                continue
            took.append(time.monotonic() - t0)
            if not wait_for(lambda: holding(work, token), 60):
                misses.append(f"{token} started a turn without its text")
        if took:
            med, worst = statistics.median(took), max(took)
            print(f"post to wake: median {med:.2f} s, worst {worst:.2f} s over {len(took)} (bars 2 and 5)")
            if med >= 2 or worst >= 5:
                misses.append(f"post to wake median {med:.2f} worst {worst:.2f}")

        idle_turns(transcript)
        first.type("Run the Bash command `sleep 20`, then reply DONE.")
        wait_for(lambda: "sleep 20" in transcript.read_text(errors="replace"), 60)
        token = f"midturn-{random.randrange(10**9)}"
        brain.post(token)
        # The turn ends with the reply DONE, which may carry the post's reply too: the post's
        # first record must come before the record of that reply.
        def reply_and_post():
            lines = transcript.read_text(errors="replace").splitlines()
            done = [i for i, x in enumerate(lines)
                    if '"type":"assistant"' in x.replace(" ", "") and "DONE" in x]
            post = [i for i, x in enumerate(lines) if token in x]
            return done and post and (done[-1], post[0])
        got = wait_for(reply_and_post, 120)
        if not got:
            misses.append("a post during a running turn did not reach the session")
        elif got[1] > got[0]:
            misses.append("a post during a running turn arrived only after the turn ended")
        else:
            print("mid-turn post: reached the session before its turn ended")

        idle_turns(transcript)
        first.type("/clear")
        time.sleep(5)
        token = f"cleared-{random.randrange(10**9)}"
        brain.post(token)
        if not wait_for(lambda: holding(work, token), 60):
            misses.append("a post after /clear did not arrive")
        else:
            print("post after /clear: arrived")

        second = Session(brain, work, join)
        sessions.append(second)
        both = wait_for(lambda: len(brain.sessions()) >= 2 and brain.sessions(), 120, 1)
        if not both:
            misses.append("the second session never joined")
        else:
            other = next(s for s in both if s != sid)
            time.sleep(10)
            token = f"successor-{random.randrange(10**9)}"
            brain.post(token)
            got = wait_for(lambda: holding(work, token), 60)
            time.sleep(10)
            got = holding(work, token)
            names = {p.stem for p in got}
            # After /clear the first session writes to a new transcript, so only the second
            # session's own may hold it.
            if names != {other}:
                misses.append(f"the takeover post reached {sorted(names)}, not only {other}")
            else:
                print("takeover: the next post reached only the second session")

        idle_turns(transcript)
        first.type("Ask me, with AskUserQuestion, whether to go on. Wait for my answer.")
        state = wait_for(lambda: next((s.get("status") for s in json.loads(subprocess.run(
            ["claude", "agents", "--json"], capture_output=True, text=True).stdout or "[]")
            if s.get("cwd") == str(work.resolve()) and s.get("status") == "waiting"), None),
            120, 3)
        print(f"waiting on the person: claude agents says {state!r}")
        if state != "waiting":
            misses.append("a session waiting on the person did not read waiting")
    finally:
        for s in sessions:
            s.close()
    if digest(PLIST) != before:
        misses.append("the LaunchAgent plist changed")
    for m in misses:
        print(f"MISS: {m}")
    print("PASS" if not misses else "FAIL")
    sys.exit(1 if misses else 0)


if __name__ == "__main__":
    main()
