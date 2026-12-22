#!/usr/bin/env python3
"""The median time of each ci test job over recent merge queue runs, report only.

Reads one JSON array per run on stdin, as `gh api .../runs/<id>/jobs --jq .jobs` prints it. A job's
own time is counted, never the run's, which includes the wait for a runner. A name with no timing at
all is an error, so missing data never reads as fast."""

import json
import statistics
import sys
from datetime import datetime

NAMES = ("test (macos-15)", "test (ubuntu-24.04)", "test (windows-2025)")
ENOUGH = 20


def seconds(job):
    start, end = (datetime.fromisoformat(job[k].replace("Z", "+00:00")) for k in ("started_at", "completed_at"))
    return (end - start).total_seconds()


def runs(text):
    decoder, at, text = json.JSONDecoder(), 0, text.strip()
    while at < len(text):
        jobs, at = decoder.raw_decode(text, at)
        yield jobs
        while at < len(text) and text[at].isspace():
            at += 1


def report(text):
    times = {name: [] for name in NAMES}
    for jobs in runs(text):
        for job in jobs:
            if job["name"] in times and job["conclusion"] == "success":
                times[job["name"]].append(seconds(job))
    missing = [name for name, found in times.items() if not found]
    if missing:
        raise ValueError("no timing for " + ", ".join(missing))
    lines = ["| job | median minutes | runs |", "|---|---|---|"]
    for name, found in times.items():
        of = len(found) if len(found) >= ENOUGH else f"{len(found)} of {ENOUGH}"
        lines.append(f"| {name} | {statistics.median(found) / 60:.1f} | {of} |")
    return "\n".join(lines)


def main():
    try:
        print(report(sys.stdin.read()))
    except (ValueError, KeyError, TypeError, AttributeError) as error:
        sys.exit(f"ci-median: {error}")


if __name__ == "__main__":
    main()
