# Stuck work, slice 1b (the proof and the live line) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** prove plan 1a's stuck work against the spec's harness (the twelve-variant matrix in four domains, 10,000 random streams, row and source mutation, the 8 December real set) and add the one chat surface 1a left out: a live session hears a stall raised to the person once, on its next turn.

**Architecture:** One matrix runner in `tests/it` drives the library's real entry points (`put_item`, `on_post`, `on_need`, `tick`) from fixture files, taking the rule table as an argument, so the mutation test runs the same matrix over mutated tables. `scripts/stuck-replay.py` replays the same fixtures and the private cases through the built binary on a fixed clock. The live line is a second `Standing`, at `Point::Prompt`, that marks what it says in a new `shown` column.

**Tech Stack:** Rust, SQLite through `brain-index`, `jiff`, `serde_json`; `proptest` 1.12 as a dev dependency of `brain` (new); Python 3 for the harness; `cargo-mutants` 27 as a tool, not a dependency.

**Spec:** `docs/omit/specs/2026-12-08-stuck-work-design.md`

**Plan 1a:** `docs/omit/plans/2026-12-08-stuck-work-1-core.md` ("Why this plan is 1a" and Not Built set this plan's scope). Research answers: `.omit/sdd/2026-12-09-stuck-work-1b/answers.md`.

## Decisions

- **D1, one matrix, in Rust.** The twelve variants are generated once, by `crates/brain/tests/it/stuck_matrix.rs`, from fixture files. Why: the mutation test (Done means 3) needs the matrix in process with a mutated table, since `Rule::when` is a `fn` and cannot be loaded from a file; a second generator in Python would be a second copy of the variants. The script replays the fixtures through the binary (variant 1 per case) and the private cases; it generates no variant.
- **D2, the fixture shape.** One file per domain, `crates/brain/tests/fixtures/stuck/<domain>.json`, one case per row: `{"row": "<Reason name>", "setup": [Event], "due_from": h, "due_at": h?, "moving": [Event], "still": Event, "second": [Event], "claimed": "<name>"?}`. An `Event` is `{"at": h, "put": {item fields}}`, `{"at": h, "post": {"author", "room", "text"}}`, `{"at": h, "need": {"stem", NeedFile fields}}` or `{"at": h, "read": "<reader>"}`; `h` is hours from `2026-12-01T00:00:00Z`, fractions allowed. The runner computes the due time as `due_from` plus the row's floor read from `RULES` (for `Limit::At`, the fixture's `due_at`), never from the store, so a loosened limit is caught. Expected reason, `raised_to` and action are read from `RULES`, never written in a fixture.
- **D3, a moving event per move.** `moving` holds one event for each `Move` the row's `moved_by` lists; the runner refuses a case that misses one, except `Move::Line`, which no event reaches until slice 2.
- **D4, the variants a row's events cannot reach.** Variant 6 (out of order) reorders posts and needs only, which carry their own times; put items are ordered by `rev`, which is slice 2. Variant 8 (crash) runs through the binary, as `a_crash_between_posting_and_posted_posts_once` does, for each case whose raise goes to a session; any other case asserts nothing is posted. Variant 12 (a name claimed twice) runs where the case gives `claimed`. `SourceSilent` runs variants 1, 2, 5, 7, 10 and 11; its moving variants wait on slice 2's line event.
- **D5, the mutants.** Per row: `when` returning `None`; each `moved_by` entry removed alone; the limit loosened (`Learned` and `Fixed` floors doubled, `At` replaced by `Fixed` one hour). A mutant is killed when any variant fails over the software fixture. The test names its expected survivors, exactly `SourceSilent` without `Line`, and fails on any other survivor and on that one being killed.
- **D6, properties in memory.** `Activity::open_memory()` runs the store's migrations on an in-memory connection, so 10,000 streams run in one nextest test. A failing seed is kept by proptest's default persistence, a `proptest-regressions` file committed beside the test.
- **D7, the restart property.** "Replaying any prefix and then the rest" replays the prefix, then takes the prefix's last post again as the start scan does (plan 1a, C1), then the rest; the stalls must equal one replay's.
- **D8, the live line.** A `Standing` named `stuck-live` at `Point::Prompt` says one line: `stuck_part` over the open stalls raised to the person whose `shown` is empty, marked shown in the same call. The brief marks the stall its line leads with, so turn one never repeats it. A session running as a background job (`CLAUDE_JOB_DIR` set, read through `cx.read`) hears nothing; no config list of reader names (chief of staff, 9 Dec 13:33). It writes as the brief's notice read already does (`brief.rs:115-120`), not in `decide`.
- **D9, `shown` is a column.** Migration `NNNN_stuck_shown` adds `shown INTEGER` to `stuck`; NNNN is the next free number on the branch at execution. Readers never migrate (plan 1a D22): a store behind this brain says nothing on a turn.
- **D10, the real set.** Built from `~/.claude-bot/reports/2026-12-08-stuck-work.md` as a JSON-lines cases file outside the repository, one case per named item, in the `cases` table's shape. It is replayed by `stuck-replay.py --cases`, and `docs/release.md` gains the step.
- **D11, the expired need.** No rule in stuck: a handoff to the needs-in-brain plan, whose expiry pass runs after the stuck start scan and tick at daemon start, so a need whose day passed while the daemon was down is still open when stuck reads it (chief of staff, 9 Dec 13:33).

## Global Constraints

- "**Twelve variants per row.** Each must pass:" (spec:183)
  - Guard: test: `every_row_passes_its_variants_in_every_domain` (T2).
- "**Public fixtures, from several domains.** One per row of the reasons table, and each row again in at least three domains that are not software: a client quote waiting on a signature, a supplier order, a contractor booking, a hire." (spec:181)
  - One case per row per domain. Guard: test: `each_domain_has_a_case_for_every_row` (T1).
  - At least three domains that are not software. Guard: test: `the_fixtures_cover_three_domains_beyond_software` (T1).
  - Fixtures restate no limit. Guard: test: `a_fixture_naming_a_limit_or_reason_field_is_refused` (T1), D2.
- "A failing seed becomes a fixed case." (spec:207)
  - Guard: test: `random_streams_hold_the_invariants` runs with proptest's file persistence on, D6.
- "**Properties.** Random event streams over random items, 10,000 or more a run, must hold:" (spec:198)
  - Guard: test: `random_streams_hold_the_invariants` (T3), its config `cases: 10_000`.
- "**Mutation.** Each row's condition, its moving events and its limit are removed or loosened one at a time, and at least one test must go red." (spec:209)
  - Guard: test: `every_row_mutant_is_killed_by_the_matrix` (T4).
- "Every case is raised under its reason." (spec:217)
  - Guard: `scripts/stuck-replay.py --cases` exits 1 on a case not raised under its reason, test: `a_case_raised_under_another_reason_fails` (T5); the run on the real set is ledgered (T6).
- "**Quiet when nothing is stuck.** Every `due` reply and brief is byte for byte what it is today." (spec:47)
  - A turn with nothing stuck adds nothing. Guard: test: `a_turn_with_nothing_unshown_says_nothing` (T7).
- A stall raised to the person while a session of theirs is open reaches that session on its next turn as one line, through the hook path the brief already uses (spec line 143; the line opens with a list marker and a bold lead the quote check cannot read).
  - Once. Guard: test: `a_stall_is_said_on_one_turn_only` (T7).
  - One line. Guard: test: `two_unshown_stalls_are_one_line` (T7).
  - Only to the person's. Guard: test: `a_stall_raised_to_a_session_is_not_said_on_a_turn` (T7).
- No em or en dashes, no emojis, no Claude attribution, in code, docs, fixtures or commits.
  - Guard: the repo rule's dash scan, widened to `*.json` under `tests/fixtures/stuck` and to `scripts/stuck-*.py` by pattern (T1, T5), and the commit-msg hook.

### Codebase care

- Layering: `ARCHITECTURE.md` "Layers". Store methods in `crates/brain-index/src/activity/stuck.rs`; the live line beside the brief in `crates/brain/src/brief.rs`, which owns session-facing stuck text; the matrix and properties in `crates/brain/tests/it`.
- Patterns to follow:
  - The replay script follows `scripts/slips-replay.py`: `refuse_real` (`:67-75`), the scratch `Brain` with `HOME`, `BRAIN_HOME`, `BRAIN_LAUNCHCTL` and `BRAIN_OPEN` set and `BRAIN*`, `ORT_*`, `LL_*` stripped (`:78-94`), the global hidden `--now` (`crates/brain/src/cli.rs:53-55`), `ok`/`FAIL` lines and exit 1 on a failure; its CI step sits beside `slips-replay.test.py` in job `test` (`.github/workflows/ci.yml:49-51`).
  - The live line follows `BRIEF` (`crates/brain/src/brief.rs:16-20`) and its `cx.read("stuck", ...)` (`brief.rs:103-108`); the hook adds it to the standing list at `crates/brain/src/hook.rs:86-89`.
  - The migration follows `crates/brain-index/migrations/activity/0006_stuck.sql`, listed in `MIGRATIONS` (`crates/brain-index/src/activity.rs:17-23`).
  - The crash variant follows `a_crash_between_posting_and_posted_posts_once` (`crates/brain/tests/it/stuck.rs:565`).
- Invariants:
  - Expected values come from `RULES`, executed values from the table under test. Prevents a mutant agreeing with itself. Binds: T1, T2, T4.
  - Times come from the passed clock, never the system's, except the hook's `SystemClock`, as today. Binds: T2, T3, T7.
  - One writer per table: `shown` is written only by `mark_stuck_shown`. Binds: T7.
  - Readers never migrate (plan 1a D22). Binds: T7.
- Registry classes: `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs": `shown` is a new nullable column a released daemon never reads (no released daemon has stuck tables). "A derived copy names every later change of its source": `shown` derives from a stall; a cleared stall is never said (test: `a_stall_cleared_before_the_turn_is_not_said`), and a stall raised again is a new row with its own `shown`.
- Docs that move with the code: `ARCHITECTURE.md` (the prompt standing, `shown`), `docs/usage.md` (a live session hears a stall once; background jobs hear none), `docs/release.md` (the real-set step), `docs/planned.md` (stuck work's later slices), `CONTRIBUTING.md` or the testing doc the repo keeps (the matrix and fixtures, `stuck-replay.py`). T8.

## Review Focus

1. Two sessions taking turns together after a raise. Expected: one says it. Pinned in T7: test: `a_mark_taken_by_another_turn_says_nothing` (the mark updates only rows whose `shown` is empty and the line is built from the ids it changed).
2. A stall cleared between its raise and the next turn. Expected: nothing said. Pinned in T7: test: `a_stall_cleared_before_the_turn_is_not_said`.
3. A store from a newer brain, or one behind, on a turn. Expected: nothing said, no error, the turn goes on. Pinned in T7: test: `a_turn_on_a_store_behind_says_nothing`.
4. A cases file with a malformed line or an unknown reason. Expected: the script names the line and exits 1 with no case counted as passed. Pinned in T5: test: `a_malformed_case_line_is_named_and_fails`.
5. Random streams with times going backwards. Expected: the invariants hold. Pinned in T3: the generator draws event times in any order (`random_streams_hold_the_invariants`).

## Second executor

none

## Not Built

- The second half of Done means 4, a replayed real week within 10%: it needs pull request events, slice 2's pushed source (spec:236).
- Done means 5, the crowd set, and the chat rehearsal's "a session reports a missed stall unasked" and "not stuck said in chat reaching the feedback loop": slice 4 builds the `report_miss` kinds they exercise.
- Variant 6 for put items and the moving variants of `SourceSilent`: slice 2 (`rev`, line events), D4.
- Asks: slice 3 (spec Proof "Asks" is that slice's harness).
- The start-scan rule for a need expired while the daemon was down: a handoff, D11.
- The known gap of a late-synced post named before the newest taken one (plan 1a, chief of staff 8 Dec 18:58): unchanged.

## Live check

- The chat rehearsal (T9): in a scratch brain, headless Claude Code sessions, three runs with a stall due and three with none, show the session-start line, the `due` section and the live-session line when a stall is due, the live line once, and none of them when nothing is stuck. Claude Code is not in CI, so this runs by hand before the final review, like `scripts/push-wake.py`.
- `cargo mutants` over the stuck library (T4): survivors are each killed by a test or ruled, ledgered.

## Handoffs

- The chief of staff, for whoever plans needs in brain: its expiry pass runs after the stuck start scan and tick at daemon start, with a test that a need whose review day passed while the daemon was down is raised once before it expires (D11).

## Library contract

| question | answer | library file:line |
| --- | --- | --- |
| proptest: where is a failing seed kept | `SourceParallel("proptest-regressions")`, a file under `proptest-regressions/` beside the source root found by `lib.rs` or `main.rs` | proptest-1.12.0 src/test_runner/failure_persistence/file.rs:50-59, 79 (cargo registry) |
| proptest: does an env var override cases | `PROPTEST_CASES` changes the default config only; a config built with `cases: 10_000` keeps it | proptest-1.12.0 src/test_runner/config.rs:20-37 (cargo registry) |

---

### Task 1: Fixtures and their loader

**Files:**
- Create: `crates/brain/tests/fixtures/stuck/software.json`, `quotes.json`, `orders.json`, `bookings.json`, `hires.json`
- Create: `crates/brain/tests/it/stuck_matrix.rs` (loader half)
- Modify: `crates/brain/tests/it/main.rs` (add `mod stuck_matrix;`)
- Modify: `crates/brain-repo-rules` dash scan, if it does not already read `*.json` under `tests/fixtures`

**Interfaces:**
- Produces: `struct Case { domain: String, row: Reason, setup: Vec<Event>, due_from: f64, due_at: Option<f64>, moving: Vec<Event>, still: Event, second: Vec<Event>, claimed: Option<String> }`, `enum Event { Put { at: f64, item: serde_json::Value }, Post { at: f64, author: String, room: String, text: String }, Need { at: f64, stem: String, file: NeedFile }, Read { at: f64, reader: String } }`, `fn cases() -> Vec<Case>` (all domains), `fn due(case: &Case) -> Timestamp` (from `RULES`, D2).

- [ ] **Step 1: Write the failing tests**: `each_domain_has_a_case_for_every_row` (every `Reason` in `RULES` once per file), `the_fixtures_cover_three_domains_beyond_software` (at least four files, one named `software`), `a_fixture_naming_a_limit_or_reason_field_is_refused` (a case carrying `limit`, `raised_to` or `action` fails to load), `a_case_missing_a_moving_event_is_refused` (D3: a `moving` list without one of its row's `moved_by` kinds, `Line` aside, fails to load). Red: no fixtures, no loader.
- [ ] **Step 2: Run** `cargo nextest run -p brain stuck_matrix` with `ORT_DYLIB_PATH` set. Expected: FAIL, module missing.
- [ ] **Step 3: Write the loader and the five files.** Each domain words its items as its own source would (`quote:acme-42`, `order:po-118`, `booking:job-7`, `hire:role-3`), with owners, parties and names in that domain's words. No field names a limit, reason, party or action.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `test(stuck): fixtures for every row in five domains, and their loader`.

### Task 2: The matrix

**Files:**
- Modify: `crates/brain/tests/it/stuck_matrix.rs`

**Interfaces:**
- Consumes: T1's `Case`, `Event`, `cases`, `due`.
- Produces: `fn run_variant(rules: &[Rule], case: &Case, v: Variant) -> Result<(), String>` (`Err` names what differed), `enum Variant { OnTime, SecondBefore, MovedBefore(usize), StillEvent, Twice, OutOfOrder, Restart, Crash, MovedAfter(usize), SecondReason, Private, ClaimedTwice }`, `fn variants(case: &Case) -> Vec<Variant>` (D4 decides which apply).

- [ ] **Step 1: Write the failing test** `every_row_passes_its_variants_in_every_domain`: for every case and every variant `variants` returns, `run_variant(&RULES, case, v)` is `Ok`; on failure it prints domain, row and variant. The assertions per variant are the spec's (spec:185-196): one stall at `due`, under the row's reason, `raised_to` and action from `RULES`; none at `due` minus one second; none at `due` after a moving event one second before; one after a `still` event; no new stall on a second replay; the same verdict with posts and needs reversed; one stall after reopening the store from its file before `due`; one post after `posted` is cleared (binary, D4); cleared with `cleared_by` equal to the moving event's id after the raise; one stall with both reasons in `holds`; a line naming only "a private item from <source>" when the case's item is put with `no_ai`; the case's `claimed` name, put on a second open item, ties neither. Red on the old code: the test does not exist; then a mutant from T4's list turns it red.
- [ ] **Step 2: Run** `cargo nextest run -p brain stuck_matrix`. Expected: FAIL, `run_variant` missing.
- [ ] **Step 3: Implement** `run_variant` and `variants` over a `tempfile` store, calling `put_item`, `on_post`, `on_need` and `tick` with the table passed in, and the binary (as `tests/it/stuck.rs`'s `home()` helpers do) for `Crash`.
- [ ] **Step 4: Run** the same command. Expected: PASS. A variant that fails on the 1a code is a defect: fix it in the library with its own named test, ledger it, and only then go on.
- [ ] **Step 5: Commit** `test(stuck): the twelve-variant matrix over every row and domain`.

**Risk point: review.** A task reviewer (sonnet) reads T1 and T2 together before T3.

### Task 3: Properties

**Files:**
- Modify: `crates/brain/Cargo.toml` (dev-dependency `proptest = "1.12"`), `Cargo.lock`, and the repo's dependency list if one tracks them
- Modify: `crates/brain-index/src/activity.rs` (`pub fn open_memory() -> anyhow::Result<Activity>`), `crates/brain-index/src/db.rs` (`migrate` made `pub(crate)` if it is private)
- Create: `crates/brain/tests/it/stuck_props.rs`; modify `crates/brain/tests/it/main.rs`

**Interfaces:**
- Produces: `Activity::open_memory() -> anyhow::Result<Activity>`.

- [ ] **Step 1: Write the failing tests**: in `crates/brain-index/tests/it/activity.rs`, `an_in_memory_store_has_every_table` (`open_memory` then `open_stuck` and `earliest_stuck_at` succeed); in `stuck_props.rs`, `random_streams_hold_the_invariants` with `ProptestConfig { cases: 10_000, .. }`, streams of 1 to 30 events over 1 to 6 items, times drawn in any order, ticks among them. After each stream it asserts the six invariants (spec:200-205): no two open stalls share an anchor and reason; `next_stuck_at(earliest_stuck_at)` equals the brute-force minimum over open rows; every open stall's `at` is at or past its hold's due time and no moving event for a held row is later than the raise; a moving event for a held row leaves no open stall holding that row; the D7 split replay gives the same open stalls (reason, anchor, holds); every `limit` stored lies between its row's floor and `CEILING`. Red on the old code: `open_memory` missing; and the D7 check is red with plan 1a's C1 fix reverted (`on_post` given `at` for recompute).
- [ ] **Step 2: Run** `cargo nextest run -p brain -p brain-index stuck_props in_memory`. Expected: FAIL.
- [ ] **Step 3: Implement** `open_memory` and the generator. Record the run's time in the ledger; it stays at 10,000 whatever it takes.
- [ ] **Step 4: Run** the same command. Expected: PASS. A shrunk failure is a defect: its seed file is committed, the library is fixed with a named test.
- [ ] **Step 5: Commit** `test(stuck): 10,000 random streams hold the invariants` (names `proptest` as the new dev dependency).

### Task 4: Mutation

**Files:**
- Modify: `crates/brain/tests/it/stuck_matrix.rs`
- Create: `.cargo/mutants.toml` (examine `crates/brain/src/stuck/*.rs` and `crates/brain-index/src/activity/stuck.rs`, test filter `stuck`)

**Interfaces:**
- Consumes: T2's `run_variant`, `variants`.

- [ ] **Step 1: Write the failing test** `every_row_mutant_is_killed_by_the_matrix`: builds each D5 mutant table from `RULES`, runs the software fixture's variants over it, and asserts the set of surviving mutants is exactly `{SourceSilent without Line}`. Red: before this task no mutant table exists; and a fixture case with one `moving` event deleted makes a `moved_by` mutant survive.
- [ ] **Step 2: Run** `cargo nextest run -p brain stuck_matrix`. Expected: FAIL, then PASS once written.
- [ ] **Step 3: Run** `cargo mutants --in-place --jobs 2` from the repo root, under the load gate, in the background. Each survivor in the stuck library is killed by a named test or ruled in the ledger with why and the cost if wrong.
- [ ] **Step 4: Run** the full suite. Expected: PASS.
- [ ] **Step 5: Commit** `test(stuck): every row mutant is killed, and cargo mutants survivors pinned`.

**Risk point: review.** A task reviewer (sonnet) reads T3 and T4.

### Task 5: The replay script

**Files:**
- Create: `scripts/stuck-replay.py`, `scripts/stuck-replay.test.py`
- Modify: `.github/workflows/ci.yml` (one step after `slips-replay.test.py`: `python3 -I scripts/stuck-replay.test.py target/debug/brain`, not on Windows)

**Interfaces:**
- Consumes: the T1 fixture files; the hidden `stuck put`, `stuck saw`, `stuck tick`, `due --json` and global `--now`.
- Produces: `stuck-replay.py [--binary B] [--cases FILE]`; with no `--cases` it replays every fixture case's variant 1 through the binary; a cases line is `{"id", "keys", "events": [Event], "expected": {"reason", "at"}}`, `Event` as in D2.

- [ ] **Step 1: Write the failing tests** in `stuck-replay.test.py`: the fixtures pass and print one `ok` per case; `a_case_raised_under_another_reason_fails` (a one-case file expecting the wrong reason exits 1); `a_malformed_case_line_is_named_and_fails` (prints the line number, exits 1, counts no pass); a `--data` inside the real data folder is refused, as `slips-replay.test.py` checks.
- [ ] **Step 2: Run** `python3 -I scripts/stuck-replay.test.py target/debug/brain`. Expected: FAIL, script missing.
- [ ] **Step 3: Implement** on `slips-replay.py`'s shape: put lines to `stuck put` on stdin, posts written as `rooms/<room>/<stamp>-<slug>.md` and needs as `needs/<stem>.md` then `stuck saw <rel>`, reads through `room read --as`, a tick after each event, the verdict from `due --json`'s `stuck` array.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `test(stuck): stuck-replay.py replays fixtures and cases through the binary, in CI`.

### Task 6: The real set

**Files:**
- Create (outside the repo, never committed): `~/.claude-bot/reports/brain-stuck-work/real-set-2026-12-08.jsonl`
- Modify: `docs/release.md` (a step beside the search gate: run `scripts/stuck-replay.py --cases <file>` on the private stuck set; a case not raised under its reason stops the release)

- [ ] **Step 1: Write the cases** from the count's named items, one each, under the reason its section gives (lanes stopped: `OwnerStopped`; queue label on, cannot move: `SetToMove`; superseded: `Replaced`; on the list but old: `AskedLongAgo`; #1100: `WaitsOnPerson`; taurus #138 to #140: `AskWent`; andrew-contract: `PastDate`), events dated as the count dates them.
- [ ] **Step 2: Run** `python3 -I scripts/stuck-replay.py --cases <file> --binary target/debug/brain`. Expected: every case `ok`. A case raised under another reason, or not at all, is a defect in a rule or limit: a public fixture case reproduces it first, then the fix.
- [ ] **Step 3: Ledger** the count of cases and passes; commit the `docs/release.md` step as `docs(release): replay the private stuck set before a tag`.

### Task 7: The live line

**Files:**
- Create: `crates/brain-index/migrations/activity/NNNN_stuck_shown.sql`
- Modify: `crates/brain-index/src/activity.rs` (`MIGRATIONS`), `crates/brain-index/src/activity/stuck.rs` (`Stuck.shown: Option<Timestamp>`, `pub fn mark_stuck_shown(&self, ids: &[i64], at: Timestamp) -> anyhow::Result<Vec<i64>>` returning the ids it changed), `crates/brain/src/stuck/line.rs` (`Shown` carries `shown`), `crates/brain/src/brief.rs` (`pub const LIVE: Standing`, and the brief marks the stall it leads with), `crates/brain/src/hook.rs` (adds `brief::LIVE` to the standing list)
- Test: `crates/brain/tests/it/brief.rs`, `crates/brain-index/tests/it/activity.rs`

**Interfaces:**
- Produces: `brief::LIVE`, `Activity::mark_stuck_shown`.

- [ ] **Step 1: Write the failing tests**: `mark_stuck_shown_changes_only_unshown_rows` (activity); and through the hook path the brief tests already drive: `a_stall_is_said_on_one_turn_only` (turn 1 says the stall's line, turn 2 says nothing); `two_unshown_stalls_are_one_line` (the line and "and 1 more stuck", as `stuck_part` writes it); `a_stall_raised_to_a_session_is_not_said_on_a_turn`; `a_turn_with_nothing_unshown_says_nothing` (no `additionalContext` at all); `the_stall_the_brief_leads_with_is_not_said_again`; `a_mark_taken_by_another_turn_says_nothing`; `a_stall_cleared_before_the_turn_is_not_said`; `a_turn_on_a_store_behind_says_nothing`; `a_background_job_hears_no_stall` (`CLAUDE_JOB_DIR` set). Red: `LIVE` and the column do not exist.
- [ ] **Step 2: Run** `cargo nextest run -p brain -p brain-index brief activity hook`. Expected: FAIL.
- [ ] **Step 3: Implement** the migration, the method, `LIVE` (its reads and the mark inside one `cx.read`, as the notice is), and the brief's mark.
- [ ] **Step 4: Run** the same command, then the full suite. Expected: PASS, and the existing brief, due and hook tests unedited.
- [ ] **Step 5: Commit** `feat(stuck): a live session hears a stall raised to the person once, on its next turn`.

**Risk point: review.** A task reviewer (sonnet) reads T7: it writes from a hook.

### Task 8: Docs

**Files:**
- Modify: `ARCHITECTURE.md`, `docs/usage.md`, `docs/planned.md`, and the repo's testing doc (whichever names `slips-replay.py` today, found by `git grep -l slips-replay -- '*.md'`)

- [ ] **Step 1:** `docs/planned.md` gains one line for stuck work's later slices (pushed sources, asks from sessions, the feedback loop, goal dates, acting on a stall with a yes, the phone), in the file's voice. `docs/usage.md` says a live session hears a stall raised to you once, and a background job hears none. `ARCHITECTURE.md` names the prompt standing and `shown`. The testing doc names the matrix, its fixtures and `stuck-replay.py`.
- [ ] **Step 2: Run** `cargo nextest run -p brain-repo-rules`. Expected: PASS (dash scan, doc rules).
- [ ] **Step 3: Commit** `docs: the live stuck line, the stuck harness and stuck work's planned slices`.

### Task 9: Chat rehearsal (Live check)

**Files:**
- Create: `scripts/stuck-chat.py` (by hand, not CI)

- [ ] **Step 1: Write** the script on `scripts/push-wake.py`'s shape: a scratch brain from the build, the plugin written by `brain connect claude-code` against a stub `claude`, then real `claude --model haiku --plugin-dir <plugin>` sessions. A stall is made due relative to the real clock (the hook reads the system clock). It reads each session's transcript under the scratch `HOME` for the SessionStart and UserPromptSubmit hook context and the `due` tool result, and prints `ok`/`FAIL` per check: the brief line, the `due` Stuck section, the live line on turn 2 once and not on turn 3; with nothing stuck, none of them.
- [ ] **Step 2: Run** it three times with a stall and three with none. Ledger each as `Live check: chat rehearsal: <what was seen>`.
- [ ] **Step 3: Commit** `test(stuck): stuck-chat.py rehearses the chat surfaces headless`.

### Task 10: Final review

- [ ] Opus `omit:adversarial-reviewer` over the branch since `0e4e0de`, then a sonnet `omit:finding-verifier`; fold, then passes 2 and 3 on sonnet, stopping when pass 3 is tidy.
