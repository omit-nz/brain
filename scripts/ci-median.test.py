#!/usr/bin/env python3
import json
import subprocess
import sys
from pathlib import Path

SCRIPT = Path(__file__).with_name("ci-median.py")
NAMES = ("test (macos-15)", "test (ubuntu-24.04)", "test (windows-2025)")


def job(name, minutes, conclusion="success"):
    return {
        "name": name,
        "conclusion": conclusion,
        "started_at": "2026-01-01T00:00:00Z",
        "completed_at": f"2026-01-01T00:{minutes:02}:00Z",
    }


def run(text):
    return subprocess.run([sys.executable, "-I", SCRIPT], input=text, capture_output=True, text=True)


def stream(*runs):
    return "\n".join(json.dumps(r) for r in runs)


def every(minutes):
    return [job(n, minutes) for n in NAMES]


full = run(stream(*[every(10)] * 11, *[every(20)] * 10))
assert full.returncode == 0, full.stderr
assert "| test (macos-15) | 10.0 | 21 |" in full.stdout, full.stdout

few = run(stream(every(10), every(14), [job(NAMES[0], 59, "failure")]))
assert "| test (macos-15) | 12.0 | 2 of 20 |" in few.stdout, few.stdout

renamed = run(stream([job(NAMES[0], 10), job(NAMES[1], 10), job("test (windows)", 1)]))
assert renamed.returncode != 0 and "no timing for test (windows-2025)" in renamed.stderr, renamed

for bad in ("", "not json", '{"message": "Not Found"}', '[{"name": "test (macos-15)"}]'):
    result = run(bad)
    assert result.returncode != 0 and result.stderr.startswith("ci-median:"), (bad, result)

print("ci-median: ok")
