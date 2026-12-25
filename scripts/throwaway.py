#!/usr/bin/env python3
"""The throwaway home every live check starts brain in, and the check that refuses the real one.

    scripts/throwaway.py <brain home> <user home> <command> [<argument>...]

A script in Python calls `env` for the environment to start brain with; one in shell runs brain
through this file. Either way brain gets a home folder, store and client config of its own, no
launchd, no window and no app of whoever runs it: what `confined` in crates/brain/tests/it/main.rs
gives the tests. Nothing starts when a folder it is given is the person's own.

The check is here, and not only in brain, because a live check may start a released brain. A debug
build looks again for itself (crates/brain-platform/src/throwaway.rs), by the folders named in MARK.
"""

import os
import pathlib
import sys

# The folders of whoever runs the check, one a line, their home first.
MARK = "BRAIN_TEST_REAL"
# Each client's variable for its config folder, and the folder in the home it uses without one.
# crates/brain-platform/src/throwaway.rs holds the same list, and a repo rule compares the two.
CLIENTS = {"CODEX_HOME": ".codex", "CLAUDE_CONFIG_DIR": ".claude"}
# What a Claude Code or a Codex running the check would hand on.
DROPPED = (*CLIENTS, "CLAUDE_CODE_SESSION_ID", "XDG_CONFIG_HOME", "XDG_DATA_HOME")


def real():
    """The home of whoever runs this, then the folders their brain and their clients keep."""
    if os.environ.get(MARK):
        return [pathlib.Path(p) for p in os.environ[MARK].split("\n")]
    home = pathlib.Path.home()
    if sys.platform == "darwin":
        folders, variables, under = ["Library/Application Support/nz.omit.brain"], (), ""
    elif os.name == "nt":
        folders = ["AppData/Local/omit/brain", "AppData/Roaming/omit/brain"]
        variables, under = ("LOCALAPPDATA", "APPDATA"), "omit/brain"
    else:
        folders = [".local/share/brain", ".config/brain"]
        variables, under = ("XDG_DATA_HOME", "XDG_CONFIG_HOME"), "brain"
    # The folder in the home is the person's whatever this run was pointed at.
    stores = [home / folder for folder in folders]
    stores += [pathlib.Path(os.environ[name], under) for name in variables if os.environ.get(name)]
    if os.environ.get("BRAIN_HOME"):
        own = pathlib.Path(os.environ["BRAIN_HOME"])
        stores += [own / "data", own / "config"]
    # The folder in the home is the person's whatever this run was pointed at.
    clients = [home / folder for folder in CLIENTS.values()]
    clients += [pathlib.Path(os.environ[name]) for name in CLIENTS if os.environ.get(name)]
    return [home, *stores, *clients]


def refusal(env):
    """Why brain must not start with `env`, or None."""
    home, *kept = [p.resolve() for p in real()]

    def inside(path):
        path = pathlib.Path(path).resolve()
        return any(path == k or k in path.parents for k in kept)

    for name in ("HOME", "USERPROFILE"):
        if not env.get(name) or pathlib.Path(env[name]).resolve() == home:
            return f"{name} would be your own home folder: set {name} to an empty temporary folder"
    own = env.get("BRAIN_HOME")
    if own and pathlib.Path(own).resolve() == home:
        return "brain would keep its store in your own home folder: set BRAIN_HOME to an empty temporary folder"
    if not own or any(inside(p) for p in (own, pathlib.Path(own, "data"), pathlib.Path(own, "config"))):
        return "brain would open your own store: set BRAIN_HOME to an empty temporary folder"
    for name in CLIENTS:
        if env.get(name) and inside(env[name]):
            return f"{name} is your own client's config: unset it, or set it to an empty temporary folder"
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
        MARK: "\n".join(str(p) for p in real()),
        "HOME": str(user),
        "USERPROFILE": str(user),
        "BRAIN_HOME": str(brain_home),
        "BRAIN_LAUNCHCTL": str(user / "no-launchctl"),
        "BRAIN_OPEN": str(user / "no-open"),
        "BRAIN_AGY": str(user / "no-agy"),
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
