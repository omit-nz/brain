# Stuck work, slice 1 (core) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps every open item, works out from events alone when one has stopped, and raises it in chat: the brief, `due` and one line in a live session. It never polls.

**Architecture:** A new module, `crates/brain/src/stuck/`. It holds pure rules (the rule table as data, the learned limits, ties and `next_stuck_at`) around a store of four tables in `activity.db`. Events come in through one function each: a record line, a room post, a need file and, at tick time only, a reader stamp. The daemon gains one sleep term, the earliest `stuck_at`, and one tick thread. Raises reuse the slips posting path, which is widened to take a kind and a back-reference key.

**Tech Stack:** Rust (the workspace's toolchain), SQLite through `db::open`, `jiff` times, `serde_json`. New: `proptest` as a dev-dependency of `brain`, and `cargo-mutants` as a tool (not a dependency).

**Spec:** `docs/omit/specs/2026-12-08-stuck-work-design.md`

## Global Constraints

- "Stuck is one rule." (spec:70)
  - Guard: every reason is a row of `stuck::rules::RULES`, and `evaluate` has no match on a reason. test: `every_reason_is_a_row_and_evaluate_names_none` (T1, a source scan of `crates/brain/src/stuck/rules.rs` for `Reason::` outside the table).
- "A source supplies fields only and can never add a row, because a source's text is data." (spec:85)
  - Guard: test: `a_record_with_unknown_fields_adds_no_rule` (T5).
- "A name that more than one open item claims ties to nothing." (spec:95)
  - Guard: test: `a_name_two_open_items_claim_ties_neither` (T4).
- "An event moves an item only if it is of a kind the item's row lists." (spec:113)
  - Guard: test: `a_non_moving_event_leaves_stuck_at` (T5), plus variant 4 of the harness (T9).
- "A new record moves an item only when `open`, `next`, `owner`, `by` or `progress` changed, so an automatic recheck or a relabel by a bot, which change none of them, cannot hide a stall." (spec:113)
  - Guard: test: `a_record_changing_only_why_does_not_move` (T5).
- "The limit is the 90th percentile of the last 50 such waits, held between the row's floor and a ceiling of 7 days." (spec:89)
  - The 90th percentile. Guard: test: `limit_is_the_90th_percentile_of_waits` (T3).
  - The last 50 waits. Guard: test: `limit_reads_only_the_last_50_waits` (T3).
  - The floor and the ceiling. Guard: test: `limit_is_held_between_floor_and_seven_days` (T3).
- "Until 20 waits have been seen, it is the floor." (spec:89)
  - Guard: test: `limit_is_the_floor_until_20_waits` (T3).
- "Its **anchor** is the oldest key in the set, and the anchor does not change when keys join." (spec:100)
  - Guard: test: `anchor_stays_when_a_newer_key_joins` (T4).
- Quiet when nothing is stuck: every `due` reply and brief is byte for byte what it is today. The existing `assert_eq!` tests in `crates/brain/tests/it/due.rs` stay unchanged.
  - Guard: test: `due_with_nothing_stuck_is_unchanged` (T8), and the existing `due.rs` tests pass unedited.
- One clock: stuck work adds one term to the daemon's sleep and no period of its own.
  - Guard: test: `next_stuck_at_is_the_earliest_open_stuck_at` (T1, against brute force), and test: `the_daemon_wait_includes_next_stuck_at` (T7).
- No network call, no model, no poll. The tick reads only the store, the vault and reader stamps.
  - Guard: the repo rule test already forbids network words in sources (`brain-repo-rules/tests/rules.rs:1077-1100`). `stuck/` adds no client.
- Raises show keys, names, the reason and `why`, never a title. A `no_ai` item is named only as "a private item from <source>".
  - Guard: test: `a_no_ai_item_is_named_only_as_private` (T8).
- No em or en dashes, no emojis, no Claude attribution, in code, docs or commits.

### Codebase care

- Layering: `ARCHITECTURE.md` "Layers". Store methods go in `brain-index` (`activity.rs`), the rules and the tick in `brain` (`stuck/`). The tick thread follows `raise_slips` (`crates/brain/src/daemon.rs:920-935`).
- Patterns to follow:
  - The tick and its hidden CLI follow `slips::tick` and `SlipsAction::Tick` (`crates/brain/src/slips.rs:203`, `crates/brain/src/cli.rs:1131`).
  - A crash-safe post follows `mark_slip_posting` and `mark_slip_posted` (`crates/brain-index/src/activity.rs:457-470`).
  - Standing context at a hook point follows `BRIEF` (`crates/brain/src/brief.rs:14-18`).
  - Migrations follow `crates/brain-index/migrations/activity/0005_slips.sql`, listed in `MIGRATIONS` (`crates/brain-index/src/activity.rs:17-23`).
- Invariants:
  - One post per stall: `posting` before the write, `posted` after, and no write while the room already holds that `stuck_of`. Prevents a double post after a crash. Binds: T6.
  - The rule table is data. Prevents a reason becoming a code path. Binds: T1, T5, T6.
  - Only moving events move `stuck_at`. Prevents a recheck hiding a stall. Binds: T5, T6.
  - Times come from the passed clock, never `Timestamp::now()` inside `stuck/`. Prevents the replay and the daemon disagreeing. Binds: T1 to T7.
- Registry classes: from `omit-run standards`. `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs": the migration makes a 0.8.0 process refuse `activity.db` until it restarts, as every migration does; say it in `docs/usage.md` (T2). "A derived copy names every later change of its source": the `work` row is derived from records, posts and need files. T5 lists what an edit, a removal and a move of each does.
- Docs that move with the code: `ARCHITECTURE.md` (the stuck thread and the `activity.db` tables), `docs/usage.md` (what `activity.db` now holds, and that it stays on the machine), the README's planned line for stuck work (Vision 8: planned until released). All in T10.

## Review Focus

1. A session name that is also an ordinary word ("cfo", "gym") appearing in a post body. Expected: it ties only where `names` lists it as a name, and a common word that many items claim ties nothing. Pinned in T4: test: `a_common_word_name_ties_nothing`.
2. A need file edited by hand to a malformed `by`. Expected: the need is kept with no `by`, and no panic. Pinned in T5: test: `a_need_with_a_bad_by_is_kept_without_one`.
3. The clock going backwards (a restored store, a changed time zone). Expected: no stall raised early, and `stuck_at` never earlier than the last event. Pinned in T6: test: `a_tick_before_the_last_event_raises_nothing`.
4. Thousands of open items (a big CRM source). Expected: a tick looks only at due items. Pinned in T6: test: `a_tick_reads_only_due_items` (counts rows read).
5. The `due` byte budget (`DUE_BYTES`, `crates/brain/src/mcp.rs`) with a long "Stuck" section. Expected: the stuck part has its own cap and a "N more stuck" line, and the due rows keep their share. Pinned in T8: test: `a_long_stuck_list_keeps_due_rows`.

## Second executor

none

## Not Built

- Pushed sources (the running program, heartbeats and restarts): slice 2. Here `brain stuck take` feeds the same `stuck::take` the program will.
- Asks found in sessions: slice 3.
- The feedback loop (`report_miss` kinds, cases from sessions, scrubbing, the fix run): slice 4. So Done means 5, the crowd set, and the "session reports a missed stall" part of Done means 6 wait for it. The `cases` table is made here, because the real set is held in its shape.
- Goal dates in handoffs, acting on a stall, and the phone: slices 5 to 7.
- The "source silent" row: it needs a pushed source (slice 2). The row is in the table, and it has no fixture until then.
- The needs-in-brain daemon pass: not built. This slice reads need files in the needs spec's shape and does not write them. Settled 3 changes that spec (Handoffs).

## Live check

- The chat rehearsal (Done means 6, minus the feedback part): headless sessions over a scratch brain show the brief line, the `due` section and the live-session line once when a stall is due, and none when nothing is stuck. T10.

## Handoffs

- The needs-in-brain lane, or whoever plans it: a need that reaches its end day is raised once as stuck, never closed quietly (spec Settled 3). The needs daemon pass must not close it before `stuck::tick` has seen it.
- The chief of staff: the omit-side plan for mapping code-host webhooks onto `item` (spec "A source that pushes") is needed before slice 2.

## Library contract

none (no third-party library is wrapped; `proptest` is used only in tests)

---

### Task 1: The rule table, the item, and `next_stuck_at`

**Files:**
- Create: `crates/brain/src/stuck/mod.rs`, `crates/brain/src/stuck/rules.rs`
- Modify: `crates/brain/src/main.rs` (declare `mod stuck`, beside `mod slips`)
- Test: `crates/brain/src/stuck/rules.rs` (unit tests)

**Interfaces:**
- Produces:
  - `pub struct Item { key: String, source: String, open: bool, owner: Option<String>, next: Next, by: Option<Timestamp>, progress: Option<Timestamp>, replaces: Vec<String>, names: Vec<String>, why: Option<String>, no_ai: bool }`
  - `pub enum Next { Owner, Person, Anyone, Party(String) }`
  - `pub enum Reason { OwnerStopped, WaitsOnPerson, AskWent, SetToMove, PastDate, Replaced, AskedLongAgo, SourceSilent }`, ordered as the spec's table
  - `pub struct Rule { reason: Reason, floor: Option<SignedDuration>, learned: bool, raised_to: RaisedTo }`
  - `pub static RULES: [Rule; 8]`
  - `pub struct Facts { owner_last_read: Option<Timestamp>, need_ties_open: bool, tied_need_closed_with_open: bool, replaced_by_open: bool, need_end: Option<Timestamp>, last_event_at: Timestamp }`
  - `pub fn evaluate(item: &Item, facts: &Facts, limit: impl Fn(Reason) -> SignedDuration) -> Vec<(Reason, Timestamp)>`, returning each matching reason with its `stuck_at`
  - `pub fn next_stuck_at(open: impl IntoIterator<Item = Timestamp>) -> Option<Timestamp>`

- [ ] **Step 1: Write the failing tests.** One test per row, each building the smallest `Item` and `Facts` that meet the row's condition and asserting `evaluate` returns that reason with `stuck_at = last_event_at + limit`. Floors, per the spec's table: owner stopped 2 h, waits on the person 1 h, set to move 6 h, replaced 24 h. The ask went has no limit. Past its date uses `by`. Asked long ago uses the need's end day. Source silent is 3 h.
  - test: `every_reason_is_a_row_and_evaluate_names_none`: reads `rules.rs` as text and fails if `Reason::` appears outside `RULES` and the enum.
  - test: `next_stuck_at_is_the_earliest_open_stuck_at`: compared with a brute-force minimum over 1,000 generated lists.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain stuck::rules`. Expected: compile errors, since the names do not exist yet.
- [ ] **Step 3: Implement.** Each `Rule` carries its condition as a `fn(&Item, &Facts) -> bool` and its limit source (learned with a floor, `by`, the end day, or none), so `evaluate` loops over `RULES`.
- [ ] **Step 4: Run the tests and see them pass.** Same command. Expected: all pass.
- [ ] **Step 5: Commit.** `git commit -m "feat(stuck): the rule table as data and next_stuck_at"`

### Task 2: The store

**Files:**
- Create: `crates/brain-index/migrations/activity/NNNN_stuck.sql` (NNNN is the next free number on the executing branch, 0006 at `b9c9f4f`)
- Modify: `crates/brain-index/src/activity.rs` (the `MIGRATIONS` list and new methods), `docs/usage.md`
- Test: `crates/brain-index/src/activity.rs` (unit tests)

**Interfaces:**
- Produces, on `Activity`:
  - `put_work(&self, w: &WorkRow) -> Result<bool>`, returning true when a moving field changed
  - `work(&self, key) -> Result<Option<WorkRow>>`
  - `due_work(&self, now: Timestamp) -> Result<Vec<WorkRow>>`, the open rows with `stuck_at <= now`, read by index
  - `earliest_stuck_at(&self) -> Result<Option<Timestamp>>`
  - `add_wait(&self, rule: &str, source: &str, waited: SignedDuration, at: Timestamp)` and `waits(&self, rule, source, n: usize) -> Result<Vec<SignedDuration>>`
  - `raise(&self, s: &NewStuck) -> Result<Option<i64>>` (`None` when the anchor and reason are already open)
  - `open_stuck() -> Result<Vec<Stuck>>`
  - `clear_stuck(id, at, by)`
  - `mark_stuck_posting(id, room)` and `mark_stuck_posted(id, at)`
  - `mark_stuck_shown(id, at)`
  - `add_case(&self, c: &NewCase)`
- The tables: `work`, `waits`, `stuck` and `cases`, with the spec's columns (spec "Store and clock"). The `stuck` table is unique on `(anchor, reason)` where `cleared IS NULL`, as a partial unique index. `work` has an index on `stuck_at` where `open = 1`.

- [ ] **Step 1: Write the failing tests.**
  - test: `a_second_raise_of_one_anchor_and_reason_is_none`
  - test: `a_cleared_stall_can_be_raised_again`
  - test: `due_work_reads_only_rows_past_stuck_at`: with 10,000 rows and 3 due, it returns 3, and `EXPLAIN QUERY PLAN` uses the index.
  - test: `put_work_reports_moving_changes_only`: a change to `why` alone returns false.
  - test: `migration_numbers_are_contiguous`: if an existing test already covers this, extend it rather than adding one.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain-index activity`. Expected: they fail.
- [ ] **Step 3: Implement** the migration and the methods. In `docs/usage.md`, say what the four tables hold, that they stay on the machine, and that a 0.8.0 process refuses `activity.db` until it restarts.
- [ ] **Step 4: Run the tests and see them pass.** Expected: pass.
- [ ] **Step 5: Commit.** `git commit -m "feat(stuck): work, waits, stuck and cases in activity.db"`

### Task 3: Learned limits

**Files:**
- Create: `crates/brain/src/stuck/limits.rs`
- Test: the same file

**Interfaces:**
- Consumes: `Activity::waits` (T2), `RULES` (T1)
- Produces:
  - `pub const CEILING: SignedDuration` (7 days), `pub const SEEN: usize` (50), `pub const LEARN_FROM: usize` (20), `pub const PERCENTILE: f64` (0.9)
  - `pub fn limit(floor: SignedDuration, waits: &[SignedDuration], cap: Option<SignedDuration>) -> SignedDuration`
  - `pub fn usual(waits) -> Option<SignedDuration>`, for the "usually moves within" words

- [ ] **Step 1: Write the failing tests.**
  - test: `limit_is_the_floor_until_20_waits`: 19 waits of 10 h, floor 2 h, gives 2 h.
  - test: `limit_is_the_90th_percentile_of_waits`: 20 waits of 1 to 20 h gives 18 h, by the nearest-rank method, written in the test.
  - test: `limit_reads_only_the_last_50_waits`: 60 waits, the oldest 10 of 100 h, give a limit that ignores them.
  - test: `limit_is_held_between_floor_and_seven_days`
  - test: `a_missed_stall_cap_lowers_the_limit`: `cap` is the spec's "a stall reported as missed sets a ceiling". The cap is stored here; the reports that set it come in slice 4.
- [ ] **Step 2: Run and see them fail.** Run: `cargo nextest run -p brain stuck::limits`
- [ ] **Step 3: Implement** with the nearest-rank percentile over the newest `SEEN` waits.
- [ ] **Step 4: Run the tests and see them pass.** Then commit: `git commit -m "feat(stuck): limits learned from the last 50 waits"`

### Task 4: Ties, names and anchors

**Files:**
- Create: `crates/brain/src/stuck/ties.rs`
- Test: the same file

**Interfaces:**
- Consumes: `Item` (T1)
- Produces:
  - `pub fn named_in(text: &str, open: &[Item]) -> Vec<String>`: the keys whose name appears in the text. A name matches only at word edges. A name that more than one open item claims gives nothing.
  - `pub fn anchor(keys: &[(String, Timestamp)]) -> String`: the oldest first-seen key.
  - `pub fn owner_after(current: Option<&str>, current_stopped: bool, poster: &str) -> String`: the spec's ownership rule.

- [ ] **Step 1: Write the failing tests.**
  - test: `a_name_two_open_items_claim_ties_neither`
  - test: `a_common_word_name_ties_nothing`
  - test: `a_name_inside_a_longer_word_does_not_match`: `#110` inside `#1100`.
  - test: `anchor_stays_when_a_newer_key_joins`
  - test: `a_later_session_naming_it_moves_ownership`
  - test: `a_replaces_key_ties_both`
- [ ] **Step 2: Run, implement, run, commit.** Run: `cargo nextest run -p brain stuck::ties`. Commit: `git commit -m "feat(stuck): ties only by stated names"`

### Task 5: Events in: records, posts, needs

**Files:**
- Create: `crates/brain/src/stuck/take.rs`
- Modify: `crates/brain/src/cli.rs` (hidden `brain stuck take`, reading JSON lines on stdin with `--at <time>`)
- Create: `crates/brain/tests/it/stuck.rs` (listed in `crates/brain/tests/it/main.rs`)

**Interfaces:**
- Consumes: T1 to T4
- Produces:
  - `pub fn take(act: &Activity, source: &str, line: &str, now: Timestamp) -> Result<Taken>`: one record line in the spec's shape (`id`, `rev`, `at`, `names`, `item`). `Taken` is `Moved | Unmoved | Refused(String)`. A lower `rev` is refused.
  - `pub fn on_post(act: &Activity, post: &room::Post, now: Timestamp) -> Result<()>`: the author becomes a `session:<name>` item (`asks::name`), and the names in the body tie and set ownership.
  - `pub fn on_need(act: &Activity, rel: &str, fm: &Frontmatter, now: Timestamp) -> Result<()>`: reads `status`, `by` and `review` from a `needs/<key>.md` in the needs spec's shape. A need that turns closed or expired while an item it names is open sets `tied_need_closed_with_open`.
  - On a moving event for an item that was waiting, `take`, `on_post` and `on_need` record the wait (`add_wait`) and clear any open stall of that row (`clear_stuck`, with the event).

- [ ] **Step 1: Write the failing tests.**
  - test: `a_non_moving_event_leaves_stuck_at`
  - test: `a_record_changing_only_why_does_not_move`
  - test: `a_record_with_unknown_fields_adds_no_rule`: an unknown field inside `item` is refused under the sources rule, and `RULES` is unchanged.
  - test: `a_lower_rev_is_refused`
  - test: `a_need_with_a_bad_by_is_kept_without_one`
  - test: `a_moving_event_clears_the_open_stall_and_records_the_wait`
  - test: `a_post_naming_an_item_makes_its_author_the_owner`
  - A derived-copy test for each source of a `work` row: test: `a_need_file_removed_closes_its_item`, test: `a_need_file_moved_keeps_its_key_by_stem`, test: `a_room_post_deleted_changes_nothing`, since a post is an event and not a state.
- [ ] **Step 2: Run, implement, run, commit.** Run: `cargo nextest run -p brain --test it stuck`. Commit: `git commit -m "feat(stuck): records, room posts and need files move items"`

### Task 6: The tick, raising and the post

**Files:**
- Create: `crates/brain/src/stuck/tick.rs`
- Modify: `crates/brain/src/slips.rs` (widen `post` to take a kind and a back-reference key, `slip_of` or `stuck_of`, with the slips callers unchanged), `crates/brain/src/room.rs` (read `stuck_of` into `Message`, beside `slip_of`, `room.rs:310-323`), `crates/brain/src/cli.rs` (hidden `brain stuck tick --at <time>`)
- Test: `crates/brain/tests/it/stuck.rs`

**Interfaces:**
- Consumes: T1 to T5
- Produces: `pub fn tick(dirs: &Dirs, vault: &Vault, config: &Config, now: Timestamp) -> Result<usize>`. It reads `due_work(now)`, re-reads the reader stamps of the owning sessions (`asks::last_read`, `asks.rs:238-255`), and evaluates. A piece of work raises its highest reason with the others listed. A stall raised to a session or its runner is posted as kind `stuck` with `stuck_of`, to the owner's home room while it is live, else `config.rooms.slips`, else nowhere. Items still moving get their `stuck_at` moved forward.

- [ ] **Step 1: Write the failing tests.**
  - test: `a_stopped_owner_is_raised_once_after_its_limit`
  - test: `not_raised_one_second_before_the_limit`
  - test: `two_reasons_on_one_piece_are_one_stall`
  - test: `a_crash_between_posting_and_posted_posts_once`: set `posting`, write the post, skip `posted`, tick again, and count one post.
  - test: `a_tick_before_the_last_event_raises_nothing`
  - test: `a_tick_reads_only_due_items`
  - test: `the_slips_posts_are_byte_for_byte_unchanged`: the existing slips tests pass unedited after the widening.
- [ ] **Step 2: Run, implement, run, commit.** Run: `cargo nextest run -p brain --test it stuck slips`. Commit: `git commit -m "feat(stuck): the tick raises once and posts through the slips path"`

### Task 7: The daemon

**Files:**
- Modify: `crates/brain/src/daemon.rs` (one sleep term at `daemon.rs:797-812`; a `raise_stuck` thread beside `raise_slips` at `daemon.rs:920`; a watcher handler that sends room posts and `needs/` files to `on_post` and `on_need` at `daemon.rs:823-829`)
- Test: `crates/brain/tests/it/daemon.rs`

**Interfaces:**
- Consumes: `Activity::earliest_stuck_at` (T2), `stuck::tick` (T6), `on_post` and `on_need` (T5)
- Produces: the earliest `stuck_at` read once after each tick and each event, and held as an `Instant` term in the wait.

- [ ] **Step 1: Write the failing tests.**
  - test: `the_daemon_wait_includes_next_stuck_at`: a pure wait helper, extracted from the existing min chain if one does not exist, is given a `stuck_at` 5 s out and returns at most 5 s.
  - test: `a_room_post_reaches_on_post_through_the_watcher`
  - test: `a_restart_raises_on_time_from_the_store`
- [ ] **Step 2: Run, implement, run, commit.** Run: `cargo nextest run -p brain --test it daemon`. Commit: `git commit -m "feat(stuck): the daemon sleeps to the earliest stuck_at"`

### Task 8: Raising in chat

**Files:**
- Modify: `crates/brain/src/mcp.rs` (`due_reply` at `mcp.rs:214` gains a leading stuck part; `--json` in `cli.rs` gains `stuck`), `crates/brain/src/brief.rs` (the top stall as the first line), and a new standing context `STUCK_LINE` at `Point::Prompt`, registered as `BRIEF` is
- Test: `crates/brain/tests/it/due.rs`, `crates/brain/tests/it/brief.rs`, `crates/brain/tests/it/hook.rs`

**Interfaces:**
- Consumes: `Activity::open_stuck`, `mark_stuck_shown` (T2); `limits::usual` (T3)
- Produces: the words below, which T9's fixtures assert. The worst stall:

```
Stuck: <keys>. <reason words>, still for <waited>; usually moves within <usual>. <who> to act: <action>.
```

  Then `and N more stuck.`, with the person's own stalls first, then by age.

- [ ] **Step 1: Write the failing tests.**
  - test: `due_with_nothing_stuck_is_unchanged`: every existing `due.rs` reply, with an empty `stuck` table.
  - test: `stuck_leads_due_and_counts_the_rest`
  - test: `a_long_stuck_list_keeps_due_rows`
  - test: `a_no_ai_item_is_named_only_as_private`
  - test: `the_brief_leads_with_the_top_stall_for_the_person`
  - test: `a_live_session_hears_a_stall_once`
  - test: `due_json_has_a_stuck_array`
- [ ] **Step 2: Run, implement, run, commit.** Run: `cargo nextest run -p brain --test it due brief hook`. Commit: `git commit -m "feat(stuck): the brief, due and a live session say what is stuck"`

### Task 9: The harness

**Files:**
- Create: `scripts/stuck-replay.py`
- Create: `scripts/stuck-replay.test.py`
- Create: `crates/brain/tests/fixtures/stuck/owner-stopped.jsonl` and one such file per row, each row again in three domains that are not software (a client quote waiting on a signature, a supplier order, a contractor booking)
- Create: `crates/brain/tests/it/stuck_props.rs`
- Create: `scripts/stuck-mutants.sh`
- Create: `crates/brain/tests/fixtures/stuck/seeds/`
- Modify: `crates/brain/Cargo.toml` (`proptest` as a dev-dependency)

**Interfaces:**
- Consumes: `brain stuck take` and `brain stuck tick` (T5, T6)
- Produces: `stuck-replay.py [--cases <file>]` prints, per fixture, each of the twelve variants as pass or fail. It exits non-zero on any fail.

- [ ] **Step 1: Write the fixtures and the twelve variants** as the spec's Proof lists them. Each fixture reads `stuck::LIMITS` through `brain stuck limits --json` (a hidden command added here), never restating a number.
- [ ] **Step 2: Write the property test** (10,000 cases, `PROPTEST_CASES` respected) with the spec's six invariants, each its own test:
  - test: `never_two_open_stalls_for_one_anchor_and_reason`
  - test: `next_stuck_at_matches_brute_force`
  - test: `every_raise_has_a_passed_limit_and_no_later_move`
  - test: `a_moving_event_clears_its_raise`
  - test: `prefix_then_rest_equals_one_replay`
  - test: `a_learned_limit_stays_in_bounds`

  A failing seed is saved under `crates/brain/tests/fixtures/stuck/seeds/` and replayed as a fixed case.
- [ ] **Step 3: Write `scripts/stuck-mutants.sh`**. It runs `cargo mutants --file 'crates/brain/src/stuck/*.rs'` and fails when any mutant survives.
- [ ] **Step 4: Run all three.** Run: `python3 scripts/stuck-replay.py`, `cargo nextest run -p brain --test it stuck_props`, `sh scripts/stuck-mutants.sh`. Expected: all pass, and no mutant survives. Add a test for every survivor.
- [ ] **Step 5: Commit.** `git commit -m "test(stuck): the replay harness, properties and mutants"`, naming `proptest` in the body.

### Task 10: The real set, docs and the chat rehearsal

**Files:**
- Create: `~/.claude-bot/private/stuck-cases-2026-12-08.jsonl` (private, outside the repository). It holds the 8 December count (`~/.claude-bot/reports/2026-12-08-stuck-work.md`) as events and expected verdicts.
- Modify: `ARCHITECTURE.md`, `README.md` (the planned line), `docs/usage.md`

- [ ] **Step 1: Write the private cases.** Write one case per item in the report, as `take` lines plus the expected reason. Run: `python3 scripts/stuck-replay.py --cases ~/.claude-bot/private/stuck-cases-2026-12-08.jsonl`. Expected: every case is raised under its reason. Ledger the count.
- [ ] **Step 2: Docs.** In `ARCHITECTURE.md`, add the stuck thread and the tables. In the README, add one line saying stuck work is planned for the next release (Vision 8).
- [ ] **Step 3: The live check.** Run headless sessions over a scratch brain, five runs each: a stall due, and nothing stuck. Ledger `Live check: chat rehearsal: <counts>`.
- [ ] **Step 4: Commit.** `git commit -m "docs(stuck): architecture, usage and the planned line"`
