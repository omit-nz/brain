#!/usr/bin/env python3
"""owner-start.py's own parsing: the Claude Code line it reads from docs/rooms.md, a post's
frontmatter, and the reason it gives when a stand-in claude cannot sign in."""

import importlib.util
import json
import os
import pathlib
import sys
import tempfile

sys.dont_write_bytecode = True
SCRIPT = pathlib.Path(__file__).with_name("owner-start.py")
DOC = SCRIPT.parent.parent / "docs/rooms.md"

spec = importlib.util.spec_from_file_location("owner_start", SCRIPT)
s = importlib.util.module_from_spec(spec)
spec.loader.exec_module(s)

failed = []


def check(what, got, want):
    if got != want:
        failed.append(f"{what}: got {got!r}, want {want!r}")


line = s.claude_line(DOC.read_text(), "haiku")
check("the line starts claude -p with the prompt", line[:3], ["claude", "-p", "{prompt}"])
check("the model is filled", line[line.index("--model") + 1], "haiku")
check("no placeholder is left", [a for a in line if "<" in a], [])
check("the copy's rules stay for brain to fill", any("/{copy}/" in a for a in line), True)
try:
    s.claude_line("For Claude Code in a git folder:\n\n```\n[\"claude\"]\n```\n", "haiku")
    failed.append("a line without <model> was taken")
except ValueError:
    pass
try:
    s.claude_line("no line here", "haiku")
    failed.append("a doc without the line was taken")
except ValueError:
    pass

post = "---\nid: 1\nauthor: builder\nposted: '2026-12-12T00:00:00Z'\nhop: '1'\n---\nANSWER-7\n"
check("frontmatter", s.front(post),
      {"id": "1", "author": "builder", "posted": "2026-12-12T00:00:00Z", "hop": "1"})
check("no frontmatter", s.front("ANSWER-7\n"), {})
written = ('---\nid: 01a2\nroom: app\nauthor: builder\nposted: 2026-12-11T14:13:20Z\n'
           'title: "For tester: done"\nvisibility: private\nmachine: 01a3\nhop: "1"\n---\nx\n')
fm = s.front(written)
check("a post as brain writes it", (fm["author"], fm["hop"], fm["title"]),
      ("builder", "1", "For tester: done"))
try:
    s.group_left(None)
    failed.append("a run with no group was read as having none left")
except ValueError:
    pass

with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    out = tmp / "claude-out"
    out.write_text("Not logged in · Please run /login")
    stub = tmp / "claude"
    stub.write_text(f"#!/bin/sh\ncat '{out}'\nexit ${{CODE:-1}}\n")
    stub.chmod(0o755)
    why = s.sign_in(str(stub), {"PATH": "/usr/bin:/bin"}, tmp, "haiku")
    check("the reason names what claude said",
          why is not None and "Not logged in" in why, True)
    check("without a token the reason says how to make one",
          why is not None and "claude setup-token" in why, True)
    token = "stand-in-token-7c1"
    why = s.sign_in(str(stub), {"PATH": "/usr/bin:/bin", "CLAUDE_CODE_OAUTH_TOKEN": token}, tmp,
                    "haiku")
    check("with a token the reason says it was set",
          why is not None and "CLAUDE_CODE_OAUTH_TOKEN was set" in why, True)
    check("the token is never in the reason", why is not None and token not in why, True)
    check("a claude that answers signs in",
          s.sign_in(str(stub), {"PATH": "/usr/bin:/bin", "CODE": "0"}, tmp, "haiku"), None)
    check("a missing claude is a reason",
          (s.sign_in(str(tmp / "none"), {}, tmp, "haiku") or "").startswith(str(tmp / "none")),
          True)

for f in failed:
    print(f"FAIL: {f}")
print("PASS" if not failed else "FAIL")
sys.exit(1 if failed else 0)
