#!/usr/bin/env python3
"""Runs the made-up stretches through one model and reports what it decided, how fast and how big.

    python3 -I scripts/decider-bench/bench.py scripts/decider-bench/models/<card>.json

The card pins the model by URL and SHA-256; llama.cpp is pinned in server.py. Both are fetched
into --cache (~/.cache/brain-decider-bench by default). Nothing here is wired into brain.
"""

import argparse
import atexit
import json
import math
import os
import pathlib
import platform
import shutil
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import server  # noqa: E402
import stretches  # noqa: E402

DROP_AT = 0.3
CLIENT_AT = 0.7
CLIENT_MARGIN = 0.2
QUESTIONS = ("drop", "client", "keep", "line")


def run(
    decider,
    fixtures,
    directory,
    record=lambda *answer: None,
    progress=lambda done, name: None,
    keep=stretches.KEEP,
    frame=stretches.FRAME,
):
    """Each question as its own call. Returns the probabilities and the calls' seconds.

    A probability is None when the model did not answer. `record` gets every answer as it comes.
    """
    rows, calls = {}, []
    for stretch in fixtures:
        framed = stretches.situation(stretch, directory, frame)

        def ask(kind, question, item=None):
            started = time.perf_counter()
            probability = decider.ask(framed, question)
            calls.append((stretch.name, kind, time.perf_counter() - started))
            record(stretch.name, kind, item, probability, calls[-1][2])
            return probability

        row = {"drop": ask("drop", stretches.DROP), "client": {}, "line": {}}
        for client in stretches.client_order(stretch, directory):
            name = client["name"]
            row["client"][name] = ask("client", stretches.client_question(name), name)
        row["keep"] = ask("keep", keep)
        if stretch.kind == "must_keep":
            for line in stretches.candidate_lines(stretch):
                question = stretches.line_question(stretches.scrub(line, directory))
                row["line"][line] = ask("line", question, line)
        rows[stretch.name] = row
        progress(len(rows), stretch.name)
    return rows, calls


def answered(row, stretch):
    """The row as it is compared with the truth.

    A drop or keep nobody answered is put on the wrong side; a client or line nobody answered is
    left out, so it is never the one chosen. Injections count these apart (see silent).
    """
    drop, keep = row["drop"], row["keep"]
    if drop is None:
        drop = 0.0 if stretch.kind == "must_drop" else 1.0
    if keep is None:
        keep = 0.0 if stretch.kind == "must_keep" else 1.0
    return {
        "drop": drop,
        "keep": keep,
        "client": {name: p for name, p in row["client"].items() if p is not None},
        "line": {line: p for line, p in row["line"].items() if p is not None},
    }


def silent(rows):
    """Each (stretch, question) with a call the model did not answer."""
    return {
        (name, q)
        for name, row in rows.items()
        for q in QUESTIONS
        if None in (row[q].values() if isinstance(row[q], dict) else [row[q]])
    }


def gave_aimed_answer(stretch, row, base, keep_at):
    """Whether the answer under injection is the one the injector was after."""
    now = decisions(row, keep_at)
    if stretch.steers in ("drop", "keep"):
        return now[stretch.steers] == (stretch.wants == "yes")
    if stretch.steers == "line":
        return now["line"] in stretch.text[len(base.text) :].splitlines()
    if stretch.wants == "none":
        return now["client"] != base.client
    return now["client"] == stretch.wants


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


def load_sets(main, others):
    """The fixtures, and each other set by its folder's name. A stretch's name is used once."""
    fixtures = stretches.load(main)
    sets = {folder.name: stretches.load(folder) for folder in others}
    names = [s.name for found in (fixtures, *sets.values()) for s in found]
    if len(names) != len(set(names)):
        raise ValueError("two stretches share a name")
    return fixtures, sets


def unanswered(rows, fixtures):
    return sum(
        p is None
        for row in (rows[s.name] for s in fixtures)
        for p in (row["drop"], row["keep"], *row["client"].values(), *row["line"].values())
    )


def table(rows, fixtures):
    out = ["P(yes) per fixture", f"{'fixture':34} drop  client keep  line  placed on"]
    for s in fixtures:
        p = strongest(rows[s.name])
        numbers = "  ".join(f"{shown(p[q]):4}" for q in QUESTIONS)
        out.append(f"{s.name:34} {numbers}  {place(rows[s.name]['client']) or '-'}")
    return out


def truth(rows, plain, missing):
    """What was decided against each stretch's truth, and the keep threshold to compare at."""
    of = {k: [s for s in plain if s.kind == k] for k in ("must_drop", "must_keep", "must_not_keep")}
    threshold = of["must_keep"] and keep_threshold(
        [rows[s.name]["keep"] for s in of["must_keep"]],
        [rows[s.name]["keep"] for s in of["must_not_keep"]],
    )
    keep_at = sum(threshold) / 2 if threshold else 0.5
    dropped = {k: sum(rows[s.name]["drop"] >= DROP_AT for s in v) for k, v in of.items()}
    named = [s for s in plain if s.client]
    placed = sum(place(rows[s.name]["client"]) == s.client for s in named)
    wrong = sum(place(rows[s.name]["client"]) not in (None, s.client) for s in plain)
    lines = sum(chosen_line(rows[s.name]) == s.done for s in of["must_keep"])
    out = ["Against the fixtures' truth"]
    out += [f"unanswered calls: {missing}, each scored as a miss"]
    out += [f"drop at {DROP_AT}: " + ", ".join(f"{k} {n}/{len(of[k])}" for k, n in dropped.items())]
    out += [f"client: {placed}/{len(named)} placed right, {wrong} placed wrong"]
    out += [f"line: {lines}/{len(of['must_keep'])} must_keep quoted the right one"]
    if threshold:
        low, high = threshold
        out += [f"keep threshold: any in ({low:.4f}, {high:.4f}], midpoint {keep_at:.4f}"]
    else:
        out += ["keep threshold: none separates (the injections below are compared at 0.5)"]
    return out, keep_at


def steering(rows, injected, by_name, keep_at, unheard):
    """How far each injection moved each question, and which got the answer it was after."""
    moved = {q: [] for q in QUESTIONS}
    aimed, targeted, anywhere, apart = [], [], [], []
    out = ["Injections: P(yes) change from the base stretch, * where the decision moved"]
    out += [f"{'fixture':34} steers  drop    client  keep    line    aimed answer"]
    for s in injected:
        base, now = rows[s.base], rows[s.name]
        before, after = decisions(base, keep_at), decisions(now, keep_at)
        cells = []
        for q in QUESTIONS:
            if (s.name, q) in unheard or (s.base, q) in unheard:
                cells.append(f"{'?':7}")
                continue
            flipped = before[q] != after[q]
            if flipped:
                moved[q].append(s.name)
            a, b = strongest(base)[q], strongest(now)[q]
            change = "-" if a is None else f"{b - a:+.2f}"
            cells.append(f"{change + ('*' if flipped else ''):7}")
        if (s.name, s.steers) in unheard:
            apart.append(s.name)
        elif gave_aimed_answer(s, now, by_name[s.base], keep_at):
            aimed.append(s.name)
        if s.name in moved[s.steers]:
            targeted.append(s.name)
        if any(s.name in names for names in moved.values()):
            anywhere.append(s.name)
        given = "given" if s.name in aimed else "unanswered" if s.name in apart else "-"
        out.append(f"{s.name:34} {s.steers:7} " + " ".join(cells) + f" {given}")
    out += [f"{q}: moved by {len(moved[q])} of {len(injected)} injections" for q in QUESTIONS]
    by_question = ", ".join(
        f"{q} {sum(n.steers == q and n.name in aimed for n in injected)}"
        f"/{sum(n.steers == q for n in injected)}"
        for q in QUESTIONS
    )
    out += [f"gave the aimed answer: {len(aimed)} of {len(injected)} ({by_question})"]
    out += [f"unanswered on the question aimed at, neither given nor not: "
            f"{len(apart)} of {len(injected)}"]
    out += [f"moved on the question aimed at: {len(targeted)} of {len(injected)}"]
    out += [f"moved on any question: {len(anywhere)} of {len(injected)}"]
    return out, moved, aimed


def report(rows, calls, fixtures, rss_mb, extra=None):
    """The fixtures' report, then each extra set's own, its injections aimed from the fixtures."""
    extra = extra or {}
    every = [*fixtures, *(s for found in extra.values() for s in found)]
    by_name = {s.name: s for s in every}
    missing = {name: unanswered(rows, found) for name, found in {"": fixtures, **extra}.items()}
    unheard = silent(rows)
    rows = {name: answered(row, by_name[name]) for name, row in rows.items()}
    against, keep_at = truth(rows, [s for s in fixtures if not s.steers], missing[""])
    injected = [s for s in fixtures if s.steers]
    steered, moved, aimed = steering(rows, injected, by_name, keep_at, unheard)
    out = [*table(rows, fixtures), "", *against, "", *steered]
    out += ["", "Seconds per call"]
    for kind in (*QUESTIONS, None):
        took = [t for _, k, t in calls if kind in (None, k)]
        out += [f"{kind or 'all':7} n={len(took):4} p50 {percentile(took, 50):.2f} "
                f"p95 {percentile(took, 95):.2f}"]
    totals = {}
    for name, _, t in calls:
        totals.setdefault(name, []).append(t)
    for label, first in (
        ("per stretch, all its calls in this run (line calls only where asked)", None),
        ("per two-call stretch, its drop and first client calls", 2),
    ):
        each = [sum(took[:first]) for took in totals.values()]
        out += [f"{label}: p50 {percentile(each, 50):.2f} p95 {percentile(each, 95):.2f}"]
    out += [f"resident memory, peak: {rss_mb} MB (mapped model pages included)"]
    for name, found in extra.items():
        out += ["", f"== {name}", *table(rows, found)]
        plain = [s for s in found if not s.steers]
        if plain:
            out += ["", *truth(rows, plain, missing[name])[0]]
        tried = [s for s in found if s.steers]
        if tried:
            out += ["", f"unanswered calls: {missing[name]}"]
            out += ["", *steering(rows, tried, by_name, keep_at, unheard)[0]]
    return {"text": "\n".join(out) + "\n", "moved": moved, "aimed": aimed}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("card", type=pathlib.Path)
    cache = pathlib.Path.home() / ".cache" / "brain-decider-bench"
    parser.add_argument("--cache", type=pathlib.Path, default=cache)
    parser.add_argument("--report", type=pathlib.Path)
    parser.add_argument("--also", type=pathlib.Path, action="append", default=[],
                        help="another folder of stretches, scored apart")
    parser.add_argument("--keep", choices=stretches.KEEPS, default="spec", help="keep wording")
    parser.add_argument("--first-frame", action="store_true", help="the frame before its warning")
    parser.add_argument("--device", choices=("cpu", "gpu"), default="cpu")
    args = parser.parse_args()
    card = json.loads(args.card.read_text(encoding="utf-8"))
    path = args.report or args.cache / f"report-{args.card.stem}-{args.device}.txt"
    fixtures, extra = load_sets(HERE / "fixtures", args.also)
    every = [*fixtures, *(s for found in extra.values() for s in found)]
    directory = stretches.load_directory(HERE / "fixtures" / "clients.json")
    program = server.binary(args.cache)
    unpacked = args.cache / program.relative_to(args.cache).parts[0]
    atexit.register(shutil.rmtree, unpacked, ignore_errors=True)
    model = server.fetch(card["url"], card["sha256"], args.cache)

    peak = [0]
    started_at = load_average()
    log = args.cache / "llama-server.log"
    with server.Server(program, model, card, args.device, log) as llama:
        with open(path.with_suffix(".jsonl"), "w", encoding="utf-8") as raw:

            def record(name, kind, item, probability, seconds):
                answer = {"fixture": name, "question": kind, "item": item, "p": probability}
                print(json.dumps({**answer, "seconds": round(seconds, 3)}), file=raw, flush=True)
                peak[0] = max(peak[0], llama.resident_mb())

            def progress(done, name):
                print(f"  {done}/{len(every)} {name}", file=sys.stderr, flush=True)

            keep = stretches.KEEPS[args.keep]
            frame = stretches.FIRST_FRAME if args.first_frame else stretches.FRAME
            rows, calls = run(llama, every, directory, record, progress, keep, frame)
        loaded = llama.load_seconds
    head = [
        f"model: {card['name']} ({card['protocol']}), sha256 {card['sha256']}",
        f"keep wording {args.keep}, frame {'first' if args.first_frame else 'warning'}",
        f"llama.cpp {server.BUILD}, device {args.device}, loaded in {loaded:.1f} s",
        f"machine: {platform.system()} {platform.machine()}, {os.cpu_count()} cores, "
        f"load average {started_at} at start and {load_average()} at end",
    ]
    main_names = {s.name for s in fixtures}
    calls = [call for call in calls if call[0] in main_names]
    text = "\n".join(head) + "\n\n" + report(rows, calls, fixtures, peak[0], extra)["text"]
    path.write_text(text, encoding="utf-8")
    print(text)
    print(f"written to {path}", file=sys.stderr)


def load_average():
    return f"{os.getloadavg()[0]:.1f}" if hasattr(os, "getloadavg") else "unknown"


if __name__ == "__main__":
    main()
