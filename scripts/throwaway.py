#!/usr/bin/env python3
"""The throwaway home every live check starts brain in, and the check that keeps it one.

    scripts/throwaway.py <brain home> <user home> <command> [<argument>...]

A script in Python calls `env` for the environment to start brain with; one in shell runs brain
through this file. Either way brain gets a home folder, store and client config of its own, what
`confined` in crates/brain/tests/it/main.rs gives the tests. Nothing starts unless each of them is
inside the system's temporary folder.

A debug build also opens no window, app or browser of whoever runs it. A released brain can: only a
debug build reads BRAIN_OPEN, BRAIN_BROWSER, BRAIN_CLIPBOARD, BRAIN_TEST_DIALOG and BRAIN_OSASCRIPT. Any build reads
BRAIN_LAUNCHCTL, BRAIN_AGY and BRAIN_APPLICATIONS.

The check is here, and not only in brain, because a live check may start a released brain. A debug
build looks again for itself (crates/brain-platform/src/throwaway.rs), by the folder named in MARK.
"""

import os
import pathlib
import sys
import tempfile

# The system's temporary folder, the one folder brain may use.
MARK = "BRAIN_TEST_TEMP"
CLIENTS = ("CODEX_HOME", "CLAUDE_CONFIG_DIR")
# What a Claude Code or a Codex running the check would hand on.
DROPPED = (*CLIENTS, "CLAUDE_CODE_SESSION_ID", "XDG_CONFIG_HOME", "XDG_DATA_HOME")


def account_home():
    """The home folder of whoever runs this, whatever HOME says, or None where the system cannot be
    asked: Windows, or an account with no entry."""
    try:
        import pwd
        return pathlib.Path(pwd.getpwuid(os.getuid()).pw_dir)
    except (ImportError, KeyError):
        return None


def inside(path, folder):
    """Whether `path` lies strictly inside `folder`, links followed. The disk says which folder is
    which, so a name it takes in any case counts in any case."""
    return any(p.exists() and p.samefile(folder) for p in pathlib.Path(path).resolve().parents)


def temp():
    """The system's temporary folder, or an exit when it is the root of a disk or a home folder."""
    folder = pathlib.Path(tempfile.gettempdir()).resolve()
    own = account_home()
    homes = [home for home in (own, pathlib.Path.home()) if home and home.exists()]
    if (folder.parent == folder or any(folder.samefile(home) for home in homes)
            or (own and inside(own, folder))):
        sys.exit(f"refusing to start brain in a live check: the temporary folder {folder} is the root of "
                 "a disk, or is or holds your own home folder: set TMPDIR to another")
    return folder


def refusal(env):
    """Why brain must not start with `env`, or None."""
    folder = temp()
    own = env.get("BRAIN_HOME")
    kept = [("HOME", env.get("HOME")), ("USERPROFILE", env.get("USERPROFILE"))]
    kept += [("BRAIN_HOME", own and pathlib.Path(own, part)) for part in ("", "data", "config")]
    kept += [(name, env[name]) for name in CLIENTS if env.get(name)]
    for name, path in kept:
        if not path or not inside(path, folder):
            return f"set {name} to a folder in the temporary folder {folder}, not {path or 'to nothing'}"
    return None


def check(env):
    """`env`, or an exit that says what to set."""
    why = refusal(env)
    if why:
        sys.exit(f"refusing to start brain in a live check: {why}")
    return env


def settings(brain_home, user):
    """What makes a brain a throwaway one, over any environment."""
    user = pathlib.Path(user)
    return {
        MARK: str(temp()),
        "HOME": str(user),
        "USERPROFILE": str(user),
        "BRAIN_HOME": str(brain_home),
        "BRAIN_LAUNCHCTL": str(user / "no-launchctl"),
        "BRAIN_OPEN": str(user / "no-open"),
        "BRAIN_BROWSER": str(user / "no-browser"),
        "BRAIN_CLIPBOARD": str(user / "no-clipboard"),
        "BRAIN_AGY": str(user / "no-agy"),
        "BRAIN_APPLICATIONS": str(user / "no-apps"),
        "BRAIN_OSASCRIPT": str(user / "no-osascript"),
        "BRAIN_TEST_DIALOG": "",
    }


def env(brain_home, user):
    """The environment to start brain with, checked. `user` is made when it is not there."""
    kept = {k: v for k, v in os.environ.items()
            if not k.startswith(("BRAIN", "ORT_", "LL_")) and k not in DROPPED}
    made = check({**kept, **settings(brain_home, user)})
    pathlib.Path(user).mkdir(parents=True, exist_ok=True)
    return made


if __name__ == "__main__":
    if len(sys.argv) < 4:
        sys.exit("usage: throwaway.py <brain home> <user home> <command> [<argument>...]")
    os.execvpe(sys.argv[3], sys.argv[3:], env(sys.argv[1], sys.argv[2]))
