#!/usr/bin/env python3
"""slips-replay.py against the built brain: the fixture passes every proof, --week counts a week
copied from a brain, --cases replays a case, and the real data folder is refused.

    scripts/slips-replay.test.py [<brain binary>]

The binary is target/debug/brain unless given. Every run has a scratch HOME, so the real data
folder it refuses is the scratch one's.
"""

import json
import os
import pathlib
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "slips-replay.py"
BINARY = str(pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else HERE.parent / "target/debug/brain")
             .resolve())

failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


def scratch_env(user):
    keep = {k: v for k, v in os.environ.items()
            if not k.startswith(("BRAIN", "ORT_", "LL_", "XDG_"))}
    return {**keep, "HOME": str(user), "USERPROFILE": str(user)}


def replay(user, *args):
    done = subprocess.run([sys.executable, "-I", str(SCRIPT), "--binary", BINARY, *args],
                          env=scratch_env(user), capture_output=True, text=True, timeout=600)
    return done.returncode, done.stdout + done.stderr


def stamp(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp).resolve()
    user = root / "user"
    user.mkdir()

    code, said = replay(user)
    check("the fixture passes every proof", code == 0 and "FAIL" not in said, said)
    check("it says both copies and both slips",
          "copied 2\n" in said and "slips 2\n" in said and "refused 2\n" in said, said)

    # A brain of its own, with one ask three hours old, copied to a room ana never read again.
    home = root / "brain-home"
    vault = root / "vault"
    vault.mkdir()
    env = {**scratch_env(user), "BRAIN_HOME": str(home),
           "BRAIN_LAUNCHCTL": str(user / "no-launchctl"), "BRAIN_OPEN": str(user / "no-open")}

    def brain(now, *args):
        clock = ["--now", stamp(now)] if now else []
        return subprocess.run([BINARY, *clock, *args], env=env, capture_output=True, text=True,
                              check=True).stdout

    now = datetime.now(timezone.utc)
    brain(None, "init", "--me", "replay", "--vault", str(vault))
    brain(None, "usage", "off")
    # ana read lane-bo days ago and left it, so lane-bo is not a room it reads.
    brain(now - timedelta(days=3), "room", "post", "--room", "lane-bo", "--as", "ana", "up")
    brain(now - timedelta(days=3), "room", "new", "--room", "lane-bo", "--as", "ana")
    brain(now - timedelta(hours=4), "room", "post", "--room", "lane-ana", "--as", "ana", "up")
    brain(now - timedelta(hours=4), "room", "new", "--room", "lane-ana", "--as", "ana")
    # ana reads again but posts nothing, so only a read time says ana was there for the second ask.
    brain(now - timedelta(minutes=190), "room", "new", "--room", "lane-ana", "--as", "ana")
    posted = brain(now - timedelta(hours=3), "room", "post", "--room", "lane-bo", "--as", "bo",
                   "For ana: the export is in.")
    check("the ask was copied", "copied to lane-ana" in posted, posted)
    brain(now - timedelta(minutes=80), "room", "post", "--room", "lane-bo", "--as", "bo",
          "For ana: the second job.")
    # The person's own name is never an addressee, though a session once read under it.
    brain(now - timedelta(minutes=55), "room", "new", "--room", "lane-ana", "--as", "sam")
    brain(now - timedelta(minutes=50), "room", "post", "--room", "lane-bo", "--as", "bo",
          "For Sam: yours to decide.")

    code, said = replay(user, "--week", "--rooms", str(vault / "rooms"), "--data",
                        str(home / "data"), "--me", "sam")
    check("--week counts what delivery would copy on the reader files alone",
          "by the reader files alone: copied 2, refused 0\n" in said, said)
    check("--week estimates refusals from when each reader last posted, listing their titles",
          "as if each reader read when it posted: copied 1, refused 1\n" in said
          and "  refused in lane-bo: For ana: the second job.\n" in said, said)
    check("--week says how many of the unshown asks delivery reaches",
          "  of the 1 asks not shown above, in a post it copies: 1\n" in said, said)
    check("--week counts the unshown ask as posted where ana does not read",
          code == 0 and "asks not shown by the end of the week: 1\n" in said
          and "posted where the addressee does not read: 1\n" in said, said)
    check("--week says what its counts stand on",
          "reader stamps: 3\n" in said and "posts opening For in the week: 3\n" in said, said)

    case = {"slip": "s/1", "kind": "unshown",
            "ask": {"room": "lane-bo", "author": "bo", "posted": "2026-12-06T05:13:42Z",
                    "title": "Export ready", "first": "For ana, from bo: the export is in."},
            "readers": [{"room": "lane-ana", "reader": "ana", "last": "2026-12-06T04:44:29Z"}]}
    cases = root / "cases.jsonl"
    cases.write_text(json.dumps(case) + "\n")
    code, said = replay(user, "--cases", str(cases))
    check("--cases posts the ask again and says where it went",
          code == 0 and "case s/1: copied to lane-ana" in said, said)

    # Without --binary it runs the brain cargo says it built, not target/debug/brain.
    tools = root / "tools"
    tools.mkdir()
    ran = root / "ran"
    built = tools / "brain-built"
    built.write_text(f"#!/bin/sh\ntouch '{ran}'\nexec '{BINARY}' \"$@\"\n")
    artifact = {"reason": "compiler-artifact", "target": {"name": "brain"},
                "executable": str(built)}
    (tools / "cargo").write_text(f"#!/bin/sh\necho '{json.dumps(artifact)}'\n")
    for tool in (built, tools / "cargo"):
        tool.chmod(0o755)
    env = {**scratch_env(user), "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}"}
    done = subprocess.run([sys.executable, "-I", str(SCRIPT)], env=env, capture_output=True,
                          text=True, timeout=600)
    check("without --binary it runs the brain cargo built",
          done.returncode == 0 and ran.exists(), done.stdout + done.stderr)

    if sys.platform == "darwin":
        real = user / "Library/Application Support/nz.omit.brain"
    else:
        real = user / ".local/share/brain"
    code, said = replay(user, "--week", "--rooms", str(vault / "rooms"), "--data",
                        str(real / "room-readers"))
    check("a data folder inside the real one is refused",
          code != 0 and "inside brain's real data folder" in said, said)

sys.exit(1 if failed else 0)
