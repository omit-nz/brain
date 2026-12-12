# Stage A storage fold Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A build of main starts on the data folder of 0.6.0, 0.8.0 or 0.9.0, folds its records into `brain.db` and `cache.db` without losing a row, and can be taken back.

**Architecture:** The runtime moves to the two new files first and the fold is written and tested as plain functions, all behind the refusal. The last pull request is the only one that replaces the refusal with the fold. A legacy file is folded from under a write lock held from its snapshot until it is rewritten, in one transaction of its own, into a stub that refuses every release.

**Tech Stack:** Rust, rusqlite, `brain-index` (`upgrade.rs`, `db.rs`, `scrub.rs`, `copies.rs`), `brain-hours`, `brain-reflex`, `brain` daemon and CLI.

**Spec:** `docs/omit/specs/2026-12-11-storage-consolidation-design.md`

## Global Constraints

- Ruling 6 (spec:132 to 158) holds except where Decisions below change it, above all its "Once `brain.made` exists, `upgrade::ready_with` **never** runs Stage A" (decision 4). Guard: the crash, restore and mixed version tests of Tasks 4 to 7.
- No original legacy file changes before its archive copy and `brain.db` are written and verified. Guard: test: `a_fold_cut_anywhere_leaves_each_file_original_or_stub_with_its_copy` (Task 5).
- Every legacy table's rows arrive: row counts and a per table content hash match, else nothing changes. `meta.schema_version` is left out and `settings.directory_version` is replaced, not inserted twice. Guard: test: `a_row_that_differs_stops_the_fold` (Task 4).
- No write by a still running old release is lost without a word. Guard: test: `an_old_connection_held_open_cannot_write_after_the_stub` (Task 5) and the mixed version run (Task 7).
- Store migrations only add. Guard: the existing `store_migrations_only_add` and `new_namespaces_keep_the_tables_they_take` in `crates/brain-repo-rules/tests/rules.rs`.
- A writer lock holder alone folds, and no non writer ever creates `brain.db` or `cache.db`. Guard: test: `a_reader_before_brain_made_creates_nothing` (Task 2).

Codebase care:
- layering: `ARCHITECTURE.md`; `brain-index` never imports the SQL of `brain-hours` or `brain-reflex`, they arrive as `ExtraFold` from `brain`.
- patterns: files are built under `files::building` and put in place by `db::seal`; interruptions are tested with `abort_at` and a child process, as `crates/brain-index/tests/it/upgrade.rs` does.
- invariants: a delete or a left out folder never comes back through a copy, archive or restore. Prevents: private text returning. Binds: T2, T3, T5, T6. A cut run is finished by the next one. Prevents: a half folded install. Binds: T4, T5, T7.
- docs that move: `ARCHITECTURE.md`, `docs/sessions.md`, `docs/traces.md`, `docs/usage.md` (Task 7).

## Decisions

1. No revert of the notes record move (#150). Other fixes can be released from the last tag.
2. The narrow save pass's two indexes and its `records()` `ORDER BY rowid` go into Task 1 (Task 1 of the narrow pass plan, pull request #172, which drops it). `brain.db` runs every store migration before rows are copied, so nobody migrates twice.
3. **Stubs are written in place, not renamed over (changes spec Ruling 6.3).** On the connection that will hold a legacy file, set `secure_delete = ON` and `foreign_keys = OFF` first (inside a transaction SQLite ignores the second), then take `BEGIN IMMEDIATE`. The fold takes every real truth file's lock before it copies any, so a busy one leaves no copy behind (busy: change nothing, try the next start); a cache file is locked, copied and stubbed one at a time. Copy each file with `db::vacuum_into` from a second connection into `legacy-pre-brain-db/` as `<name>.<n>`, `n` one past the highest there, and verify the copy. An attempt that fails (a full disk, a failed check) removes the copies it wrote of files it did not stub. No copy is ever overwritten, and **the newest copy of a name is the one the fold, Stage B and the way back read**. A rebuilt `index-2.db` met once `legacy_folded` is set is removed, not copied: it holds note text. Only after `brain.db` holds the rows and is verified, in the holding transaction, drop the original's views, then its virtual tables, then the rest, listed again and leaving SQLite's own tables, and create `meta(schema_version = '999')` with triggers that refuse insert, update and delete. Then, outside any transaction, `VACUUM` and `wal_checkpoint(TRUNCATE)`: a dropped table otherwise leaves the file at its full size. Both are best effort and never undo or block the fold; every writer start repeats them on a stub over 64 KiB or with a non empty `-wal`. In a folder that had any legacy file, a legacy name with no file gets a stub too, built aside, checkpointed and put in place with `brain_platform::fs::create_new`, which never replaces, so a running old release cannot create one; a fresh install gets none. No name that was there is ever absent, an open old connection finds its tables gone and its writes refused, and Windows needs no rename over an open file. Each writer start first removes `*.upgrading*` and `*.tmp.*` in the data folder and the archive: a cut copy holds session text.
4. **One rule decides what folds (changes spec Ruling 6.1, 6.2 and the `.building` step).** A legacy name is *real* when it is a database with at least one table and a `meta.schema_version` other than 999; a 0 byte or table-less file counts as absent. The fold is **one transaction on `brain.db`** (a copy is kept first as `brain.db.v<n>`, which the scrub covers), and it writes a `meta` row `folded:<name>` for all four truth names, read or not, as does whatever makes `brain.db` where no legacy name is real or stubbed. So a file an old release later makes for a name that had none is never folded over the new record. It reads a real file unless `brain.made` exists **and** that row is there; it reads a stub's newest copy only when the row is not there (`brain.db` was lost). Each name read replaces its namespace's tables and is verified inside the transaction; a namespace with no source is left as it is (the store a 0.6.0 `index.db` or a main build made is never rebuilt from nothing). `brain.made` only says the doors may write: it is written after the last stub, and neither `build_store` nor the marker repair at `upgrade.rs:143` writes it, nor `legacy_folded`, while a real legacy file exists. A real file whose row is there once `brain.made` exists (an old release was run after going back) is never folded: it is copied into the archive, stubbed and named in a notice. **Fences are never replaced:** in the fold each namespace is replaced and verified first, then the union of spec Ruling 6.4, hours off included, is applied (`meta` is merged by key, so earlier `folded:` rows stay); a real file that is not folded is unioned under the lock it is stubbed with, so a delete or a left out folder survives going back and coming forward. **Coming back fails closed:** a fold that reads a stub's copy (`brain.db` was lost) or finds a `brain.db.unreadable-<sec>` ends, in the same transaction, with the restore step of spec Ruling 6.4 (sharing cleared, `restored.gap`, the mirror and the set aside file unioned, and Task 6's pause when neither is complete), and a real legacy file met once `brain.made` exists clears sharing too, committed before the file is stubbed. A folder a build of main made already has `legacy_folded`, so its session words and verdicts stay in the archive: developer installs only, accepted.
5. Cache files (`index-2.db`, `verdicts.db`, and the words of `transcripts.db`) are copied and stubbed as above by `fold::retire`, read in Stage B from the copies, and every `index-2.db` copy is removed once `cache.db` is verified (spec Ruling 1). Stage B carries an existing `cache.db`'s own rows.
6. No free space check before the fold. A fold that cannot write fails, removes its own partial files and copies, and leaves every file it has not stubbed as it was. Peak extra disk is reached while the old search index is stubbed and `cache.db` is built beside its copy: from file sizes a build of main made, plus 1,536 bytes of vector per note, about 200 MB at 31,000 notes and 2 GB at 312,000 (computed, not measured as a run; Task 7 measures it). What stays on disk is the archive of the truth files. While a fold has not finished, `brain status`, the session start brief and the tool replies that say brain is updating add: the upgrade could not finish, why, that nothing was lost, and that it needs about twice the size of the old files free (about 240 MB at 31,000 notes, 2.4 GB at 312,000). The reason is kept in `upgrade.failed` in the data folder, removed by a start that finishes; if even that cannot be written, the line is said without a reason. The daemon updates itself before it folds, so a fixed release can still arrive at an install whose fold fails.

## Way back, at every crash step

"Old files" are `store.db`, `hours.db`, `transcripts.db`, `activity.db`, `verdicts.db` and `index-2.db` with their copy folders and markers.

| Cut after | On disk | The new release's next start | Going back |
|---|---|---|---|
| nothing, or archive copies | old files untouched | copies made again | old files as they were |
| the fold transaction, no stub | old files untouched; `brain.db` whole or as before | folded again, no `brain.made` yet | the same |
| some stubs, no `brain.made` | each name is its original or a stub | real files folded again, stubbed names already in `brain.db`, rest stubbed | keep each original; over each stub that has an archive copy, copy its newest one; delete every other stub; remove the `-wal` and `-shm` of both |
| `brain.made`, in or before Stage B | stubs, copies | Stage B | the same as above |
| done | stubs, copies | normal | the same |

At every step each legacy name holds its original, a stub whose newest full copy is in `legacy-pre-brain-db/`, or a stub with nothing to restore (a name that had no file, and `index-2.db` once `cache.db` is built: delete it and the old release builds its index again). Nothing recorded before the upgrade is lost (a delete asked for later is applied to the copies too, by the spec's ruling 1). Note files are never written. What going back does lose: everything the new release recorded after the upgrade, including withdrawals (a deleted session, a left out folder, sharing off, sessions off, hours off, a declined person): the old files hold them as they were before. It all stays in `brain.db`, which the old release cannot read.

**Going back is not only reinstalling.** First quit every AI session, then stop the new release's background service and keep it from starting at login (`brain stop` on macOS; elsewhere end `brain daemon` and remove its login entry) and close its hooks and MCP entries, so nothing writes while files are copied back. Copy `store-copies/`, `hours-copies/`, `store.made` and `hours.made` back from `legacy-pre-brain-db/` too, the newest of each, so the old release keeps its daily copies. 0.8.0 and 0.9.0 update themselves on the daemon's first turn, so an installed old release is brought forward again at once. The written steps run the old binary from outside `brain-current`, which never updates; the normal way out of a bad release stays releasing forward, as `docs/release.md` says.

**Coming forward again.** Left alone, what the old release wrote is archived, only its fences are taken and sharing is switched off. To fold it, before the new release first starts: rename `brain.db` to `brain.db.unreadable-<sec>` with its `-wal` and `-shm`, delete `brain.made` and `cache.db` (with its `-wal` and `-shm`), and move `brain-copies/` into `legacy-pre-brain-db/`, where later deletes still reach it. Records only the new release could hold then leave the live brain.

## Review Focus

- A 0.9.0 MCP server or daemon still running through the update writes, or creates a missing `hours.db` by listing clients, after the fold: it gets a refusal, never a silent row or a new file (Task 5).
- The disk fills during the fold: partial files go, old files are unchanged, the daemon still updates itself (Task 4, Task 7).
- A legacy file corrupt with no copy is set aside with a notice and the rest folds (Task 4).
- A lost `hours.db` or `store.db` with copies is restored before it is folded (Task 7).
- A 0.6.0 folder with `index.db` and `activity.db` and no `store.db` keeps its usage history (Task 4).

## Second executor

none

## Not Built

- A command that undoes the upgrade: written steps first (question 2).
- A free space check: decision 6.

## Live check

- Rehearsal on a scratch copy of a large real data folder: hashes equal, `scripts/eval-search.py --check-ranking-parity` N of N, p99 search lock wait under 50 ms during a pass, and the written way back walked end to end. Owner: the lane running Task 7.
- The stub and the write lock on Windows with a 0.9.0 process open: the mixed version run of Task 7 on the Windows runner.

## Handoffs

- The narrow pass lane: its Task 1 moved here (decision 2).
- Pull request #159 (due and written_since indexes, `notes_review` and `notes_said`): they stay out of the migrations, as its repo rule holds. The fold replaces rows and never drops a store table, and Task 7 keeps its index build in `ready_with` after `brain.made`. Whichever merges second merges main in.

## Library contract

none

---

### Task 1: Every namespace present, with the narrow pass's indexes (PR 1)

**Files:**
- Create: `crates/brain-index/migrations/store/0004_narrow_indexes.sql`, `crates/brain-index/tests/fixtures/store/4.sql`
- Modify: `crates/brain-index/src/store.rs`, `crates/brain-index/src/reindex.rs`, `crates/brain/src/daemon.rs`
- Test: `crates/brain-index/tests/it/store.rs`, `crates/brain-index/tests/it/upgrade.rs`

**Interfaces:**
- Produces: `writer_index` calls `upgrade::ready_with` with `brain_hours::BRAIN_HOURS_MIGRATIONS` as an extra brain fold and `brain_reflex::CACHE_VERDICTS_MIGRATIONS` as an extra cache fold.

- [ ] Write `a_writer_start_has_every_namespace` (`store`, `sessions`, `activity`, `hours` in `brain.db`; `index`, `sessions_cache`, `verdicts` in `cache.db`). Run, see it fail.
- [ ] Add the migration (`CREATE INDEX notes_here_path ON notes(source, here, path COLLATE NOCASE); CREATE INDEX notes_file ON notes(source, file_id) WHERE file_id IS NOT NULL;`), `ORDER BY rowid` on `records()` with `records_come_in_rowid_order` (red once the path index exists and the order clause is removed), the fixture and the extras. Run `scripts/test.sh`. Commit.

### Task 2: Activity, verdicts and hours read and write the new files (PR 2)

**Files:**
- Modify: `crates/brain-index/src/activity.rs`, `crates/brain-index/src/scrub.rs`, `crates/brain/src/usage.rs`, `crates/brain/src/cli.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/slips.rs`, `crates/brain/src/daemon.rs`, `crates/brain-hours/src/store.rs`, `crates/brain/src/hours_cmd.rs`, `crates/brain/src/clients_cmd.rs`, `crates/brain-reflex/src/store.rs`, `crates/brain-reflex/src/fire.rs`, `crates/brain-reflex/src/lib.rs`
- Test: `crates/brain-index/tests/it/activity.rs`, `crates/brain-hours/src/store.rs` tests, `crates/brain-reflex/src/store.rs` tests, `crates/brain/tests/it/vault.rs`

**Interfaces:**
- Produces: `Activity::open(data: &Path)` opens `brain.db` without creating it (`db::open_current`, `db::Durability::Normal`, busy timeout) and returns `store::Updating` with no `brain.made`; `Hours::open(data)` does the same at `Durability::Full`; `Verdicts` opens `cache.db`.

- [ ] Tests: `a_reader_before_brain_made_creates_nothing` (each of the three), `a_placement_write_counts_the_directory_once` (the seven dropped triggers, an `INSERT OR IGNORE` that changes nothing, `contact_add`, and `clients import-old`, whose writes already run inside a transaction, so the count uses a savepoint), `removing_a_client_leaves_no_byte_in_brain_copies_or_the_archive`, `hours_off_stays_off_in_brain_copies`. See them fail.
- [ ] Test `a_rebuilt_cache_keeps_the_verdicts` (through `brain index`: a `cache.db` holding rows in all four `reflex_*` tables, labels on a verdict and a pick, and no `index_ready`; every column compared by SQL, and a purged top id is not handed out again; an old `cache.db` with no `reflex_*` tables still starts). See it fail, then give `writer_index`'s verdicts `ExtraFold` its carry (spec: `reflex_*` rows survive a `cache.db` rebuild).
- [ ] Move the openers; move the `hours-copies/` scrubs of `client_remove` and switching off onto `brain-copies/` and the archive. Run `scripts/test.sh`. Commit.

### Task 3: Sessions read and write the new files, with the fence mirror (PR 3)

**Files:**
- Modify: `crates/brain-index/src/sessions.rs`, `crates/brain/src/sessions/mod.rs`, `crates/brain/src/mcp.rs`, `crates/brain-index/src/scrub.rs`, `crates/brain-index/src/people/consent.rs`, `crates/brain-index/src/upgrade.rs`
- Test: `crates/brain-index/tests/it/sessions.rs`

**Interfaces:**
- Produces: the switch, pause, skips, tombstones and buried files in `brain.db`; words in `cache.db`; `fence_mirror_complete` cleared before and set after every fence commit, declined people included, and reconciled at each start and pass (spec Rulings 1 and 4.3); `reset` as spec Ruling 7.2.

- [ ] Tests: `a_delete_leaves_no_byte_in_cache_brain_or_copies` (set aside transcript files too), `a_crash_between_the_fence_commit_and_the_mirror_leaves_it_incomplete`, `a_decline_reaches_the_mirror`, `reset_keeps_what_was_deleted`, `hours_never_switches_sessions_on`, `a_rebuilt_cache_keeps_the_sessions_and_nothing_deleted` (the old `cache.db` still holds rows that `brain.db` fences by a record, a session and a days tombstone and by a skipped folder, the fences written straight to `brain.db`: none of their exchanges, FTS hits or titles come through; a kept exchange does, with its FTS hit, records, seen, title and read; the fence mirror is complete; an old `cache.db` with no `session_*` tables still starts; `upgrade::build_index` carries them, as it does vectors). See them fail.
- [ ] Move the store, commit order as the spec's. Run `scripts/test.sh`. Commit.

### Task 4: Stage A, the truth fold, as functions nothing calls yet (PR 4)

**Files:**
- Create: `crates/brain-index/src/fold.rs`, `crates/brain-index/tests/it/fold.rs`
- Modify: `crates/brain-index/src/lib.rs`, `crates/brain-index/src/db.rs`, `crates/brain-index/src/store.rs`, `crates/brain-index/src/upgrade.rs`, `crates/brain-index/src/scrub.rs`, `crates/brain-index/tests/it/main.rs`, `crates/brain-index/tests/it/upgrade.rs`, `crates/brain/src/daemon.rs` (their `ExtraFold` literals)

**Interfaces:**
- Produces: `ExtraFold` gains `legacy: Option<Legacy<'a>>`; `Legacy { file, steps: &'a db::Migrations<'a>, copies, made, tables: &'a [(&str, &str)] }` (old and new table names, the pairs in `TAKEN`), and every existing `ExtraFold` literal gains the field; `LEGACY_STORE_MIGRATIONS` is the first three steps of `store::MIGRATIONS`, not a second `include_str!`. `fold::truth(data: &Path, now: Timestamp, brain: &[&db::Migrations], legacy: &[Legacy<'_>]) -> anyhow::Result<fold::Held>`, where `Held` names what was read and keeps each real source's write lock, taken on a connection with the pragmas of decision 3, for Task 5; it is empty when there is nothing to fold. The fence union lives here and Task 6 calls it.

- [ ] Tests, red first: `a_fold_carries_every_row_of_every_table` (every legacy step list, rows in each table, uncheckpointed WAL rows), `a_row_that_differs_stops_the_fold`, `a_busy_legacy_file_folds_nothing` (the third file busy: no numbered copy of the first two), `a_cut_fold_is_done_again` (child process, `abort_at` at `fold-before-commit` and `fold-committed`), `a_full_disk_leaves_only_the_old_files` (no numbered copy of the failed attempt left), `a_corrupt_optional_file_is_set_aside`, `a_06_folder_keeps_its_store_and_activity`, `a_later_copy_never_overwrites_an_earlier_one`, `the_newest_copy_is_the_one_that_was_folded` (copy, write to the source, copy again, cut, resume: the later row is in `brain.db` and in the newest copy), `a_file_an_old_release_makes_for_an_absent_name_is_not_folded` (a fresh install and an upgraded one), `a_main_build_folder_folds_its_hours_and_sessions` (`brain.made` there, no `folded:` row), `a_lost_brain_db_is_folded_from_the_newest_copies_as_a_restore` (sharing off, the gap open, `paused` written with no complete fence source; Task 6 adds the notice and the refusal of facts), `an_empty_file_is_not_folded`, `fences_from_both_sides_survive_a_round_trip`.
- [ ] Implement decision 3's copy and decision 4's rule: a copy is migrated by its frozen list in a temporary `*.upgrading` file (the scrub covers it, and it and any `.upgrading.v*` are removed before the fold ends), attached and inserted inside the one transaction; counts and a SHA-256 over rows in primary key order, each value type tagged. Run `scripts/test.sh`. Commit.

### Task 5: The stubs and Stage B (PR 5)

**Files:**
- Modify: `crates/brain-index/src/fold.rs`, `crates/brain-index/src/scrub.rs`, `crates/brain-index/src/upgrade.rs`
- Test: `crates/brain-index/tests/it/fold.rs`

**Interfaces:**
- Produces: `fold::retire(data: &Path, held: fold::Held, now: Timestamp) -> anyhow::Result<bool>`, run at every writer start (decision 3): stubs the held files, then every other legacy name not yet a stub (cache files are locked, copied and stubbed here; with no `brain.made`, a real truth file that is not in `held` (an old release made it after `truth` ran) is left for the next start's fold and `retire` returns false), moves copy folders and markers after the stubs (under a new numbered name where the archive already holds one), and vacuums and checkpoints every stub that needs it; and `fold::cache(data: &Path, vault: &Vault, now: Timestamp, extra: &[ExtraFold<'_>]) -> anyhow::Result<()>` (spec Ruling 6 Stage B: current tombstones and skips applied to the sessions copy first, vectors carried, verified, complete fence mirror, `index_ready`, sealed, `legacy_folded`, every `index-2.db` copy removed, `copy_today`). Nothing calls them before Task 7.

- [ ] Tests: `a_fold_cut_anywhere_leaves_each_file_original_or_stub_with_its_copy` (an `abort_at` before and after each file's commit), `an_old_connection_held_open_cannot_write_after_the_stub`, `an_absent_name_gets_a_stub`, `a_stub_of_a_file_with_foreign_keys_and_full_text_is_written` (released schemas with rows in every table), `a_stub_is_under_64_kib` (from a source of a few megabytes), `a_second_trip_forward_keeps_both_copy_folders`, `a_vacuum_that_fails_leaves_the_fold_done_and_is_repeated`, `a_stub_that_fails_leaves_the_copy_folders_where_they_were`, `a_stub_and_its_wal_hold_no_byte_of_the_old_text`, `a_file_real_again_after_brain_made_is_copied_stubbed_and_named`, `an_old_release_refuses_every_stub` (`open`, `open_current`, `attach`), `a_delete_reaches_the_copies_byte_for_byte`, `a_session_deleted_before_stage_b_is_not_folded`, `vectors_are_kept_not_made_again`. Also `a_busy_checkpoint_is_repeated_at_the_next_start` (a second reader held across the stub, dropped, started again, then the raw bytes), `a_fresh_install_gets_no_stub`, `the_index_2_copy_goes_once_cache_db_is_sealed`, `a_planted_tmp_or_upgrading_file_is_removed`, `a_second_trip_back_gets_what_the_old_release_wrote`, `an_old_release_run_after_the_upgrade_leaves_sharing_off`, `an_index_2_rebuilt_after_stage_b_is_removed`, `stage_b_keeps_what_hooks_wrote_to_cache_db_before_it`, `a_file_made_after_truth_holds_brain_made_and_is_folded_next_start` (`retire` returns false, the file stays real, the next run has its rows). See them fail.
- [ ] Implement. Run `scripts/test.sh`. Commit.

### Task 6: Restore keeps the fences and fails closed (PR 6)

**Files:**
- Modify: `crates/brain-index/src/store.rs`, `crates/brain-index/src/copies.rs`, `crates/brain-index/src/upgrade.rs`, `crates/brain-index/src/people/consent.rs`, `crates/brain/src/cli.rs`, `crates/brain/src/sessions/mod.rs`, `crates/brain/src/mcp.rs`
- Test: `crates/brain-index/tests/it/store.rs`

**Interfaces:**
- Produces: `store::restore_with` unions fences from the set aside `brain.db.unreadable-<sec>` and a complete mirror (spec Ruling 6.4); with neither, pauses sessions and refuses new person facts until the `fence_loss` notice is acknowledged by its own yes or no: the MCP `confirm` tool also takes `fence_loss`, asked of the person, and it changes nothing about sessions. Restore reads `brain-copies/` only; the archive is for going back.

- [ ] Tests: set aside only, mirror only, both, neither, `acknowledging_fence_loss_allows_facts_again`, `people_parents_come_before_their_facts`. See them fail.
- [ ] Implement. Run `scripts/test.sh`. Commit.

### Task 7: The refusal goes, with the proofs and the way back (PR 7)

**Files:**
- Modify: `crates/brain-index/src/upgrade.rs`, `crates/brain/src/daemon.rs`, `crates/brain/src/cli.rs`, `crates/brain/src/brief.rs`, `crates/brain/src/mcp.rs`, `.github/workflows/ci.yml`, `scripts/upgrade-check.sh`, `scripts/upgrade-check.test.sh`, `scripts/eval-search.py`, `crates/brain-repo-rules/tests/rules.rs`, `crates/brain-index/tests/it/upgrade.rs` (its refusal test goes), `ARCHITECTURE.md`, `docs/sessions.md`, `docs/traces.md`, `docs/usage.md`
- Create: `docs/going-back.md`

**Interfaces:**
- Consumes: `fold::truth`, `fold::retire`, `fold::cache`.

- [ ] Wire `ready_with` (0.6.0 `index.db` first, then restore of a lost legacy file, then restore of a lost `brain.db` when `brain.made` exists, then `truth`, `retire`, and `brain.made` and `cache` only when `retire` returns true, with pull request #159's `ensure_due_indexes`, if merged, after `brain.made` and before `cache` takes the first daily copy); the refusal goes and the daemon updates itself before folding. Tests: `a_folder_of_each_release_upgrades` (0.6.0 by the existing `old_brain` helper plus an `activity.db` and a `transcripts.db`, then a past session is searched; after each, sharing is as it was and sessions are not paused), `an_old_release_listing_clients_after_the_upgrade_changes_nothing`, `a_lost_legacy_file_is_restored_then_folded`, `a_fold_that_fails_still_updates`, `a_fold_without_disk_says_so` (status, the brief and a tool reply name the reason and the space; failing before the first stub leaves every old file unchanged, failing after it loses no row), `a_cut_upgrade_through_ready_with_finishes` (`abort_at` after the fold commits, after the first stub and before `brain.made`, then run again).
- [ ] `status` shows the archive's size and names what could not be folded or was written by an old release after the upgrade; a proof that `rm cache.db` rebuilds it without changing `brain.db`. The rehearsal records the peak disk the fold used.
- [ ] `upgrade-check.sh` runs on every pull request against 0.8.0 and 0.9.0, comparing search, rooms, hours and session counts, and does the mixed version run: a released daemon and MCP server held open through the upgrade, writing before and after.
- [ ] The database ceiling rule (spec Ruling 8), the parity flag, the docs and earlier spec amendments of Ruling 9, and `docs/going-back.md` as the way back above says, coming forward again included; the rehearsal starts the old daemon and lists clients. Rehearse it on a copy. Run `scripts/test.sh`. Commit.

## Questions for Robin (with the go)

1. Going back loses what the new release recorded after the upgrade, withdrawals included. Accept?
2. Written steps (running the old release where it cannot update itself), or one command in the new release that does the copies back first?
