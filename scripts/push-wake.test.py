#!/usr/bin/env python3
"""push-wake.py with no token to sign in with starts nothing and makes no folder."""

import os
import pathlib
import subprocess
import sys
import tempfile

SCRIPT = pathlib.Path(__file__).resolve().parent / "push-wake.py"

failed = 0
for token in (None, ""):
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        scratch = root / "scratch"
        scratch.mkdir()
        env = {k: v for k, v in os.environ.items() if k != "CLAUDE_CODE_OAUTH_TOKEN"}
        env.update({"HOME": str(root), "TMPDIR": str(scratch)})
        if token is not None:
            env["CLAUDE_CODE_OAUTH_TOKEN"] = token
        # With the check gone it stops at a build that is not there, before any session.
        done = subprocess.run([sys.executable, "-I", str(SCRIPT), "--brain", str(root / "no-brain")],
                              env=env, capture_output=True, text=True)
        left = [str(p) for p in scratch.iterdir()]
    said = "refusing to start" in done.stderr and "CLAUDE_CODE_OAUTH_TOKEN" in done.stderr
    for name, ok in (("is refused, saying what to set", done.returncode == 1 and said),
                     ("makes no temporary folder", not left)):
        print(("ok   " if ok else "FAIL ") + f"a run with {'no' if token is None else 'an empty'} token {name}")
        if not ok:
            print(done.returncode, done.stderr, left)
            failed += 1
sys.exit(1 if failed else 0)
