# Brain Zero-Overhead Performance Measurement Pipeline

Status: design + Step 1 baseline, 11 Dec 2026. Target commit baseline: `omit-nz/brain` `origin/main` (`221e09e9`, v0.9.0). Aligns with Phase 0 storage consolidation (`brain#143`, `2 + 1` SQLite boundary).

## Vision

Serves `VISION.md` principles:
- **2, never in the way, always helpful**: measurement adds zero runtime cost to normal hooks, saves, or MCP calls. Benchmarks run out-of-band against isolated temp homes; passive production timing piggybacks on existing telemetry or in-memory ring buffers with `< 0.1 ms` overhead and zero extra blocking I/O or new SQLite databases.
- **4, make it work, then right, then fast**: gives every speed fix and Phase 0 storage change reproducible before/after proof so regressions are caught before merge and optimizations target verified bottlenecks rather than guesses.
- **5, local first**: synthetic benchmark corpora never touch `~/omit-brain`, live `BRAIN_HOME`, or `~/.claude/projects`. Passive production timings store numeric buckets/microseconds only, never note text, queries, or paths.
- **7, a recall regression is a top bug**: every search optimization pairs `scripts/perf-bench.py` with `scripts/eval-search.py --check-ranking-parity` so latency gains never degrade recall.

## Verified Baseline Summary (`origin/main` `221e09e9`, v0.9.0)

Measured with a clean offline release binary (`47 MB`, `cargo build --release --bin brain`) in isolated temp `BRAIN_HOME` + `HOME` directories (`SEED=20261211`, zero touch to live brain/daemon). Host load during capture was elevated (`load_1m` 11.8 to 24.0 on 15 cores); absolute numbers include host contention and will be re-baselined under quiet load (`load_1m < 0.5 * ncpu`) once the harness lands. `ORT_DYLIB_PATH` was absent in the sandbox; 384-dim hybrid vector scan scaling was measured directly via `brain_index::HashEmbedder::new(384)` (identical `1,536`-byte rows to `bge-small`), excluding ONNX query embedding and cross-encoder reranking.

### Surface 1: Hooks and CLI Cold Start

| Command | 100 notes p50 / p95 (ms) | 1k notes p50 / p95 (ms) | 10k notes p50 / p95 (ms) | Max RSS @ 10k (MB) |
| --- | ---: | ---: | ---: | ---: |
| `brain hook session-start` | 12.7 / 13.8 | 14.8 / **15.5** | 19.0 / **22.4** | 17.3 |
| `brain hook post-write` (non-note) | 6.3 / 6.9 | 6.9 / 7.5 | 7.1 / 7.4 | 8.1 |
| `brain hook post-write` (note) | 6.5 / 6.9 | 6.6 / 7.2 | 7.1 / 7.8 | 8.3 |
| `brain due` | 9.9 / 11.5 | 12.4 / 15.8 | 28.4 / 29.9 | 25.1 |
| `brain status` | 10.6 / 12.5 | 11.3 / 12.1 | 13.8 / 16.6 | 17.1 |
| `brain room new` | 11.9 / 13.6 | 12.0 / 13.1 | 11.1 / 12.0 | 9.7 |

### Surface 2: Search Latency

| Path | 100 notes p50 / p95 (ms) | 1k notes p50 / p95 (ms) | 10k notes p50 / p95 (ms) |
| --- | ---: | ---: | ---: |
| In-process `Index::search` (lexical + PPR) | 1.3 / 3.2 | 2.2 / 7.7 | 12.5 / 28.1 |
| In-process `Index::search` (hybrid 384d scan + PPR, no ONNX) | 4.4 / 4.7 | 7.6 / 9.0 | 39.9 / **51.0** |
| MCP `search_my_brain` (lexical + PPR + trace/usage) | 5.0 / 7.2 | 5.2 / 10.9 | 16.5 / 33.0 |
| CLI `brain search` cold (lexical + PPR) | 13.2 / 16.4 | 16.6 / 20.4 | 25.3 / 40.4 |

### Surface 3: MCP Boot and Tool Round-Trips (1k-note vault, 21 tools)

- Cold boot: `initialize` `8.4 / 9.1 ms` (p50 / p95); ready after `tools/list` `11.6 / 12.2 ms`.
- Steady-state footprint: `18.41 MB` RSS, `4` threads, `17` open FDs.
- Round-trips (p50 / p95): `search_my_brain` `5.2 / 10.9 ms`, `capture` `6.0 / 11.7 ms`, `room_post` plain `5.0 / 6.0 ms`, `room_post` addressed `10.0 / 10.6 ms`, `room_new` `6.0 / 8.3 ms`.

### Surface 4: Daemon Idle, Indexing, and Lock Contention

- Initial `brain index`: 100 notes `30.8 ms` (`3,247 notes/s`, `14.9 MB` RSS), 1k notes `129.5 ms` (`7,725 notes/s`, `19.1 MB` RSS), 10k notes `1,362.4 ms` (`7,340 notes/s`, `43.8 MB` RSS).
- Warm no-op `Index::reindex()` (full vault walk): `1.6 ms` (100) / `9.7 ms` (1k) / **`91.5 ms`** (10k).
- Idle daemon (1k vault, 10 s): `0.023%` CPU (Mach timebase-scaled `125/3`), `22.4` unix syscalls/s (1 s poll loop), `21.0 MB` RSS, `5` threads, `26` open FDs.
- Incremental single-note save to FTS searchable (1k vault): **`547.3 / 552.8 ms`** (p50 / p95; `notify_debouncer_full` 500 ms default + full `reindex`).
- SQLite lock contention (`search_my_brain` during 200-note daemon write burst, `n=352`): `10.0 / 21.5 / 28.0 ms` (p50 / p95 / p99, max `36.4 ms`, `0` errors).

### Surface 5: Room Fanout and Watch Latency

| Metric | 10 rooms | 50 rooms | 200 rooms |
| --- | ---: | ---: | ---: |
| `brain listen` startup to ready (ms) | 136.7 | 1,168.9 | **7,996.0** (`1.50M` syscalls) |
| `brain listen` open FDs | 106 | 427 | **1,627** (~8 FDs/room) |
| `brain listen` wakeup p50 / p95 (ms; `room-199` tail at 200) | 67.1 / 72.6 | 50.7 / 61.2 | **686.1 / 746.7** |
| Single-room `brain room watch --once` wakeup p50 / p95 (ms) | 0.88 / 4.20 | 0.76 / 1.17 | 0.35 / 0.56 |
| CLI `brain room post` addressed p50 / p95 (ms) | 25.8 / 27.2 | 30.5 / 31.6 | 26.9 / 28.7 |

---

## Architecture of the Zero-Overhead Perf Pipeline

### 1. Deterministic Benchmark Harness (`scripts/perf-bench.py` + `scripts/perf-bench.test.py`)

Zero runtime cost: the harness lives exclusively in `scripts/` and invokes a pinned release binary against ephemeral temp directories.

#### Deterministic Corpus Generator
- Seeded PRNG (`--seed`, default `20261211`) produces byte-identical markdown vaults across runs and machines:
  - Notes across 5 folders (`notes/`, `clients/`, `ops/`, `decisions/`, `guides/`), 3 kinds (`knowledge`, `rule`, `history`), deterministic `review:` dates (~14% overdue), wikilinks (~25% of notes linking 2 earlier notes), and `supersedes:` declarations (~2%) so `due()`, `links()` PPR, and `mark_overtaken()` exercise realistic paths.
  - Rooms (`rooms/room-000` .. `rooms/room-NNN`) with dated posts and pre-seeded reader `.read` / `.watch` / seen files.
  - Optional synthetic session transcripts (`--with-transcripts`) for `search_my_brain` transcript fusion benchmarks.
- Strict environment isolation: every subprocess receives `BRAIN_HOME=<tmp>/brain_home`, `HOME=<tmp>/home`, `TMPDIR=<tmp>/tmp`, and `XDG_CONFIG_HOME` / `XDG_DATA_HOME` inside `<tmp>`. The harness refuses to run if any target path resolves inside the user's real home or live vault.

#### Execution Profiles and Subcommands
1. `scripts/perf-bench.py run --bin <path> --profile <quick|full|phase0> --out <json>`:
   - `quick` (~15 s, PR smoke): 100 + 1,000 note scales, Surfaces 1 to 3 + 10/50 room fanout + 1k lock contention.
   - `full` (~60 s, release / nightly / perf PRs): 100 / 1,000 / 10,000 notes, all 5 surfaces including 200-room `brain listen` head/tail wakeup and 10 s daemon idle sampling.
   - `phase0` (~25 s, tailored for `brain#143` storage consolidation rehearsal): measures 1k + 10k `brain.db`/`cache.db` lock contention during 200-note burst writes (verifying the `p99 <= 50 ms` Phase 0 Vision bend gate), hook `session-start` open cost, and warm `reindex()`.
2. `scripts/perf-bench.py compare <baseline.json> <candidate.json> [--markdown <path>] [--fail-on-regression]`:
   - Emits JSON + Markdown before/after diff table (`p50`, `p95`, `p99`, `RSS MB`, `open FDs`, delta %, status `PASS` / `REGRESSED` / `NOISY`).
   - Checks both **relative regression** (`> +15%` AND `> +2 ms` floor on p95, or `> +15%` RSS) and **absolute budget ceiling** (Section 3).

#### Fair Comparison Discipline (Anti-Flake, Load-Aware)
- **Pinned release binary**: records binary SHA-256, `brain --version`, git commit (when available), binary size in bytes, macOS/Linux OS + CPU core count, and whether `ORT_DYLIB_PATH` is active. Refuses debug builds unless `--allow-debug` is passed explicitly.
- **Warmup discipline**: every timed loop runs 2 to 3 unmeasured warmup iterations first so SQLite page cache, APFS/filesystem dentry cache, and dyld/mmap pages are warm and steady-state.
- **Host load and thermal hygiene**: samples `os.getloadavg()` before and after each surface. If `load_1m > 0.65 * ncpu` (default threshold, configurable via `--max-load-ratio`), the run marks `"noisy": true` with the exact load readings. In `compare`, a noisy run emits `NOISY` instead of a false `REGRESSED` failure, preventing bogus alerts when parallel lanes are compiling.
- **Single-slot execution**: all surfaces run strictly sequentially with zero parallel child benchmark floods; `os.wait4` captures exact per-child `ru_maxrss` and user/sys CPU time, and macOS `libproc` (`proc_pidinfo(PROC_PIDTASKINFO)`) samples steady-state RSS, threads, CPU ns, and unix syscalls for long-lived processes (`daemon`, `mcp`, `listen`).
- **Companions**: `scripts/perf-bench.test.py` tests corpus determinism, isolation invariants, percentile/diff math, noisy-load gating, budget evaluation, and end-to-end execution against a lightweight stand-in `brain` binary (`python3 -I` safe, zero external Python deps).

---

### 2. Passive Production Timing (Zero New DBs, `< 0.1 ms` Overhead)

Respecting `VISION.md` Principle 2 and Phase 0's `2 + 1` SQLite boundary (`brain.db` + `cache.db` + external `traces.db`):

- **Zero new SQLite databases and zero new tables on hot paths.**
- **Long-lived processes (`brain mcp`, `brain daemon`, `brain listen`)**:
  - Keep a fixed-size, lock-free or uncontended in-memory ring buffer (e.g., 256 slots per operation kind: `search`, `capture`, `room_post`, `room_new`, `reindex`, `embed_batch`, `room_wake`) recording `u32` microseconds (`Instant::now()` delta, ~25 ns per call, ~16 KB fixed RAM, zero heap allocations after init).
  - Flush coarse summary histograms asynchronously (or on hourly/shutdown flush) into the existing `activity_counts` table in `brain.db` (Phase 0) / `activity.db` (today) using the existing bucket pattern (`Event::SearchUnder100ms` etc. in `crates/brain/src/usage.rs:53-60`), extended with finer local-only buckets (`<15ms`, `<50ms`, `<150ms`, `<500ms`, `>=500ms`) that never leave the machine.
  - Zero extra `fsync`, zero blocking channel waits on MCP replies, zero new files on disk.
- **Short-lived processes (`brain hook`, CLI)**:
  - `brain hook` already runs inside `hook.rs:within()`. Do **not** add any SQLite write to `post-write` or `session-start`. When `BRAIN_PERF_LOG=<path>` is explicitly set for local profiling, append one JSONL timing line (`op`, `us`, `rss_kb`) with `O_APPEND` (~0.02 ms); when unset (default), cost is a single `OnceLock` env check (`< 10 ns`).
- **Inspection (`brain status --perf`)**:
  - Reads existing `activity_counts` latency buckets + DB file sizes (`brain.db`, `cache.db`, `traces.db`) + active daemon/watcher FD/RSS summary when requested, adding zero cost to normal `brain status`.

---

### 3. Regression Budgets and CI / Local Integration

#### Target Budgets (Quiet Host, Release Build)

| Surface | Metric | 1k-note / 50-room Budget | 10k-note / 200-room Budget | Current Baseline (`221e09e9`) | Status Today |
| --- | --- | ---: | ---: | ---: | --- |
| Hook `session-start` | p95 wall / RSS | `< 12 ms` / `< 16 MB` | `< 15 ms` / `< 20 MB` | `15.5 ms` (1k) / `22.4 ms` (10k) | **OVER BUDGET** |
| Hook `post-write` | p95 wall / RSS | `< 10 ms` / `< 12 MB` | `< 10 ms` / `< 12 MB` | `7.2 ms` (1k) / `7.8 ms` (10k) | PASS |
| CLI `due` / `status` / `room new` | p95 wall | `< 15 ms` | `< 20 ms` | `29.9 ms` (`due` @ 10k) | **OVER BUDGET** (`due`) |
| Search lexical + PPR (MCP) | p95 wall | `< 12 ms` | `< 25 ms` | `10.9 ms` (1k) / `33.0 ms` (10k) | **OVER BUDGET** (10k) |
| Search hybrid 384d (no ONNX) | p95 wall | `< 12 ms` | `< 30 ms` (leaves `20 ms` for ONNX) | `9.0 ms` (1k) / `51.0 ms` (10k) | **OVER BUDGET** (10k) |
| Search hybrid + ONNX (when ORT present) | p95 wall | `< 35 ms` | `< 50 ms` | TBD with ORT | Tracked when ORT set |
| MCP boot (`initialize` -> `tools/list`) | p95 wall / RSS | `< 15 ms` / `< 25 MB` | `< 15 ms` / `< 30 MB` | `12.2 ms` / `18.4 MB` | PASS |
| MCP mutations (`capture`, `room_post`, `room_new`) | p95 wall | `< 10 ms` | `< 12 ms` | `6.0 to 11.7 ms` | PASS (borderline on `capture`) |
| Daemon idle | CPU % / RSS / FDs | `< 0.1%` / `< 30 MB` / `< 40` | `< 0.1%` / `< 50 MB` / `< 40` | `0.023%` / `21.0 MB` / `26` | PASS |
| Daemon incremental save -> searchable | p95 wall | `< 150 ms` | `< 200 ms` | `552.8 ms` (1k) | **OVER BUDGET** |
| SQLite lock contention (search during burst) | p99 wall / errors | `< 35 ms` / `0` | `< 50 ms` / `0` (Phase 0 gate) | `28.0 ms` / `0` (1k) | PASS (watch in Phase 0) |
| Multi-room `brain listen` startup | wall / FDs | `< 150 ms` / `< 30` | `< 300 ms` / `< 30` | `7,996 ms` / `1,627 FDs` (200) | **OVER BUDGET (27x / 54x)** |
| Multi-room `brain listen` wakeup | p95 wall | `< 20 ms` | `< 25 ms` | `746.7 ms` (200) | **OVER BUDGET (30x)** |

#### CI and Local Integration
- **PR CI (`ci.yml`)**: run `python3 -I scripts/perf-bench.test.py` on every PR (sub-second unit + stand-in test verifying harness correctness). Do **not** run wall-clock timing gates on noisy shared GitHub-hosted runners.
- **Local pre-merge / perf PRs**: run `scripts/perf-bench.py run --profile quick` (or `phase0` for storage PRs) on baseline vs branch binary and paste the `compare` Markdown table into the PR description.
- **Nightly / on-demand full suite**: run `scripts/perf-bench.py run --profile full` on a quiet local Mac (respecting `load_1m < 0.65 * ncpu`) and archive timestamped JSON snapshots to catch gradual creep across releases.

---

## Top 5 Ranked Bottlenecks and Concrete Fixes (Post-Harness)

Ranked by user-perceived impact and scaling severity from Step 1 baselines:

1. **Multi-room watcher O(R) watches + O(R) full rescan per event** (`crates/brain/src/room_watch.rs:160-366`)
   - *Baseline*: at 200 rooms, `brain listen` takes `8.0 s` to start (`1.50M` syscalls), holds `1,627` open FDs, and wakes in `686 ms` p50 / `747 ms` p95 (vs `0.35 ms` single-room).
   - *Fix*: watch `rooms/` **once** (`RecursiveMode::Recursive` on macOS FSEvents, or single parent watch + event path dispatch) instead of calling `w.watch()` per room; dispatch each `notify` event to **only** the affected room(s) in `current` via a `HashMap<String, usize>` instead of scanning all `R` rooms; keep `.read` stamp throttling (e.g., at most once per 30 s per room) so waking does not execute 200 `write_atomic` fsyncs. Expected result: `< 30` FDs, `< 100 ms` startup, `< 15 ms` p95 wakeup at 200 rooms.

2. **Search 10k-scale brute-force vector allocations + full link graph reload + N+1 `self.hit()` + full `known` scan** (`crates/brain-index/src/search.rs:430-760`)
   - *Baseline*: at 10k notes, in-process 384-dim hybrid search hits `51.0 ms` p95 before ONNX inference (`28.1 ms` lexical+PPR + `23 ms` vector scan); MCP adds another `~5 ms`.
   - *Fix*: (a) eliminate per-row `Vec<u8>` + `Vec<f32>` allocations by using `r.get_ref(1)?.as_blob()?` with zero-copy little-endian chunk dot-product (or an in-memory vector cache on long-lived `Index` invalidated by `meta` generation counter); (b) hydrate only `q.limit.max(RERANK_TOP)` rows in a single batched `IN (...)` query instead of 200 individual 4-table `self.hit()` queries; (c) load `links` lazily/cached per index generation or restrict PPR to 2-hop neighbors of `seeds` via indexed `links(source_id)` and `links_target`; (d) index `notes(corrects)` / `notes(supersedes)` and query only rows matching the candidate hits instead of scanning all 10k rows via `self.named()`. Expected result: `< 12 ms` p95 hybrid scan at 10k notes.

3. **Synchronous `traces.db` open+prune+fsync on MCP replies and `SessionStart` hook, plus double `Index::open` and unindexed `due()`** (`crates/brain/src/calls.rs:117-135`, `crates/brain-reflex/src/fire.rs:178-232`, `crates/brain/src/brief.rs:50-115`, `crates/brain-index/src/lib.rs:297-324`)
   - *Baseline*: `hook session-start` hits `15.5 ms` p95 at 1k notes and `22.4 ms` at 10k notes; `brain due` hits `29.9 ms` at 10k; every MCP tool call pays ~4 to 5 ms waiting on `calls::Records`.
   - *Fix*: (a) keep one persistent `traces.db` connection inside `calls::Records`'s worker thread (pruning once at startup and every 24 hours, not on every tool call) while keeping `written.recv_timeout(1s)` bounded and flushing on shutdown; (b) in `brief::say`, open `Index` **once** and share it between `due` and `notice`; (c) if 3-run median 10k `hook session-start` p95 remains `>= 10 ms` after (a), (b), and (d), ship follow-up Bottleneck #3c to skip `traces.db` open in `brain_reflex::fire` when `REGISTRY.is_empty()` and no standing trace is requested and move pruning/checkpointing off the hook path; (d) add a covering index on `notes(place, owner, review)` (or `store.notes(review)` in Phase 0) so `due()` avoids full table scans. Expected result: `hook session-start` `< 10 ms` p95 at 10k notes, MCP round-trips drop by `3 to 5 ms`.

4. **Daemon 500 ms debounce + full-vault `reindex()` on single-note saves + 1 s idle wake loop** (`crates/brain/src/daemon.rs:56-878`, `crates/brain-index/src/reindex.rs:143-349`)
   - *Baseline*: incremental save -> searchable is `552.8 ms` p95 at 1k notes; warm no-op `reindex()` is `91.5 ms` at 10k notes; idle loop wakes every 1 s (`22.4` syscalls/s).
   - *Fix*: (a) lower `notify_debouncer_full` window from default 500 ms to `50 to 75 ms`; (b) add a fast single-path incremental update path when watcher events name concrete modified `.md` files (falling back to full `vault.walk()` only on dir renames, rescan events, or backstop ticks); (c) watch `requests/` with `notify` instead of polling every 1 s and cache `Config` by `(mtime, size)` like `mcp.rs`'s `Ledger` cache. Expected result: save -> searchable `< 120 ms` p95 even at 10k notes, idle syscalls `< 1/s`.

5. **Per-open `db::open` PRAGMA/`read_dir` overhead + addressed `room::post` directory storm** (`crates/brain-index/src/db.rs:48-67`, `crates/brain/src/asks.rs:127-160`, `crates/brain/src/room.rs:637-646`)
   - *Baseline*: every `db::open` runs `PRAGMA journal_mode = WAL` + 4 PRAGMAs + `ensure_private_file` + `read_dir(dir)` (`drop_earlier_copies`); addressed `room::post` calls `room::list()`, running `read_dir` + sort on every room in the vault.
   - *Fix*: (a) in `db::open`, skip `PRAGMA journal_mode = WAL` when already WAL (check or set only on creation/migration) and run `drop_earlier_copies` only once per process per directory (`OnceLock`/cache) or inside writers; (b) in `asks::Readers::load`, read room directory names only via `room::named` without listing/sorting posts inside every room, and skip lock-fallback room scan unless stamps miss.

---

## Open Calls (At Most 3, With Recommendations)

1. **Harness location and CI scope**: Recommended: land `scripts/perf-bench.py` + `scripts/perf-bench.test.py` in `omit-nz/brain` (`python3 -I` tested in `ci.yml`, wall-clock timing runs local/on-demand only so shared CI runners never flake).
2. **Passive timing home**: Recommended: land the in-memory ring buffer + `brain status --perf` **after** Phase 0 (`brain#143`) folds `activity_counts` into `brain.db`, so we avoid touching `activity.db` twice.
3. **First perf fix PR after harness lands**: Recommended: ship Bottleneck #1 (`room_watch.rs` single-watch + per-event room dispatch, eliminating `1,627` FDs / `8 s` boot / `747 ms` wakeup at 200 rooms) first while Phase 0 (`brain#143`) finishes, since it has zero file overlap with `db.rs` / `store.rs` / `upgrade.rs`!
