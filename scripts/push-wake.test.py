#!/usr/bin/env python3
"""push-wake.py starts nothing and leaves no folder when it has no token to sign in with, or when the
temporary folder or the brain it is given is not a throwaway one."""

import importlib.util
import os
import pathlib
import subprocess
import sys
import tempfile
from unittest import mock

SCRIPT = pathlib.Path(__file__).resolve().parent / "push-wake.py"

failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name)
    if not ok:
        print(said)
        failed += 1


# The home folder as the temporary folder is refused.
for name, token, home, says in (
    ("no token", None, ".", "CLAUDE_CODE_OAUTH_TOKEN"),
    ("an empty token", "", ".", "CLAUDE_CODE_OAUTH_TOKEN"),
    ("the home folder as the temporary folder", "none", "scratch", "set TMPDIR"),
):
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        scratch = root / "scratch"
        scratch.mkdir()
        env = {k: v for k, v in os.environ.items() if k != "CLAUDE_CODE_OAUTH_TOKEN"}
        env.update({"HOME": str(root / home), "TMPDIR": str(scratch)})
        if token is not None:
            env["CLAUDE_CODE_OAUTH_TOKEN"] = token
        # With the check gone it stops at a build that is not there, before any session.
        done = subprocess.run([sys.executable, "-I", str(SCRIPT), "--brain", str(root / "no-brain")],
                              env=env, capture_output=True, text=True)
        left = [str(p) for p in scratch.iterdir()]
    check(f"a run with {name} is refused, saying what to set",
          done.returncode == 1 and "refusing to start" in done.stderr and says in done.stderr,
          f"{done.returncode} {done.stderr}")
    check(f"a run with {name} makes no temporary folder", not left, left)

spec = importlib.util.spec_from_file_location("push_wake", SCRIPT)
push_wake = importlib.util.module_from_spec(spec)
sys.dont_write_bytecode = True
spec.loader.exec_module(push_wake)
with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp)
    scratch, beside = root / "scratch", root / "beside"
    scratch.mkdir()
    with mock.patch.object(tempfile, "tempdir", str(scratch)):
        try:
            push_wake.Brain(beside, root / "no-brain")
            said = "let through"
        except SystemExit as e:
            said = str(e)
    check("a brain outside the temporary folder is refused, with no vault made",
          "set HOME" in said and not beside.exists(), f"{said} {list(root.rglob('*'))}")
sys.exit(1 if failed else 0)
