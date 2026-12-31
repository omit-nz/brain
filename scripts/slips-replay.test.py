#!/usr/bin/env python3
"""slips-replay.py against the built brain: the fixture passes every proof, --week counts a week
copied from a brain, --cases replays a case, and data that is no copy in the temporary folder is
refused.

    scripts/slips-replay.test.py [<brain binary>]

The binary is target/debug/brain unless given. Every run has a scratch HOME.
"""

import json
import os
import pathlib
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone

HERE = pathlib.Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import throwaway  # noqa: E402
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


def replay(user, *args, **more):
    done = subprocess.run([sys.executable, "-I", str(SCRIPT), "--binary", BINARY, *args],
                          env={**scratch_env(user), **more}, capture_output=True, text=True, timeout=600)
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
    env = throwaway.env(home, user)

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

    # carol watched a room nobody made, so brain knows where carol reads and cannot copy there.
    brain(now - timedelta(minutes=175), "room", "new", "--room", "lane-carol", "--as", "carol")
    failed_copy = brain(now - timedelta(minutes=170), "room", "post", "--room", "lane-bo", "--as",
                        "bo", "For carol: yours.")
    check("the ask for carol could not be copied", "not copied to lane-carol" in failed_copy,
          failed_copy)

    code, said = replay(user, "--week", "--rooms", str(vault / "rooms"), "--data",
                        str(home / "data"), "--me", "sam")
    check("--week counts what delivery would copy, never to the person's own name nor a failed copy",
          "by the reader files alone: copied 2, refused 0\n" in said, said)
    check("--week counts the unshown asks as posted where their addressee does not read",
          code == 0 and "asks not shown by the end of the week: 2\n" in said
          and "posted where the addressee does not read: 2\n" in said, said)
    check("--week says what its counts stand on",
          "reader stamps: 4\n" in said and "posts opening For in the week: 4\n" in said, said)

    code, said = replay(user, "--week", "--rooms", str(vault / "rooms"), "--data",
                        str(home / "data"))
    check("--week needs the person's name", code != 0 and "--week needs" in said, said)

    # The shape a 0.8.0 install leaves: lock files and no read stamps.
    home = root / "locks-home"
    vault = root / "locks-vault"
    vault.mkdir()
    env["BRAIN_HOME"] = str(home)
    brain(None, "init", "--me", "replay", "--vault", str(vault))
    brain(None, "usage", "off")

    def ago(minutes):
        return now - timedelta(minutes=minutes)

    def post(minutes, room, author, text):
        brain(ago(minutes), "room", "post", "--room", room, "--as", author, text)

    # ana posts under a session id and reads under the plain name, and eve reads a room that holds
    # no post.
    post(240, "lane-ana", "ana [a1b2c3]", "up")
    (vault / "rooms/lane-eve").mkdir()
    post(230, "lane-bo", "bo", "up")
    for minutes, room, reader in ((200, "lane-bo", "bo"), (190, "lane-ana", "ana"),
                                  (190, "lane-eve", "eve")):
        brain(ago(minutes), "room", "new", "--room", room, "--as", reader)
    post(180, "lane-bo", "dee", "For ana: the export is in.")
    post(150, "lane-bo", "dee", "For ana and bo: both of you.")
    post(100, "lane-bo", "dee", "For eve: look.")
    post(80, "lane-bo", "dee", "For ana: the second job.")
    (vault / "rooms/lane-bo/notes.md").write_text("For ana: a note, not a post.\n")
    for read in (home / "data/room-readers").glob("*.read"):
        read.unlink()

    code, said = replay(user, "--week", "--rooms", str(vault / "rooms"), "--data",
                        str(home / "data"), "--me", "sam")
    check("on lock files alone, --week counts the posts delivery copies",
          code == 0 and "posts opening For in the week: 4\n" in said
          and "by the reader files alone: copied 4, refused 0\n" in said, said)
    check("--week estimates refusals from when each reader last posted, listing their titles",
          "as if each reader read when it posted: copied 3, refused 1\n" in said
          and "    refused in lane-bo: For ana: the second job.\n" in said, said)
    check("--week counts an unshown ask as reached only for the addressee its copy reaches",
          "  of the 3 asks not shown above, copied to a room the addressee reads: 2\n" in said,
          said)

    code, said = replay(user, "--week", "--rooms", str(vault / "rooms"), "--data",
                        str(home), "--me", "sam")
    check("a data folder with no reader files is refused, never counted as a quiet week",
          code != 0 and "holds no reader files" in said, said)
    code, said = replay(user, "--week", "--rooms", str(vault), "--data", str(home / "data"),
                        "--me", "sam")
    check("a rooms folder with no posts is refused too",
          code != 0 and "holds no room posts" in said, said)

    # dan's only read is days old and dan never posts.
    home = root / "stale-home"
    vault = root / "stale-vault"
    vault.mkdir()
    env["BRAIN_HOME"] = str(home)
    brain(None, "init", "--me", "replay", "--vault", str(vault))
    brain(None, "usage", "off")
    post(200, "lane-dan", "bo", "up")
    post(170, "lane-bo", "bo", "For dan: are you there?")
    brain(now - timedelta(days=3), "room", "new", "--room", "lane-dan", "--as", "dan")
    code, said = replay(user, "--week", "--rooms", str(vault / "rooms"), "--data",
                        str(home / "data"), "--me", "sam")
    check("a refusal the reader files alone make is listed by title",
          "by the reader files alone: copied 0, refused 1\n    refused in lane-bo: "
          "For dan: are you there?\n" in said, said)
    check("the estimate leaves the read stamps out",
          "as if each reader read when it posted: copied 1, refused 0\n" in said, said)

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

    # The folders of whoever runs it are beside the temporary one, wherever their brain keeps its own.
    scratch = root / "scratch"
    scratch.mkdir()
    data, link = root / "xdg/brain", scratch / "link"
    data.mkdir(parents=True)
    link.symlink_to(data)
    good = scratch / "copy"
    good.mkdir()
    named = {"TMPDIR": str(scratch), "XDG_DATA_HOME": str(root / "xdg")}
    for name, rooms, given in (("--data", good, data), ("--data through a link", good, link),
                               ("--rooms", data, good)):
        code, said = replay(user, "--week", "--rooms", str(rooms), "--data", str(given), "--me", "sam",
                            **named)
        check(f"a {name} outside the temporary folder is refused",
              code != 0 and "is not in the temporary folder" in said, said)

sys.exit(1 if failed else 0)
