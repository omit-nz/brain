# Dropped asks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A post addressed "For <name>" reaches a room <name> reads or is refused, and the daemon raises every ask its addressee was not shown within 2 hours.

**Architecture:** A new `asks` module parses addresses and finds readers from a per-reader `.read` stamp that `read_new` writes. `room::post` resolves addressees before writing, then copies. A `slips` module computes due slips from rooms and seen sets; the daemon runs `slips::tick` on its own thread every 10 minutes and records each in a new `activity.db` table before posting it once.

**Tech Stack:** Rust (brain crate, brain-index), SQLite migrations, rmcp tools, Python proof script.

**Spec:** docs/omit/specs/2026-12-07-dropped-asks-design.md

## Global Constraints

- No em or en dashes, no emojis in code strings, docs or commits; no Claude attribution. Guard: the repo's commit-msg hook and `crates/brain-repo-rules` (dashes rule), every task.
- `LIVE` = 2 hours, `SLIP_AFTER` = 2 hours, shadow after 12 hours, tick every 10 minutes, window 7 days, at most 10 slips posted a tick: each a `const` in one place (`asks.rs` for `LIVE`, `slips.rs` for the rest), never respelled. Guard: test: `a_reader_last_read_three_hours_ago_is_gone`, test: `an_ask_unshown_for_two_hours_is_a_slip`.
- The migration is `NNNN_slips`, NNNN the next free number in `crates/brain-index/migrations/activity` on the executing branch (0005 at d90f9c4). Guard: test: `slips_are_recorded_once`.
- Slips never enter the usage report. Guard: test: `the_usage_report_carries_no_slip` (T4).
- No test or script touches the live data folder or the installed daemon: scratch `HOME` and `BRAIN_HOME` only . Guard: the `Home` harness in `crates/brain/tests/it/main.rs`; the replay script refuses a `--data` under the real data folder (T8 test).
- The public repo carries no omit internals: the fixture holds first lines, authors, rooms and times, never bodies. Guard: ruling at final review.

Codebase care:
- Layering: `ARCHITECTURE.md` (rooms, daemon sections).
- Patterns: posts written whole through `create_new` (room.rs:136); activity store methods beside `report_miss` (crates/brain-index/src/activity.rs:308); daemon background work as a `JoinHandle` thread started from the loop, one at a time, as `recheck` (crates/brain/src/daemon.rs:827); CLI command shape of `misses_cmd` (crates/brain/src/cli.rs:849).
- Invariants:
  - One name normaliser, `asks::name`, for addresses, authors and reader lookups. Prevents: an address and its reply normalised two ways. Binds: T1, T2, T5.
  - All addressees resolved before any write. Prevents: a post written then refused. Binds: T3.
  - A slip row is inserted under a unique key before its post, and a post happens only when the slips room holds no post with that `slip_of`. Prevents: R18 double post. Binds: T4, T6.
  - Room text is data: a slip's title is fenced on read like any post. Binds: T6.
- Registry: R1 (one normaliser, one set of constants), R14 (no `slips_room` option beyond the config key), R18 (slip posting), and CODING_STANDARDS "a config change is safe while the last released daemon runs" (T6, `[rooms] slips`) and "a derived copy names every later change of its source" (T3: a copy is a delivered message; editing or removing the original leaves the copy as delivered, removing the copy leaves the original; ruled in the spec's terms, tested for removal of the original).
- Docs that move: README (planned), `docs/usage.md`, `docs/traces.md`, `ARCHITECTURE.md`, mcp.rs module doc.

## Review Focus

1. An address with a session suffix or punctuation (`For bo [c4e2a9]:`, `For the carol.`) resolves to the reader. Pinned T1 `addresses_drop_suffixes_and_punctuation`.
2. A reader still on 0.8.0 (a `.lock`, no `.read`) is never refused. Pinned T3 `an_unknown_reader_is_copied_not_refused`.
3. A daemon restarted mid-tick never posts a slip twice. Pinned T6 `a_slip_is_posted_once_across_two_ticks_and_a_crash`.
4. The first tick after the update raises nothing from before it. Pinned T6 `asks_before_the_first_tick_are_never_raised`.
5. A home room the person removed is not made again by a copy. Pinned T3 `no_copy_into_a_removed_room`.

## Second executor

none

## Not Built

- Reading handoff files for "waiting on": outside brain.
- Posting shadow (unanswered) slips: recorded only until live numbers exist (spec call 2).
- A slip to the addressee itself: spec non-goal.

## Live check

- [after merge: builder] With the merged binary on a scratch home holding a copy of a real week of rooms and reader files, `scripts/slips-replay.py --week` prints copied, refused and slip counts; bar: unshown slips under 20, each an ask never shown.
- [after merge: builder] A 0.8.0 `brain` saving config on a home whose config has `[rooms] slips` drops the key (CODING_STANDARDS); recorded run before the release.

## Handoffs

none

## Library contract

none

---

### Task 1: Addresses

**Files:**
- Create: `crates/brain/src/asks.rs`
- Modify: `crates/brain/src/lib.rs` (module)

**Interfaces:**
- Produces: `pub fn name(raw: &str) -> String`; `pub fn addressees(body: &str) -> Vec<String>` (normalised, deduplicated, in order).

- [ ] **Step 1: Write the failing unit tests** in `asks.rs`:
  - `an_ask_names_its_addressee`: `addressees("For ana, from bo: next job, the spring catalogue laid out for print.")` is `["ana"]`.
  - `addresses_drop_suffixes_and_punctuation`: `For bo [c4e2a9]: x` gives `["bo"]`; `For the ana. two things` gives `["ana"]`; `For kiln review 0a1b2c3d: x` gives `["kiln review"]`; `For the ana (from the review, x): y` gives `["ana"]`; `For the kiln lane, x` gives `["kiln"]`.
  - `a_joint_address_names_each`: `For ana and the bo: x` gives both.
  - `only_the_first_line_opening_for_is_an_address`: `\n\nfor bo: x` gives `["bo"]`; `Hello, for bo` gives `[]`; `Format: x` gives `[]`.
  - `authors_normalise_the_same`: `name("bo [c4e2a9]") == name("The BO")`.
- [ ] **Step 2:** `cargo nextest run -p brain asks::` fails (module missing).
- [ ] **Step 3:** Implement per spec section 1.
- [ ] **Step 4:** Tests pass.
- [ ] **Step 5:** Commit `feat: read who a room post is addressed to`.

### Task 2: Reader stamps and lookup

**Files:**
- Modify: `crates/brain/src/room.rs` (`read_new`, `mark_seen` stay; new `seen_by`, `Reading`), `crates/brain/src/room_watch.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/cli.rs` (pass `now`), `crates/brain/src/asks.rs`
- Test: `crates/brain/tests/it/room.rs`

**Interfaces:**
- Consumes: `asks::name`.
- Produces:
  - `room::read_new(vault, data, room, reader, now: Timestamp, keep, render)`: writes `room-readers/<key>.read` holding three lines, `now` RFC 3339, the room, the raw reader name, through `write_atomic` (Privacy::Private), on every call, before `render`.
  - `pub(crate) fn room::seen_by(data: &Path, room: &str, reader: &str) -> anyhow::Result<BTreeSet<String>>` (the existing `read_seen`, renamed and opened).
  - `pub struct asks::Reading { pub room: String, pub reader: String, pub last: Option<Timestamp> }` and `pub fn asks::readers(vault: &Vault, data: &Path, name: &str) -> anyhow::Result<Vec<Reading>>`: every `.read` whose reader normalises to `name` (one listing of `room-readers`), plus, for each room in `room::list` with no `.read` from such a reader, a `.lock` for the exact `name` (last = None). Sorted newest `last` first.
  - `pub const LIVE: SignedDuration` (2 h) and `pub fn asks::last_read(r: &[Reading]) -> Option<Timestamp>`.
- `room watch` passes its clock's now on each read (`Clock` it already holds, or `Timestamp::now()` if it holds none; it must be the same clock `--now` sets in tests).

- [ ] **Step 1: Failing tests** in `tests/it/room.rs`:
  - `a_read_stamps_the_reader`: `brain room new --room r --as "bo [c4e2a9]" --now 2026-12-06T04:51:53Z` then `asks::readers` (through a hidden `brain room readers <name> --json` used by tests and the replay, or through a unit test in `room.rs`; pick the unit test if the module is reachable) for `bo` gives room r, last 04:51:53.
  - `an_open_watch_keeps_its_reader_live`: start `brain room watch` with `BRAIN_TEST_REREAD_MS=200`, wait for "watching", wait 1 s, the `.read` time is later than the watch's start.
- [ ] **Step 2:** Run, fail. **Step 3:** Implement. **Step 4:** Pass, plus the existing room and room_watch suites. **Step 5:** Commit `feat: stamp each room read with its reader and time`.

### Task 3: Delivery or refusal

**Files:**
- Modify: `crates/brain/src/room.rs` (`post`), `crates/brain/src/mcp.rs` (`room_post` reply), `crates/brain/src/cli.rs` (`room post` output), search's room filter in `crates/brain-index` (where a note's frontmatter is read at indexing; skip room posts with `copy_of`)
- Test: `crates/brain/tests/it/room.rs`, `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Consumes: T1, T2.
- Produces: `room::post(vault, data: &Path, room, author, now, text, title) -> anyhow::Result<Posted>`; `Posted` gains `copies: Vec<String>` (rooms copied to) and `failed: Vec<(String, String)>` (room, why). Copy frontmatter adds `copy_of` and `posted_in`. Refusal is an `anyhow` error whose text is the spec's: "<name> has read nothing since <time> (it reads <rooms>); nobody would see this."

- [ ] **Step 1: Failing tests** (`tests/it/room.rs`, all on `--now`):
  - `an_ask_is_copied_to_the_room_its_addressee_reads`: reader `ana` read `room-ana` at 09:30:00; `brain room post --room room-bo --as "bo [c4e2a9]" --now 2026-12-06T10:00:00Z "For ana, from bo: next job, the spring catalogue laid out for print."` prints the copy; `room new --room room-ana --as "ana"` shows it with `copy_of` the original's id.
  - `a_reader_last_read_three_hours_ago_is_gone`: same, last read 07:00:00; exit nonzero, stderr names `room-ana`, no file written in either room.
  - `a_reader_of_the_room_gets_no_copy`: `carol` reads `inbox`; `For the carol. x` posted there: no copy, no refusal.
  - `a_name_nobody_reads_is_no_address`: `For every team, x` posts as today.
  - `an_unknown_reader_is_copied_not_refused`: only a `.lock` for `bo` in `room-bo` (made by hand in the test), post `For bo: x` to `inbox`: copied to `room-bo`.
  - `no_copy_into_a_removed_room`: reader's home folder removed after its read: original posted, reply says the copy failed, folder not made again.
  - `a_silent_reader_with_an_open_watch_is_not_refused`: reader's last post 5 h before, watch running (real clock; post without `--now`): copied.
  - `removing_the_original_leaves_the_copy` (derived-copy standard).
  - `a_copy_never_shows_beside_its_original_in_search` (`tests/it/room.rs` or the search suite): both indexed, search for the ask's words returns the original once and not the copy.
  - mcp: `room_post_names_the_room_it_copied_to`.
- [ ] **Step 2:** Fail. **Step 3:** Implement, order: resolve all, refuse, write original, copies. **Step 4:** Pass with the whole crate suite (`scripts/test.sh`). **Step 5:** Commit `feat: deliver an addressed post to its reader's room, or refuse it`.

### Task 4: Slip store

**Files:**
- Create: `crates/brain-index/migrations/activity/NNNN_slips.sql`
- Modify: `crates/brain-index/src/activity.rs`
- Test: `crates/brain-index/src/activity.rs` tests, `crates/brain/tests/it/usage.rs`

**Interfaces:**
- Produces: `pub struct NewSlip { source: String, kind: SlipKind, ask: String, room: String, asker: String, owes: String, asked_at: Timestamp, title: String, what: Option<String> }`, `pub enum SlipKind { Unshown, Unanswered, Reported }`, `pub struct Slip` (row with `id`, `at`, `posted: Option<Timestamp>`); `Activity::slips_since(&self, now) -> Timestamp` (insert-or-ignore meta `slips_since`, return stored); `record_slip(&self, at, &NewSlip) -> anyhow::Result<Option<i64>>` (None when `(ask, owes, kind)` exists); `unposted_slips(&self) -> Vec<Slip>` (kind unshown, posted null); `mark_slip_posted(&self, id, at)`; `slips(&self) -> Vec<Slip>` newest first.

- [ ] **Step 1: Failing tests:** `slips_are_recorded_once` (second `record_slip` returns None), `slips_since_is_set_once`, `the_usage_report_carries_no_slip`.
- [ ] **Steps 2 to 5:** fail, implement, pass, commit `feat: keep slips in the activity store`.

### Task 5: Due slips

**Files:**
- Create: `crates/brain/src/slips.rs`
- Test: unit tests in `slips.rs`

**Interfaces:**
- Consumes: T1, T2, `room::seen_by`.
- Produces: `pub fn slips::due(vault, data, now: Timestamp, since: Timestamp) -> anyhow::Result<Vec<NewSlip>>`: posts by file-name time in `[max(since, now - 7 d), now - SLIP_AFTER]`, not copies; for each addressee with readers: `Unshown` when no candidate reader's seen set holds the ask in its room or any copy in the copy's room; `Unanswered` when shown, the ask is older than 12 h, and no post authored by the addressee (by `asks::name`) is in any room after it. Source `daemon`.

- [ ] **Step 1: Failing tests:** `an_ask_unshown_for_two_hours_is_a_slip` (fixture at 07:22:24 gives two Unshown for ana, at 07:22:22 gives one: the 05:21:06 ask only), `a_copy_seen_closes_the_ask`, `a_shown_ask_unanswered_for_twelve_hours_is_a_shadow_slip`, `an_answer_anywhere_closes_the_shadow`, `asks_older_than_since_are_left_out`.
- [ ] **Steps 2 to 5:** fail, implement, pass, commit `feat: find asks their addressee was never shown`.

### Task 6: The tick and the daemon

**Files:**
- Modify: `crates/brain/src/slips.rs`, `crates/brain/src/daemon.rs`, `crates/brain/src/config.rs` (`[rooms] slips: Option<String>`), `crates/brain/src/cli.rs` (hidden `brain slips tick [--now]` for tests and replay)
- Create: `crates/brain/tests/it/slips.rs` (added to `crates/brain/tests/it/main.rs`)
- Test: `crates/brain/tests/it/daemon.rs`

**Interfaces:**
- Produces: `pub fn slips::tick(dirs: &Dirs, now: Timestamp) -> anyhow::Result<usize>` (slips posted): `since = slips_since(now)`; record every due; for up to 10 unposted, skip if the slips room holds a post with `slip_of: <ask id>` naming `owes`, else post as author `brain` with frontmatter `slip_of`, `owes`, then `mark_slip_posted`. Slips room: `config.rooms.slips`, else the asker's home (`asks::readers(asker)` first room), else the ask's room. Text per spec section 4. Daemon: start `tick` on a thread every 10 minutes (`BRAIN_TEST_SLIPS_EVERY_MS` overrides), never two at once.
- `room::post` needs frontmatter beyond its fixed keys for `slip_of` and `copy_of`: add `extra: &[(&str, &str)]` to the internal writer shared by post, copy and slip, keeping `post`'s public signature from T3.

- [ ] **Step 1: Failing tests** (the new slips suite, the fixture written by the test):
  - `two_unshown_asks_raise_two_slips_after_two_hours`: copies delivered (T3), `brain slips tick --now 2026-12-06T12:10:00Z` posts two slips to the configured room, each naming ana and room-bo.
  - `a_slip_is_posted_once_across_two_ticks_and_a_crash`: tick twice: still two; then a row reset to `posted` null by SQL and a third tick: still two posts.
  - `asks_before_the_first_tick_are_never_raised`: first tick at 08:00 on the case with asks from 07:00: none raised; a later ask is.
  - `with_no_slips_room_a_slip_goes_to_the_askers_room`.
  - `at_most_ten_slips_a_tick`.
  - daemon: `the_daemon_raises_a_slip_on_its_own` with `BRAIN_TEST_SLIPS_EVERY_MS=200` (real clock, ask posted with `--now` 3 h back): a slip appears; give the bound for a loaded runner (a 3-core runner).
- [ ] **Steps 2 to 5:** fail, implement, pass, commit `feat: the daemon raises asks nobody was shown`.

### Task 7: Agents report slips; list and cases

**Files:**
- Modify: `crates/brain/src/mcp.rs` (`report_slip`, module doc), `crates/brain/src/cli.rs` (`brain slips`, `brain slips report`, `brain slips cases --into`), `crates/brain/src/slips.rs`, README.md, `docs/usage.md`, `docs/traces.md`, `ARCHITECTURE.md`
- Test: `crates/brain/tests/it/mcp.rs` (tools/list), the slips suite from Task 6

**Interfaces:**
- `report_slip` args `room`, `post`, `owes`, `what` (text args traced as length, `calls::counted`); description "Tell brain an ask slipped: a post for someone that was never seen or never answered. Recorded as a slip; no need to ask." Reply: "Recorded as slip <n>."
- `cases`: one JSON line per slip not already in the file by `<store>/<id>`, holding the spec section 6 fields.

- [ ] **Step 1: Failing tests:** `report_slip_records_and_lists`, `a_reported_slip_does_not_stop_the_daemons`, `slip_cases_into_a_file_add_each_once`, the tools/list test with `report_slip`, `the_readme_names_the_commands_the_cli_has` (README lists `brain slips` as planned).
- [ ] **Steps 2 to 5:** fail, implement, pass, commit `feat: report_slip and brain slips`.

### Task 8: Replay proof

**Files:**
- Create: `scripts/slips-replay.py`, `scripts/slips-replay.test.py`

**Interfaces:**
- `slips-replay.py [--binary B] [--rooms DIR --readers DIR --week]`: with no rooms, lays down the fixture in a scratch `HOME`, replays it on `--now` through `room post`, `room new` and `slips tick`, and checks each spec Proof bullet, exiting nonzero on any miss. With `--week`, copies the given rooms and reader files into the scratch home, replays the last 7 days' ticks, and prints counts (report only, never fails). Refuses a data folder under the real one.

- [ ] **Step 1: Failing test:** `slips-replay.test.py` runs the script against the built binary and expects exit 0 and the lines "copied 2", "slips 2"; a second case points `--readers` at the real data folder path and expects a refusal.
- [ ] **Steps 2 to 5:** fail, implement, pass, commit `test: replay an unshown ask end to end`.

## Review fold (cold plan review)

Each line overrides the task text above where they differ.

- B1: every slip test and the replay run a first `brain slips tick --now <before the asks>` so `slips_since` sits before them; `asks_before_the_first_tick_are_never_raised` keeps its own order.
- B2: modules live in `crates/brain/src/main.rs` (done for T1, T2).
- B3: T7 adds `brain slips` to `docs/commands.md`; the test is `the_docs_name_the_commands_the_cli_has` (cli.rs), plus README "planned".
- I1: no author scan (8,000 file reads a post is in the way). A 0.8.0 reader under a suffixed name is found once its process runs the new brain; until then a post to it is taken as today. Lock-only rooms order by the lock's modified time (done, `an_unstamped_reader_calls_its_last_locked_room_home`).
- I2: copies are left out of the index by a `Skip` reason in brain-note for a room post whose frontmatter holds `copy_of`; the key is one `pub const COPY_OF` in brain-note, read by brain and brain-index. `brain status` counts them under that reason. The search test first asserts the copy file exists.
- I3: T3 makes one internal writer `room::write(vault, room, author, now, text, title, extra: &[(&str, &str)])` used by post, copy and slip; `Message` gains `copy_of: Option<String>` and `slip_of: Option<String>`.
- I4: a copy is written only when the home folder is a directory at that moment; the race with a removal is accepted.
- I5: the watch takes `&dyn Clock` from the CLI (done).
- I6: the skip branch marks the row posted; a failed post is logged on stderr and the tick goes on; `[rooms] slips` is checked with `check_room` when config loads; the crash test's fourth tick asserts the row is marked.
- I7: one `Lock` on `data/slips.lock` held across a whole tick, CLI and daemon alike.
- I8: the watch test reads the stamp after "watching" and waits for it to move (done); the silent-reader test makes a `room new --now <5 h back>` read in another room first; T2 tests are unit tests in `asks.rs` (done), and T8 drives the CLI only.
- I9: add `a_reader_last_read_1h59_ago_gets_a_copy` and `a_reader_last_read_2h01_ago_is_gone`.
- I10: T8 takes `--cases <file>` too; `--week` reports "posted where the addressee does not read" apart from "never shown", report only.
- I11: T8 wires `scripts/slips-replay.test.py` into the CI job that runs the other `scripts/*.test.py`, and sets `HOME` and `BRAIN_HOME` to scratch.
- I12: `room_watch::keep` also keeps a post whose `asks::addressees` holds `asks::name(reader)`; test `a_named_watch_under_a_suffixed_name_keeps_a_post_for_it`.
- I13: docs that move add `docs/rooms.md`, `docs/install.md` (tool count), `docs/commands.md`, `docs/traces.md` (`room-readers/*.read` and `slips`), and the Windows dead-watch line in `docs/rooms.md`. ARCHITECTURE gets a short rooms paragraph under Processes.
- I14: a stamp failure never fails a read (done, `a_stamp_that_cannot_be_written_never_stops_a_read`).
- I15: T7 adds `report_slip` to the MCP flood test and the tools/list test.
- M10: the public fixture is hand-written with made-up names; real posts stay out of the repository.
- M11: a session id is a trailing word of 6 or more hex digits holding a digit (done, `facade` cases).
- M16: T4 tests go in `crates/brain-index/tests/it/activity.rs`; src test fixtures write through `brain_platform::fs`.
- M2, M7: the migration is added to `MIGRATIONS`; the slip thread gets owned `PathBuf`s as `recheck` does.
