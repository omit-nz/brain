#!/usr/bin/env python3
"""Post-to-wake latency and idle cost of a room watcher, on a throwaway brain.

    scripts/room-wake.py [--brain PATH] [--posts N] [--idle SECONDS] poll|watch

poll is the watcher sessions run today: `brain room new` every 30 seconds, exiting on a post,
started again at once (a session's re-arm gap is not counted, so poll's figures are its best
case). watch is `brain room watch`, one process that prints a line a post and never exits.

Each post is written by `brain room post` at a random gap of 1 to 40 seconds; its latency is
from just before the post command starts to the moment its line reaches the harness. The idle
cost is the CPU every process the watcher started used over --idle seconds with no post.

Everything runs under a scratch HOME and BRAIN_HOME with launchd stubbed, so nothing of the
person's brain, rooms or login items is read or changed; the script checks the login item's
bytes before and after.
"""

import argparse
import hashlib
import os
import queue
import random
import resource
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOM = "wake"
READER = "reader"
WRITER = "writer"
POLL_SECONDS = 30
TURNS = None
PLIST = Path.home() / "Library/LaunchAgents/nz.omit.brain.plist"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else None


def scratch_env(root):
    user = root / "user"
    vault = root / "vault"
    for d in (user, vault):
        d.mkdir(parents=True)
    env = dict(os.environ)
    env.update(
        HOME=str(user),
        BRAIN_HOME=str(root / "brain-home"),
        BRAIN_LAUNCHCTL=str(root / "no-launchctl"),
        BRAIN_OPEN=str(root / "no-open"),
    )
    env.pop("ORT_DYLIB_PATH", None)
    return env, vault


def watcher_command(brain, mode):
    if mode == "watch":
        return [brain, "room", "watch", "--room", ROOM, "--as", READER]
    # chief-inbox-watch.sh as sessions run it, against the scratch room.
    # Each turn of the loop adds a byte to $1, so the processes it starts are counted.
    script = (
        "while :; do "
        'printf x >> "$1"; '
        f'out=$("$0" room new --room {ROOM} --as {READER} | grep -v "^nothing new"); '
        '[ -n "$out" ] && { printf "%s\\n" "$out"; exit 0; }; '
        f"sleep {POLL_SECONDS}; done"
    )
    return ["sh", "-c", script, brain, str(TURNS)]


def run_watcher(cmd, mode, env, vault, lines, stop):
    """Runs `cmd` and puts (arrival time, line) on `lines`; starts it again when it exits, as a
    session re-arms its watcher, until `stop` is set."""
    while not stop.is_set():
        p = subprocess.Popen(cmd, env=env, cwd=vault, stdout=subprocess.PIPE, text=True)
        run_watcher.current = p
        for line in p.stdout:
            lines.put((time.monotonic(), line))
        p.wait()
        # watch never exits on its own: one that does has failed, and the run fails with it.
        if mode == "watch" and not stop.is_set():
            lines.put((time.monotonic(), None))
            return


def latencies(brain, env, vault, mode, posts):
    lines = queue.Queue()
    stop = threading.Event()
    t = threading.Thread(
        target=run_watcher, args=(watcher_command(brain, mode), mode, env, vault, lines, stop), daemon=True
    )
    t.start()
    time.sleep(2)
    out = []
    for i in range(posts):
        time.sleep(random.uniform(1, 40))
        token = f"wake-{i}-{random.randrange(10**9)}"
        sent = time.monotonic()
        subprocess.run(
            [brain, "room", "post", "--room", ROOM, "--as", WRITER, token],
            env=env, cwd=vault, check=True, stdout=subprocess.DEVNULL,
        )
        while True:
            at, line = lines.get(timeout=POLL_SECONDS * 3)
            if line is None:
                sys.exit(f"the watch exited at post {i + 1}")
            if token in line:
                out.append(at - sent)
                print(f"post {i + 1}/{posts}: {at - sent:.3f} s", flush=True)
                break
    stop.set()
    run_watcher.current.terminate()
    run_watcher.current.wait()
    return out


def cpu_of_children():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


def idle_cost(brain, env, vault, mode, seconds):
    TURNS.write_bytes(b"")
    before = cpu_of_children()
    p = subprocess.Popen(
        watcher_command(brain, mode), env=env, cwd=vault, stdout=subprocess.DEVNULL
    )
    # The watch's own children, sampled every second: a poll turn's are counted by the loop
    # itself, since they live shorter than a sample. The sampler's pgrep runs are children too,
    # so their CPU is taken back out.
    children = set()
    sampling = 0.0
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        time.sleep(1)
        start = cpu_of_children()
        found = subprocess.run(["pgrep", "-P", str(p.pid)], capture_output=True, text=True)
        sampling += cpu_of_children() - start
        children.update(found.stdout.split())
    if p.poll() is not None:
        sys.exit(f"the {mode} watcher exited during the idle window")
    p.terminate()
    p.wait()
    cpu = cpu_of_children() - before - sampling
    # A poll turn starts a subshell, brain, grep and sleep.
    procs = len(TURNS.read_bytes()) * 4 if mode == "poll" else len(children)
    return cpu * 3600 / seconds, procs * 3600 / seconds


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["poll", "watch"])
    ap.add_argument("--brain", default=shutil.which("brain"))
    ap.add_argument("--posts", type=int, default=20)
    ap.add_argument("--idle", type=int, default=600)
    a = ap.parse_args()
    brain = str(Path(a.brain).resolve())
    plist = digest(PLIST)
    with tempfile.TemporaryDirectory() as tmp:
        global TURNS
        TURNS = Path(tmp) / "turns"
        TURNS.write_bytes(b"")
        env, vault = scratch_env(Path(tmp))
        subprocess.run(
            [brain, "init", "--me", WRITER], env=env, cwd=vault, check=True,
            stdout=subprocess.DEVNULL,
        )
        # The first post makes the room; the reader starts with nothing new.
        subprocess.run(
            [brain, "room", "post", "--room", ROOM, "--as", WRITER, "open"],
            env=env, cwd=vault, check=True, stdout=subprocess.DEVNULL,
        )
        subprocess.run(
            [brain, "room", "new", "--room", ROOM, "--as", READER],
            env=env, cwd=vault, check=True, stdout=subprocess.DEVNULL,
        )
        lat = latencies(brain, env, vault, a.mode, a.posts) if a.posts else []
        idle = idle_cost(brain, env, vault, a.mode, a.idle) if a.idle else None
    if digest(PLIST) != plist:
        sys.exit(f"the login item {PLIST} changed during the run")
    lat.sort()
    print(f"\n{a.mode}, {len(lat)} posts, {brain}")
    if lat:
        print(f"post-to-wake median {statistics.median(lat):.3f} s, worst {lat[-1]:.3f} s")
    if idle is not None:
        cpu, procs = idle
        print(f"idle hour: {cpu:.2f} CPU seconds, {procs:.0f} processes started by a timer")


if __name__ == "__main__":
    main()
