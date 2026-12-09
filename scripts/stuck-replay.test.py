#!/usr/bin/env python3
"""stuck-replay.py against the built brain: the fixtures pass through the binary, a case raised
under another reason fails, a malformed case line is named, and the real data folder is refused.

    scripts/stuck-replay.test.py [<brain binary>]

The binary is target/debug/brain unless given. Every run has a scratch HOME.
"""

import json
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "stuck-replay.py"
FIXTURES = HERE.parent / "crates/brain/tests/fixtures/stuck"
BINARY = str(pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else HERE.parent / "target/debug/brain")
             .resolve())

failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


def scratch_env(user, **more):
    keep = {k: v for k, v in os.environ.items()
            if not k.startswith(("BRAIN", "ORT_", "LL_", "XDG_"))}
    ort = {k: v for k, v in os.environ.items() if k.startswith("ORT_")}
    return {**keep, **ort, "HOME": str(user), "USERPROFILE": str(user), **more}


def replay(user, *args, **env):
    done = subprocess.run([sys.executable, "-I", str(SCRIPT), "--binary", BINARY, *args],
                          env=scratch_env(user, **env), capture_output=True, text=True,
                          timeout=900)
    return done.returncode, done.stdout + done.stderr


def case_count():
    return sum(len(json.loads(f.read_text())) for f in FIXTURES.glob("*.json"))


# One OwnerStopped case, expected under the right reason, and the same under the wrong one.
CASE = {
    "id": "pr-12",
    "keys": ["pr:12"],
    "events": [{"at": 0, "put": {"key": "pr:12", "source": "github", "open": True,
                                 "next": "owner", "owner": "session:ana", "names": ["pr-12"]}}],
    "expected": {"reason": "OwnerStopped", "at": "2026-12-01T02:00:00Z"},
}

with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp).resolve()
    user = root / "user"
    user.mkdir()

    code, said = replay(user)
    lines = said.splitlines()
    first = sum(l.startswith("ok   ") and l.endswith("variant 1") for l in lines)
    crash = sum(l.startswith("ok   ") and l.endswith("variant 8") for l in lines)
    check("the fixtures pass through the binary, variant 1 for every case",
          code == 0 and "FAIL" not in said and first == case_count(), said)
    check("variant 8 runs for the rows a session hears, in every domain",
          crash >= len(list(FIXTURES.glob("*.json"))), said)

    cases = root / "cases.jsonl"
    cases.write_text(json.dumps(CASE) + "\n")
    code, said = replay(user, "--cases", str(cases))
    check("a case raised under its reason passes", code == 0 and "ok   pr-12" in said, said)

    wrong = {**CASE, "expected": {**CASE["expected"], "reason": "SetToMove"}}
    cases.write_text(json.dumps(wrong) + "\n")
    code, said = replay(user, "--cases", str(cases))
    check("a case raised under another reason fails",
          code == 1 and "FAIL pr-12" in said and "OwnerStopped" in said, said)

    cases.write_text(json.dumps(CASE) + "\n{not json\n" + json.dumps(CASE) + "\n")
    code, said = replay(user, "--cases", str(cases))
    check("a malformed case line is named and fails, and no case counts as passed",
          code == 1 and "line 2" in said and "ok   " not in said, said)

    cases.write_text(json.dumps({**CASE, "expected": {"reason": "Nope", "at": "x"}}) + "\n")
    code, said = replay(user, "--cases", str(cases))
    check("an unknown reason is named and fails", code == 1 and "line 1" in said, said)

    bad = {**CASE, "events": [{"at": 0, "bogus": {}}]}
    cases.write_text(json.dumps(CASE) + "\n" + json.dumps(bad) + "\n")
    code, said = replay(user, "--cases", str(cases))
    check("a case with an unknown event kind is named by line and fails, with no traceback",
          code == 1 and "line 2" in said and "Traceback" not in said and "ok   " not in said, said)

    refused = {**CASE, "events": [{"at": 0, "put": {"key": "pr:12", "bogus": 1}}]}
    cases.write_text(json.dumps(refused) + "\n")
    code, said = replay(user, "--cases", str(cases))
    check("an event the binary refuses is named by line and fails, with no traceback",
          code == 1 and "line 1" in said and "Traceback" not in said, said)

    real = root / "real"
    (real / "data").mkdir(parents=True)
    inside = real / "data/cases.jsonl"
    inside.write_text(json.dumps(CASE) + "\n")
    code, said = replay(user, "--cases", str(inside), BRAIN_HOME=str(real))
    check("a cases file inside the real data folder is refused",
          code != 0 and "inside brain's real data folder" in said, said)

sys.exit(1 if failed else 0)
