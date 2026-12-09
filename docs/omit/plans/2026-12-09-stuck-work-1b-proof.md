# Stuck work, slice 1b (the proof and the live line) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** prove plan 1a's stuck work against the spec's harness (the twelve-variant matrix in four domains, 10,000 random streams, row and source mutation, the 8 December real set) and add the one chat surface 1a left out: a live session hears a stall raised to the person once, on its next turn.

**Architecture:** One matrix runner in `tests/it` drives the library's real entry points (`put_item`, `on_post`, `on_need`, `tick`) from fixture files, taking the rule table as an argument, so the mutation test runs the same matrix over mutated tables. `scripts/stuck-replay.py` replays the same fixtures and the private cases through the built binary on a fixed clock. The live line is a second `Standing`, at `Point::Prompt`, that marks what it says in a new `shown` column.

**Tech Stack:** Rust, SQLite through `brain-index`, `jiff`, `serde_json`; `proptest` 1.12 as a dev dependency of `brain` (new); Python 3 for the harness; `cargo-mutants` 27 as a tool, not a dependency.

**Spec:** `docs/omit/specs/2026-12-08-stuck-work-design.md`

**Plan 1a:** `docs/omit/plans/2026-12-08-stuck-work-1-core.md` ("Why this plan is 1a" and Not Built set this plan's scope). Research answers: `.omit/sdd/2026-12-09-stuck-work-1b/answers.md`.

## Decisions

Cold plan review 1 (`.omit/reviews/cold-plan-1b-1.md`) found the majors in the matrix and the mutants (B1 to B4, I1, I10, I12, I13). They are folded as the decision list and the per-row table below, not row by row.

- **D1, one variant generator, in Rust.** `crates/brain/tests/it/stuck_matrix.rs` runs the in-process variants from fixture files over a rule table passed in, so the mutation test runs the same matrix over a mutated table (`Rule::when` is a `fn` and cannot be loaded from a file). The binary-only variants, 1 end to end and 8 (crash), run in `scripts/stuck-replay.py`, the one translator from a fixture event to binary calls (I13).
- **D2, the fixture shape.** One file per domain, `crates/brain/tests/fixtures/stuck/<domain>.json`, one case per reachable row: `{"row": "<Reason name>", "setup": [Event], "due_from": h, "due_at": h?, "moving": [Event], "still": Event, "second": [Event]?, "claimed": "<name>"?}`. An `Event` is `{"at": h, "put": {item fields}}`, `{"at": h, "post": {"author", "room", "text"}}`, `{"at": h, "need": {"stem", NeedFile fields}}` or `{"at": h, "read": "<reader>"}`; `h` is hours from `2026-12-01T00:00:00Z`. A case may not carry `limit`, `floor`, `raised_to` or `action`. Order: each event is applied at its own time, then a tick at that time; then the variant's ticks (M12).
- **D3, expectations come from `RULES`, execution from the table under test.** The due time is `due_from` plus the row's floor from `RULES`, or `due_at` for `Limit::At`; reason, `raised_to` and action are read from `RULES`. Never from the store, so a loosened limit cannot agree with itself. The script reads the same values from a hidden `brain stuck rules --json` that prints `RULES` (B4); no second copy.
- **D4, a moving event records its wait.** Variants 3 and 9 assert, besides the stall, that the moving event records one wait under the row for the item's source (`Activity::waits` grows by one, plan 1a D20). For `Start::At` rows and for `Close`, the wait is the only effect `moved_by` has (`rules.rs:295-305`, `item.rs:113-127`), so this is what kills those mutants (B2).
- **D5, the per-row variant table.** One line per reachable row; a variant not listed for a row does not run for it, with the reason given. The guard `every_variant_runs_for_some_row` reads this table as the const `VARIANTS` in the matrix file (I12).

| row | runs | differs |
| --- | --- | --- |
| OwnerStopped | 1 to 12 | 9 for `Read`: cleared at the recheck tick, `cleared_by` = `tick` (`tick.rs:46-56`) |
| WaitsOnPerson | 1 to 7, 9 to 12 | 8 only where raised to a session; 12: a need naming a claimed name ties nothing, so still raised |
| AskWent | 1 to 7, 9, 10, 12 | 11 not built: a need item has no `no_ai` (`item.rs:358-367`) |
| SetToMove | 1 to 7, 9 to 11 | 12 not built: no tie decides it |
| PastDate | 1 to 7, 9 to 11 | as SetToMove |
| Replaced | 1 to 7, 9 to 11 | as SetToMove |
| AskedLongAgo | 1 to 7, 9, 10 | 11 as AskWent; 12 as SetToMove |

  - Variant 5 replays the same events a second time shifted past the first run's last time, under the same event ids; the open stall's `id` is unchanged and nothing new is raised (replaying at the original times is the clock going back, ruled 9 Dec 12:57 and pinned in plan 1a).
  - Variant 6 permutes events of different items or different need stems only; one need file's own states keep their order (a file is a state, `item.rs:449-488`).
  - Variant 7 reopens the store from its file before due.
  - Variant 8 (script) clears `posted` after the raise, with `[rooms] slips` configured in the scratch brain, and asserts one post after the next tick; only where the raise goes to a session.
- **D6, SourceSilent has no fixture case in 1b.** No entry point makes a `source:` item until slice 2 (`item.rs:20`, `:213-217`; spec:236). Its row stays pinned by `each_row_raises_at_its_start_plus_limit` (B1).
- **D7, the mutants.** Per reachable row: `when` returning `None`; each `moved_by` entry removed alone; the limit loosened (`Learned` floor doubled, `Fixed(d)` to `Fixed(d + 1 h)`, `At` to `Fixed(1 h)`). Run over the software fixture's in-process variants. The test names its survivors, each with why, and fails on any other survivor and on a named one being killed. Known before the run: every SourceSilent mutant (D6) and AskedLongAgo without `Answer` (an answer always comes with `Close`, `item.rs:480-485`). Any further survivor is a missing test: the task adds the test, or the chief of staff rules it a survivor.
- **D8, the 1a defect the matrix finds first.** A need naming an item records `NeedNaming` after the tie, from facts where `asked` is already true, so WaitsOnPerson and AskWent never record that wait (I1). T2 fixes it: facts are read before the tie.
- **D9, properties.** `Activity::open_memory()` runs the store's migrations on an in-memory connection. The test is written with the `proptest!` macro, so a failing seed is kept in `proptest-regressions` beside the test source and committed (I10). Its nextest timeout is an override measured in T3 (I2); cargo mutants filters it out.
- **D10, the restart property.** Replay a prefix, take the prefix's last post again as the start scan does (plan 1a C1), then the rest: the open stalls equal one replay's.
- **D11, the live line** (chief of staff, 9 Dec 13:33). A `Standing` named `stuck-live` at `Point::Prompt` says one line: the top unshown stall raised to the person (`line::persons(holds, me)`) as `stall_line` writes it, with "and N more stuck" on the same line, escaped and fenced as the brief fences its stuck part (`brief.rs:215-216`). It marks exactly the stalls it names with `mark_stuck_shown`, which updates only rows whose `shown` is empty and returns the ids it changed; the line is built from those ids. The brief marks the stall it leads with, in a read named `stuck-shown` placed before `notice` (I4). A session running as a background job (`CLAUDE_JOB_DIR` set, read through `cx.read`) neither hears the line nor lets the brief mark (I5). No config list of reader names. Cost accepted: a turn that marks and then runs over the 250 ms hook budget loses that line; `due` and the brief still show the stall (I9).
- **D12, `shown` goes into `0006_stuck.sql`.** 0006 is unreleased (no tag carries it), so the column is added there, not in a new migration (M15).
- **D13, the real set.** Built from `~/.claude-bot/reports/2026-12-08-stuck-work.md` as a JSON-lines cases file outside the repository, one case per named item, in the `cases` table's shape, replayed by `stuck-replay.py --cases`; `docs/release.md` gains the step.
- **D14, the expired need** (chief of staff, 9 Dec 13:33): no rule in stuck; a handoff to the needs-in-brain plan.

## Global Constraints

- "**Twelve variants per row.** Each must pass:" (spec:183)
  - Each variant D5 lists passes. Guard: test: `every_row_passes_its_variants_in_every_domain` (T2), and variants 1 and 8 by test: `the_fixtures_pass_through_the_binary` (T5).
  - Every variant runs for some row. Guard: test: `every_variant_runs_for_some_row` (T2).
- "**Public fixtures, from several domains.** One per row of the reasons table, and each row again in at least three domains that are not software: a client quote waiting on a signature, a supplier order, a contractor booking, a hire." (spec:181)
  - One case per reachable row per domain (D6). Guard: test: `each_domain_has_a_case_for_every_reachable_row` (T1).
  - At least three domains that are not software. Guard: test: `the_fixtures_cover_three_domains_beyond_software` (T1).
  - Fixtures restate no limit, party or action. Guard: test: `a_fixture_naming_a_limit_party_or_action_is_refused` (T1).
- "**Properties.** Random event streams over random items, 10,000 or more a run, must hold:" (spec:198)
  - Guard: test: `random_streams_hold_the_invariants` (T3), `cases: 10_000` in its `proptest!` config.
- "A failing seed becomes a fixed case." (spec:207)
  - proptest's default file persistence under the `proptest!` macro (D9, Library contract); a seed found in T3 is committed with its fix. It is a tool behaviour, not a test of ours.
- "**Mutation.** Each row's condition, its moving events and its limit are removed or loosened one at a time, and at least one test must go red." (spec:209)
  - Guard: test: `every_row_mutant_is_killed_by_the_matrix` (T4), with its named survivors (D7).
- "Every case is raised under its reason." (spec:217)
  - Guard: `scripts/stuck-replay.py --cases` exits 1 on a case not raised under its reason, test: `a_case_raised_under_another_reason_fails` (T5); the run on the real set is ledgered (T6).
- "**Quiet when nothing is stuck.** Every `due` reply and brief is byte for byte what it is today." (spec:47)
  - A turn with nothing unshown adds nothing. Guard: test: `a_turn_with_nothing_unshown_says_nothing` (T7).
- A stall raised to the person while a session of theirs is open reaches that session on its next turn as one line, through the hook path the brief already uses (spec line 143; the line opens with a list marker and a bold lead the quote check cannot read).
  - Once. Guard: test: `a_stall_is_said_on_one_turn_only` (T7).
  - One line. Guard: test: `two_unshown_stalls_are_one_line` (T7), asserting no newline in the said text.
  - Only the person's. Guard: test: `a_stall_raised_to_a_session_is_not_said_on_a_turn` (T7).
- No em or en dashes, no emojis, no Claude attribution, in code, docs, fixtures or commits.
  - Guard: the repo rule's dash scan, widened to `scripts/*.py` (T5; fixtures under `crates/` are scanned already), and the commit-msg hook.

### Codebase care

- Layering: `ARCHITECTURE.md` "Layers". Store methods in `crates/brain-index/src/activity/stuck.rs`; the live line beside the brief in `crates/brain/src/brief.rs`; the rule table's JSON in `crates/brain/src/stuck/rules.rs`; the matrix and properties in `crates/brain/tests/it`.
- Patterns to follow:
  - The replay script follows `scripts/slips-replay.py`: `refuse_real` (`:67-75`), the scratch `Brain` (`:78-94`), reads through `room post` then `room new --as` under `--now` (`:107-110`), the global hidden `--now` (`crates/brain/src/cli.rs:53-55`), `ok`/`FAIL` lines and exit 1; `TZ=UTC` in its env, since `saw` reads needs in the system zone (`stuck_io.rs:84`). Its CI step sits beside `slips-replay.test.py` (`.github/workflows/ci.yml:49-51`).
  - The hidden `stuck rules` subcommand follows `StuckAction` (`crates/brain/src/cli.rs:490-498`).
  - The live line follows `BRIEF` (`crates/brain/src/brief.rs:16-20`) and its `cx.read("stuck", ...)` (`brief.rs:103-108`); the hook adds it at `crates/brain/src/hook.rs:86-89`.
- Invariants:
  - Expected values from `RULES`, executed values from the table under test (D3). Binds: T1, T2, T4, T5.
  - Times from the passed clock; the hook keeps its `SystemClock`. Binds: T2, T3, T7.
  - One writer of `shown`: `mark_stuck_shown`, conditional on `shown` being empty (D11). Binds: T7.
  - Readers never migrate (plan 1a D22): a store behind or newer says nothing on a turn. Binds: T7.
- Registry classes: `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs": no release carries 0006 (D12). "A derived copy names every later change of its source": `shown` derives from a stall. Cleared: never said (test: `a_stall_cleared_before_the_turn_is_not_said`). Joined into another stall, or its top reason changed: the open stall keeps its row and `shown`, so a join or a reason change is not said again on a turn (test: `a_join_after_the_line_is_not_said_again`); `due` and the brief show the current reason. Raised again: a new row with its own `shown`. R18 (repeat not idempotent): the mark is the conditional update, test: `mark_stuck_shown_changes_only_unshown_rows`.
- Docs that move with the code: `ARCHITECTURE.md` (the prompt standing, `shown`, the matrix and its fixtures, `stuck-replay.py`), `docs/usage.md` (a live session hears a stall once; background jobs hear none), `docs/release.md` (the real-set step), `docs/planned.md` (stuck work's later slices). T8.

## Review Focus

1. Two sessions taking turns together after a raise. Expected: one says it. Pinned in T7: test: `mark_stuck_shown_changes_only_unshown_rows` (the second mark of the same ids returns none) and test: `a_stall_another_turn_marked_is_not_said` (a row marked between the read and the mark is left out, through a store seeded with `shown` set).
2. A stall cleared between its raise and the next turn. Expected: nothing said. Pinned in T7: test: `a_stall_cleared_before_the_turn_is_not_said`.
3. A store behind this brain, or from a newer one, on a turn. Expected: nothing said, no error. Pinned in T7: test: `a_turn_on_a_store_behind_says_nothing` and test: `a_turn_on_a_newer_store_says_nothing`.
4. A cases file with a malformed line or an unknown reason. Expected: the script names the line and exits 1 with no case counted as passed. Pinned in T5: test: `a_malformed_case_line_is_named_and_fails`.
5. Random streams with times going backwards. Expected: the invariants hold. Pinned in T3: the generator draws event times in any order. Narrowed (chief of staff, 9 Dec 14:25): the D10 restart replay draws its stream in time order, so this focus covers the other five invariants; a clock gone back across a restart stays pinned by plan 1a's clock-back tests.

## Second executor

none

## Not Built

- SourceSilent's fixture cases and mutants: slice 2 makes `source:` items (D6).
- The second half of Done means 4, a replayed real week within 10%: it needs pull request events, slice 2's pushed source (spec:236).
- Done means 5, the crowd set, and the rehearsal's "a session reports a missed stall unasked" and "not stuck said in chat reaching the feedback loop": slice 4 builds the `report_miss` kinds they exercise.
- Variant 6 for one put item's own events: slice 2 (`rev`). Variant 11 for need items, which carry no `no_ai`; variant 12 where no tie decides the row (D5).
- Asks: slice 3.
- The start-scan rule for a need expired while the daemon was down: a handoff (D14).
- The known gap of a late-synced post named before the newest taken one (plan 1a, chief of staff 8 Dec 18:58): unchanged.

## Live check

- The chat rehearsal (T9): in a scratch brain, headless Claude Code sessions, three runs with a stall due and three with none, show the session-start line, the `due` section and the live line when a stall is due, the live line once, and none of them when nothing is stuck; one run with `CLAUDE_JOB_DIR` set shows that the hook process sees it and says nothing. Claude Code is not in CI, so this runs by hand before the final review, like `scripts/push-wake.py`.
- `cargo mutants` over the stuck library (T4): its cost measured first, survivors each killed by a test or ruled, ledgered.

## Handoffs

- The chief of staff, for whoever plans needs in brain: its expiry pass runs after the stuck start scan and tick at daemon start, with a test that a need whose review day passed while the daemon was down is raised once and is shown in `due` or the brief before its expiry clears it (D14; the review's M14: a raise cleared in the same pass is seen by nobody).

## Library contract

| question | answer | library file:line |
| --- | --- | --- |
| proptest: where is a failing seed kept | `SourceParallel("proptest-regressions")` by default: a file under `proptest-regressions/` beside the source root found by `lib.rs` or `main.rs` | proptest-1.12.0 src/test_runner/failure_persistence/file.rs:50-59, 79 (cargo registry) |
| proptest: when is it used | only when the test is written with the `proptest!` macro, which gives the runner the source file | proptest-1.12.0 src/sugar.rs:966 (cargo registry) |
| proptest: does an env var override cases | `PROPTEST_CASES` changes the default config only; a config built with `cases: 10_000` keeps it | proptest-1.12.0 src/test_runner/config.rs:20-37 (cargo registry) |

---

### Task 1: Fixtures, their loader and the rule table's JSON

**Files:**
- Create: `crates/brain/tests/fixtures/stuck/software.json`, `quotes.json`, `orders.json`, `bookings.json`, `hires.json`
- Create: `crates/brain/tests/it/stuck_matrix.rs` (loader half); modify `crates/brain/tests/it/main.rs`
- Modify: `crates/brain/src/stuck/rules.rs` (`pub fn table_json(rules: &[Rule]) -> serde_json::Value`), `crates/brain/src/cli.rs` (`StuckAction::Rules`, prints `table_json(&RULES)`)

**Interfaces:**
- Produces: `struct Case { domain: String, row: Reason, setup: Vec<Event>, due_from: f64, due_at: Option<f64>, moving: Vec<Event>, still: Event, second: Vec<Event>, claimed: Option<String> }`; `enum Event { Put { at: f64, item: serde_json::Value }, Post { at: f64, author: String, room: String, text: String }, Need { at: f64, stem: String, file: NeedFile }, Read { at: f64, reader: String } }`; `fn cases() -> Vec<Case>`; `fn due(case: &Case) -> Timestamp` (D3); `table_json` gives per row `reason`, `limit` (`{"kind": "learned"|"fixed"|"at", "secs": n?}`), `raised_to`, `action`, `moved_by`.

- [ ] **Step 1: Write the failing tests**: `each_domain_has_a_case_for_every_reachable_row` (every reason but SourceSilent once per file); `the_fixtures_cover_three_domains_beyond_software`; `a_fixture_naming_a_limit_party_or_action_is_refused`; `a_case_missing_a_moving_event_is_refused` (`moving` must hold one event per `moved_by` kind of its row in `RULES`; checked at load against `RULES`, M6); in `tests/it/stuck.rs`, `stuck_rules_lists_every_row` (the binary's `stuck rules` prints all eight reasons with `RULES`' limits). Red: none of it exists.
- [ ] **Step 2: Run** `cargo nextest run -p brain stuck_matrix stuck_rules` with `ORT_DYLIB_PATH` set. Expected: FAIL.
- [ ] **Step 3: Write** the loader, `table_json`, the subcommand and the five files, each domain in its own words (`quote:acme-42`, `order:po-118`, `booking:job-7`, `hire:role-3`).
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `test(stuck): fixtures for every row in five domains, and the rule table as JSON`.

### Task 2: The matrix, and the NeedNaming wait

**Files:**
- Modify: `crates/brain/tests/it/stuck_matrix.rs`, `crates/brain/src/stuck/item.rs` (D8)
- Test: `crates/brain/tests/it/stuck.rs`

**Interfaces:**
- Consumes: T1's `Case`, `Event`, `cases`, `due`.
- Produces: `enum Variant { OnTime, SecondBefore, MovedBefore(usize), StillEvent, Twice, OutOfOrder, Restart, MovedAfter(usize), SecondReason, Private, ClaimedTwice }` (variant 8 is T5's); `const VARIANTS: &[(Reason, &[Variant kind])]` (D5's table); `fn run_variant(rules: &[Rule], case: &Case, v: Variant) -> Result<(), String>`.

- [ ] **Step 1: Write the failing tests**: `a_need_naming_an_item_records_its_wait_under_waits_on_person` (red today, D8); `every_variant_runs_for_some_row` (every `Variant` kind appears in `VARIANTS`, and each row's list matches D5); `every_row_passes_its_variants_in_every_domain` (each listed variant `Ok` for every case of that row; a failure prints domain, row, variant). Per variant, D5's assertions: one stall at `due` with reason, `raised_to` and action from `RULES`; none at `due` minus 1 s; for each moving event one second before due, no stall and one wait more; one stall after `still`; variant 5 and 6 as D5 says; one stall after reopening the store before due; for each moving event after the raise, the stall cleared with `cleared_by` its event id (`tick` for `Read`) and one wait more; one stall holding both reasons after `second`; the private line for a `no_ai` put; `claimed` put on a second open item ties neither.
- [ ] **Step 2: Run** `cargo nextest run -p brain stuck_matrix a_need_naming`. Expected: FAIL.
- [ ] **Step 3: Implement** `run_variant` over a `tempfile` store, calling `put_item`, `on_post`, `on_need` (with `TimeZone::UTC`) and `tick` with the table passed in; fix D8 in `on_need` (facts read before the tie).
- [ ] **Step 4: Run** the same command. Expected: PASS. A variant failing on correct code where D5 says it should pass is ledgered and posted to the chief of staff before the library changes, unless it is a plain defect like D8, which gets its named test first.
- [ ] **Step 5: Commit** `test(stuck): the variant matrix over every row and domain; a need naming an item records its wait`.

**Risk point: review.** A task reviewer (sonnet) reads T1 and T2 before T3.

### Task 3: Properties

**Files:**
- Modify: root `Cargo.toml` (`proptest = "1.12"` under `[workspace.dependencies]`), `crates/brain/Cargo.toml` (`proptest = { workspace = true }` under dev-dependencies), `Cargo.lock`
- Modify: `crates/brain-index/src/activity.rs` (`pub fn open_memory() -> anyhow::Result<Activity>`), `crates/brain-index/src/db.rs` (`migrate` reachable from `activity.rs`), `.config/nextest.toml` (one override)
- Create: `crates/brain/tests/it/stuck_props.rs`; modify `crates/brain/tests/it/main.rs`

**Interfaces:**
- Produces: `Activity::open_memory() -> anyhow::Result<Activity>`.

- [ ] **Step 1: Write the failing tests**: `an_in_memory_store_has_every_table` (brain-index); `random_streams_hold_the_invariants` with the `proptest!` macro, `cases: 10_000`, streams of 1 to 30 events over 1 to 6 items, times in any order, ticks among them. Invariants after each stream (spec:200-205): no two open stalls share an anchor; `next_stuck_at(earliest_stuck_at(..))` equals the minimum of the due times recomputed for every open row from `rules::held` over `piece::item` and `eval::facts`, not from the `stuck_at` column (I10); every open stall's `at` is at or past each hold's due and no moving event for a held row is later than the raise; a moving event for a held row leaves no open stall holding it; the D10 split replay gives the same open stalls (anchor, reason, holds); every stored `limit` lies between its row's floor and `CEILING`. Red: `open_memory` is missing; the D10 check is red with plan 1a's C1 fix reverted.
- [ ] **Step 2: Time** 200 streams first and ledger the figure; set the nextest override `filter = 'test(=stuck_props::random_streams_hold_the_invariants)'` with a `slow-timeout` above the measured 10,000 time.
- [ ] **Step 3: Implement** `open_memory` and the generator.
- [ ] **Step 4: Run** `cargo nextest run -p brain -p brain-index stuck_props in_memory`. Expected: PASS. A shrunk failure is a defect: its seed file is committed with the fix and a named test.
- [ ] **Step 5: Commit** `test(stuck): 10,000 random streams hold the invariants` (names `proptest` as the new dev dependency).

### Task 4: Mutation

**Files:**
- Modify: `crates/brain/tests/it/stuck_matrix.rs`
- Create: `.cargo/mutants.toml` (examine `crates/brain/src/stuck/*.rs` and `crates/brain-index/src/activity/stuck.rs`; tests filtered to the stuck tests, the properties test left out)

**Interfaces:**
- Consumes: T2's `run_variant`, `VARIANTS`.

- [ ] **Step 1: Write the failing test** `every_row_mutant_is_killed_by_the_matrix`: each D7 mutant table from `RULES`, the software fixture's in-process variants over it, survivors exactly the named list with a why each. Red: before this task no mutant runs; and deleting one `moving` event from the software fixture makes its `moved_by` mutant survive.
- [ ] **Step 2: Run** `cargo nextest run -p brain stuck_matrix`. A survivor beyond D7's two is a missing variant or assertion: add it, or post it to the chief of staff for a ruling. Expected: PASS.
- [ ] **Step 3: Measure** `cargo mutants --list` for the count and one mutant's build and test time; ledger the estimate. Run `cargo mutants -j 2` in the background under the load gate if the estimate is under 3 h; otherwise scope it to `rules.rs`, `eval.rs`, `piece.rs` and `tick.rs` and ledger why. Each survivor is killed by a named test or ruled in the ledger with why and the cost if wrong.
- [ ] **Step 4: Run** the full suite. Expected: PASS.
- [ ] **Step 5: Commit** `test(stuck): every row mutant is killed, and cargo mutants survivors pinned`.

**Risk point: review.** A task reviewer (sonnet) reads T3 and T4.

### Task 5: The replay script

**Files:**
- Create: `scripts/stuck-replay.py`, `scripts/stuck-replay.test.py`
- Modify: `.github/workflows/ci.yml` (after `slips-replay.test.py`: `python3 -I scripts/stuck-replay.test.py target/debug/brain`, not on Windows); `crates/brain-repo-rules` (the dash scan reads `scripts/*.py`)

**Interfaces:**
- Consumes: the T1 fixtures and `brain stuck rules`; the hidden `stuck put`, `stuck saw`, `stuck tick`, `due --json`, `room post`, `room new --as` and the global `--now`.
- Produces: `stuck-replay.py [--binary B] [--cases FILE]`. With no `--cases` it runs variants 1 and 8 (D5) for every fixture case; a cases line is `{"id", "keys", "events": [Event], "expected": {"reason", "at"}}`.

- [ ] **Step 1: Write the failing tests**: `the_fixtures_pass_through_the_binary` (one `ok` per case and variant); `a_case_raised_under_another_reason_fails`; `a_malformed_case_line_is_named_and_fails` (the line number printed, exit 1, no pass counted); `the_scratch_brain_never_touches_the_real_data_folder` (`refuse_real` exits on a `BRAIN_HOME` inside the real folder, as `slips-replay.test.py:210-217` checks).
- [ ] **Step 2: Run** `python3 -I scripts/stuck-replay.test.py target/debug/brain`. Expected: FAIL.
- [ ] **Step 3: Implement** on `slips-replay.py`'s shape, with `TZ=UTC` and `[rooms] slips` configured; due, reason, party and action from `brain stuck rules`.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `test(stuck): stuck-replay.py replays fixtures and cases through the binary, in CI`.

### Task 6: The real set

**Files:**
- Create (outside the repo, never committed): `~/.claude-bot/reports/brain-stuck-work/real-set-2026-12-08.jsonl`
- Modify: `docs/release.md`

- [ ] **Step 1: Write the cases** from the count's named items, one each, under the reason its section gives (lanes stopped: `OwnerStopped`; queue label on, cannot move: `SetToMove`; superseded: `Replaced`; on the list but old: `AskedLongAgo`; #1100: `WaitsOnPerson`; taurus #138 to #140: `AskWent`; andrew-contract: `PastDate`), events dated as the count dates them.
- [ ] **Step 2: Run** `python3 -I scripts/stuck-replay.py --cases <file> --binary target/debug/brain`. Expected: every case `ok`. A miss gets a public fixture case reproducing it before any fix.
- [ ] **Step 3: Ledger** the counts; commit the release step as `docs(release): replay the private stuck set before a tag`.

### Task 7: The live line

**Files:**
- Modify: `crates/brain-index/migrations/activity/0006_stuck.sql` (`shown INTEGER` on `stuck`, D12), `crates/brain-index/src/activity/stuck.rs` (`Stuck.shown: Option<Timestamp>`; `pub fn mark_stuck_shown(&self, ids: &[i64], at: Timestamp) -> anyhow::Result<Vec<i64>>`), `crates/brain/src/stuck/line.rs` (`Shown` carries `shown`), `crates/brain/src/brief.rs` (`pub const LIVE: Standing`; the `stuck-shown` read), `crates/brain/src/hook.rs` (`LIVE` in the standing list)
- Test: `crates/brain/tests/it/brief.rs`, `crates/brain/tests/it/hook.rs` (`:76` replays with `&[brain::brief::LIVE]`, the list the prompt hook now stands with, I3; the brief's read-list test at `brief.rs:311-314` gains `stuck-shown`), `crates/brain-index/tests/it/activity.rs`

**Interfaces:**
- Produces: `brief::LIVE`, `Activity::mark_stuck_shown`.

- [ ] **Step 1: Write the failing tests**: `mark_stuck_shown_changes_only_unshown_rows`; through the hook path the brief tests drive: `a_stall_is_said_on_one_turn_only`; `two_unshown_stalls_are_one_line`; `a_stall_raised_to_a_session_is_not_said_on_a_turn`; `a_turn_with_nothing_unshown_says_nothing` (no `additionalContext`); `the_stall_the_brief_leads_with_is_not_said_again`; `a_stall_another_turn_marked_is_not_said`; `a_stall_cleared_before_the_turn_is_not_said`; `a_join_after_the_line_is_not_said_again`; `a_turn_on_a_store_behind_says_nothing`; `a_turn_on_a_newer_store_says_nothing`; `a_background_job_hears_no_stall_and_marks_none` (`CLAUDE_JOB_DIR` set: no line on a turn, and its session start marks nothing); `the_live_line_is_fenced_and_escaped` (a `why` with a fence and a control character). Red: `LIVE` and the column do not exist.
- [ ] **Step 2: Run** `cargo nextest run -p brain -p brain-index brief hook activity`. Expected: FAIL.
- [ ] **Step 3: Implement** per D11.
- [ ] **Step 4: Run** the same command, then the full suite. Expected: PASS; the only edits to existing tests are the two named in Files.
- [ ] **Step 5: Commit** `feat(stuck): a live session hears a stall raised to the person once, on its next turn`.

**Risk point: review.** A task reviewer (sonnet) reads T7: it writes from a hook.

### Task 8: Docs

**Files:**
- Modify: `ARCHITECTURE.md`, `docs/usage.md`, `docs/planned.md`

- [ ] **Step 1:** `docs/planned.md` gains one line for stuck work's later slices (pushed sources, asks from sessions, the feedback loop, goal dates, acting on a stall with a yes, the phone), in its voice. `docs/usage.md` says a live session hears a stall raised to you once and a background job hears none. `ARCHITECTURE.md` names the prompt standing, `shown`, the matrix and its fixtures, and `stuck-replay.py`.
- [ ] **Step 2: Run** `cargo nextest run -p brain-repo-rules`. Expected: PASS.
- [ ] **Step 3: Commit** `docs: the live stuck line, the stuck harness and stuck work's planned slices`.

### Task 9: Chat rehearsal (Live check)

**Files:**
- Create: `scripts/stuck-chat.py` (by hand, not CI)

- [ ] **Step 1: Write** the script on `scripts/push-wake.py`'s shape: a scratch brain from the build, the plugin written by `brain connect claude-code` against a stub `claude`, then real `claude --model haiku --plugin-dir <plugin>` sessions. A stall is made due relative to the real clock. It reads each session's transcript under the scratch `HOME` for the SessionStart and UserPromptSubmit hook context and the `due` tool result, and prints `ok`/`FAIL` per check: the brief line, the `due` Stuck section, the live line on turn 2 once and not on turn 3; with nothing stuck, none; with `CLAUDE_JOB_DIR` set, no live line.
- [ ] **Step 2: Run** it three times with a stall, three with none, once as a job. Ledger each as `Live check: chat rehearsal: <what was seen>`.
- [ ] **Step 3: Commit** `test(stuck): stuck-chat.py rehearses the chat surfaces headless`.

### Task 10: Final review

- [ ] Opus `omit:adversarial-reviewer` over `79fc2a6..HEAD` (after the main merge), then a sonnet `omit:finding-verifier`; fold, then passes 2 and 3 on sonnet, stopping when pass 3 is tidy.
