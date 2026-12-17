#!/usr/bin/env python3
"""Deterministic, zero-runtime-cost performance benchmark harness for omit-nz/brain.

Runs a pinned brain binary against reproducible seeded synthetic vaults inside
isolated temporary BRAIN_HOME and HOME directories. Never touches the caller's
live brain, live daemon, or personal notes.

Subcommands:
  run       Execute a benchmark profile (quick, full, phase0, large, floors) and emit
            JSON/Markdown. `large` is run by hand only, never in CI: hours and gigabytes at its
            top scales, all of them or the one `--scale` names. `floors` times search and due on
            a vault where a tenth of the notes are under a floor, for a caller that meets it and
            one that does not, against `--baseline-bin`, a release from before floors.
  compare   Compare candidate JSON against baseline JSON with load-aware gating.
  generate  Materialise a deterministic synthetic vault at a chosen directory.
"""

from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import math
import os
import platform
import random
import select
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any, Callable

DEFAULT_SEED = 20261211
DEFAULT_MAX_LOAD_RATIO = 0.65
DEFAULT_MAX_REL_REGRESSION = 0.15
DEFAULT_MIN_ABS_MS = 2.0

SCHEMA_VERSION = 1

# The `large` profile: note scales, each with its wall-clock limit in seconds.
LARGE_SCALES = {10_000: 1800, 31_000: 3600, 156_000: 14400, 312_000: 28800}
EXCHANGES_PER_NOTE = 550_000 / 312_000
# What a scale needs free before it starts: a floor, then a share for each note and its exchanges.
LARGE_DISK_FLOOR, LARGE_DISK_PER_NOTE = 2 * 1024**3, 24 * 1024
LARGE_MEMORY_FLOOR, LARGE_MEMORY_PER_NOTE = 2 * 1024**3, 8 * 1024
# How a scale ends without figures, and what brain allows a hook (`BUDGET` in hook.rs).
UNFINISHED = ("refused", "stopped", "failed")
HOOK_BUDGET_MS = 250
LARGE_SEARCH_MODE = (
    "word search only: no ONNX Runtime and no model, so no vector search and no rerank, "
    "and search_my_brain reads no past exchanges"
)

# The `floors` profile: its note scales, the calls timed per arm, and how far over the binary
# from before floors a p95 may be.
FLOOR_SCALES = (1_000, 10_000)
FLOOR_ITERS = 100
FLOOR_BOUND = 0.10
FLOOR_FOLDER = "floored"

TOPICS = (
    "billing", "onboarding", "deployment", "postgres", "sqlite", "auth",
    "oauth", "webhook", "stripe", "dns", "tls", "cloudflare", "nginx",
    "backup", "restore", "incident", "runbook", "pricing", "contract",
    "invoice", "payroll", "hiring", "security", "audit", "gdpr",
    "privacy", "retention", "caching", "indexing", "search", "ranking",
    "embeddings", "onnx", "launchd", "macos", "linux", "windows",
    "testing", "ci", "release", "signing", "notarization", "telemetry",
    "metrics", "latency", "memory", "profiling", "rooms", "watchers",
    "transcripts",
)

CLIENTS = (
    "acme", "northwind", "globex", "initech", "umbrella", "soylent",
    "stark", "wayne", "cyberdyne", "hooli", "piedpiper", "aperture",
    "blackmesa", "tyrell", "weyland", "massive", "veridian", "wonka",
    "oscorp", "monarch",
)

KINDS = ("knowledge", "rule", "history")

FOLDERS = ("notes", "clients", "ops", "decisions", "guides")

SEARCH_QUERIES = (
    "northwind billing configuration",
    "zephyr-protocol port northwind",
    "quartz-pipeline retry backoff",
    "postgres backup failover timeout",
    "cloudflare tls certificate renewal",
    "sqlite indexing lock contention",
    "nonexistent xylophone quantum gap query",
    "stripe webhook",
)

# Concrete regression ceilings (p95 ms unless metric ends in _p99_ms / _mb / _fds).
BUDGETS: dict[str, dict[str, float]] = {
    "1k": {
        "hook_session_start_p95_ms": 12.0,
        "hook_post_write_non_note_p95_ms": 10.0,
        "hook_post_write_note_p95_ms": 10.0,
        "cli_due_p95_ms": 15.0,
        "cli_status_p95_ms": 15.0,
        "cli_room_new_p95_ms": 15.0,
        "mcp_boot_tools_list_p95_ms": 15.0,
        "mcp_search_p95_ms": 12.0,
        "mcp_capture_p95_ms": 10.0,
        "mcp_room_post_plain_p95_ms": 10.0,
        "mcp_room_new_p95_ms": 10.0,
        "daemon_save_to_searchable_p95_ms": 150.0,
        "lock_contention_search_p99_ms": 35.0,
        "lock_contention_search_errors": 0.0,
    },
    "10k": {
        "hook_session_start_p95_ms": 15.0,
        "hook_post_write_non_note_p95_ms": 10.0,
        "hook_post_write_note_p95_ms": 10.0,
        "cli_due_p95_ms": 20.0,
        "cli_status_p95_ms": 20.0,
        "cli_room_new_p95_ms": 20.0,
        "mcp_search_p95_ms": 25.0,
        "lock_contention_search_p99_ms": 50.0,
        "lock_contention_search_errors": 0.0,
    },
    "rooms_50": {
        "listen_startup_ready_ms": 150.0,
        "listen_fds": 30.0,
        "listen_wakeup_p95_ms": 20.0,
    },
    "rooms_200": {
        "listen_startup_ready_ms": 300.0,
        "listen_fds": 30.0,
        "listen_wakeup_p95_ms": 25.0,
    },
}


def percentile(values: list[float], p: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    k = (len(ordered) - 1) * (p / 100.0)
    lo = math.floor(k)
    hi = math.ceil(k)
    if lo == hi:
        return ordered[int(k)]
    return ordered[lo] + (ordered[hi] - ordered[lo]) * (k - lo)


def summarize_ms(samples: list[float]) -> dict[str, Any]:
    if not samples:
        return {"n": 0}
    return {
        "n": len(samples),
        "min_ms": round(min(samples), 3),
        "p50_ms": round(percentile(samples, 50.0) or 0.0, 3),
        "p95_ms": round(percentile(samples, 95.0) or 0.0, 3),
        "p99_ms": round(percentile(samples, 99.0) or 0.0, 3),
        "max_ms": round(max(samples), 3),
        "mean_ms": round(sum(samples) / len(samples), 3),
    }


def host_load() -> dict[str, Any]:
    ncpu = os.cpu_count() or 1
    try:
        l1, l5, l15 = os.getloadavg()
    except OSError:
        l1, l5, l15 = 0.0, 0.0, 0.0
    return {
        "load_1m": round(l1, 2),
        "load_5m": round(l5, 2),
        "load_15m": round(l15, 2),
        "ncpu": ncpu,
        "load_ratio": round(l1 / ncpu, 3),
    }


def is_noisy_load(load: dict[str, Any], max_ratio: float) -> bool:
    return float(load.get("load_ratio", 0.0)) > max_ratio


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def check_binary_release(bin_path: Path, allow_debug: bool) -> None:
    if not bin_path.is_file():
        raise SystemExit(f"binary not found: {bin_path}")
    if not os.access(bin_path, os.X_OK):
        raise SystemExit(f"binary is not executable: {bin_path}")
    resolved = str(bin_path.resolve())
    if not allow_debug and ("/target/debug/" in resolved or resolved.endswith("/debug/brain")):
        raise SystemExit(
            f"refusing debug binary {bin_path}: build with `cargo build --release --bin brain` "
            "or pass --allow-debug explicitly"
        )


def assert_isolated_dir(path: Path) -> None:
    """Require benchmark outputs to stay strictly under the temp root and never touch live brain dirs."""
    resolved = path.resolve()
    real_home = Path.home().resolve()
    if resolved == real_home:
        raise RuntimeError(f"refusing user home path: {resolved}")
    live_brain_dirs = (
        real_home / "omit-brain",
        real_home / "Library" / "Application Support" / "nz.omit.brain",
        real_home / ".local" / "share" / "brain",
        real_home / ".config" / "brain",
    )
    for bad in live_brain_dirs:
        if resolved == bad or bad in resolved.parents:
            raise RuntimeError(f"refusing live brain path: {resolved}")
    temp_roots = {Path(tempfile.gettempdir()).resolve()}
    if Path("/tmp").exists():
        temp_roots.add(Path("/tmp").resolve())
    if not any(root in resolved.parents for root in temp_roots):
        raise RuntimeError(
            f"refusing path outside temp root ({sorted(str(r) for r in temp_roots)}): {resolved}"
        )


def isolated_workspace(prefix: str) -> tuple[Path, Path, Path, Path, dict[str, str]]:
    """Create an isolated temp root with vault, brain_home, fake home, and sanitized env."""
    tmp = Path(tempfile.mkdtemp(prefix=prefix))
    vault = tmp / "vault"
    bhome = tmp / "brain_home"
    fhome = tmp / "home"
    fhome.mkdir()
    env = make_isolated_env(bhome, fhome)
    return tmp, vault, bhome, fhome, env


def reap_wait4(proc: subprocess.Popen[Any]) -> tuple[int, Any]:
    """Reap a child process with wait4, record its returncode on Popen, and return (rc, rusage)."""
    _, status, rusage = os.wait4(proc.pid, 0)
    rc = os.WEXITSTATUS(status) if os.WIFEXITED(status) else -os.WTERMSIG(status)
    proc.returncode = rc
    return rc, rusage


def make_isolated_env(
    brain_home: Path,
    fake_home: Path,
    extra: dict[str, str] | None = None,
) -> dict[str, str]:
    assert_isolated_dir(brain_home)
    assert_isolated_dir(fake_home)
    tmp_dir = brain_home / "tmp"
    tmp_dir.mkdir(parents=True, exist_ok=True)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(fake_home),
        "BRAIN_HOME": str(brain_home),
        "BRAIN_LAUNCHCTL": "/usr/bin/false",
        "XDG_CONFIG_HOME": str(fake_home / ".config"),
        "XDG_DATA_HOME": str(fake_home / ".local" / "share"),
        "LANG": "en_US.UTF-8",
        "TMPDIR": str(tmp_dir),
    }
    if "ORT_DYLIB_PATH" in os.environ:
        env["ORT_DYLIB_PATH"] = os.environ["ORT_DYLIB_PATH"]
    if extra:
        env.update(extra)
    return env


def maxrss_to_mb(ru_maxrss: int) -> float:
    # macOS reports ru_maxrss in bytes; Linux reports kilobytes.
    if sys.platform == "darwin":
        return ru_maxrss / (1024.0 * 1024.0)
    return ru_maxrss / 1024.0


def run_timed_cmd(
    args: list[str],
    env: dict[str, str],
    stdin_bytes: bytes = b"",
    cwd: Path | None = None,
) -> tuple[int, float, float, float, bytes, bytes]:
    t0 = time.perf_counter_ns()
    proc = subprocess.Popen(
        args,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        cwd=str(cwd) if cwd else None,
    )
    assert proc.stdin is not None and proc.stdout is not None and proc.stderr is not None
    out_chunks: list[bytes] = []
    err_chunks: list[bytes] = []

    def _drain(stream: Any, dest: list[bytes]) -> None:
        try:
            dest.append(stream.read())
        finally:
            stream.close()

    t_out = threading.Thread(target=_drain, args=(proc.stdout, out_chunks), daemon=True)
    t_err = threading.Thread(target=_drain, args=(proc.stderr, err_chunks), daemon=True)
    reaped = False
    try:
        t_out.start()
        t_err.start()
        try:
            if stdin_bytes:
                proc.stdin.write(stdin_bytes)
        except BrokenPipeError:
            pass
        finally:
            proc.stdin.close()
        t_out.join()
        t_err.join()
        rc, rusage = reap_wait4(proc)
        reaped = True
        t1 = time.perf_counter_ns()
    finally:
        if not reaped:
            try:
                proc.kill()
            except OSError:
                pass
            try:
                proc.wait(timeout=5)
            except Exception:
                pass
            for s in (proc.stdin, proc.stdout, proc.stderr):
                try:
                    if s is not None:
                        s.close()
                except Exception:
                    pass
    wall_ms = (t1 - t0) / 1e6
    rss_mb = maxrss_to_mb(rusage.ru_maxrss)
    cpu_ms = (rusage.ru_utime + rusage.ru_stime) * 1000.0
    stdout = b"".join(out_chunks)
    stderr = b"".join(err_chunks)
    return rc, wall_ms, rss_mb, cpu_ms, stdout, stderr


class _DarwinMachTimebaseInfo(ctypes.Structure):
    _fields_ = [
        ("numer", ctypes.c_uint32),
        ("denom", ctypes.c_uint32),
    ]


def mach_ticks_to_ms(ticks: int, numer: int, denom: int) -> float:
    """Convert Mach absolute time ticks to milliseconds using mach_timebase_info."""
    if denom <= 0:
        return 0.0
    return (ticks * numer) / (denom * 1e6)


_DARWIN_LIBSYSTEM: Any = None
_DARWIN_TIMEBASE: tuple[int, int] | None = None


def _darwin_libsystem() -> tuple[Any, tuple[int, int]]:
    global _DARWIN_LIBSYSTEM, _DARWIN_TIMEBASE
    if _DARWIN_LIBSYSTEM is None:
        lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
        lib.proc_pidinfo.argtypes = [
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_uint64,
            ctypes.c_void_p,
            ctypes.c_int,
        ]
        lib.proc_pidinfo.restype = ctypes.c_int
        lib.mach_timebase_info.argtypes = [ctypes.c_void_p]
        lib.mach_timebase_info.restype = ctypes.c_int
        tb = _DarwinMachTimebaseInfo()
        if lib.mach_timebase_info(ctypes.byref(tb)) == 0 and tb.denom > 0:
            _DARWIN_TIMEBASE = (int(tb.numer), int(tb.denom))
        else:
            _DARWIN_TIMEBASE = (1, 1)
        _DARWIN_LIBSYSTEM = lib
    assert _DARWIN_TIMEBASE is not None
    return _DARWIN_LIBSYSTEM, _DARWIN_TIMEBASE


class _DarwinProcTaskInfo(ctypes.Structure):
    _fields_ = [
        ("pti_virtual_size", ctypes.c_uint64),
        ("pti_resident_size", ctypes.c_uint64),
        ("pti_total_user", ctypes.c_uint64),
        ("pti_total_system", ctypes.c_uint64),
        ("pti_threads_user", ctypes.c_uint64),
        ("pti_threads_system", ctypes.c_uint64),
        ("pti_policy", ctypes.c_int32),
        ("pti_faults", ctypes.c_int32),
        ("pti_pageins", ctypes.c_int32),
        ("pti_cow_faults", ctypes.c_int32),
        ("pti_messages_sent", ctypes.c_int32),
        ("pti_messages_received", ctypes.c_int32),
        ("pti_syscalls_mach", ctypes.c_int32),
        ("pti_syscalls_unix", ctypes.c_int32),
        ("pti_csw", ctypes.c_int32),
        ("pti_threadnum", ctypes.c_int32),
        ("pti_numrunning", ctypes.c_int32),
        ("pti_priority", ctypes.c_int32),
    ]


def sample_process_metrics(pid: int) -> dict[str, Any]:
    """Sample live process RSS, CPU ms, threads, unix syscalls, and open FDs."""
    info: dict[str, Any] = {
        "rss_mb": None,
        "cpu_ms": None,
        "threads": None,
        "syscalls_unix": None,
        "open_fds": None,
    }
    if sys.platform == "darwin":
        try:
            lib, (numer, denom) = _darwin_libsystem()
            buf = _DarwinProcTaskInfo()
            ret = lib.proc_pidinfo(pid, 4, 0, ctypes.byref(buf), ctypes.sizeof(buf))
            if ret > 0:
                info["rss_mb"] = round(buf.pti_resident_size / (1024.0 * 1024.0), 2)
                ticks = int(buf.pti_total_user) + int(buf.pti_total_system)
                info["cpu_ms"] = round(mach_ticks_to_ms(ticks, numer, denom), 3)
                info["threads"] = int(buf.pti_threadnum)
                info["syscalls_unix"] = int(buf.pti_syscalls_unix)
        except Exception:
            pass
        try:
            out = subprocess.check_output(
                ["lsof", "-n", "-P", "-p", str(pid)],
                text=True,
                stderr=subprocess.DEVNULL,
            )
            info["open_fds"] = max(0, len(out.strip().splitlines()) - 1)
        except Exception:
            pass
    elif sys.platform.startswith("linux"):
        try:
            status_text = Path(f"/proc/{pid}/status").read_text(encoding="utf-8")
            for line in status_text.splitlines():
                if line.startswith("VmRSS:"):
                    info["rss_mb"] = round(int(line.split()[1]) / 1024.0, 2)
                elif line.startswith("Threads:"):
                    info["threads"] = int(line.split()[1])
        except Exception:
            pass
        try:
            stat_fields = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8").rsplit(")", 1)[1].split()
            ticks = os.sysconf(os.sysconf_names["SC_CLK_TCK"])
            utime = int(stat_fields[11])
            stime = int(stat_fields[12])
            info["cpu_ms"] = round(((utime + stime) / ticks) * 1000.0, 3)
        except Exception:
            pass
        try:
            info["open_fds"] = len(os.listdir(f"/proc/{pid}/fd"))
        except Exception:
            pass
    return info


def generate_synthetic_vault(
    vault_dir: Path,
    num_notes: int,
    num_rooms: int = 10,
    posts_per_room: int = 5,
    seed: int = DEFAULT_SEED,
) -> dict[str, int]:
    """Generate a deterministic markdown vault with notes, links, supersessions, and rooms."""
    rng = random.Random(seed + num_notes)
    vault_dir.mkdir(parents=True, exist_ok=True)
    for folder in FOLDERS:
        (vault_dir / folder).mkdir(exist_ok=True)

    due_count = 0
    supersedes_count = 0
    links_count = 0

    for i in range(num_notes):
        folder = FOLDERS[i % len(FOLDERS)]
        topic1 = TOPICS[rng.randrange(len(TOPICS))]
        topic2 = TOPICS[rng.randrange(len(TOPICS))]
        client = CLIENTS[rng.randrange(len(CLIENTS))]
        kind = KINDS[i % len(KINDS)]
        day = 1 + (i % 28)
        month = 1 + ((i // 28) % 11)
        date_str = f"2026-{month:02d}-{day:02d}"

        fm = [
            "---",
            f"title: {client.title()} {topic1} {topic2} note {i:05d}",
            f"kind: {kind}",
            f"date: {date_str}",
            "owner: bench",
            f"tags: [{topic1}, {topic2}, {client}]",
        ]
        if i % 7 == 0:
            fm.append("review: 2026-11-01")
            due_count += 1
        if i > 20 and i % 50 == 0:
            prev_folder = FOLDERS[(i - 10) % len(FOLDERS)]
            fm.append(f"supersedes: {prev_folder}/note-{i - 10:05d}.md")
            supersedes_count += 1
        fm.append("---")

        links = ""
        if i > 5 and i % 4 == 0:
            t1 = rng.randrange(i)
            t2 = rng.randrange(i)
            links = f"\nSee also [[note-{t1:05d}]] and [[note-{t2:05d}]].\n"
            links_count += 2

        needle = ""
        if i == num_notes // 2:
            needle = "\nNeedle fact: zephyr-protocol port is 7443 for client northwind.\n"
        elif i == num_notes - 1:
            needle = "\nNeedle update: quartz-pipeline retries every 12 seconds after backoff.\n"

        body = (
            f"\n# {client.title()} {topic1} {topic2}\n\n"
            f"This {kind} note documents {topic1} configuration and {topic2} procedures for {client}. "
            f"During the 2026-{month:02d} review, the team verified checksum validation, connection pooling, "
            f"retry budgets, and failover timeouts across staging and production clusters. "
            f"Record index {i:05d} tracks operational parameters for {client} {topic1} workloads.\n"
            f"{needle}{links}"
        )
        (vault_dir / folder / f"note-{i:05d}.md").write_text("\n".join(fm) + body, encoding="utf-8")

    rooms_dir = vault_dir / "rooms"
    rooms_dir.mkdir(exist_ok=True)
    posts_written = 0
    for r in range(num_rooms):
        rname = f"room-{r:03d}"
        rdir = rooms_dir / rname
        rdir.mkdir(exist_ok=True)
        for p in range(posts_per_room):
            ts = f"20261210T{10 + (p // 60):02d}{p % 60:02d}00Z"
            pid = f"019b0000-0000-7000-8000-{r:06d}{p:06d}"
            content = (
                "---\n"
                f"id: {pid}\n"
                f"room: {rname}\n"
                f"author: peer-{p % 3}\n"
                f"posted: 2026-12-10T{10 + (p // 60):02d}:{p % 60:02d}:00Z\n"
                f"title: Update {p} in {rname}\n"
                "visibility: private\n"
                "---\n"
                f"Status update {p} for {rname} covering {TOPICS[(r + p) % len(TOPICS)]}.\n"
            )
            (rdir / f"{ts}-update-{p}.md").write_text(content, encoding="utf-8")
            posts_written += 1

    return {
        "notes": num_notes,
        "due_notes": due_count,
        "supersedes_notes": supersedes_count,
        "wikilinks": links_count,
        "rooms": num_rooms,
        "room_posts": posts_written,
    }


def init_empty_vault(brain_bin: str, vault_dir: Path, env: dict[str, str]) -> float:
    vault_dir.mkdir(parents=True, exist_ok=True)
    rc, wall_ms, _, _, _, err = run_timed_cmd(
        [brain_bin, "init", "--me", "bench", "--vault", str(vault_dir)],
        env=env,
    )
    if rc != 0:
        raise RuntimeError(f"brain init failed ({rc}): {err.decode(errors='replace')}")
    # Ensure isolated runs never attempt usage telemetry network sends.
    cfg = Path(env["BRAIN_HOME"]) / "config" / "config.toml"
    if not cfg.is_file():
        raise RuntimeError(f"brain init did not create config at {cfg}")
    text = cfg.read_text(encoding="utf-8")
    if "[usage]" not in text:
        cfg.write_text(text.rstrip() + "\n\n[usage]\nsend = false\n", encoding="utf-8")
    return round(wall_ms, 3)


def index_vault(brain_bin: str, env: dict[str, str], init_ms: float, note_count: int) -> dict[str, Any]:
    rc, wall_ms, rss_mb, cpu_ms, out, err = run_timed_cmd([brain_bin, "index"], env=env)
    if rc != 0:
        raise RuntimeError(f"brain index failed ({rc}): {err.decode(errors='replace')}")
    return {
        "init_ms": init_ms,
        "index_ms": round(wall_ms, 3),
        "notes_per_sec": round(note_count / max(wall_ms / 1000.0, 1e-6), 1),
        "rss_max_mb": round(rss_mb, 2),
        "cpu_ms": round(cpu_ms, 2),
        "output": (out + err).decode(errors="replace").strip(),
    }


class McpClient:
    def __init__(self, brain_bin: str, env: dict[str, str], extra: tuple[str, ...] = ()):
        self.t_spawn = time.perf_counter_ns()
        self.proc = subprocess.Popen(
            [brain_bin, "mcp", "--door", "other", "--as", "bench-agent", *extra],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
            bufsize=0,
        )
        self._id = 0

    def _send(self, obj: dict[str, Any]) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write((json.dumps(obj) + "\n").encode("utf-8"))
        self.proc.stdin.flush()

    def _recv(self, timeout: float = 30.0) -> dict[str, Any]:
        assert self.proc.stdout is not None and self.proc.stderr is not None
        ready, _, _ = select.select([self.proc.stdout], [], [], timeout)
        if not ready:
            raise TimeoutError("MCP server did not respond in time")
        line = self.proc.stdout.readline()
        if not line:
            err = self.proc.stderr.read().decode(errors="replace")
            raise RuntimeError(f"MCP EOF. stderr: {err}")
        return json.loads(line.decode("utf-8"))

    def initialize(self) -> dict[str, Any]:
        self._id += 1
        self._send({
            "jsonrpc": "2.0",
            "id": self._id,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "perf-bench", "version": "1.0"},
            },
        })
        self._recv()
        t_init = time.perf_counter_ns()
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        self._id += 1
        self._send({"jsonrpc": "2.0", "id": self._id, "method": "tools/list", "params": {}})
        tools_resp = self._recv()
        t_tools = time.perf_counter_ns()
        return {
            "init_ms": round((t_init - self.t_spawn) / 1e6, 3),
            "tools_list_total_ms": round((t_tools - self.t_spawn) / 1e6, 3),
            "tools_count": len(tools_resp.get("result", {}).get("tools", [])),
        }

    def call_tool(self, name: str, arguments: dict[str, Any]) -> tuple[float, dict[str, Any]]:
        self._id += 1
        t0 = time.perf_counter_ns()
        self._send({
            "jsonrpc": "2.0",
            "id": self._id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        })
        resp = self._recv()
        t1 = time.perf_counter_ns()
        if "error" in resp:
            raise RuntimeError(f"MCP tool {name} error: {resp['error']}")
        return (t1 - t0) / 1e6, resp

    def close(self) -> None:
        for stream in (self.proc.stdin, self.proc.stdout, self.proc.stderr):
            try:
                if stream is not None:
                    stream.close()
            except Exception:
                pass
        try:
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()
            self.proc.wait()


def bench_hooks_and_cli(
    brain_bin: str,
    vault: Path,
    fake_home: Path,
    env: dict[str, str],
    iters: int,
) -> dict[str, Any]:
    note_path = vault / "notes" / "note-00000.md"
    non_note_path = fake_home / "src" / "app.rs"
    non_note_path.parent.mkdir(parents=True, exist_ok=True)
    non_note_path.write_text("fn main() {}\n", encoding="utf-8")

    session_payload = json.dumps({
        "session_id": "bench-session-001",
        "cwd": str(fake_home),
        "transcript_path": str(fake_home / ".claude" / "projects" / "bench" / "sess.jsonl"),
    }).encode("utf-8")

    post_write_non_note = json.dumps({
        "tool_input": {"file_path": str(non_note_path)},
        "tool_response": {"type": "update", "structuredPatch": []},
    }).encode("utf-8")

    post_write_note = json.dumps({
        "tool_input": {"file_path": str(note_path)},
        "tool_response": {"type": "create", "structuredPatch": []},
    }).encode("utf-8")

    cases = (
        ("hook_session_start", [brain_bin, "hook", "session-start"], session_payload),
        ("hook_post_write_non_note", [brain_bin, "hook", "post-write"], post_write_non_note),
        ("hook_post_write_note", [brain_bin, "hook", "post-write"], post_write_note),
        ("cli_due", [brain_bin, "due"], b""),
        ("cli_status", [brain_bin, "status"], b""),
        ("cli_room_new", [brain_bin, "room", "new", "--room", "room-000", "--as", "bench-reader"], b""),
    )

    out: dict[str, Any] = {}
    for name, cmd, stdin_bytes in cases:
        for _ in range(2):
            rc, _, _, _, _, err = run_timed_cmd(cmd, env, stdin_bytes)
            if rc != 0:
                raise RuntimeError(f"{name} warmup failed ({rc}): {err.decode(errors='replace')}")
        walls: list[float] = []
        rss_vals: list[float] = []
        cpu_vals: list[float] = []
        for _ in range(iters):
            rc, wall_ms, rss_mb, cpu_ms, _, err = run_timed_cmd(cmd, env, stdin_bytes)
            if rc != 0:
                raise RuntimeError(f"{name} failed ({rc}): {err.decode(errors='replace')}")
            walls.append(wall_ms)
            rss_vals.append(rss_mb)
            cpu_vals.append(cpu_ms)
        stats = summarize_ms(walls)
        stats["rss_p50_mb"] = round(percentile(rss_vals, 50.0) or 0.0, 2)
        stats["rss_max_mb"] = round(max(rss_vals), 2)
        stats["cpu_p50_ms"] = round(percentile(cpu_vals, 50.0) or 0.0, 2)
        out[name] = stats
    return out


def measure_db_sizes_mb(data_dir: Path) -> dict[str, float]:
    sizes: dict[str, float] = {}
    for name in ("store.db", "index-2.db", "activity.db", "traces.db", "brain.db", "cache.db", "transcripts.db"):
        p = data_dir / name
        if p.exists():
            sizes[name] = round(p.stat().st_size / (1024.0 * 1024.0), 3)
    return sizes


def find_fts_db(data_dir: Path) -> Path:
    """Support both v0.9.0 (index-2.db) and Phase 0 (cache.db)."""
    for candidate in ("cache.db", "index-2.db"):
        p = data_dir / candidate
        if p.exists():
            return p
    return data_dir / "index-2.db"


def bench_daemon_surface(
    brain_bin: str,
    num_notes: int,
    seed: int,
    idle_window_s: float,
    incr_trials: int,
    burst_notes: int,
    burst_wait_s: float = 3.5,
    ready_s: float = 30.0,
    save_wait_s: float = 15.0,
    after_index: Callable[[Path, Path, Path, dict[str, str], dict[str, Any]], dict[str, Any]] | None = None,
) -> dict[str, Any]:
    tmp, vault, bhome, fhome, env = isolated_workspace(f"brain-perf-daemon-{num_notes}-")
    daemon_proc = None
    try:
        init_ms = init_empty_vault(brain_bin, vault, env)
        generate_synthetic_vault(vault, num_notes=num_notes, num_rooms=10, posts_per_room=3, seed=seed)
        idx_stats = index_vault(brain_bin, env, init_ms, num_notes)
        extra = after_index(vault, bhome, fhome, env, idx_stats) if after_index else {}

        daemon_log = tmp / "daemon.stderr.log"
        with daemon_log.open("wb") as err_f:
            daemon_proc = subprocess.Popen(
                [brain_bin, "daemon"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=err_f,
                env=env,
            )

            deadline = time.perf_counter() + ready_s
            daemon_ready = False
            while time.perf_counter() < deadline:
                if daemon_proc.poll() is not None:
                    log_tail = daemon_log.read_text(errors="replace") if daemon_log.exists() else ""
                    raise RuntimeError(f"daemon exited early ({daemon_proc.returncode}): {log_tail[-4000:]}")
                if daemon_log.exists() and "pass 1:" in daemon_log.read_text(errors="replace"):
                    daemon_ready = True
                    break
                time.sleep(0.1)
            if not daemon_ready:
                log_tail = daemon_log.read_text(errors="replace") if daemon_log.exists() else ""
                raise TimeoutError(f"daemon did not complete pass 1 within {ready_s:.0f}s: {log_tail[-4000:]}")

            idle_result: dict[str, Any] = {}
            if idle_window_s > 0:
                time.sleep(1.5)
                m0 = sample_process_metrics(daemon_proc.pid)
                t0 = time.perf_counter()
                time.sleep(idle_window_s)
                m1 = sample_process_metrics(daemon_proc.pid)
                dt = time.perf_counter() - t0
                cpu_pct = None
                if m0["cpu_ms"] is not None and m1["cpu_ms"] is not None and dt > 0:
                    cpu_pct = round(((m1["cpu_ms"] - m0["cpu_ms"]) / 1000.0) / dt * 100.0, 3)
                syscalls_s = None
                if m0["syscalls_unix"] is not None and m1["syscalls_unix"] is not None and dt > 0:
                    syscalls_s = round((m1["syscalls_unix"] - m0["syscalls_unix"]) / dt, 1)
                idle_result = {
                    "window_s": round(dt, 2),
                    "cpu_pct": cpu_pct,
                    "syscalls_per_sec": syscalls_s,
                    "rss_mb": m1["rss_mb"],
                    "threads": m1["threads"],
                    "open_fds": m1["open_fds"],
                }

            index_db = find_fts_db(bhome / "data")
            save_to_searchable: list[float] = []
            for i in range(incr_trials):
                sentinel = f"sentinelincr{num_notes}x{i}q9z"
                note_file = vault / "notes" / f"incr-{i:03d}.md"
                t_write = time.perf_counter_ns()
                note_file.write_text(
                    f"---\ntitle: Incremental test {i}\nkind: knowledge\ndate: 2026-12-11\nowner: bench\n---\n\n"
                    f"Unique token {sentinel} for incremental indexing latency test.\n",
                    encoding="utf-8",
                )
                found_ns = None
                poll_end = time.perf_counter() + save_wait_s
                while time.perf_counter() < poll_end:
                    conn = None
                    try:
                        conn = sqlite3.connect(f"file:{index_db}?mode=ro", uri=True, timeout=0.05)
                        row = conn.execute(
                            "SELECT 1 FROM notes_fts WHERE notes_fts MATCH ? LIMIT 1",
                            (sentinel,),
                        ).fetchone()
                        if row is not None:
                            found_ns = time.perf_counter_ns()
                            break
                    except sqlite3.OperationalError:
                        pass
                    finally:
                        if conn is not None:
                            conn.close()
                    time.sleep(0.015)
                if found_ns is None:
                    # The workspace is removed on the way out, and the log with it.
                    log_tail = daemon_log.read_text(errors="replace")[-4000:]
                    raise TimeoutError(
                        f"daemon did not index incremental note {sentinel} within {save_wait_s:.0f}s "
                        f"(exit {daemon_proc.poll()}): {log_tail}"
                    )
                save_to_searchable.append((found_ns - t_write) / 1e6)
                time.sleep(0.6)

            # Lock contention: continuous MCP search_my_brain during burst note writes.
            client = McpClient(brain_bin, env)
            stop_ev = threading.Event()
            contended_ms: list[float] = []
            contended_errors: list[str] = []
            reader_thread: threading.Thread | None = None
            try:
                client.initialize()

                def _reader_loop() -> None:
                    while not stop_ev.is_set():
                        try:
                            dt_ms, _ = client.call_tool(
                                "search_my_brain",
                                {"query": "northwind billing configuration", "limit": 5},
                            )
                            contended_ms.append(dt_ms)
                        except Exception as exc:
                            contended_errors.append(str(exc))
                            # Stop spinning if the MCP pipe/process died.
                            if isinstance(exc, (BrokenPipeError, EOFError, OSError)) or "EOF" in str(exc):
                                break

                reader_thread = threading.Thread(target=_reader_loop, daemon=True)
                reader_thread.start()
                for j in range(burst_notes):
                    (vault / "notes" / f"burst-{j:03d}.md").write_text(
                        f"---\ntitle: Burst note {j}\nkind: knowledge\ndate: 2026-12-11\nowner: bench\n---\n\n"
                        f"Burst content {j} for northwind billing lock contention measurement.\n",
                        encoding="utf-8",
                    )
                time.sleep(burst_wait_s)
            finally:
                stop_ev.set()
                if reader_thread is not None:
                    reader_thread.join(timeout=10)
                client.close()

            if burst_notes and not contended_ms and not contended_errors:
                raise RuntimeError("no lock contention searches completed during burst window")

            daemon_proc.terminate()
            _, ru = reap_wait4(daemon_proc)
            daemon_proc = None

        return {
            **extra,
            "notes": num_notes,
            "idle": idle_result,
            "max_rss_mb": round(maxrss_to_mb(ru.ru_maxrss), 2),
            "incremental_save_to_searchable": summarize_ms(save_to_searchable),
            "sqlite_lock_contention_search": {
                **summarize_ms(contended_ms),
                "errors": len(contended_errors),
            },
        }
    finally:
        signal.alarm(0)  # A scale's time limit never cuts its own cleanup short.
        if daemon_proc is not None and daemon_proc.poll() is None:
            daemon_proc.kill()
            daemon_proc.wait()
        shutil.rmtree(tmp, ignore_errors=True)


def bench_rooms_surface(
    brain_bin: str,
    room_counts: tuple[int, ...],
    trials: int,
    seed: int,
) -> dict[str, Any]:
    scales: dict[str, Any] = {}
    for nrooms in room_counts:
        tmp, vault, bhome, fhome, env = isolated_workspace(f"brain-perf-rooms-{nrooms}-")
        listen_proc = None
        try:
            init_ms = init_empty_vault(brain_bin, vault, env)
            generate_synthetic_vault(vault, num_notes=50, num_rooms=nrooms, posts_per_room=3, seed=seed)
            index_vault(brain_bin, env, init_ms, 50)

            # Seed reader stamp for addressed room_post measurement.
            run_timed_cmd([brain_bin, "room", "new", "--room", "room-000", "--as", "bench-peer"], env)

            # Prepare brain listen watching all nrooms.
            session_id = f"bench-listen-{nrooms}"
            push_dir = bhome / "data" / "push"
            readers_dir = bhome / "data" / "room-readers"
            seen_dir = bhome / "data" / "rooms"
            for d in (push_dir, readers_dir, seen_dir):
                d.mkdir(parents=True, exist_ok=True)

            follows = []
            mark = f"session:{session_id}"
            for r in range(nrooms):
                rname = f"room-{r:03d}"
                follows.append({"kind": "room", "room": rname, "as": "bench-listener", "named": False})
                h = hashlib.sha256(f"{rname}\0bench-listener".encode("utf-8")).hexdigest()
                (readers_dir / f"{h}.watch").write_text(mark, encoding="utf-8")
                rdir = vault / "rooms" / rname
                seen_files = sorted(f.name for f in rdir.iterdir() if f.suffix == ".md")
                (seen_dir / h).write_text("\n".join(seen_files) + "\n", encoding="utf-8")
            (push_dir / f"{session_id}.json").write_text(json.dumps(follows), encoding="utf-8")

            listen_env = make_isolated_env(bhome, fhome, {"CLAUDE_CODE_SESSION_ID": session_id})
            t_boot0 = time.perf_counter_ns()
            listen_proc = subprocess.Popen(
                [brain_bin, "listen"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                env=listen_env,
                bufsize=0,
            )
            assert listen_proc.stdout is not None and listen_proc.stderr is not None

            ready_ms = None
            while True:
                ready, _, _ = select.select([listen_proc.stderr], [], [], 30.0)
                if not ready:
                    raise TimeoutError(f"brain listen ready timeout for {nrooms} rooms")
                raw_line = listen_proc.stderr.readline()
                if not raw_line:
                    raise RuntimeError(f"brain listen exited before ready for {nrooms} rooms")
                line = raw_line.decode(errors="replace")
                if f"listening for {session_id}" in line:
                    ready_ms = (time.perf_counter_ns() - t_boot0) / 1e6
                    break

            listen_metrics = sample_process_metrics(listen_proc.pid)

            # Measure wakeup on tail room (worst-case linear scan index nrooms - 1).
            tail_room = f"room-{nrooms - 1:03d}"
            listen_wake_ms: list[float] = []
            for t in range(trials):
                tok = f"wake-tail-{nrooms}-{t}"
                t0 = time.perf_counter_ns()
                ts = f"20261211T17{t:02d}{t:02d}Z"
                pid = f"019b1111-0000-7000-8000-{nrooms:06d}{t:06d}"
                (vault / "rooms" / tail_room / f"{ts}-{tok}.md").write_text(
                    f"---\nid: {pid}\nroom: {tail_room}\nauthor: sender\n"
                    f"posted: 2026-12-11T17:{t:02d}:{t:02d}Z\ntitle: {tok}\nvisibility: private\n---\n"
                    f"Message {tok}\n",
                    encoding="utf-8",
                )
                trial_deadline = time.perf_counter() + 15.0
                matched = False
                while time.perf_counter() < trial_deadline:
                    remaining = max(0.01, trial_deadline - time.perf_counter())
                    ready, _, _ = select.select([listen_proc.stdout], [], [], remaining)
                    if not ready:
                        break
                    raw_out = listen_proc.stdout.readline()
                    if not raw_out:
                        raise RuntimeError(f"brain listen EOF waiting for {tok} at {nrooms} rooms")
                    if tok in raw_out.decode(errors="replace"):
                        listen_wake_ms.append((time.perf_counter_ns() - t0) / 1e6)
                        matched = True
                        break
                if not matched:
                    raise TimeoutError(f"brain listen missed {tok} at {nrooms} rooms")
                time.sleep(0.1)

            listen_proc.terminate()
            _, ru_l = reap_wait4(listen_proc)
            listen_proc.stdout.close()
            listen_proc.stderr.close()
            listen_proc = None

            # Single-room watch baseline.
            single_wake_ms: list[float] = []
            for t in range(min(trials, 8)):
                tok = f"wake-single-{nrooms}-{t}"
                wproc = subprocess.Popen(
                    [brain_bin, "room", "watch", "--room", "room-000", "--as", "single-watcher", "--once"],
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    env=env,
                    bufsize=0,
                )
                assert wproc.stdout is not None and wproc.stderr is not None
                try:
                    ready_deadline = time.perf_counter() + 15.0
                    watch_ready = False
                    while time.perf_counter() < ready_deadline:
                        remaining = max(0.01, ready_deadline - time.perf_counter())
                        ready, _, _ = select.select([wproc.stderr], [], [], remaining)
                        if not ready:
                            break
                        raw_err = wproc.stderr.readline()
                        if not raw_err:
                            raise RuntimeError("single room watch exited before ready")
                        if "watching room-000" in raw_err.decode(errors="replace"):
                            watch_ready = True
                            break
                    if not watch_ready:
                        raise TimeoutError("single room watch ready timeout")
                    t0 = time.perf_counter_ns()
                    ts = f"20261211T18{t:02d}{t:02d}Z"
                    pid = f"019b2222-0000-7000-8000-{nrooms:06d}{t:06d}"
                    (vault / "rooms" / "room-000" / f"{ts}-{tok}.md").write_text(
                        f"---\nid: {pid}\nroom: room-000\nauthor: sender\n"
                        f"posted: 2026-12-11T18:{t:02d}:{t:02d}Z\ntitle: {tok}\nvisibility: private\n---\n"
                        f"Body {tok}\n",
                        encoding="utf-8",
                    )
                    ready, _, _ = select.select([wproc.stdout], [], [], 15.0)
                    if not ready:
                        raise TimeoutError("single room watch wakeup timeout")
                    raw_out = wproc.stdout.readline()
                    if not raw_out:
                        raise RuntimeError("single room watch exited before emitting post")
                    single_wake_ms.append((time.perf_counter_ns() - t0) / 1e6)
                    wproc.wait(timeout=5)
                finally:
                    if wproc.poll() is None:
                        wproc.kill()
                        wproc.wait(timeout=5)
                    wproc.stdout.close()
                    wproc.stderr.close()

            addressed_ms: list[float] = []
            for t in range(5):
                rc, w, _, _, _, err = run_timed_cmd(
                    [
                        brain_bin, "room", "post", "--room", "room-001", "--as", "sender",
                        f"For bench-peer: addressed update {t}",
                    ],
                    env,
                )
                if rc != 0:
                    raise RuntimeError(f"room post addressed failed: {err.decode(errors='replace')}")
                addressed_ms.append(w)

            scales[str(nrooms)] = {
                "rooms": nrooms,
                "listen_startup_ready_ms": round(ready_ms or 0.0, 3),
                "listen_rss_mb": listen_metrics["rss_mb"] or round(maxrss_to_mb(ru_l.ru_maxrss), 2),
                "listen_fds": listen_metrics["open_fds"],
                "listen_syscalls_unix": listen_metrics["syscalls_unix"],
                "listen_tail_wakeup": summarize_ms(listen_wake_ms),
                "single_room_watch_wakeup": summarize_ms(single_wake_ms),
                "cli_room_post_addressed": summarize_ms(addressed_ms),
            }
        finally:
            if listen_proc is not None:
                if listen_proc.poll() is None:
                    listen_proc.kill()
                    listen_proc.wait()
                for s in (listen_proc.stdout, listen_proc.stderr):
                    if s is not None:
                        s.close()
            shutil.rmtree(tmp, ignore_errors=True)
    return {"scales": scales}


def generate_exchanges(db_path: Path, count: int, seed: int) -> None:
    """Write made-up past exchanges into the sessions cache the binary made."""
    rng = random.Random(seed + count)
    newest = int(time.time() * 1000)

    def rows() -> Any:
        for i in range(count):
            topic, other = rng.choice(TOPICS), rng.choice(TOPICS)
            client = rng.choice(CLIENTS)
            # Inside the 90 days brain keeps, so none is pruned during the run.
            at = newest - rng.randrange(30 * 86_400_000)
            title = f"How is {client} {topic} set up?"
            text = (
                f"{title}\n\nThe {client} {topic} setup follows the {other} procedure: "
                f"check the retry budget, the failover timeout and the pool size, record {i:06d}."
            )
            yield (f"bench-{i:07d}", f"bench-session-{i // 20:05d}", at, at, text, title)

    conn = sqlite3.connect(db_path)
    try:
        with conn:
            conn.executemany(
                "INSERT INTO session_exchanges(uuid, session, at, until, agent, text, title, typed) "
                "VALUES (?, ?, ?, ?, 0, ?, ?, 1)",
                rows(),
            )
    finally:
        conn.close()


def free_memory_bytes() -> int:
    if sys.platform == "darwin":
        out = subprocess.check_output(["vm_stat"], text=True)
        page = int(out.split("page size of ")[1].split()[0])
        counts = dict(line.split(":", 1) for line in out.splitlines()[1:])
        return page * sum(
            int(counts[f"Pages {kind}"].strip(" ."))
            for kind in ("free", "inactive", "speculative", "purgeable")
        )
    meminfo = Path("/proc/meminfo").read_text(encoding="utf-8")
    return int(meminfo.split("MemAvailable:")[1].split()[0]) * 1024


def short_of(notes: int) -> str | None:
    """Why this computer cannot hold a scale now, or None when it can."""
    for what, free, need in (
        ("disk", shutil.disk_usage(tempfile.gettempdir()).free,
         LARGE_DISK_FLOOR + notes * LARGE_DISK_PER_NOTE),
        ("memory", free_memory_bytes(), LARGE_MEMORY_FLOOR + notes * LARGE_MEMORY_PER_NOTE),
    ):
        if free < need:
            return f"not enough free {what}: {free / 1024**3:.1f} GB free, {need / 1024**3:.1f} GB needed"
    return None


class ScaleTimeout(BaseException):
    """A scale passed its wall-clock limit. Not an Exception, so no broad handler swallows it."""


def _on_alarm(signum: int, frame: Any) -> None:
    raise ScaleTimeout


def bench_large_scale(brain_bin: str, notes: int, seed: int, limit_s: int) -> dict[str, Any]:
    exchanges = round(notes * EXCHANGES_PER_NOTE)

    def measure(vault: Path, bhome: Path, fhome: Path, env: dict[str, str], idx: dict[str, Any]) -> dict[str, Any]:
        rc, _, _, _, _, err = run_timed_cmd([brain_bin, "transcripts", "on"], env)
        if rc != 0:
            raise RuntimeError(f"brain transcripts on failed: {err.decode(errors='replace')}")
        data = bhome / "data"
        generate_exchanges(data / "cache.db", exchanges, seed)
        rc, _, _, _, out, err = run_timed_cmd([brain_bin, "status", "--json"], env)
        if rc != 0:
            raise RuntimeError(f"brain status failed: {err.decode(errors='replace')}")
        held = json.loads(out)["sessions"].get("exchanges")
        if held != exchanges:
            raise RuntimeError(f"brain holds {held} past exchanges, not the {exchanges} written")
        index_mb = sum(f.stat().st_size for f in data.rglob("*") if f.is_file()) / 1024**2

        client = McpClient(brain_bin, env)
        try:
            client.initialize()
            for q in SEARCH_QUERIES[:2]:
                client.call_tool("search_my_brain", {"query": q, "limit": 5})
            search_ms = [
                client.call_tool(
                    "search_my_brain",
                    {"query": SEARCH_QUERIES[i % len(SEARCH_QUERIES)], "limit": 5},
                )[0]
                for i in range(40)
            ]
            assert client.proc.stdin is not None
            client.proc.stdin.close()
            _, mcp_usage = reap_wait4(client.proc)
        finally:
            client.close()

        past_ms: list[float] = []
        past_rss: list[float] = []
        for i in range(20):
            rc, wall_ms, rss_mb, _, _, err = run_timed_cmd(
                [brain_bin, "transcripts", "search", SEARCH_QUERIES[i % len(SEARCH_QUERIES)]], env
            )
            if rc != 0:
                raise RuntimeError(f"brain transcripts search failed: {err.decode(errors='replace')}")
            past_ms.append(wall_ms)
            past_rss.append(rss_mb)

        hooks = bench_hooks_and_cli(brain_bin, vault, fhome, env, 10)
        return {
            "exchanges": exchanges,
            "indexing": idx,
            "db_sizes_mb": measure_db_sizes_mb(data),
            "index_mb": round(index_mb, 3),
            "mcp_search": summarize_ms(search_ms),
            "exchange_search": summarize_ms(past_ms),
            "hooks_and_cli": hooks,
            "peak_rss_mb": max(
                idx["rss_max_mb"],
                maxrss_to_mb(mcp_usage.ru_maxrss),
                *past_rss,
                *(h["rss_max_mb"] for h in hooks.values()),
            ),
        }

    out = bench_daemon_surface(
        brain_bin,
        num_notes=notes,
        seed=seed,
        idle_window_s=10.0,
        incr_trials=5,
        burst_notes=0,
        burst_wait_s=0.0,
        ready_s=limit_s,
        save_wait_s=600.0,
        after_index=measure,
    )
    del out["sqlite_lock_contention_search"]
    out["peak_rss_mb"] = round(max(out["peak_rss_mb"], out["max_rss_mb"]), 2)
    return out


def run_large(brain_bin: Path, seed: int, scales: tuple[int, ...]) -> dict[str, Any]:
    """One scale at a time. A scale that is refused, too slow or broken says so and keeps the rest."""
    shipped = brain_bin.resolve().parent / "lib"
    if any(shipped.glob("*onnxruntime*")):
        raise SystemExit(
            f"{shipped} ships ONNX Runtime beside the binary, so it would download the model and "
            "embed: point --bin at a build without it"
        )
    os.environ.pop("ORT_DYLIB_PATH", None)
    signal.signal(signal.SIGALRM, _on_alarm)
    # A kill or a closed terminal unwinds as Ctrl-C does, unless the caller asked to ignore it.
    for sig in (signal.SIGTERM, signal.SIGHUP):
        if signal.getsignal(sig) != signal.SIG_IGN:
            signal.signal(sig, signal.default_int_handler)
    out: dict[str, Any] = {}
    for notes in scales:
        short = short_of(notes)
        if short:
            out[str(notes)] = {"refused": short}
        else:
            limit_s = LARGE_SCALES[notes]
            print(f"large: {notes} notes, limit {limit_s} s", file=sys.stderr, flush=True)
            try:
                signal.alarm(limit_s)
                out[str(notes)] = bench_large_scale(str(brain_bin), notes, seed, limit_s)
            except ScaleTimeout:
                out[str(notes)] = {"stopped": f"passed its {limit_s} s limit"}
            except KeyboardInterrupt:
                # The finished scales are still reported.
                out[str(notes)] = {"stopped": "interrupted"}
                break
            except Exception as exc:
                out[str(notes)] = {"failed": str(exc)}
            finally:
                signal.alarm(0)
        for why in UNFINISHED:
            if why in out[str(notes)]:
                print(f"large: {notes} notes {why}: {out[str(notes)][why]}", file=sys.stderr, flush=True)
    return out


def run_typed(args: list[str], env: dict[str, str], typed: str) -> None:
    """Run a command as a person at a terminal, who types `typed`: brain takes a floor or a
    seat from no one else."""
    master, slave = os.openpty()
    try:
        proc = subprocess.Popen(args, stdin=slave, stdout=slave, stderr=slave, env=env)
    finally:
        os.close(slave)
    said: list[bytes] = []

    def _drain() -> None:
        try:
            while chunk := os.read(master, 4096):
                said.append(chunk)
        except OSError:  # The far end closed.
            pass

    drain = threading.Thread(target=_drain, daemon=True)
    drain.start()
    try:
        os.write(master, typed.encode())
        rc = proc.wait(timeout=60)
        drain.join(timeout=5)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        os.close(master)
    if rc != 0:
        raise RuntimeError(f"{args[1]} failed ({rc}): {b''.join(said).decode(errors='replace')}")


def move_a_tenth(vault: Path) -> int:
    """Move every tenth note into the folder to be floored, and add one only its words find."""
    held = sorted(vault.glob("*/note-*.md"), key=lambda p: p.name)[::10]
    (vault / FLOOR_FOLDER).mkdir()
    for note in held:
        note.rename(vault / FLOOR_FOLDER / note.name)
    (vault / FLOOR_FOLDER / "marker.md").write_text(
        "---\nowner: bench\n---\n# Marker\n\nThe floored marker is mandarinquince.\n", encoding="utf-8"
    )
    return len(held)


def pin_commercial_caller(brain_bin: str, tmp: Path, env: dict[str, str]) -> str:
    """Connect a seat that meets the floor, with Claude Code stubbed, and return its id."""
    installed = Path(env["BRAIN_HOME"]) / "data" / "bin" / "brain-current"
    installed.mkdir(parents=True, exist_ok=True)
    (installed / "brain").symlink_to(Path(brain_bin).resolve())
    stub = tmp / "stub"
    stub.mkdir()
    calls = stub / "calls"
    (stub / "claude").write_text(f"#!/bin/sh\necho \"$@\" >> '{calls}'\n", encoding="utf-8")
    (stub / "claude").chmod(0o755)
    run_typed(
        [brain_bin, "connect", "claude-code", "--tier", "commercial", "--sessions", "none"],
        {**env, "PATH": f"{stub}{os.pathsep}{env['PATH']}"},
        "yes anthropic/commercial\n",
    )
    words = calls.read_text(encoding="utf-8").split()
    return words[words.index("--caller") + 1]


def bench_floors_scale(brain_bin: str, baseline_bin: str, notes: int, seed: int) -> dict[str, Any]:
    """Search and due over MCP, one call of each arm in turn so that all meet the same load."""
    workspaces: list[Path] = []
    clients: dict[str, McpClient] = {}
    try:
        vaults = {}
        for name, binary in (("today", baseline_bin), ("floors", brain_bin)):
            tmp, vault, bhome, fhome, env = isolated_workspace(f"brain-perf-floors-{notes}-")
            workspaces.append(tmp)
            init_ms = init_empty_vault(binary, vault, env)
            generate_synthetic_vault(vault, num_notes=notes, num_rooms=10, posts_per_room=3, seed=seed)
            floored = move_a_tenth(vault)
            index_vault(binary, env, init_ms, notes)
            vaults[name] = (tmp, env)

        clients["today"] = McpClient(baseline_bin, vaults["today"][1])
        tmp, env = vaults["floors"]
        run_typed([brain_bin, "floor", "set", FLOOR_FOLDER, "--min-tier", "commercial"], env, f"yes {FLOOR_FOLDER}\n")
        index_vault(brain_bin, env, 0.0, notes)
        caller = pin_commercial_caller(brain_bin, tmp, env)
        clients["passing"] = McpClient(brain_bin, env, ("--caller", caller))
        clients["failing"] = McpClient(brain_bin, env)

        for name, client in clients.items():
            client.initialize()
            # An arm that is not who it says measures something else.
            _, reply = client.call_tool("search_my_brain", {"query": "mandarinquince marker", "limit": 5})
            found = f"{FLOOR_FOLDER}/marker.md" in json.dumps(reply)
            if name != "today" and found != (name == "passing"):
                raise RuntimeError(f"the {name} caller {'finds' if found else 'does not find'} the floored note")
            for q in SEARCH_QUERIES[:2]:
                client.call_tool("search_my_brain", {"query": q, "limit": 5})
                client.call_tool("due", {})

        samples: dict[str, dict[str, list[float]]] = {n: {"search": [], "due": []} for n in clients}
        names = list(clients)
        for i in range(FLOOR_ITERS):
            # Each arm takes each place in the turn as often as the others.
            for name in names[i % len(names):] + names[: i % len(names)]:
                q = SEARCH_QUERIES[i % len(SEARCH_QUERIES)]
                samples[name]["search"].append(clients[name].call_tool("search_my_brain", {"query": q, "limit": 5})[0])
                samples[name]["due"].append(clients[name].call_tool("due", {})[0])
    finally:
        for client in clients.values():
            client.close()
        for tmp in workspaces:
            shutil.rmtree(tmp, ignore_errors=True)

    arms = {n: {op: summarize_ms(v) for op, v in ops.items()} for n, ops in samples.items()}
    over = {
        n: {op: round(arms[n][op]["p95_ms"] / arms["today"][op]["p95_ms"] - 1.0, 3) for op in ("search", "due")}
        for n in ("passing", "failing")
    }
    return {
        "floored_notes": floored,
        "arms": arms,
        "over_today": over,
        "holds": all(r <= FLOOR_BOUND for ops in over.values() for r in ops.values()),
    }


def close_meta(meta: dict[str, Any], noisy_reasons: list[str], max_load_ratio: float) -> None:
    load_end = host_load()
    if is_noisy_load(load_end, max_load_ratio):
        noisy_reasons.append(f"end load_ratio={load_end['load_ratio']} > {max_load_ratio}")
    meta["host_load_end"] = load_end
    meta["noisy"] = bool(noisy_reasons)
    meta["noisy_reasons"] = noisy_reasons


def run_benchmark(
    brain_bin: Path,
    profile: str,
    seed: int,
    max_load_ratio: float,
    scale: int | None = None,
    baseline_bin: Path | None = None,
) -> dict[str, Any]:
    load_start = host_load()
    noisy_reasons: list[str] = []
    if is_noisy_load(load_start, max_load_ratio):
        noisy_reasons.append(f"start load_ratio={load_start['load_ratio']} > {max_load_ratio}")

    ver_env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin")}
    ver_out = subprocess.check_output([str(brain_bin), "--version"], text=True, env=ver_env).strip()
    meta = {
        "schema_version": SCHEMA_VERSION,
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "profile": profile,
        "seed": seed,
        "binary_path": str(brain_bin),
        "binary_version": ver_out,
        "binary_sha256": sha256_file(brain_bin),
        "binary_size_bytes": brain_bin.stat().st_size,
        "ort_enabled": bool(os.environ.get("ORT_DYLIB_PATH")),
        "platform": platform.platform(),
        "machine": platform.machine(),
        "ncpu": os.cpu_count() or 1,
        "max_load_ratio": max_load_ratio,
        "host_load_start": load_start,
    }

    if profile == "large":
        large = run_large(brain_bin, seed, (scale,) if scale else tuple(LARGE_SCALES))
        meta["ort_enabled"] = False
        meta["search_mode"] = LARGE_SEARCH_MODE
        close_meta(meta, noisy_reasons, max_load_ratio)
        return {"meta": meta, "large": large}

    if profile == "floors":
        assert baseline_bin is not None
        meta["baseline_version"] = subprocess.check_output(
            [str(baseline_bin), "--version"], text=True, env=ver_env
        ).strip()
        meta["baseline_sha256"] = sha256_file(baseline_bin)
        floors = {
            str(n): bench_floors_scale(str(brain_bin), str(baseline_bin), n, seed) for n in FLOOR_SCALES
        }
        close_meta(meta, noisy_reasons, max_load_ratio)
        return {"meta": meta, "floors": floors}

    if profile == "smoke":
        note_scales = (20,)
        search_iters = 3
        hook_iters = 2
        room_counts = (3,)
        room_trials = 2
        daemon_scale = 20
        idle_s = 0.0
        incr_trials = 2
        burst_notes = 10
        burst_wait_s = 0.4
    elif profile == "quick":
        note_scales = (100, 1000)
        search_iters = 12
        hook_iters = 10
        room_counts = (10, 50)
        room_trials = 4
        daemon_scale = 1000
        idle_s = 0.0
        incr_trials = 3
        burst_notes = 150
        burst_wait_s = 3.5
    elif profile == "phase0":
        note_scales = (1000, 10000)
        search_iters = 16
        hook_iters = 12
        room_counts = ()
        room_trials = 0
        daemon_scale = 1000
        idle_s = 0.0
        incr_trials = 3
        burst_notes = 200
        burst_wait_s = 3.5
    else:  # full
        note_scales = (100, 1000, 10000)
        search_iters = 20
        hook_iters = 15
        room_counts = (10, 50, 200)
        room_trials = 6
        daemon_scale = 1000
        idle_s = 10.0
        incr_trials = 6
        burst_notes = 200
        burst_wait_s = 3.5

    scales_out: dict[str, Any] = {}
    for n in note_scales:
        tmp, vault, bhome, fhome, env = isolated_workspace(f"brain-perf-s{n}-")
        try:
            init_ms = init_empty_vault(str(brain_bin), vault, env)
            corpus = generate_synthetic_vault(vault, num_notes=n, num_rooms=10, posts_per_room=5, seed=seed)
            idx_stats = index_vault(str(brain_bin), env, init_ms, n)
            db_sizes = measure_db_sizes_mb(bhome / "data")

            boot_init: list[float] = []
            boot_tools: list[float] = []
            tools_count = 0
            for _ in range(3):
                c = McpClient(str(brain_bin), env)
                b = c.initialize()
                boot_init.append(b["init_ms"])
                boot_tools.append(b["tools_list_total_ms"])
                tools_count = b["tools_count"]
                c.close()

            client = McpClient(str(brain_bin), env)
            client.initialize()
            for q in SEARCH_QUERIES[:2]:
                client.call_tool("search_my_brain", {"query": q, "limit": 5})

            mcp_search_ms: list[float] = []
            for i in range(search_iters):
                dt, _ = client.call_tool(
                    "search_my_brain",
                    {"query": SEARCH_QUERIES[i % len(SEARCH_QUERIES)], "limit": 5},
                )
                mcp_search_ms.append(dt)
            mcp_metrics = sample_process_metrics(client.proc.pid)

            entry: dict[str, Any] = {
                "corpus": corpus,
                "indexing": idx_stats,
                "db_sizes_mb": db_sizes,
                "mcp_boot": {
                    "initialize": summarize_ms(boot_init),
                    "tools_list_total": summarize_ms(boot_tools),
                    "tools_count": tools_count,
                },
                "mcp_steady": mcp_metrics,
                "mcp_search": summarize_ms(mcp_search_ms),
            }

            if n == 1000:
                cap_ms = [
                    client.call_tool(
                        "capture",
                        {
                            "text": f"Captured decision {i} covering postgres failover timeouts.",
                            "title": f"Bench capture {i}",
                            "kind": "knowledge",
                        },
                    )[0]
                    for i in range(12)
                ]
                rp_plain_ms = [
                    client.call_tool(
                        "room_post",
                        {"room": "room-000", "text": f"Plain status update {i}."},
                    )[0]
                    for i in range(12)
                ]
                rn_ms = [
                    client.call_tool(
                        "room_new",
                        {"room": "room-000", "as": "bench-agent"},
                    )[0]
                    for _ in range(12)
                ]
                rp_addr_ms = [
                    client.call_tool(
                        "room_post",
                        {"room": "room-001", "text": f"For bench-agent: addressed update {i}."},
                    )[0]
                    for i in range(12)
                ]
                entry["mcp_capture"] = summarize_ms(cap_ms)
                entry["mcp_room_post_plain"] = summarize_ms(rp_plain_ms)
                entry["mcp_room_new"] = summarize_ms(rn_ms)
                entry["mcp_room_post_addressed"] = summarize_ms(rp_addr_ms)

            client.close()

            cli_search_ms: list[float] = []
            for i in range(8):
                rc, w, _, _, _, err = run_timed_cmd(
                    [str(brain_bin), "search", SEARCH_QUERIES[i % len(SEARCH_QUERIES)]],
                    env,
                )
                if rc != 0:
                    raise RuntimeError(f"brain search failed: {err.decode(errors='replace')}")
                cli_search_ms.append(w)
            entry["cli_search_cold"] = summarize_ms(cli_search_ms)
            entry["hooks_and_cli"] = bench_hooks_and_cli(str(brain_bin), vault, fhome, env, hook_iters)
            scales_out[str(n)] = entry
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    daemon_out = bench_daemon_surface(
        str(brain_bin),
        num_notes=daemon_scale,
        seed=seed,
        idle_window_s=idle_s,
        incr_trials=incr_trials,
        burst_notes=burst_notes,
        burst_wait_s=burst_wait_s,
    )

    rooms_out = (
        bench_rooms_surface(str(brain_bin), room_counts=room_counts, trials=room_trials, seed=seed)
        if room_counts
        else {"scales": {}}
    )

    close_meta(meta, noisy_reasons, max_load_ratio)

    return {
        "meta": meta,
        "scales": scales_out,
        "daemon": daemon_out,
        "rooms": rooms_out,
    }


def extract_key_metrics(report: dict[str, Any]) -> dict[str, float]:
    """Flatten a benchmark report into comparable numeric metrics."""
    flat: dict[str, float] = {}
    scales = report.get("scales", {})
    for n_str, tag in (("20", "20"), ("100", "100"), ("1000", "1k"), ("10000", "10k")):
        s = scales.get(n_str)
        if not s:
            continue
        if "indexing" in s and "index_ms" in s["indexing"]:
            flat[f"{tag}.index_ms"] = float(s["indexing"]["index_ms"])
        if "mcp_boot" in s and "tools_list_total" in s["mcp_boot"]:
            v = s["mcp_boot"]["tools_list_total"].get("p95_ms")
            if v is not None:
                flat[f"{tag}.mcp_boot_tools_list_p95_ms"] = float(v)
        if "mcp_search" in s and s["mcp_search"].get("p95_ms") is not None:
            flat[f"{tag}.mcp_search_p50_ms"] = float(s["mcp_search"]["p50_ms"])
            flat[f"{tag}.mcp_search_p95_ms"] = float(s["mcp_search"]["p95_ms"])
        for op in ("mcp_capture", "mcp_room_post_plain", "mcp_room_post_addressed", "mcp_room_new"):
            if op in s and s[op].get("p95_ms") is not None:
                flat[f"{tag}.{op}_p95_ms"] = float(s[op]["p95_ms"])
        hooks = s.get("hooks_and_cli", {})
        for cmd in (
            "hook_session_start",
            "hook_post_write_non_note",
            "hook_post_write_note",
            "cli_due",
            "cli_status",
            "cli_room_new",
        ):
            if cmd in hooks and hooks[cmd].get("p95_ms") is not None:
                flat[f"{tag}.{cmd}_p50_ms"] = float(hooks[cmd]["p50_ms"])
                flat[f"{tag}.{cmd}_p95_ms"] = float(hooks[cmd]["p95_ms"])

    daemon = report.get("daemon", {})
    if daemon:
        d_notes = daemon.get("notes", 1000)
        d_tag = {1000: "1k", 10000: "10k"}.get(d_notes, str(d_notes))
        incr = daemon.get("incremental_save_to_searchable", {})
        if incr.get("n", 0) > 0 and incr.get("p95_ms") is not None:
            flat[f"{d_tag}.daemon_save_to_searchable_p95_ms"] = float(incr["p95_ms"])
        lock = daemon.get("sqlite_lock_contention_search", {})
        if lock.get("n", 0) > 0 and lock.get("p99_ms") is not None:
            flat[f"{d_tag}.lock_contention_search_p95_ms"] = float(lock["p95_ms"])
            flat[f"{d_tag}.lock_contention_search_p99_ms"] = float(lock["p99_ms"])
        if "errors" in lock:
            flat[f"{d_tag}.lock_contention_search_errors"] = float(lock["errors"])
        if daemon.get("max_rss_mb") is not None:
            flat[f"{d_tag}.daemon_max_rss_mb"] = float(daemon["max_rss_mb"])

    rooms = report.get("rooms", {}).get("scales", {})
    for r_str in ("3", "10", "50", "200"):
        r = rooms.get(r_str)
        if not r:
            continue
        tag = f"rooms_{r_str}"
        if r.get("listen_startup_ready_ms") is not None:
            flat[f"{tag}.listen_startup_ready_ms"] = float(r["listen_startup_ready_ms"])
        if r.get("listen_fds") is not None:
            flat[f"{tag}.listen_fds"] = float(r["listen_fds"])
        wake = r.get("listen_tail_wakeup", {})
        if wake.get("p95_ms") is not None:
            flat[f"{tag}.listen_wakeup_p95_ms"] = float(wake["p95_ms"])
        single = r.get("single_room_watch_wakeup", {})
        if single.get("p95_ms") is not None:
            flat[f"{tag}.single_room_watch_wakeup_p95_ms"] = float(single["p95_ms"])
    return flat


def budget_for_key(key: str) -> float | None:
    if "." not in key:
        return None
    bucket, metric = key.split(".", 1)
    return BUDGETS.get(bucket, {}).get(metric)


def compare_reports(
    baseline: dict[str, Any],
    candidate: dict[str, Any],
    max_rel_regression: float = DEFAULT_MAX_REL_REGRESSION,
    min_abs_ms: float = DEFAULT_MIN_ABS_MS,
) -> dict[str, Any]:
    b_profile = baseline.get("meta", {}).get("profile")
    c_profile = candidate.get("meta", {}).get("profile")
    for read_only in ("large", "floors"):
        if read_only in (b_profile, c_profile):
            raise ValueError(f"{read_only} reports are read, not compared")
    if b_profile and c_profile and b_profile != c_profile:
        raise ValueError(
            f"cannot compare different benchmark profiles: baseline={b_profile!r}, candidate={c_profile!r}"
        )

    b_noisy = bool(baseline.get("meta", {}).get("noisy", False))
    c_noisy = bool(candidate.get("meta", {}).get("noisy", False))
    either_noisy = b_noisy or c_noisy

    b_metrics = extract_key_metrics(baseline)
    c_metrics = extract_key_metrics(candidate)
    all_keys = sorted(set(b_metrics) | set(c_metrics))

    rows: list[dict[str, Any]] = []
    regressed_count = 0
    over_budget_count = 0
    missing_count = 0

    for key in all_keys:
        bv = b_metrics.get(key)
        cv = c_metrics.get(key)
        budget = budget_for_key(key)
        delta = (cv - bv) if (bv is not None and cv is not None) else None
        pct_delta = ((delta / bv) * 100.0) if (delta is not None and bv and bv > 0) else None

        is_error_metric = key.endswith("_errors")
        is_ms = key.endswith("_ms")
        abs_floor = 0.0 if is_error_metric else (min_abs_ms if is_ms else 1.0)
        rel_regressed = (
            delta is not None
            and delta > abs_floor
            and (is_error_metric or (pct_delta is not None and (pct_delta / 100.0) > max_rel_regression))
        )
        over_budget = (
            (is_error_metric and cv is not None and cv > 0.0)
            or (budget is not None and cv is not None and cv > budget)
        )

        if bv is not None and cv is None:
            status = "MISSING"
            missing_count += 1
        elif is_error_metric and cv is not None and cv > 0.0:
            status = "OVER_BUDGET"
            over_budget_count += 1
        elif either_noisy and (rel_regressed or over_budget):
            status = "NOISY"
        elif rel_regressed:
            status = "REGRESSED"
            regressed_count += 1
        elif over_budget:
            status = "OVER_BUDGET"
            over_budget_count += 1
        elif pct_delta is not None and pct_delta <= -(max_rel_regression * 100.0) and delta is not None and abs(delta) > abs_floor:
            status = "IMPROVED"
        else:
            status = "PASS"

        rows.append({
            "metric": key,
            "baseline": round(bv, 3) if bv is not None else None,
            "candidate": round(cv, 3) if cv is not None else None,
            "delta": round(delta, 3) if delta is not None else None,
            "pct_delta": round(pct_delta, 1) if pct_delta is not None else None,
            "budget": budget,
            "status": status,
        })

    return {
        "baseline_noisy": b_noisy,
        "candidate_noisy": c_noisy,
        "noisy": either_noisy,
        "regressed_count": regressed_count,
        "over_budget_count": over_budget_count,
        "missing_count": missing_count,
        "rows": rows,
    }


def render_comparison_markdown(diff: dict[str, Any]) -> str:
    lines = ["## Brain Performance Comparison", ""]
    if diff["noisy"]:
        lines.append(
            "WARNING: Host load exceeded threshold on baseline or candidate. "
            "Relative regressions are marked `NOISY` instead of failing."
        )
        lines.append("")
    lines.append("| Metric | Baseline | Candidate | Delta | Delta % | Budget | Status |")
    lines.append("| --- | ---: | ---: | ---: | ---: | ---: | --- |")
    for r in diff["rows"]:
        b_s = f"{r['baseline']:.2f}" if r["baseline"] is not None else "-"
        c_s = f"{r['candidate']:.2f}" if r["candidate"] is not None else "-"
        d_s = f"{r['delta']:+.2f}" if r["delta"] is not None else "-"
        p_s = f"{r['pct_delta']:+.1f}%" if r["pct_delta"] is not None else "-"
        g_s = f"{r['budget']:.1f}" if r["budget"] is not None else "-"
        lines.append(f"| `{r['metric']}` | {b_s} | {c_s} | {d_s} | {p_s} | {g_s} | {r['status']} |")
    lines.append("")
    lines.append(
        f"Summary: {diff['regressed_count']} regressed, {diff['over_budget_count']} over budget, "
        f"{diff.get('missing_count', 0)} missing, noisy={str(diff['noisy']).lower()}."
    )
    return "\n".join(lines) + "\n"


def render_large_markdown(report: dict[str, Any]) -> str:
    meta = report["meta"]
    lines = [
        "## Brain Performance Run (large)",
        "",
        f"- Binary: `{meta['binary_version']}` (`{meta['binary_sha256'][:12]}`)",
        f"- Host: `{meta['platform']}`, {meta['ncpu']} CPUs (noisy={str(meta['noisy']).lower()})",
        f"- Search: {meta['search_mode']}.",
        f"- All notes and past exchanges are made up. brain gives up on a hook at {HOOK_BUDGET_MS} ms.",
    ]
    for notes, s in report["large"].items():
        lines += ["", f"### {notes} notes", ""]
        why = next((k for k in UNFINISHED if k in s), None)
        if why:
            lines.append(f"{why.title()}: {s[why]}")
            continue
        lines += ["| Metric | p50 | p95 |", "| --- | ---: | ---: |"]
        for name, stats in (
            ("save to searchable, daemon (ms)", s["incremental_save_to_searchable"]),
            ("note search, words only (ms)", s["mcp_search"]),
            (f"past exchange search, words only, {s['exchanges']} exchanges (ms)", s["exchange_search"]),
            ("hook wait, session start (ms)", s["hooks_and_cli"]["hook_session_start"]),
            ("hook wait, note write (ms)", s["hooks_and_cli"]["hook_post_write_note"]),
        ):
            lines.append(f"| {name} | {stats['p50_ms']} | {stats['p95_ms']} |")
        lines += [
            "",
            f"- Daemon idle: {s['idle']['cpu_pct']}% CPU, {s['idle']['rss_mb']} MB resident",
            f"- Peak resident memory of the measured processes: {s['peak_rss_mb']} MB",
            f"- Index size on disk (brain's data folder): {s['index_mb']} MB",
        ]
    return "\n".join(lines) + "\n"


def render_floors_markdown(report: dict[str, Any]) -> str:
    meta = report["meta"]
    lines = [
        "## Brain Performance Run (floors)",
        "",
        f"- Binary: `{meta['binary_version']}` (`{meta['binary_sha256'][:12]}`), today: "
        f"`{meta['baseline_version']}` (`{meta['baseline_sha256'][:12]}`), ORT={meta['ort_enabled']}",
        f"- Host: `{meta['platform']}`, {meta['ncpu']} CPUs, "
        f"load_1m {meta['host_load_start']['load_1m']} -> {meta['host_load_end']['load_1m']} "
        f"(noisy={str(meta['noisy']).lower()})",
        f"- A p95 holds within {FLOOR_BOUND:.0%} of today's.",
    ]
    for notes, s in report["floors"].items():
        lines += [
            "",
            f"### {notes} notes, {s['floored_notes']} under a floor: {'holds' if s['holds'] else 'over'}",
            "",
            "| Arm | Call | p50 ms | p95 ms | p95 over today |",
            "| --- | --- | ---: | ---: | ---: |",
        ]
        for arm, ops in s["arms"].items():
            for op, stats in ops.items():
                over = s["over_today"].get(arm, {}).get(op)
                shown = "-" if over is None else f"{over:+.1%}"
                lines.append(f"| {arm} | {op} | {stats['p50_ms']} | {stats['p95_ms']} | {shown} |")
    return "\n".join(lines) + "\n"


def render_run_markdown(report: dict[str, Any]) -> str:
    meta = report["meta"]
    if meta["profile"] == "large":
        return render_large_markdown(report)
    if meta["profile"] == "floors":
        return render_floors_markdown(report)
    lines = [
        f"## Brain Performance Run ({meta['profile']})",
        "",
        f"- Binary: `{meta['binary_version']}` (`{meta['binary_sha256'][:12]}`, "
        f"{meta['binary_size_bytes'] / (1024 * 1024):.1f} MB, ORT={meta['ort_enabled']})",
        f"- Host: `{meta['platform']}`, {meta['ncpu']} CPUs, "
        f"load_1m {meta['host_load_start']['load_1m']} -> {meta['host_load_end']['load_1m']} "
        f"(noisy={str(meta['noisy']).lower()})",
        "",
        "| Metric | Value | Budget | Status |",
        "| --- | ---: | ---: | --- |",
    ]
    flat = extract_key_metrics(report)
    for k in sorted(flat):
        v = flat[k]
        budget = budget_for_key(k)
        status = "OVER_BUDGET" if (budget is not None and v > budget) else "PASS"
        b_s = f"{budget:.1f}" if budget is not None else "-"
        lines.append(f"| `{k}` | {v:.2f} | {b_s} | {status} |")
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Zero-overhead performance harness for brain.")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_run = sub.add_parser("run", help="Run benchmark profile against a pinned brain binary.")
    p_run.add_argument("--bin", required=True, type=Path, help="Path to release brain binary.")
    p_run.add_argument("--profile", choices=("smoke", "quick", "full", "phase0", "large", "floors"), default="quick")
    p_run.add_argument("--baseline-bin", type=Path, help="The release binary `floors` compares with.")
    p_run.add_argument("--scale", type=int, choices=tuple(LARGE_SCALES), help="Run one `large` note scale.")
    p_run.add_argument("--seed", type=int, default=DEFAULT_SEED)
    p_run.add_argument("--max-load-ratio", type=float, default=DEFAULT_MAX_LOAD_RATIO)
    p_run.add_argument("--allow-debug", action="store_true")
    p_run.add_argument("--out", type=Path, help="Write JSON report to this path.")
    p_run.add_argument("--markdown", type=Path, help="Write Markdown summary to this path.")

    p_cmp = sub.add_parser("compare", help="Compare candidate report JSON against baseline JSON.")
    p_cmp.add_argument("baseline", type=Path)
    p_cmp.add_argument("candidate", type=Path)
    p_cmp.add_argument("--max-rel-regression", type=float, default=DEFAULT_MAX_REL_REGRESSION)
    p_cmp.add_argument("--min-abs-ms", type=float, default=DEFAULT_MIN_ABS_MS)
    p_cmp.add_argument("--markdown", type=Path, help="Write Markdown diff table to this path.")
    p_cmp.add_argument("--json-out", type=Path, help="Write JSON diff to this path.")
    p_cmp.add_argument("--fail-on-regression", action="store_true")

    p_gen = sub.add_parser("generate", help="Generate a deterministic synthetic vault.")
    p_gen.add_argument("--out", required=True, type=Path)
    p_gen.add_argument("--notes", type=int, default=100)
    p_gen.add_argument("--rooms", type=int, default=10)
    p_gen.add_argument("--posts-per-room", type=int, default=5)
    p_gen.add_argument("--seed", type=int, default=DEFAULT_SEED)

    args = parser.parse_args(argv)

    if args.cmd == "generate":
        assert_isolated_dir(args.out)
        stats = generate_synthetic_vault(
            args.out,
            num_notes=args.notes,
            num_rooms=args.rooms,
            posts_per_room=args.posts_per_room,
            seed=args.seed,
        )
        print(json.dumps(stats, indent=2))
        return 0

    if args.cmd == "run":
        if args.scale and args.profile != "large":
            p_run.error("--scale goes with --profile large")
        if (args.profile == "floors") != bool(args.baseline_bin):
            p_run.error("--profile floors and --baseline-bin go together")
        check_binary_release(args.bin, allow_debug=args.allow_debug)
        if args.baseline_bin:
            check_binary_release(args.baseline_bin, allow_debug=args.allow_debug)
        report = run_benchmark(
            args.bin, args.profile, args.seed, args.max_load_ratio, args.scale, args.baseline_bin
        )
        if args.out:
            args.out.parent.mkdir(parents=True, exist_ok=True)
            args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        md = render_run_markdown(report)
        if args.markdown:
            args.markdown.parent.mkdir(parents=True, exist_ok=True)
            args.markdown.write_text(md, encoding="utf-8")
        print(md)
        short = any(k in s for s in report.get("large", {}).values() for k in UNFINISHED)
        over = not report["meta"]["noisy"] and not all(s["holds"] for s in report.get("floors", {}).values())
        return 1 if short or over else 0

    if args.cmd == "compare":
        baseline = json.loads(args.baseline.read_text(encoding="utf-8"))
        candidate = json.loads(args.candidate.read_text(encoding="utf-8"))
        try:
            diff = compare_reports(
                baseline,
                candidate,
                max_rel_regression=args.max_rel_regression,
                min_abs_ms=args.min_abs_ms,
            )
        except ValueError as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 2
        md = render_comparison_markdown(diff)
        if args.markdown:
            args.markdown.parent.mkdir(parents=True, exist_ok=True)
            args.markdown.write_text(md, encoding="utf-8")
        if args.json_out:
            args.json_out.parent.mkdir(parents=True, exist_ok=True)
            args.json_out.write_text(json.dumps(diff, indent=2) + "\n", encoding="utf-8")
        print(md)
        if args.fail_on_regression and (
            diff["regressed_count"] > 0
            or diff["over_budget_count"] > 0
            or diff["missing_count"] > 0
        ):
            return 1
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
