#!/usr/bin/env python3
"""Rehearses the chat surfaces of stuck work with real headless Claude Code sessions (haiku).

Usage: scripts/stuck-chat.py [--brain PATH] [--stall N] [--none N] [--job N]

It sets up a throwaway brain from the given build (the debug build unless named), writes brain's
Claude Code plugin with `brain connect claude-code` against a stub `claude`, and runs `claude -p`
turns that load only that plugin and the branch build's MCP server, the scratch BRAIN_HOME in
their environment. The live data folder is never opened. Run by hand: Claude Code is not in CI.

Each run is one session of three turns fed over stream-json (so its session start fires once, as
in a chat), then a second session. With a stall made due after the
first turn (--stall runs), each prints ok or FAIL for:
- the first turn, before the stall, hears no stall;
- the second turn hears the live line, once, and the `due` tool shows its Stuck section;
- the third turn does not hear it again;
- a new session's start brings the brief's Stuck line, and its first turn does not repeat it.
With nothing stuck (--none runs) no turn hears any. With CLAUDE_JOB_DIR set (--job runs) no turn
hears the live line and the stall stays unmarked. Any FAIL exits 1.
"""

import argparse
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

NAME = "tester"
REPO = Path(__file__).resolve().parent.parent
ITEM = {"key": "pr:7", "source": "gh", "open": True, "next": "person", "why": "needs a price"}
failed = 0


def check(name, ok, said=""):
    global failed
    print(("ok   " if ok else "FAIL ") + name, flush=True)
    if not ok:
        print(said)
        failed += 1


def stamp(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


class Brain:
    """A throwaway brain: its own HOME for brain, BRAIN_HOME and stubbed launchctl and open."""

    def __init__(self, root, build):
        self.root = root
        self.user = root / "user"
        self.vault = root / "vault"
        self.home = root / "brain-home"
        for d in (self.user, self.vault):
            d.mkdir(parents=True)
        self.extra = {"BRAIN_HOME": str(self.home), "BRAIN_LAUNCHCTL": str(root / "no-launchctl"),
                      "BRAIN_OPEN": str(root / "no-open")}
        self.exe = self.home / "data/bin/brain-current/brain"
        self.exe.parent.mkdir(parents=True)
        shutil.copy2(build, self.exe)
        self.run(None, "init", "--me", NAME, "--vault", str(self.vault))
        self.run(None, "usage", "off")
        stub = root / "stub"
        stub.mkdir()
        (stub / "claude").write_text("#!/bin/sh\nexit 0\n")
        (stub / "claude").chmod(0o755)
        self.run(None, "connect", "claude-code", PATH=f"{stub}:/usr/bin:/bin")
        self.plugin = self.home / "data/claude-plugin/brain"
        self.mcp = root / "mcp.json"
        self.mcp.write_text(json.dumps({"mcpServers": {"brain": {
            "command": str(self.exe), "args": ["mcp", "--door", "claude-code", "--as", NAME],
            "env": {**self.extra}}}}))

    def env(self, claude=False, **more):
        """The scratch environment. A Claude Code run keeps the real HOME, where its login lives;
        its brain hooks and tools still reach only BRAIN_HOME."""
        env = {k: v for k, v in os.environ.items()
               if k not in ("ORT_DYLIB_PATH", "CLAUDE_CODE_SESSION_ID", "CLAUDE_JOB_DIR")}
        env.update(self.extra, **more)
        if not claude:
            env["HOME"] = str(self.user)
        return env

    def run(self, now, *args, stdin=None, **more):
        clock = ["--now", stamp(now)] if now else []
        return subprocess.run([str(self.exe), *clock, *args], env=self.env(**more), cwd=self.vault,
                              input=stdin, check=True, capture_output=True, text=True).stdout

    def make_stall(self, item=ITEM):
        """A person's stall, raised now: the item put three hours ago, due after one."""
        now = datetime.now(timezone.utc)
        self.run(now - timedelta(hours=3), "stuck", "put", stdin=json.dumps(item) + "\n")
        self.run(now, "stuck", "tick")

    def shown(self):
        con = sqlite3.connect(self.home / "data/activity.db")
        try:
            return con.execute("SELECT count(*) FROM stuck WHERE shown IS NOT NULL").fetchone()[0]
        finally:
            con.close()


class Session:
    """One Claude Code process fed turns over stream-json, so its session start fires once, as in a
    chat. `say` returns the turn's hook contexts by event and its tool results."""

    def __init__(self, brain, work, job=False):
        argv = ["claude", "-p", "--model", "haiku", "--strict-mcp-config", "--mcp-config",
                str(brain.mcp), "--settings", json.dumps({"enabledPlugins": {"brain@brain": False}}),
                "--plugin-dir", str(brain.plugin), "--allowedTools", "mcp__brain__due",
                "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
                "--include-hook-events"]
        env = brain.env(claude=True, **({"CLAUDE_JOB_DIR": str(work)} if job else {}))
        self.proc = subprocess.Popen(argv, env=env, cwd=work, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)

    def say(self, prompt):
        message = {"type": "user", "message": {"role": "user", "content": prompt}}
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()
        contexts, tools = {}, []
        for line in self.proc.stdout:
            try:
                e = json.loads(line)
            except ValueError:
                continue
            if e.get("subtype") == "hook_response":
                try:
                    body = json.loads(e.get("stdout") or "{}")["hookSpecificOutput"]
                    contexts.setdefault(e.get("hook_event"), []).append(body["additionalContext"])
                except (ValueError, KeyError, TypeError):
                    pass
            if e.get("type") == "user":
                for c in (e.get("message") or {}).get("content") or []:
                    if isinstance(c, dict) and c.get("type") == "tool_result":
                        tools.append(json.dumps(c.get("content")))
            if e.get("type") == "result":
                break
        return contexts, tools

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=60)


def heard(contexts, event):
    return any("Stuck:" in c for c in contexts.get(event, []))


ASK = "Reply with the single word ok."
ASK_DUE = "Call the due tool once, then reply with the single word ok."


def rehearse(build, kind, n):
    with tempfile.TemporaryDirectory(prefix="brain-stuck-chat-") as tmp:
        root = Path(tmp).resolve()
        brain = Brain(root, build)
        work = root / "work"
        work.mkdir()
        job = kind == "job"
        name = f"{kind} run {n}"
        chat = Session(brain, work, job)
        c1, _ = chat.say(ASK)
        check(f"{name}: the first turn hears no stall", not heard(c1, "UserPromptSubmit"), c1)
        if kind != "none":
            brain.make_stall()
        c2, tools = chat.say(ASK_DUE)
        c3, _ = chat.say(ASK)
        chat.close()
        if kind == "stall":
            check(f"{name}: the second turn hears the live line", heard(c2, "UserPromptSubmit"), c2)
            check(f"{name}: the due tool shows its Stuck section",
                  any("Stuck:" in t for t in tools), tools)
            check(f"{name}: the third turn does not hear it again",
                  not heard(c3, "UserPromptSubmit"), c3)
            # A second stall comes while no session is open: the brief leads with the first, which
            # was said already, so the new session's first turn says only the second.
            brain.make_stall(dict(ITEM, key="pr:8"))
            again = Session(brain, work)
            c4, _ = again.say(ASK)
            again.close()
            check(f"{name}: a new session starts with the brief's Stuck line",
                  heard(c4, "SessionStart"), c4)
            turn = c4.get("UserPromptSubmit", [])
            check(f"{name}: and its first turn says the new stall, not the one said before",
                  any("pr:8" in c for c in turn) and not any("pr:7" in c for c in turn), c4)
        elif kind == "none":
            check(f"{name}: no turn hears a stall",
                  not any(heard(c, e) for c in (c1, c2, c3) for e in c), (c1, c2, c3))
        else:
            check(f"{name}: no turn of a background job hears the live line",
                  not any(heard(c, "UserPromptSubmit") for c in (c2, c3)), (c2, c3))
            check(f"{name}: the stall stays unmarked", brain.shown() == 0, brain.shown())


def main():
    args = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    args.add_argument("--brain", default=str(REPO / "target/debug/brain"))
    args.add_argument("--stall", type=int, default=3)
    args.add_argument("--none", type=int, default=3)
    args.add_argument("--job", type=int, default=1)
    args = args.parse_args()
    build = Path(args.brain).resolve()
    for kind, runs in (("stall", args.stall), ("none", args.none), ("job", args.job)):
        for n in range(1, runs + 1):
            rehearse(build, kind, n)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
