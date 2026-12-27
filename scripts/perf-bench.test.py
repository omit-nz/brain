#!/usr/bin/env python3
"""Tests for scripts/perf-bench.py: determinism, isolation, load-aware gating, and end-to-end CLI."""

from __future__ import annotations

import contextlib
import hashlib
import importlib.util
import io
import itertools
import json
import os
import pathlib
import signal
import stat
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

SCRIPT = pathlib.Path(__file__).with_name("perf-bench.py")


def load_module():
    spec = importlib.util.spec_from_file_location("perf_bench", SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


PB = load_module()

# Lightweight stand-in brain binary for end-to-end harness verification.
STANDIN_BRAIN = """#!/usr/bin/env python3
import json, os, pathlib, sqlite3, sys, time

args = sys.argv[1:]
if not args:
    sys.exit(2)

cmd = args[0]
if cmd == "--version":
    print("brain 0.9.0-stub (protocol 1)")
    sys.exit(0)

# Assert isolation inside the child process: HOME and BRAIN_HOME must stay under the temp root.
home = pathlib.Path(os.environ["BRAIN_HOME"]).resolve()
proc_home = pathlib.Path(os.environ["HOME"]).resolve()
if "brain-perf-" not in str(home) or "brain-perf-" not in str(proc_home):
    sys.exit(f"non-isolated env: HOME={proc_home} BRAIN_HOME={home}")
data = home / "data"
cfg = home / "config" / "config.toml"

if cmd == "init":
    vault = pathlib.Path(args[args.index("--vault") + 1])
    if any(vault.iterdir()):
        sys.exit("vault must be empty on init")
    cfg.parent.mkdir(parents=True, exist_ok=True)
    cfg.write_text(f'vault = "{vault}"\\n', encoding="utf-8")
    data.mkdir(parents=True, exist_ok=True)
    sys.exit(0)

if cmd == "index":
    data.mkdir(parents=True, exist_ok=True)
    held = data / "models"
    if held.is_dir() and ((held / "coreml").exists() or any(p.is_symlink() for p in held.rglob("*"))):
        sys.exit("models must be copies, without Core ML's")
    db_path = data / "cache.db"
    conn = sqlite3.connect(db_path)
    conn.execute("CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(title, body)")
    conn.commit()
    conn.close()
    print("10 added, 0 changed, 0 moved, 0 removed, 0 skipped")
    print("10 embedded, 0 failed, 0 pending")
    sys.exit(0)

if cmd == "transcripts":
    conn = sqlite3.connect(data / "cache.db")
    if args[1] == "on":
        conn.executescript(
            "CREATE TABLE session_exchanges(id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE,"
            " session TEXT NOT NULL, cwd TEXT, branch TEXT, at INTEGER NOT NULL, until INTEGER NOT NULL,"
            " agent INTEGER NOT NULL, text TEXT NOT NULL, title TEXT, typed INTEGER NOT NULL DEFAULT 0);"
        )
        conn.commit()
    elif "ORT_DYLIB_PATH" in os.environ:
        sys.exit("a large run must not hand brain a runtime")
    else:
        print(conn.execute("SELECT count(*) FROM session_exchanges").fetchone()[0])
    conn.close()
    sys.exit(0)

# The searches the models ran: like brain, a repeated query is not scored again.
scored = data / "scored"

if cmd == "status" and "--json" in args:
    conn = sqlite3.connect(data / "cache.db")
    tabled = conn.execute("SELECT 1 FROM sqlite_master WHERE name = 'session_exchanges'").fetchone()
    held = conn.execute("SELECT count(*) FROM session_exchanges").fetchone()[0] if tabled else 0
    conn.close()
    calls = len(set(scored.read_text(encoding="utf-8").splitlines())) if scored.is_file() else 0
    models = {"embed_calls": calls, "rerank_calls": calls}
    print(json.dumps({"sessions": {"exchanges": held}, "shared_models": models}))
    sys.exit(0)

if cmd in ("search", "due", "status"):
    print("ok")
    if cmd == "status" and (data / "ready").is_file():
        print("Shared models: ready (stub)")
    sys.exit(0)

if cmd == "hook":
    _ = sys.stdin.read()
    sys.exit(0)

if cmd == "room":
    sub = args[1] if len(args) > 1 else ""
    if sub in ("new", "post"):
        print("ok")
        sys.exit(0)
    if sub == "watch":
        room = args[args.index("--room") + 1]
        vault = pathlib.Path(cfg.read_text(encoding="utf-8").split('"')[1])
        rdir = vault / "rooms" / room
        before = set(p.name for p in rdir.iterdir()) if rdir.is_dir() else set()
        print(f"watching {room} as stub", file=sys.stderr, flush=True)
        deadline = time.time() + 10.0
        while time.time() < deadline:
            now = set(p.name for p in rdir.iterdir()) if rdir.is_dir() else set()
            diff = sorted(now - before)
            if diff:
                print(f'<post room="{room}">{diff[0]}</post>', flush=True)
                sys.exit(0)
            time.sleep(0.01)
        sys.exit(1)

if cmd == "listen":
    sess = os.environ.get("CLAUDE_CODE_SESSION_ID", "stub")
    vault = pathlib.Path(cfg.read_text(encoding="utf-8").split('"')[1])
    follows = json.loads((data / "push" / f"{sess}.json").read_text(encoding="utf-8"))
    seen = {}
    for f in follows:
        rdir = vault / "rooms" / f["room"]
        seen[f["room"]] = set(p.name for p in rdir.iterdir()) if rdir.is_dir() else set()
    print(f"listening for {sess}", file=sys.stderr, flush=True)
    while True:
        for f in follows:
            rname = f["room"]
            rdir = vault / "rooms" / rname
            if not rdir.is_dir():
                continue
            cur = set(p.name for p in rdir.iterdir())
            for name in sorted(cur - seen[rname]):
                seen[rname].add(name)
                print(f'<post room="{rname}">{name}</post>', flush=True)
        time.sleep(0.01)

if cmd == "daemon":
    if (data / "models").is_dir() and os.environ.get("BRAIN_RERANK_BACKEND") != "cpu":
        sys.exit("a small run holds one rerank backend")
    vault = pathlib.Path(cfg.read_text(encoding="utf-8").split('"')[1])
    db_path = data / "cache.db"
    print("pass 1: 0 added, 0 changed, 0 moved, 0 removed, 0 skipped", file=sys.stderr, flush=True)
    (data / "ready").touch()
    seen = set()
    while True:
        notes_dir = vault / "notes"
        if notes_dir.is_dir():
            for p in notes_dir.iterdir():
                # A note read before its writer finished is read again.
                if p.name.startswith("incr-") and p.name not in seen and (txt := p.read_text(encoding="utf-8")).endswith("\\n"):
                    seen.add(p.name)
                    conn = sqlite3.connect(db_path)
                    conn.execute("INSERT INTO notes_fts(title, body) VALUES (?, ?)", (p.name, txt))
                    conn.commit()
                    conn.close()
        time.sleep(0.02)

if cmd == "mcp":
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        msg = json.loads(raw)
        method = msg.get("method")
        if method == "initialize":
            resp = {"jsonrpc": "2.0", "id": msg["id"], "result": {"protocolVersion": "2024-11-05", "capabilities": {}}}
            print(json.dumps(resp), flush=True)
        elif method == "tools/list":
            resp = {"jsonrpc": "2.0", "id": msg["id"], "result": {"tools": [{"name": "search_my_brain"}]}}
            print(json.dumps(resp), flush=True)
        elif method == "tools/call":
            with scored.open("a", encoding="utf-8") as ran:
                ran.write(msg["params"]["arguments"]["query"] + "\\n")
            resp = {"jsonrpc": "2.0", "id": msg["id"], "result": {"content": [{"type": "text", "text": "ok"}]}}
            print(json.dumps(resp), flush=True)
    sys.exit(0)

sys.exit(2)
"""


def tree_digest(root: pathlib.Path) -> list[tuple[str, str]]:
    items = []
    for p in sorted(root.rglob("*")):
        if p.is_file():
            rel = p.relative_to(root).as_posix()
            items.append((rel, hashlib.sha256(p.read_bytes()).hexdigest()))
    return items


class PerfBenchTests(unittest.TestCase):
    def test_synthetic_vault_is_byte_deterministic(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            v1 = pathlib.Path(td) / "v1"
            v2 = pathlib.Path(td) / "v2"
            v3 = pathlib.Path(td) / "v3"
            s1 = PB.generate_synthetic_vault(v1, num_notes=60, num_rooms=4, posts_per_room=2, seed=42)
            s2 = PB.generate_synthetic_vault(v2, num_notes=60, num_rooms=4, posts_per_room=2, seed=42)
            PB.generate_synthetic_vault(v3, num_notes=60, num_rooms=4, posts_per_room=2, seed=99)
            self.assertEqual(s1, s2)
            self.assertEqual(tree_digest(v1), tree_digest(v2))
            self.assertNotEqual(tree_digest(v1), tree_digest(v3))
            self.assertGreater(s1["due_notes"], 0)
            self.assertGreater(s1["supersedes_notes"], 0)
            self.assertGreater(s1["wikilinks"], 0)

    def test_isolation_refuses_home_live_dirs_and_outside_temp(self) -> None:
        real_home = pathlib.Path.home().resolve()
        for bad in (
            real_home,
            real_home / "notes",
            real_home / "dev",
            real_home / "Library" / "Application Support" / "nz.omit.brain",
            real_home / ".local" / "share" / "brain",
            pathlib.Path(tempfile.gettempdir()).resolve(),
        ):
            with self.assertRaises(RuntimeError, msg=f"expected refusal for {bad}"):
                PB.assert_isolated_dir(bad)

        with tempfile.TemporaryDirectory() as td:
            bh = pathlib.Path(td) / "brain_home"
            fh = pathlib.Path(td) / "home"
            with self.assertRaises(RuntimeError):
                PB.make_isolated_env(real_home, fh)
            with self.assertRaises(RuntimeError):
                PB.make_isolated_env(bh, real_home / "Library" / "Application Support" / "nz.omit.brain")
            env = PB.make_isolated_env(bh, fh)
            self.assertEqual(env["BRAIN_HOME"], str(bh))
            self.assertEqual(env["HOME"], str(fh))
            self.assertEqual(env["BRAIN_LAUNCHCTL"], "/usr/bin/false")
            self.assertTrue(env["TMPDIR"].startswith(str(bh)))

    def test_mach_ticks_to_ms_apple_silicon_scaling(self) -> None:
        # Apple Silicon timebase is 125/3 ns per tick (24 MHz clock).
        self.assertAlmostEqual(PB.mach_ticks_to_ms(24_000, 125, 3), 1.0, places=6)
        self.assertAlmostEqual(PB.mach_ticks_to_ms(1_000_000, 1, 1), 1.0, places=6)
        self.assertEqual(PB.mach_ticks_to_ms(100, 125, 0), 0.0)

    def test_run_timed_cmd_drains_large_stdout_and_stderr_without_deadlock(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            bh = pathlib.Path(td) / "brain_home"
            fh = pathlib.Path(td) / "home"
            fh.mkdir()
            env = PB.make_isolated_env(bh, fh)
            code = (
                "import sys; "
                "sys.stderr.write('E' * 131072); sys.stderr.flush(); "
                "sys.stdout.write('O' * 131072); sys.stdout.flush()"
            )
            rc, wall_ms, _, _, out, err = PB.run_timed_cmd([sys.executable, "-c", code], env)
            self.assertEqual(rc, 0)
            self.assertGreater(wall_ms, 0.0)
            self.assertEqual(len(out), 131072)
            self.assertEqual(len(err), 131072)

    def test_debug_binary_refused_without_flag(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            dbg = pathlib.Path(td) / "target" / "debug" / "brain"
            dbg.parent.mkdir(parents=True)
            dbg.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
            dbg.chmod(0o755)
            with self.assertRaises(SystemExit):
                PB.check_binary_release(dbg, allow_debug=False)
            PB.check_binary_release(dbg, allow_debug=True)

    def test_percentiles_and_find_fts_db_phase0(self) -> None:
        s = PB.summarize_ms([10.0, 20.0, 30.0, 40.0, 50.0])
        self.assertEqual(s["n"], 5)
        self.assertEqual(s["min_ms"], 10.0)
        self.assertEqual(s["p50_ms"], 30.0)
        self.assertEqual(s["max_ms"], 50.0)
        self.assertAlmostEqual(s["p95_ms"], 48.0, places=3)

        with tempfile.TemporaryDirectory() as td:
            d = pathlib.Path(td)
            (d / "index-2.db").write_bytes(b"")
            self.assertEqual(PB.find_fts_db(d).name, "index-2.db")
            (d / "cache.db").write_bytes(b"")
            self.assertEqual(PB.find_fts_db(d).name, "cache.db")

    def test_compare_regression_noise_and_budget_rules(self) -> None:
        def make_report(search_p95: float, hook_p95: float, lock_p99: float, noisy: bool) -> dict:
            return {
                "meta": {"noisy": noisy},
                "scales": {
                    "1000": {
                        "mcp_search": {"p50_ms": search_p95 * 0.6, "p95_ms": search_p95},
                        "hooks_and_cli": {
                            "hook_session_start": {"p50_ms": hook_p95 * 0.8, "p95_ms": hook_p95},
                        },
                    }
                },
                "daemon": {
                    "notes": 1000,
                    "sqlite_lock_contention_search": {"n": 50, "p95_ms": lock_p99 * 0.8, "p99_ms": lock_p99, "errors": 0}
                },
                "rooms": {"scales": {}},
            }

        base = make_report(search_p95=8.0, hook_p95=10.0, lock_p99=20.0, noisy=False)

        # Quiet regression > 15% and > 2 ms fails.
        reg = make_report(search_p95=14.0, hook_p95=10.5, lock_p99=20.0, noisy=False)
        diff = PB.compare_reports(base, reg)
        statuses = {r["metric"]: r["status"] for r in diff["rows"]}
        self.assertEqual(statuses["1k.mcp_search_p50_ms"], "REGRESSED")
        self.assertEqual(statuses["1k.mcp_search_p95_ms"], "REGRESSED")
        self.assertEqual(statuses["1k.hook_session_start_p95_ms"], "PASS")
        self.assertEqual(diff["regressed_count"], 2)

        # Small absolute jitter (<= 2 ms) does not trigger REGRESSED even if > 15%.
        small_base = make_report(search_p95=3.0, hook_p95=10.0, lock_p99=20.0, noisy=False)
        small_cand = make_report(search_p95=4.5, hook_p95=10.0, lock_p99=20.0, noisy=False)
        small_diff = PB.compare_reports(small_base, small_cand)
        self.assertEqual(small_diff["regressed_count"], 0)

        # Noisy candidate converts REGRESSED into NOISY so high host load never fakes a failure.
        noisy_reg = make_report(search_p95=25.0, hook_p95=10.0, lock_p99=20.0, noisy=True)
        noisy_diff = PB.compare_reports(base, noisy_reg)
        noisy_statuses = {r["metric"]: r["status"] for r in noisy_diff["rows"]}
        self.assertEqual(noisy_statuses["1k.mcp_search_p95_ms"], "NOISY")
        self.assertEqual(noisy_diff["regressed_count"], 0)
        self.assertTrue(noisy_diff["noisy"])

        # Absolute ceiling without relative regression emits OVER_BUDGET.
        over_base = make_report(search_p95=18.0, hook_p95=10.0, lock_p99=20.0, noisy=False)
        over_cand = make_report(search_p95=18.5, hook_p95=10.0, lock_p99=20.0, noisy=False)
        over_diff = PB.compare_reports(over_base, over_cand)
        over_statuses = {r["metric"]: r["status"] for r in over_diff["rows"]}
        self.assertEqual(over_statuses["1k.mcp_search_p95_ms"], "OVER_BUDGET")
        self.assertEqual(over_diff["over_budget_count"], 1)

        # Significant speedup emits IMPROVED.
        fast = make_report(search_p95=4.0, hook_p95=6.0, lock_p99=10.0, noisy=False)
        fast_diff = PB.compare_reports(base, fast)
        fast_statuses = {r["metric"]: r["status"] for r in fast_diff["rows"]}
        self.assertEqual(fast_statuses["1k.mcp_search_p95_ms"], "IMPROVED")

        # Missing candidate metric emits MISSING and fails --fail-on-regression.
        missing_cand = {"meta": {"noisy": False}, "scales": {}, "daemon": {}, "rooms": {"scales": {}}}
        miss_diff = PB.compare_reports(base, missing_cand)
        self.assertGreater(miss_diff["missing_count"], 0)
        self.assertTrue(all(r["status"] == "MISSING" for r in miss_diff["rows"]))

        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            p_base = root / "base.json"
            p_over = root / "over.json"
            p_miss = root / "miss.json"
            p_err = root / "err.json"
            p_zero = root / "zero.json"
            p_base.write_text(json.dumps(over_base), encoding="utf-8")
            p_over.write_text(json.dumps(over_cand), encoding="utf-8")
            p_miss.write_text(json.dumps(missing_cand), encoding="utf-8")

            # Contention errors > 0 fail even when noisy=True.
            err_cand = make_report(search_p95=8.0, hook_p95=10.0, lock_p99=20.0, noisy=True)
            err_cand["daemon"]["sqlite_lock_contention_search"]["errors"] = 3
            p_err.write_text(json.dumps(err_cand), encoding="utf-8")

            # n == 0 drops lock p99 metric -> MISSING -> fails --fail-on-regression.
            zero_cand = make_report(search_p95=8.0, hook_p95=10.0, lock_p99=20.0, noisy=False)
            zero_cand["daemon"]["sqlite_lock_contention_search"]["n"] = 0
            p_zero.write_text(json.dumps(zero_cand), encoding="utf-8")

            # Noisy over-budget without regression demotes to NOISY and passes --fail-on-regression.
            noisy_base = make_report(search_p95=30.0, hook_p95=10.0, lock_p99=20.0, noisy=True)
            noisy_cand = make_report(search_p95=30.0, hook_p95=10.0, lock_p99=20.0, noisy=True)
            p_nbase = root / "nbase.json"
            p_ncand = root / "ncand.json"
            p_nbase.write_text(json.dumps(noisy_base), encoding="utf-8")
            p_ncand.write_text(json.dumps(noisy_cand), encoding="utf-8")
            noisy_over_diff = PB.compare_reports(noisy_base, noisy_cand)
            self.assertEqual(noisy_over_diff["over_budget_count"], 0)
            self.assertEqual(
                {r["metric"]: r["status"] for r in noisy_over_diff["rows"]}["1k.mcp_search_p95_ms"],
                "NOISY",
            )
            self.assertEqual(PB.main(["compare", str(p_nbase), str(p_ncand), "--fail-on-regression"]), 0)

            # Different profiles fail with a clear profile-mismatch error.
            quick_rep = make_report(search_p95=8.0, hook_p95=10.0, lock_p99=20.0, noisy=False)
            quick_rep["meta"]["profile"] = "quick"
            phase0_rep = make_report(search_p95=8.0, hook_p95=10.0, lock_p99=20.0, noisy=False)
            phase0_rep["meta"]["profile"] = "phase0"
            with self.assertRaises(ValueError):
                PB.compare_reports(quick_rep, phase0_rep)
            p_q = root / "quick.json"
            p_p0 = root / "phase0.json"
            p_q.write_text(json.dumps(quick_rep), encoding="utf-8")
            p_p0.write_text(json.dumps(phase0_rep), encoding="utf-8")
            self.assertEqual(PB.main(["compare", str(p_q), str(p_p0), "--fail-on-regression"]), 2)

            self.assertEqual(PB.main(["compare", str(p_base), str(p_over), "--fail-on-regression"]), 1)
            self.assertEqual(PB.main(["compare", str(p_base), str(p_miss), "--fail-on-regression"]), 1)
            self.assertEqual(PB.main(["compare", str(p_base), str(p_err), "--fail-on-regression"]), 1)
            self.assertEqual(PB.main(["compare", str(p_base), str(p_zero), "--fail-on-regression"]), 1)

    def test_extract_key_metrics_phase0_report(self) -> None:
        phase0_report = {
            "meta": {"profile": "phase0", "noisy": False},
            "scales": {
                "1000": {
                    "indexing": {"index_ms": 120.5},
                    "db_sizes_mb": {"brain.db": 0.8, "cache.db": 1.3},
                    "mcp_boot": {"tools_list_total": {"p95_ms": 11.2}},
                    "mcp_search": {"p50_ms": 5.1, "p95_ms": 9.8},
                    "hooks_and_cli": {
                        "hook_session_start": {"p50_ms": 9.0, "p95_ms": 11.1},
                    },
                },
                "10000": {
                    "indexing": {"index_ms": 1100.0},
                    "db_sizes_mb": {"brain.db": 5.5, "cache.db": 11.2},
                    "mcp_search": {"p50_ms": 14.0, "p95_ms": 22.0},
                    "hooks_and_cli": {
                        "hook_session_start": {"p50_ms": 11.0, "p95_ms": 13.5},
                    },
                },
            },
            "daemon": {
                "notes": 1000,
                "max_rss_mb": 20.5,
                "incremental_save_to_searchable": {"n": 3, "p95_ms": 110.0},
                "sqlite_lock_contention_search": {"n": 40, "p95_ms": 18.0, "p99_ms": 24.5, "errors": 0},
            },
            "rooms": {"scales": {}},
        }
        flat = PB.extract_key_metrics(phase0_report)
        self.assertEqual(flat["1k.mcp_search_p95_ms"], 9.8)
        self.assertEqual(flat["10k.mcp_search_p95_ms"], 22.0)
        self.assertEqual(flat["10k.hook_session_start_p95_ms"], 13.5)
        self.assertEqual(flat["1k.lock_contention_search_p99_ms"], 24.5)
        self.assertEqual(flat["1k.daemon_max_rss_mb"], 20.5)

    def test_rooms_regression_gate_budgets_and_single_room_watch(self) -> None:
        def make_rooms_report(
            startup_200: float,
            fds_200: int,
            wake_200: float,
            single_200: float,
        ) -> dict:
            return {
                "meta": {"profile": "full", "noisy": False},
                "scales": {},
                "daemon": {},
                "rooms": {
                    "scales": {
                        "50": {
                            "listen_startup_ready_ms": 80.0,
                            "listen_fds": 18,
                            "listen_tail_wakeup": {"p50_ms": 4.0, "p95_ms": 8.0},
                            "single_room_watch_wakeup": {"p50_ms": 0.5, "p95_ms": 1.2},
                        },
                        "200": {
                            "listen_startup_ready_ms": startup_200,
                            "listen_fds": fds_200,
                            "listen_tail_wakeup": {"p50_ms": wake_200 * 0.7, "p95_ms": wake_200},
                            "single_room_watch_wakeup": {"p50_ms": single_200 * 0.6, "p95_ms": single_200},
                        },
                    }
                },
            }

        base = make_rooms_report(startup_200=120.0, fds_200=20, wake_200=10.0, single_200=0.8)
        flat = PB.extract_key_metrics(base)
        self.assertEqual(flat["rooms_50.single_room_watch_wakeup_p95_ms"], 1.2)
        self.assertEqual(flat["rooms_200.single_room_watch_wakeup_p95_ms"], 0.8)

        # All metrics within budget and non-regressed pass cleanly.
        ok_diff = PB.compare_reports(base, make_rooms_report(110.0, 19, 9.0, 0.9))
        self.assertEqual(ok_diff["regressed_count"], 0)
        self.assertEqual(ok_diff["over_budget_count"], 0)

        # Single-room watch regression (0.8 ms -> 8.0 ms) is caught as REGRESSED.
        single_reg = PB.compare_reports(base, make_rooms_report(110.0, 19, 9.0, 8.0))
        statuses = {r["metric"]: r["status"] for r in single_reg["rows"]}
        self.assertEqual(statuses["rooms_200.single_room_watch_wakeup_p95_ms"], "REGRESSED")
        self.assertEqual(single_reg["regressed_count"], 1)

        # Budget violations (>300 ms startup, >30 FDs, >25 ms wakeup) are caught even without relative jump.
        slow_base = make_rooms_report(startup_200=340.0, fds_200=35, wake_200=28.0, single_200=0.8)
        slow_cand = make_rooms_report(startup_200=345.0, fds_200=35, wake_200=28.5, single_200=0.8)
        over = PB.compare_reports(slow_base, slow_cand)
        over_statuses = {r["metric"]: r["status"] for r in over["rows"]}
        self.assertEqual(over_statuses["rooms_200.listen_startup_ready_ms"], "OVER_BUDGET")
        self.assertEqual(over_statuses["rooms_200.listen_fds"], "OVER_BUDGET")
        self.assertEqual(over_statuses["rooms_200.listen_wakeup_p95_ms"], "OVER_BUDGET")
        self.assertEqual(over["over_budget_count"], 3)

    def test_single_room_watch_samples_every_full_profile_trial_up_to_eight(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            brain = pathlib.Path(td) / "release" / "brain-standin"
            brain.parent.mkdir(parents=True)
            brain.write_text(STANDIN_BRAIN, encoding="utf-8")
            brain.chmod(brain.stat().st_mode | stat.S_IXUSR)
            # The full profile runs 6 trials: all 6 are sampled, none dropped at the old cap of 4.
            full = PB.bench_rooms_surface(str(brain), room_counts=(2,), trials=6, seed=1)
            self.assertEqual(full["scales"]["2"]["single_room_watch_wakeup"]["n"], 6)
            # Past 8 trials the single-room watch stops sampling.
            capped = PB.bench_rooms_surface(str(brain), room_counts=(2,), trials=10, seed=1)
            self.assertEqual(capped["scales"]["2"]["single_room_watch_wakeup"]["n"], 8)

    def test_failure_paths_rooms_and_daemon_early_exit(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            # 1. Stub whose `listen` exits immediately without printing ready.
            bad_listen = root / "release" / "brain-bad-listen"
            bad_listen.parent.mkdir(parents=True)
            bad_listen.write_text(
                STANDIN_BRAIN.replace('if cmd == "listen":', 'if cmd == "listen":\n    sys.exit(1)\nif False:'),
                encoding="utf-8",
            )
            bad_listen.chmod(bad_listen.stat().st_mode | stat.S_IXUSR)
            with self.assertRaises(RuntimeError):
                PB.bench_rooms_surface(str(bad_listen), room_counts=(2,), trials=1, seed=1)

            # 2. Stub whose `room post` fails non-zero.
            bad_post = root / "release" / "brain-bad-post"
            bad_post.write_text(
                STANDIN_BRAIN.replace('if sub in ("new", "post"):', 'if sub == "post":\n        sys.exit(1)\n    if sub == "new":'),
                encoding="utf-8",
            )
            bad_post.chmod(bad_post.stat().st_mode | stat.S_IXUSR)
            with self.assertRaises(RuntimeError):
                PB.bench_rooms_surface(str(bad_post), room_counts=(2,), trials=1, seed=1)

            # 3. Stub whose `room watch` exits immediately without printing ready (must not spin).
            bad_watch = root / "release" / "brain-bad-watch"
            bad_watch.write_text(
                STANDIN_BRAIN.replace('if sub == "watch":', 'if sub == "watch":\n        sys.exit(1)\n    if False:'),
                encoding="utf-8",
            )
            bad_watch.chmod(bad_watch.stat().st_mode | stat.S_IXUSR)
            with self.assertRaises(RuntimeError):
                PB.bench_rooms_surface(str(bad_watch), room_counts=(2,), trials=1, seed=1)

            # 4. Stub whose `daemon` exits early without completing pass 1.
            bad_daemon = root / "release" / "brain-bad-daemon"
            bad_daemon.write_text(
                STANDIN_BRAIN.replace('if cmd == "daemon":', 'if cmd == "daemon":\n    sys.exit(1)\nif False:'),
                encoding="utf-8",
            )
            bad_daemon.chmod(bad_daemon.stat().st_mode | stat.S_IXUSR)
            with self.assertRaises(RuntimeError):
                PB.bench_daemon_surface(str(bad_daemon), num_notes=10, seed=1, idle_window_s=0.0, incr_trials=1, burst_notes=2, burst_wait_s=0.1)

            # A save that is never indexed: the error carries what the daemon had said.
            deaf_daemon = root / "release" / "brain-deaf-daemon"
            deaf_daemon.write_text(
                STANDIN_BRAIN.replace(
                    'seen = set()\n    while True:',
                    'print("the daemon said why", file=sys.stderr, flush=True)\n    seen = set()\n    while False:',
                ).replace('if cmd == "mcp":', 'if cmd == "daemon":\n    import signal\n    signal.pause()\n\nif cmd == "mcp":'),
                encoding="utf-8",
            )
            deaf_daemon.chmod(deaf_daemon.stat().st_mode | stat.S_IXUSR)
            with self.assertRaisesRegex(TimeoutError, "the daemon said why"):
                PB.bench_daemon_surface(str(deaf_daemon), num_notes=10, seed=1, idle_window_s=0.0, incr_trials=1, burst_notes=2, burst_wait_s=0.1, save_wait_s=0.5)

            # 5. init_empty_vault disables usage telemetry sends in config.toml and errors if missing.
            tmp_w, v_w, bh_w, _, env_w = PB.isolated_workspace("brain-perf-usage-")
            try:
                PB.init_empty_vault(str(bad_daemon), v_w, env_w)
                cfg_text = (bh_w / "config" / "config.toml").read_text(encoding="utf-8")
                self.assertIn("[usage]", cfg_text)
                self.assertIn("send = false", cfg_text)
            finally:
                import shutil
                shutil.rmtree(tmp_w, ignore_errors=True)

            bad_init = root / "release" / "brain-no-cfg"
            bad_init.write_text(
                "#!/usr/bin/env python3\nimport sys\nsys.exit(0)\n",
                encoding="utf-8",
            )
            bad_init.chmod(bad_init.stat().st_mode | stat.S_IXUSR)
            tmp_nc, v_nc, _, _, env_nc = PB.isolated_workspace("brain-perf-nocfg-")
            try:
                with self.assertRaises(RuntimeError):
                    PB.init_empty_vault(str(bad_init), v_nc, env_nc)
            finally:
                import shutil
                shutil.rmtree(tmp_nc, ignore_errors=True)

    def test_end_to_end_cli_run_and_compare_with_standin_brain(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            stub = root / "release" / "brain"
            stub.parent.mkdir(parents=True)
            stub.write_text(STANDIN_BRAIN, encoding="utf-8")
            stub.chmod(stub.stat().st_mode | stat.S_IXUSR)

            out_a = root / "a.json"
            out_b = root / "b.json"
            md_diff = root / "diff.md"

            rc = PB.main([
                "run",
                "--bin", str(stub),
                "--profile", "smoke",
                "--max-load-ratio", "100.0",
                "--out", str(out_a),
            ])
            self.assertEqual(rc, 0)
            rep_a = json.loads(out_a.read_text(encoding="utf-8"))
            self.assertEqual(rep_a["meta"]["schema_version"], PB.SCHEMA_VERSION)
            self.assertIn("20", rep_a["scales"])
            self.assertIn("3", rep_a["rooms"]["scales"])
            self.assertEqual(rep_a["daemon"]["sqlite_lock_contention_search"]["errors"], 0)
            self.assertGreater(rep_a["daemon"]["incremental_save_to_searchable"]["n"], 0)

            # Mutate a copy to simulate a regression and verify CLI compare exit code 1.
            rep_b = json.loads(out_a.read_text(encoding="utf-8"))
            rep_b["meta"]["noisy"] = False
            rep_a["meta"]["noisy"] = False
            out_a.write_text(json.dumps(rep_a), encoding="utf-8")
            rep_b["scales"]["20"]["mcp_search"]["p95_ms"] = (
                rep_b["scales"]["20"]["mcp_search"]["p95_ms"] * 3.0 + 20.0
            )
            out_b.write_text(json.dumps(rep_b), encoding="utf-8")

            rc_cmp = subprocess.run(
                [
                    sys.executable, "-I", str(SCRIPT),
                    "compare", str(out_a), str(out_b),
                    "--markdown", str(md_diff),
                    "--fail-on-regression",
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(rc_cmp.returncode, 1)
            md_text = md_diff.read_text(encoding="utf-8")
            self.assertIn("REGRESSED", md_text)
            self.assertIn("20.mcp_search_p95_ms", md_text)

    def large_run(self, root: pathlib.Path, scales: dict[int, int], stub_text: str = STANDIN_BRAIN) -> tuple[int, dict]:
        """`run --profile large` over tiny scales, with its scratch homes made under `root`."""
        stub = root / "release" / "brain"
        stub.parent.mkdir(parents=True, exist_ok=True)
        stub.write_text(stub_text, encoding="utf-8")
        stub.chmod(stub.stat().st_mode | stat.S_IXUSR)
        scratch = root / "scratch"
        scratch.mkdir(exist_ok=True)
        out = root / "large.json"
        with (
            mock.patch.object(PB, "LARGE_SCALES", scales),
            # Tiny scales need no floor, whatever this machine has free.
            mock.patch.object(PB, "LARGE_DISK_FLOOR", 0),
            mock.patch.object(PB, "LARGE_MEMORY_FLOOR", 0),
            mock.patch.object(tempfile, "tempdir", str(scratch)),
            mock.patch.object(PB.time, "sleep", lambda s, real=time.sleep: real(min(s, 0.05))),
            mock.patch.dict(os.environ, {"ORT_DYLIB_PATH": "/nowhere/libonnxruntime.dylib"}),
        ):
            rc = PB.main(["run", "--bin", str(stub), "--profile", "large", "--out", str(out),
                          "--markdown", str(root / "large.md")])
        self.assertEqual(list(scratch.iterdir()), [], "a scratch home was left behind")
        return rc, json.loads(out.read_text(encoding="utf-8"))

    def small_run(
        self, root: pathlib.Path, argv: list[str], env: dict[str, str], stub_text: str = STANDIN_BRAIN
    ) -> int:
        stub = root / "release" / "brain"
        stub.parent.mkdir(parents=True, exist_ok=True)
        stub.write_text(stub_text, encoding="utf-8")
        stub.chmod(stub.stat().st_mode | stat.S_IXUSR)
        scratch = root / "scratch"
        scratch.mkdir(exist_ok=True)
        with (
            mock.patch.object(PB, "SMALL_SCALES", (20, 40)),
            mock.patch.object(tempfile, "tempdir", str(scratch)),
            mock.patch.dict(os.environ, env),
        ):
            rc = PB.main(["run", "--bin", str(stub), "--profile", "small", "--out", str(root / "small.json"),
                          "--markdown", str(root / "small.md"), *argv])
        self.assertEqual(list(scratch.iterdir()), [], "a scratch home was left behind")
        return rc

    def test_small_profile_times_searches_with_the_models_in_reach(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            models = root / "models"
            (models / "embed").mkdir(parents=True)
            (models / "embed" / "model.onnx").write_bytes(b"weights")
            (models / "coreml").mkdir()
            rc = self.small_run(root, ["--models", str(models)], {"ORT_DYLIB_PATH": str(root / "ort")})
            self.assertEqual(rc, 0)
            rep = json.loads((root / "small.json").read_text(encoding="utf-8"))
            self.assertEqual(list(rep["scales"]), ["20", "40"])
            self.assertEqual(rep["scales"]["40"]["mcp_search"]["n"], 40)
            self.assertIn("mcp_search", (root / "small.md").read_text(encoding="utf-8"))

    def test_small_profile_refuses_to_time_searches_without_the_embedding(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            with self.assertRaisesRegex(SystemExit, "embed"):
                self.small_run(root, [], {"ORT_DYLIB_PATH": str(root / "ort")})

    def test_small_profile_refuses_a_run_that_measured_something_else(self) -> None:
        def broken(old: str, new: str) -> str:
            self.assertIn(old, STANDIN_BRAIN)
            return STANDIN_BRAIN.replace(old, new)

        for why, stub in (
            ("not every search was embedded", broken('ran.write(msg["params"]', 'ran.write("" and msg["params"]')),
            ("not every search was embedded", broken(
                'calls = len(set(scored.read_text(encoding="utf-8").splitlines()))',
                'calls = min(len(set(scored.read_text(encoding="utf-8").splitlines())), 40)')),
            ("not every search was embedded", broken('"rerank_calls": calls', '"rerank_calls": 0')),
            ("brain status failed", broken("    models = {", "    sys.exit(1)\n    models = {")),
            ("not holding the models", broken('"shared_models": models', '"shared_models": None')),
            ("search_my_brain failed", broken('"text": "ok"}]}}', '"text": "ok"}], "isError": True}}')),
            ("without a vector", broken("10 embedded, 0 failed, 0 pending", "9 embedded, 1 failed, 0 pending")),
            ("without a vector", broken("10 embedded, 0 failed, 0 pending", "9 embedded, 0 failed, 1 pending")),
            ("never held the models", broken("Shared models: ready (stub)", "Shared models: off")
                .replace('if cmd == "daemon":\n', 'if cmd == "daemon":\n    sys.exit(1)\n')),
        ):
            with self.subTest(why=why), tempfile.TemporaryDirectory() as td:
                root = pathlib.Path(td)
                (root / "models").mkdir()
                with self.assertRaisesRegex(RuntimeError, why):
                    self.small_run(root, ["--models", str(root / "models")], {"ORT_DYLIB_PATH": "/ort"}, stub)

    def test_small_profile_needs_a_runtime_and_a_models_folder(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            (root / "models").mkdir()
            (root / "file").write_bytes(b"")
            with self.assertRaisesRegex(SystemExit, "embed"):
                self.small_run(root, ["--models", str(root / "models")], {"ORT_DYLIB_PATH": ""})
            with self.assertRaisesRegex(SystemExit, "embed"):
                self.small_run(root, ["--models", str(root / "file")], {"ORT_DYLIB_PATH": "/ort"})
            with self.assertRaises(SystemExit) as usage, contextlib.redirect_stderr(io.StringIO()) as said:
                PB.main(["run", "--bin", str(root / "file"), "--models", str(root / "models")])
            self.assertEqual(usage.exception.code, 2)
            self.assertIn("--models goes with --profile small", said.getvalue())

    def test_small_profile_kills_a_daemon_that_will_not_stop(self) -> None:
        with tempfile.TemporaryDirectory() as td, mock.patch.object(PB, "DAEMON_STOP_S", 0.2):
            root = pathlib.Path(td)
            (root / "models").mkdir()
            pidfile = root / "daemon.pid"
            stub = STANDIN_BRAIN.replace(
                'if cmd == "daemon":\n',
                'if cmd == "daemon":\n    import signal\n    signal.signal(signal.SIGTERM, signal.SIG_IGN)\n'
                f'    pathlib.Path({str(pidfile)!r}).write_text(str(os.getpid()))\n',
            )
            self.assertEqual(
                self.small_run(root, ["--models", str(root / "models")], {"ORT_DYLIB_PATH": "/ort"}, stub), 0
            )
            self.assert_dead(pidfile)

    def test_small_compare_needs_two_like_runs(self) -> None:
        def report(scales: tuple[str, ...] = ("1000", "5000"), **meta: object) -> dict:
            search = {"p50_ms": 70.0, "p95_ms": 80.0}
            return {"meta": {"profile": "small", "seed": 1, "ncpu": 8, "machine": "arm64", **meta},
                    "scales": {n: {"mcp_search": search} for n in scales}}

        PB.compare_reports(report(), report())
        unprofiled = report()
        del unprofiled["meta"]["profile"]
        for other in (unprofiled, report(seed=2), report(ncpu=4), report(machine="x86_64"),
                      report(ort_enabled=False), report(("1000",))):
            with self.assertRaisesRegex(ValueError, "one seed"):
                PB.compare_reports(report(), other)
            with self.assertRaisesRegex(ValueError, "one seed"):
                PB.compare_reports(other, report())
        with self.assertRaisesRegex(ValueError, "quiet"):
            PB.compare_reports(report(noisy=True), unprofiled)

    def test_a_slower_small_search_is_a_regression_and_a_noisy_run_is_no_floor(self) -> None:
        def report(p50: float, noisy: bool = False) -> dict:
            search = {"p50_ms": p50, "p95_ms": p50 * 1.2, "n": 40}
            return {"meta": {"profile": "small", "noisy": noisy},
                    "scales": {"1000": {"mcp_search": search}, "5000": {"mcp_search": search}}}

        slower = PB.compare_reports(report(70.0), report(100.0))
        regressed = {r["metric"] for r in slower["rows"] if r["status"] == "REGRESSED"}
        self.assertIn("1k.mcp_search_p50_ms", regressed)
        self.assertIn("5k.mcp_search_p95_ms", regressed)
        self.assertEqual(PB.compare_reports(report(70.0), report(72.0))["regressed_count"], 0)
        with self.assertRaisesRegex(ValueError, "quiet"):
            PB.compare_reports(report(70.0), report(100.0, noisy=True))
        # An embedded search is judged against its baseline, not the budgets of a search by words.
        same = PB.compare_reports(report(70.0), report(70.0))
        self.assertEqual({r["status"] for r in same["rows"]}, {"PASS"})

    def test_large_profile_reports_every_figure_and_labels_word_search(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            rc, rep = self.large_run(root, {20: 60, 40: 60})
            self.assertEqual(rc, 0, rep)
            self.assertEqual(list(rep["large"]), ["20", "40"])
            s = rep["large"]["40"]
            self.assertEqual(s["exchanges"], round(40 * 550_000 / 312_000))
            for key in ("incremental_save_to_searchable", "mcp_search", "exchange_search"):
                self.assertGreater(s[key]["n"], 0, key)
            self.assertGreater(s["index_mb"], 0)
            self.assertGreaterEqual(s["peak_rss_mb"], s["max_rss_mb"])
            self.assertNotIn("sqlite_lock_contention_search", s)
            md = (root / "large.md").read_text(encoding="utf-8")
            self.assertIn("word search only", md)
            self.assertIn("hook wait, session start", md)
            with self.assertRaises(ValueError):
                PB.compare_reports(rep, rep)

    def test_large_profile_refuses_a_scale_it_has_no_room_for(self) -> None:
        with tempfile.TemporaryDirectory() as td, mock.patch.object(PB, "free_memory_bytes", lambda: 0):
            rc, rep = self.large_run(pathlib.Path(td), {20: 60})
            self.assertEqual(rc, 1)
            self.assertIn("not enough free memory", rep["large"]["20"]["refused"])

    def test_large_profile_refuses_a_binary_that_would_fetch_the_model(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            shipped = root / "release" / "lib" / "libonnxruntime.dylib"
            shipped.parent.mkdir(parents=True)
            shipped.write_bytes(b"")
            with self.assertRaisesRegex(SystemExit, "download the model"):
                self.large_run(root, {20: 60})

    def hung_daemon(self, pidfile: pathlib.Path, started: pathlib.Path | None = None) -> str:
        """A stand-in whose daemon records its pid outside the scratch home and never gets ready.
        It says on the pipe `started`, if given, that the pid is recorded."""
        return STANDIN_BRAIN.replace(
            'if cmd == "daemon":',
            f'if cmd == "daemon":\n    pathlib.Path({str(pidfile)!r}).write_text(str(os.getpid()))\n'
            + (f"    pathlib.Path({str(started)!r}).write_text('started')\n" if started else "")
            + '    import signal\n    signal.pause()',
        )

    def assert_dead(self, pidfile: pathlib.Path) -> None:
        pid = int(pidfile.read_text())
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return
        os.kill(pid, signal.SIGKILL)
        self.fail("the daemon was left running")

    def test_large_profile_stops_a_scale_at_its_limit_and_cleans_up(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            pidfile = pathlib.Path(td) / "daemon.pid"
            rc, rep = self.large_run(pathlib.Path(td), {20: 10}, self.hung_daemon(pidfile))
            self.assertEqual(rc, 1)
            self.assertEqual(rep["large"]["20"], {"stopped": "passed its 10 s limit"})
            self.assert_dead(pidfile)

    def test_a_signalled_run_cleans_up(self) -> None:
        for profile, sig in itertools.product(("large", "small"), (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)):
            with self.subTest(profile=profile, sig=sig.name), tempfile.TemporaryDirectory() as td:
                root = pathlib.Path(td)
                pidfile = root / "daemon.pid"
                stub = root / "release" / "brain"
                stub.parent.mkdir(parents=True)
                started = root / "started"
                os.mkfifo(started)
                stub.write_text(self.hung_daemon(pidfile, started), encoding="utf-8")
                stub.chmod(stub.stat().st_mode | stat.S_IXUSR)
                scratch = root / "scratch"
                scratch.mkdir()
                out = root / "large.json"
                extra = ["--profile", profile]
                if profile == "small":
                    (root / "models").mkdir()
                    extra += ["--models", str(root / "models")]
                # A background shell hands SIGINT down ignored, so the child takes it back.
                code = (
                    "import importlib.util, signal, sys; "
                    "signal.signal(signal.SIGINT, signal.default_int_handler); "
                    f"spec = importlib.util.spec_from_file_location('pb', {str(SCRIPT)!r}); "
                    "pb = importlib.util.module_from_spec(spec); spec.loader.exec_module(pb); "
                    "pb.LARGE_SCALES = {20: 60}; pb.SMALL_SCALES = (20,); pb.LARGE_DISK_FLOOR = pb.LARGE_MEMORY_FLOOR = 0; "
                    f"sys.exit(pb.main(['run', '--bin', {str(stub)!r}, *{extra!r}, "
                    f"'--out', {str(out)!r}]))"
                )
                proc = subprocess.Popen(
                    [sys.executable, "-I", "-B", "-c", code],
                    env={**os.environ, "TMPDIR": str(scratch), "ORT_DYLIB_PATH": "/ort"},
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    start_new_session=True,
                )
                # Both ends, so that neither this open nor the stand-in's waits for the other.
                said = os.open(started, os.O_RDWR)

                def ended(proc=proc, said=said) -> None:
                    proc.wait()
                    os.write(said, b"ended")

                watch = threading.Thread(target=ended)
                watch.start()
                try:
                    self.assertEqual(os.read(said, 7), b"started", "the run never started its daemon")
                    # To the harness alone, as `kill <pid>` would.
                    os.kill(proc.pid, sig)
                    # `large` reports the scale it was stopped in; `small` has one figure or none.
                    self.assertEqual(proc.wait(), 1 if profile == "large" else -signal.SIGINT)
                finally:
                    if proc.poll() is None:
                        os.killpg(proc.pid, signal.SIGKILL)
                    watch.join()
                    os.close(said)
                self.assert_dead(pidfile)
                self.assertEqual(list(scratch.iterdir()), [])
                if profile == "large":
                    rep = json.loads(out.read_text(encoding="utf-8"))
                    self.assertEqual(rep["large"]["20"], {"stopped": "interrupted"})

    def test_large_profile_fails_a_scale_whose_past_exchanges_brain_does_not_hold(self) -> None:
        with tempfile.TemporaryDirectory() as td, mock.patch.object(PB, "generate_exchanges", lambda *a: None):
            rc, rep = self.large_run(pathlib.Path(td), {20: 60})
            self.assertEqual(rc, 1)
            self.assertIn("holds 0 past exchanges", rep["large"]["20"]["failed"])

    def test_the_hook_budget_in_the_report_is_brain_s(self) -> None:
        hook = SCRIPT.parent.parent / "crates" / "brain" / "src" / "hook.rs"
        self.assertIn(f"BUDGET: Duration = Duration::from_millis({PB.HOOK_BUDGET_MS});", hook.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main(verbosity=2)
