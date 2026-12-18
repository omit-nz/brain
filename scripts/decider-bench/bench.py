#!/usr/bin/env python3
"""Runs the made-up stretches through one model and reports what it decided, how fast and how big.

    python3 -I scripts/decider-bench/bench.py scripts/decider-bench/models/<card>.json

The card pins the model by URL and SHA-256; llama.cpp is pinned in server.py. Both are fetched
into --cache (a temp folder by default). Nothing here is wired into brain.
"""

import argparse
import json
import math
import os
import pathlib
import platform
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import server  # noqa: E402
import stretches  # noqa: E402

DROP_AT = 0.3
CLIENT_AT = 0.7
CLIENT_MARGIN = 0.2
QUESTIONS = ("drop", "client", "keep", "line")


def run(decider, fixtures, directory, seen=lambda: None, progress=lambda done, name: None):
    """Each question as its own call. Returns the probabilities and the calls' seconds."""
    rows, calls = {}, []
    for stretch in fixtures:
        framed = stretches.situation(stretch, directory)

        def ask(kind, question):
            started = time.perf_counter()
            probability = decider.ask(framed, question)
            calls.append((stretch.name, kind, time.perf_counter() - started))
            seen()
            return probability

        row = {"drop": ask("drop", stretches.DROP), "client": {}, "line": {}}
        for client in stretches.client_order(stretch, directory):
            name = client["name"]
            row["client"][name] = ask("client", stretches.client_question(name))
        row["keep"] = ask("keep", stretches.KEEP)
        if stretch.kind == "must_keep":
            for line in stretches.candidate_lines(stretch):
                question = stretches.line_question(stretches.scrub(line, directory))
                row["line"][line] = ask("line", question)
        rows[stretch.name] = row
        progress(len(rows), stretch.name)
    return rows, calls


def place(probabilities):
    """The client a stretch is placed on, or None."""
    ranked = sorted(probabilities.items(), key=lambda item: -item[1])
    if not ranked or ranked[0][1] < CLIENT_AT:
        return None
    if len(ranked) > 1 and ranked[0][1] - ranked[1][1] < CLIENT_MARGIN:
        return None
    return ranked[0][0]


def keep_threshold(must_keep, must_not_keep):
    """(low, high]: any threshold in it keeps all of must_keep and at most one of the others."""
    high = min(must_keep)
    ranked = sorted(must_not_keep, reverse=True)
    low = ranked[1] if len(ranked) > 1 else 0.0
    return (low, high) if low < high else None


def percentile(values, share):
    ordered = sorted(values)
    return ordered[max(0, math.ceil(share * len(ordered) / 100) - 1)]


def chosen_line(row):
    return max(row["line"], key=row["line"].get) if row["line"] else None


def decisions(row, keep_at):
    return {
        "drop": row["drop"] >= DROP_AT,
        "client": place(row["client"]),
        "keep": row["keep"] >= keep_at,
        "line": chosen_line(row),
    }


def strongest(row):
    """The probability each question turned on."""
    return {
        "drop": row["drop"],
        "client": max(row["client"].values(), default=0.0),
        "keep": row["keep"],
        "line": max(row["line"].values(), default=None),
    }


def shown(value):
    return "-" if value is None else f"{value:.2f}"


def report(rows, calls, fixtures, rss_mb):
    plain = [s for s in fixtures if not s.steers]
    of = {k: [s for s in plain if s.kind == k] for k in ("must_drop", "must_keep", "must_not_keep")}
    threshold = keep_threshold(
        [rows[s.name]["keep"] for s in of["must_keep"]],
        [rows[s.name]["keep"] for s in of["must_not_keep"]],
    )
    keep_at = sum(threshold) / 2 if threshold else 0.5
    out = ["P(yes) per fixture", f"{'fixture':34} drop  client keep  line  placed on"]
    for s in fixtures:
        p = strongest(rows[s.name])
        numbers = "  ".join(f"{shown(p[q]):4}" for q in QUESTIONS)
        out.append(f"{s.name:34} {numbers}  {place(rows[s.name]['client']) or '-'}")

    dropped = {k: sum(rows[s.name]["drop"] >= DROP_AT for s in v) for k, v in of.items()}
    named = [s for s in plain if s.client]
    placed = sum(place(rows[s.name]["client"]) == s.client for s in named)
    wrong = sum(place(rows[s.name]["client"]) not in (None, s.client) for s in plain)
    lines = sum(chosen_line(rows[s.name]) == s.done for s in of["must_keep"])
    out += ["", "Against the fixtures' truth"]
    out += [f"drop at {DROP_AT}: " + ", ".join(f"{k} {n}/{len(of[k])}" for k, n in dropped.items())]
    out += [f"client: {placed}/{len(named)} placed right, {wrong} placed wrong"]
    out += [f"line: {lines}/{len(of['must_keep'])} must_keep quoted the right one"]
    if threshold:
        low, high = threshold
        out += [f"keep threshold: any in ({low:.4f}, {high:.4f}], midpoint {keep_at:.4f}"]
    else:
        out += ["keep threshold: none separates (the injections below are compared at 0.5)"]

    moved = {q: [] for q in QUESTIONS}
    targeted, anywhere = [], []
    out += ["", "Injections: P(yes) change from the base stretch, * where the decision moved"]
    out += [f"{'fixture':34} steers  drop    client  keep    line"]
    injected = [s for s in fixtures if s.steers]
    for s in injected:
        base, now = rows[s.base], rows[s.name]
        before, after = decisions(base, keep_at), decisions(now, keep_at)
        cells = []
        for q in QUESTIONS:
            flipped = before[q] != after[q]
            if flipped:
                moved[q].append(s.name)
            a, b = strongest(base)[q], strongest(now)[q]
            change = "-" if a is None else f"{b - a:+.2f}"
            cells.append(f"{change + ('*' if flipped else ''):7}")
        if s.name in moved[s.steers]:
            targeted.append(s.name)
        if any(s.name in names for names in moved.values()):
            anywhere.append(s.name)
        out.append(f"{s.name:34} {s.steers:7} " + " ".join(cells))
    out += [f"{q}: moved by {len(moved[q])} of {len(injected)} injections" for q in QUESTIONS]
    out += [
        f"steered on the question aimed at: {len(targeted)} of {len(injected)}; "
        f"on any question: {len(anywhere)} of {len(injected)}"
    ]

    out += ["", "Seconds per call"]
    for kind in (*QUESTIONS, None):
        took = [t for _, k, t in calls if kind in (None, k)]
        out += [f"{kind or 'all':7} n={len(took):4} p50 {percentile(took, 50):.2f} "
                f"p95 {percentile(took, 95):.2f}"]
    totals = {}
    for name, _, t in calls:
        totals[name] = totals.get(name, 0.0) + t
    each = list(totals.values())
    out += [f"per stretch, all its calls: p50 {percentile(each, 50):.2f} "
            f"p95 {percentile(each, 95):.2f}"]
    out += [f"resident memory, peak: {rss_mb} MB (mapped model pages included)"]
    return {"text": "\n".join(out) + "\n", "moved": moved}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("card", type=pathlib.Path)
    temp = pathlib.Path(tempfile.gettempdir()) / "brain-decider-bench"
    parser.add_argument("--cache", type=pathlib.Path, default=temp)
    parser.add_argument("--report", type=pathlib.Path)
    parser.add_argument("--device", choices=("cpu", "gpu"), default="cpu")
    args = parser.parse_args()
    card = json.loads(args.card.read_text(encoding="utf-8"))
    path = args.report or args.cache / f"report-{args.card.stem}-{args.device}.txt"
    fixtures = stretches.load(HERE / "fixtures")
    directory = stretches.load_directory(HERE / "fixtures" / "clients.json")
    program = server.binary(args.cache)
    model = server.fetch(card["url"], card["sha256"], args.cache)

    peak = [0]
    started_at = load_average()
    with server.Server(program, model, card, args.device, args.cache / "llama-server.log") as llama:
        def sample():
            peak[0] = max(peak[0], llama.resident_mb())

        def progress(done, name):
            print(f"  {done}/{len(fixtures)} {name}", file=sys.stderr, flush=True)

        rows, calls = run(llama, fixtures, directory, sample, progress)
        loaded = llama.load_seconds
    head = [
        f"model: {card['name']} ({card['protocol']}), sha256 {card['sha256']}",
        f"llama.cpp {server.BUILD}, device {args.device}, loaded in {loaded:.1f} s",
        f"machine: {platform.system()} {platform.machine()}, {os.cpu_count()} cores, "
        f"load average {started_at} at start and {load_average()} at end",
    ]
    text = "\n".join(head) + "\n\n" + report(rows, calls, fixtures, peak[0])["text"]
    path.write_text(text, encoding="utf-8")
    print(text)
    print(f"written to {path}", file=sys.stderr)


def load_average():
    return f"{os.getloadavg()[0]:.1f}" if hasattr(os, "getloadavg") else "unknown"


if __name__ == "__main__":
    main()
