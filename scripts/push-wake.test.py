#!/usr/bin/env python3
"""push-wake.py runs `init` from a scratch install, so what it starts must reach nothing of the
person's login items: each system's tool is a stub, and there is no user bus, which holds for a
release build too, one that reads no systemctl stub.

    scripts/push-wake.test.py
"""

import importlib.util
import os
import pathlib
import sys
import tempfile

sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve().parent
BUS = {"DBUS_SESSION_BUS_ADDRESS": "unix:path=/nowhere/bus", "XDG_RUNTIME_DIR": "/nowhere"}

os.environ.update(BUS)
spec = importlib.util.spec_from_file_location("push_wake", HERE / "push-wake.py")
push_wake = importlib.util.module_from_spec(spec)
spec.loader.exec_module(push_wake)

failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp).resolve()
    # A stand-in for brain that says what it was started with.
    build = root / "build"
    build.write_text("#!/bin/sh\nenv\n")
    build.chmod(0o755)
    brain = push_wake.Brain(root / "run", build)
    got = dict(line.split("=", 1) for line in brain.run("init").splitlines() if "=" in line)
    for name in ("BRAIN_LAUNCHCTL", "BRAIN_SYSTEMCTL"):
        stub = pathlib.Path(got.get(name, "/"))
        check(f"{name} is a stub of the run's own", root in stub.parents and not stub.exists(), got.get(name))
    for name in BUS:
        check(f"no {name}", name not in got, got.get(name))
        check(f"no {name} for a session", name not in os.environ, os.environ.get(name))

sys.exit(1 if failed else 0)
