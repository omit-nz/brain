# Stage A storage fold Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A build of main starts on the data folder of 0.6.0, 0.8.0 or 0.9.0, folds its records into `brain.db` and `cache.db` without losing a row, and can be taken back to the old release by written steps.

**Architecture:** The runtime moves to the two new files first and the fold is written and tested as plain functions, all behind the refusal `upgrade::ready_with` already raises for a folder that still holds `store.db`. The last pull request is the only one that replaces the refusal with the fold, so no earlier build of main can start an existing install on half of it.

**Tech Stack:** Rust, rusqlite, `brain-index` (`upgrade.rs`, `db.rs`, `scrub.rs`, `copies.rs`), `brain-hours`, `brain-reflex`, `brain` daemon and CLI.

**Spec:** `docs/omit/specs/2026-12-11-storage-consolidation-design.md`

## Global Constraints

- "Stage A (`brain.db` fold, gated on `!brain.made.exists()`" and the rest of Ruling 6 (spec:132 to 158) hold as written, with the two additions under Decisions. Guard: the crash tests of Tasks 4 and 5.
- No original legacy file is written before `brain.db` is sealed and verified. Guard: test: `a_fold_cut_anywhere_leaves_the_old_files_byte_for_byte` (Task 4).
- Every legacy table's rows arrive: row counts and a per table content hash match, else nothing is renamed. Guard: test: `a_row_that_differs_stops_the_fold` (Task 4).
- Store migrations only add. Guard: the existing `store_migrations_only_add` and `new_namespaces_keep_the_tables_they_take` in `crates/brain-repo-rules/tests/rules.rs`.
- A writer lock holder alone folds, and no non writer ever creates `brain.db` or `cache.db`. Guard: test: `a_reader_before_brain_made_creates_nothing` (Task 2).

Codebase care:
- layering: `ARCHITECTURE.md`; `brain-index` never imports the SQL of `brain-hours` or `brain-reflex`, they arrive as `ExtraFold` from `brain`.
- patterns: files are built under `files::building` and put in place by `db::seal`; interruptions are tested with `abort_at` and a child process, as `crates/brain-index/tests/it/upgrade.rs` does.
- invariants: a delete or a left out folder never comes back through a copy, archive or restore. Prevents: private text returning. Binds: T3, T5, T6. A cut run is finished by the next one. Prevents: a half folded install. Binds: T4, T5, T7.
- docs that move: `ARCHITECTURE.md`, `docs/sessions.md`, `docs/traces.md`, `docs/usage.md` (Task 7).

## Decisions

1. No revert of the notes record move (#150). Fixes for other things can be released from the last tag, and reverting then landing it again doubles the review of the same code. Main stays unreleasable until Task 7 merges.
2. The narrow save pass's two indexes and its `records()` `ORDER BY rowid` go into Task 1 (they are Task 1 of the narrow pass plan in pull request #172, which drops it). `brain.db.building` runs every store migration before rows are copied, so nobody migrates a second time. The frozen legacy step lists stay as released.
3. A `brain.db` with no `brain.made` beside a real legacy truth file is cleared and folded again. Today `ready_with` would adopt it and write `brain.made`, and whatever the old release recorded after a crash would be silently ignored.
4. A legacy name is never absent once its archive step starts: checkpoint the original, hard link it into `legacy-pre-brain-db/`, then rename the built stub over the original name. Copy folders and markers move first, so an old binary cannot restore a stale copy. A checkpoint refused by an open handle leaves that file for the next start.
5. No free space check. A fold that cannot write fails, removes its own partial files and leaves the old files as they were.

## Way back, at every crash step

"Old files" are `store.db`, `hours.db`, `transcripts.db`, `activity.db`, `verdicts.db` and `index-2.db` with their copy folders and markers. "New files" are `brain.db`, `brain.made`, `cache.db` and `brain-copies/`.

| Cut after | On disk | The new release's next start | Going back to the old release |
|---|---|---|---|
| nothing, or the snapshots | old files untouched, `*.upgrading` | snapshots cleared, redone | install it; it ignores the leftovers |
| `brain.db.building` part filled | old files untouched | `.building` cleared, redone | the same |
| `brain.db` renamed, no `brain.made` | old files untouched, `brain.db` | folded again (decision 3) | the same |
| `brain.made`, in or before Stage B | old files untouched | Stage B; Stage A never again | move the new files aside first |
| `legacy_folded`, part archived | each name is the original or a stub | the archive finishes | delete stubs, move the real files and markers back, move the new files aside |
| archive complete | stubs, `legacy-pre-brain-db/` | normal | the same |

Nothing recorded before the upgrade is lost at any step (a delete asked for afterwards is applied to the archive too, by the spec's ruling 1). Note files are never written. What going back does lose is what the new release recorded after the upgrade: it stays in the set aside `brain.db`, which the old release cannot read. Forgetting to move the new files aside would make a later upgrade skip the old release's newer records; Task 7 makes a start that finds a real `store.db` beside `brain.made` with no stub ever written say so instead.

## Review Focus

- A 0.9.0 MCP server or daemon still running through the update writes to `store.db` after the fold: the stub refuses it, or on Windows the file is archived `.post-<timestamp>` and `status` names it (Task 5).
- The disk fills during the fold: partial files go, old files are unchanged, the next start tries again (Task 4).
- A session deleted between `brain.made` and Stage B must not reappear (Task 5).
- A legacy file that is corrupt with no copy is set aside with a notice and the rest still folds (Task 4).
- A 0.6.0 folder with `index.db` and `activity.db` but no `store.db`: the truth files still fold (Task 4).

## Second executor

none

## Not Built

- A command that undoes the upgrade: written steps first (question 2 for Robin).
- A free space check: decision 5.

## Live check

- Rehearsal on a scratch copy of a large real data folder: hashes equal, `scripts/eval-search.py --check-ranking-parity` N of N, p99 search lock wait under 50 ms during a pass, and the written way back walked end to end. Owner: the lane running Task 7.

## Handoffs

- The narrow pass lane: its Task 1 moved here (decision 2).

## Library contract

none

---

### Task 1: Every namespace present, with the narrow pass's indexes (PR 1)

**Files:**
- Create: `crates/brain-index/migrations/store/0004_narrow_indexes.sql`, `crates/brain-index/tests/fixtures/store/4.sql`
- Modify: `crates/brain-index/src/store.rs`, `crates/brain-index/src/reindex.rs`, `crates/brain/src/daemon.rs`
- Test: `crates/brain-index/tests/it/store.rs`, `crates/brain-index/tests/it/upgrade.rs`

**Interfaces:**
- Produces: `writer_index` calls `upgrade::ready_with` with `brain_hours::BRAIN_HOURS_MIGRATIONS` as an extra brain fold and `brain_reflex::CACHE_VERDICTS_MIGRATIONS` as an extra cache fold. `brain-serve` keeps `upgrade::ready`.

- [ ] Write `records_come_in_rowid_order` and `a_writer_start_has_every_namespace` (a fresh `writer_index` leaves `schema_migrations` with `store`, `sessions`, `activity`, `hours` in `brain.db` and `index`, `sessions_cache`, `verdicts` in `cache.db`). Run, see them fail.
- [ ] Add the migration (the two partial indexes of the narrow pass plan's Task 1), `ORDER BY rowid` on `records()`, the fixture and the extras. Run `scripts/test.sh`. Commit.

### Task 2: Activity, verdicts and hours read and write the new files (PR 2)

**Files:**
- Modify: `crates/brain-index/src/activity.rs`, `crates/brain/src/usage.rs`, `crates/brain/src/cli.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/slips.rs`, `crates/brain/src/daemon.rs`, `crates/brain-hours/src/store.rs`, `crates/brain/src/hours_cmd.rs`, `crates/brain-reflex/src/store.rs`, `crates/brain-reflex/src/lib.rs`
- Test: `crates/brain-index/tests/it/activity.rs`, `crates/brain-hours/src/store.rs` tests

**Interfaces:**
- Produces: `Activity::open(data: &Path)` opens `brain.db` without creating it (`db::open_current`, `SyncMode::Normal`) and returns `store::Updating` with no `brain.made`; `Hours::open(data)` does the same on `brain.db` at `SyncMode::Full`; `Verdicts` opens `cache.db`.

- [ ] Tests: `a_reader_before_brain_made_creates_nothing` (activity, hours, verdicts each), `a_placement_write_counts_the_directory_once` (the seven dropped triggers' rules, one case each, including an `INSERT OR IGNORE` that changes nothing and `contact_add`, which never counts). See them fail.
- [ ] Move the openers; count `directory_version` in the five writer methods, one transaction each; delete the separate `hours-copies/` path once `brain-copies/` carries the tables. Run `scripts/test.sh`. Commit.

### Task 3: Sessions read and write the new files, with the fence mirror (PR 3)

**Files:**
- Modify: `crates/brain-index/src/sessions.rs`, `crates/brain/src/sessions/mod.rs`, `crates/brain/src/mcp.rs`, `crates/brain-index/src/scrub.rs`
- Test: `crates/brain-index/tests/it/sessions.rs`

**Interfaces:**
- Produces: the switch, pause, skips, tombstones and buried files in `brain.db`; words in `cache.db`; `fence_mirror_complete` in `cache.db` cleared before and set after every fence commit (spec Ruling 4.3); `reset` as spec Ruling 7.2.

- [ ] Tests: `a_delete_leaves_no_byte_in_cache_brain_or_copies`, `a_crash_between_the_fence_commit_and_the_mirror_leaves_it_incomplete`, `reset_keeps_what_was_deleted`, `hours_never_switches_sessions_on`. See them fail.
- [ ] Move the store, commit order as the spec's. Run `scripts/test.sh`. Commit.

### Task 4: Stage A, the truth fold, as functions nothing calls (PR 4)

**Files:**
- Create: `crates/brain-index/src/fold.rs`, `crates/brain-index/tests/it/fold.rs`
- Modify: `crates/brain-index/src/lib.rs`, `crates/brain-index/src/db.rs`, `crates/brain-index/tests/it/main.rs`

**Interfaces:**
- Produces: `pub fn fold::truth(data: &Path, now: Timestamp, brain: &[&db::Migrations], extra: &[Legacy<'_>]) -> anyhow::Result<bool>`, where `Legacy` names a legacy file, its frozen step list and its old to new table pairs (the pairs in `TAKEN`); `true` when it folded. It does nothing when `brain.made` exists or no legacy truth file is real.

- [ ] Tests, red first: `a_fold_carries_every_row_of_every_table` (a folder made with every legacy step list and rows in each table, including uncommitted-checkpoint WAL rows), `a_row_that_differs_stops_the_fold`, `a_fold_cut_anywhere_leaves_the_old_files_byte_for_byte` (child process, `abort_at` at `brain-built` and `brain-sealed-before-made`), `a_made_less_brain_db_is_folded_again`, `a_full_disk_leaves_only_the_old_files` (a trigger or read only directory makes a write fail), `a_corrupt_optional_file_is_set_aside`.
- [ ] Implement: snapshot each real legacy file with `db::vacuum_into` to `<name>.upgrading` from a read connection, migrate the snapshot with its frozen list, build `brain.db.building`, `ATTACH` and `INSERT` table by table, compare counts and a SHA-256 over the rows in primary key order with each value type tagged, `db::seal`, write `brain.made`, remove snapshots. Run `scripts/test.sh`. Commit.

### Task 5: Stage B, the archive, the stubs (PR 5)

**Files:**
- Modify: `crates/brain-index/src/fold.rs`, `crates/brain-index/src/scrub.rs`, `crates/brain-index/src/upgrade.rs`
- Test: `crates/brain-index/tests/it/fold.rs`

**Interfaces:**
- Produces: `pub fn fold::cache(...)` (spec Ruling 6, Stage B: apply the current tombstones and skips to the sessions snapshot, carry vectors, verify, set `index_ready`, seal, set `legacy_folded`, then `copy_today`) and `pub fn fold::archive(data: &Path) -> anyhow::Result<()>` (decision 4).

- [ ] Tests: `a_session_deleted_before_stage_b_is_not_folded`, `every_archive_step_cut_leaves_each_name_original_or_stub` (an `abort_at` after each link and each rename), `an_old_release_refuses_every_stub` (meta `schema_version` 999, no `schema_migrations` afterwards), `a_delete_reaches_the_archive_byte_for_byte`, `vectors_are_kept_not_made_again`. See them fail.
- [ ] Implement; `abort_at` names as spec Proof 1. Run `scripts/test.sh`. Commit.

### Task 6: Restore keeps the fences and fails closed (PR 6)

**Files:**
- Modify: `crates/brain-index/src/store.rs`, `crates/brain-index/src/copies.rs`, `crates/brain-index/src/upgrade.rs`
- Test: `crates/brain-index/tests/it/store.rs`

**Interfaces:**
- Produces: `store::restore_with` unions fences from the set aside `brain.db.unreadable-<sec>` and from a complete mirror (spec Ruling 6.4); with neither, pauses sessions and blocks new person facts until acknowledged.

- [ ] Tests: one per source (set aside only, mirror only, both, neither), `people_parents_come_before_their_facts`. See them fail.
- [ ] Implement. Run `scripts/test.sh`. Commit.

### Task 7: The refusal goes, with the proofs and the way back (PR 7)

**Files:**
- Modify: `crates/brain-index/src/upgrade.rs`, `.github/workflows/ci.yml`, `scripts/upgrade-check.sh`, `scripts/eval-search.py`, `crates/brain-repo-rules/tests/rules.rs`, `ARCHITECTURE.md`, `docs/sessions.md`, `docs/traces.md`, `docs/usage.md`
- Create: `docs/going-back.md`

**Interfaces:**
- Consumes: `fold::truth`, `fold::cache`, `fold::archive`.

- [ ] Wire `ready_with` in the spec's order (0.6.0 `index.db` first, then restore of a lost legacy store, then `truth`, `cache`, `archive`); the refusal goes. Tests: `a_folder_of_each_release_upgrades` (0.6.0 written by the existing `old_brain` helper; 0.8.0 and 0.9.0 made by their released binaries, as `scripts/upgrade-check.sh` does), `a_start_after_going_back_says_what_to_move_aside`.
- [ ] `upgrade-check.sh` runs on every pull request against 0.8.0 and 0.9.0 and compares search, rooms, hours and sessions counts before and after.
- [ ] The database ceiling rule (spec Ruling 8), the parity flag, the docs of Ruling 9, and `docs/going-back.md`: quit AI sessions and the background service; delete the stubs; move the files and folders in `legacy-pre-brain-db/` back; move the new files aside; install the old release. Rehearse it on a copy. Run `scripts/test.sh`. Commit.

## Questions for Robin (with the go)

1. Going back loses what the new release recorded after the upgrade. Accept?
2. Written steps, or one command in the new release that does the moves before the older one is installed?
