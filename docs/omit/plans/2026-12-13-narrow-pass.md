# Narrow Pass Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A saved note's words are searchable within 120 ms (p95) at 31k to 312k notes. The gate is measured with embeddings off; the figure with them on is measured and reported beside it, and a save made just after another must not wait on an embedding round.

**Architecture:** `reindex` gains a scope: all, or the `.md` files the events named. A narrow pass loads only the records at their paths, runs the same `claim`, and writes only what the spec's "When a save goes narrow" proves; anything unproven writes nothing and asks for a full pass. The embedding round stops running three whole-table statements per turn.

**Tech Stack:** Rust, rusqlite (SQLite partial indexes), notify, windows-sys.

**Spec:** docs/omit/specs/2026-12-13-narrow-pass-design.md

## Global Constraints

- The narrow pass never sets `missed`, never calls a note gone, never owes a purge, never deletes `confirmed_words` except as `keep_words` does, never deletes a note's index row and never scrubs. Guard: test: `a_narrow_pass_destroys_nothing` (Task 3).
- A narrow pass produces the same rows as a full pass or declines, but for the two split cases the spec names. Guard: test: `narrow_and_full_passes_agree` (Task 4).
- No statement of the narrow path scans a notes table. Guard: test: `the_narrow_path_scans_no_table` (Task 3).
- A narrow pass moves no timer and does not clear a pending miss. Guard: test: `a_narrow_save_moves_no_timer_and_keeps_a_miss` (Task 6).
- No file of the person's is changed. Guard: the existing daemon test `the_daemon_writes_no_id_into_a_note`, unchanged.
- Store migrations only add. The two indexes and the pending index are already on main, in no tagged release yet (v0.10.0 predates them). Guard: `brain-repo-rules` `store_migrations_only_add`.

### Codebase care

- Layering: ARCHITECTURE.md. Identity rules live once, in `claim` (`crates/brain-index/src/identity.rs`). Platform calls live in `crates/brain-platform`; `std::os` and `set_permissions` are refused outside it.
- Patterns: the pass writes store first, index second, each in its own transaction (`Index::reindex` in `crates/brain-index/src/reindex.rs`). The narrow pass keeps that order.
- Invariants: A purge is owed inside the write that moves the record. Prevents traces outliving a note leaving sharing. Binds: T3 (decided before any write transaction, and declines).
- Docs that move with the code: the spec (numbers), ARCHITECTURE.md (the pass section), `docs/limits.md` (a change the watcher misses is found within 10 minutes, ending with `the_routine_pass_still_comes_under_steady_saves`; a save that cannot be proven to be the note's own takes the full pass, which includes every save by rename on Linux and every save on a disk without file identity, ending with `an_unproven_save_takes_the_full_pass`).

## Measured before this plan (spike, throwaway, scratch copies)

Save to searchable, p50 / p95 ms, release build, load about 9 to 11 on 15 cores. Embeddings on means real embedding of saved notes over an index whose other notes were given zero vectors.

| notes | kind | embeddings off | on, today's embed round | on, with Task 7's fix |
|---|---|---|---|---|
| 31k | new | 70 / 82 | 71 / 84 | not run |
| 31k | save just after another | not run | 73 / 83 | not run |
| 312k | new | 68 / 85 | 70 / 85 | 70 / 85 |
| 312k | edit | 73 / 85 | 78 / 88 | 81 / 96 |
| 312k | save just after another | not run | 645 / 900 | 76 / 85 |
| 312k | text typed into a new empty note 0.5 s later | not run | 278 / 387 | 73 / 83 |
| 312k | new empty note | 72 / 5,918 | 72 / 227 | 77 / 102 |

- With today's embed round, 20 of 20 back-to-back saves at 312k waited on it (round p50 626 ms, p95 1,003 ms; 32 ms p50 at 31k). So the three statements in `embed.rs` are part of this work (Task 7).
- Empty new notes: in the earlier runs with embeddings off, the only slow trials were the 11th and 12th empty saves at every size. The first routine full pass comes 60 s after start, and those trials fell there. It was followed at once by a second full pass because the throwaway code indexed a file in a folder the walk hides, which the next full pass called missing; Task 5's walk rule removes that. Trial by trial at 312k, 20 empty saves a second apart across the first routine pass: trials 5 and 6 took 4.8 s and 4.7 s, each inside a full pass of 5.5 s; the other 18 took 65 to 179 ms. The second of those full passes is one the daemon asked for itself: the routine pass found the note saved during it before reading its event, took the watcher for deaf, reopened it and passed again at once. Today's code does the same for any save during a routine pass; Task 6 fixes it. An empty note is a save like any other: it waits only if a full pass is running, at most about 2% of the time after the first (50 times a pass's cost between passes). The words typed next are read by whichever pass takes the save.
- A 156k run once ended "not indexed in 180 s, or daemon gone" with its log lost. Hunted afterwards: seven runs of new, edit and new empty saves passed and the eighth failed on an edit, the daemon alive. Its log shows the narrow pass declining that note and the full pass after it changing nothing, which is what a note brain skips on purpose does. The edit targets are picked from a copy of a vault that other programs keep writing to, so the pick moves between runs, and in the same list a room copy sits two places from that trial's. The snapshot was not kept, so this is the explanation that fits, not a proof. Task 8 makes the benchmark edit only notes that are indexed, and keep its log.
- The old-file question on Windows, tried on a CI runner (NTFS, two volumes): `OpenFileById` succeeds while the file exists under any name (renamed, moved, kept as a backup), and fails with error 87 once it is replaced by rename, or deleted. Deleted while another handle holds it, it still succeeds, which errs to a full pass. So "gone" is error 87 and nothing else. ReFS and network disks were not tried.

## Review Focus

- A save in a hidden folder, a `_` folder, the archive or behind a linked folder writes nothing (Task 5).
- A file that appears, vanishes or changes between the event and the read: the narrow pass declines, never errors the daemon (Task 3).
- A volume where the old file cannot be asked for (another volume than the record, a disk without identity): unproven (Task 2).
- More than 200 paths in one batch, such as a sync landing: full pass (Task 5).
- A save while embedding a long first backlog: still one batch at a time, the narrow pass between (Task 6).

## Second executor

none

## Not Built

- A narrow path for renames, moves and deletes: rarer than saves, and where identity and purging live (spec Not goals).
- An in-memory copy of the records: other processes write the store.
- A way to ask whether an old file exists on Linux: there is none, so a save by rename is a full pass there.

## Live check

- [after merge: maintainer] A save in Obsidian and in a terminal editor is searchable at once on macOS, with the daemon log showing narrow passes.

## Handoffs

- Storage consolidation lane: landed; Tasks 1 and 7's indexes are on main.

## Library contract

| question | answer | library file:line |
|---|---|---|
| Which paths and kinds does the watcher report for an atomic save, a rename, a folder move? | Task 5 step 1 records them on macOS, Linux and Windows before the table is coded | notify-debouncer-full-0.8.0, probed |
| Does `/.vol/<device>/<inode>` answer `ENOENT` only once no file holds that inode? | Yes on APFS, tried; `EPERM` and `EACCES` are not an answer | not a library; probe `volfs.py`, rerun as Task 2's test |
| Does `OpenFileById` answer error 87 once a file id is gone? | Yes on NTFS, tried on two volumes; a driver without the call may answer 87 for everything, so the file at the path must open by its own id first | windows-sys `OpenFileById`, probed on a CI runner |

---

### Task 1: Two indexes in the store (already on main: only the checks remain)

Main has `migrations/store/0004_narrow_indexes.sql` (`notes_here_path`, `notes_file`), `ORDER BY rowid` in `records()` and the fixture. Run the two named tests below against main; add nothing that already exists.

**Files:**
- Exists on main: `crates/brain-index/migrations/store/0004_narrow_indexes.sql`
- Modify: `crates/brain-index/src/store.rs` (`MIGRATIONS`)
- Modify: `crates/brain-index/src/reindex.rs` (`records`)
- Test: `crates/brain-index/tests/it/upgrade.rs`, `crates/brain-index/tests/it/store.rs`, `crates/brain-index/tests/fixtures/store/`

**Produces:** indexes `notes_here_path` on `notes(source, here, path COLLATE NOCASE)` and `notes_file` on `notes(source, file_id) WHERE file_id IS NOT NULL`.

- [ ] Write the failing test `the_narrow_indexes_are_made`: a store upgraded from the previous schema fixture lists both names in `sqlite_master`. Run it, see it fail.
- [ ] Write `records_come_in_rowid_order`: a gone record inserted after a present one, at one path with one hash, is still listed second. It goes red once the path index exists, since `claim` breaks ties by this order and the index would reorder the full pass's load.
- [ ] Add `ORDER BY rowid` to `records()`, the migration and the `MIGRATIONS` entry, with the new released-schema fixture `tests/fixtures/store/<N>.sql` and the new name in the exact applied list of `tests/it/store.rs`. Run `scripts/test.sh`.
- [ ] Commit `feat: two store indexes for a pass over named files`.

### Task 2: Does a file id still exist

**Files:**
- Modify: `crates/brain-platform/src/fs.rs`, `crates/brain-platform/Cargo.toml` (add the `Win32_Security` feature of windows-sys, which `OpenFileById` needs)
- Test: the tests module of `crates/brain-platform/src/fs.rs`

**Produces:** `pub fn file_gone(near: &Path, id: FileId) -> bool`. True only when the system says no file has that id: `near` is the file now at the record's path. False whenever it cannot tell. And `pub fn one_name(path: &Path) -> bool`: true only when the file has exactly one hard link (`nlink` on Unix, `GetFileInformationByHandle` on Windows), false on any error.

- macOS: `stat` of `/.vol/<device>/<inode>`; gone only on `ENOENT` (`EPERM` and `EACCES` are not gone), and only when the id's volume is the volume of `near` (brain's `volume` is `statvfs` `f_fsid`, the `/.vol` path needs `st_dev`, both read from `near`).
- Windows: `OpenFileById` with `ExtendedFileIdType`, share read, write and delete, hint handle from `near`; gone only on error 87, only when the id's volume serial is that of `near`, and only once `near` itself opens by its own id (else false). `FILE_ID_128` is the id's `to_le_bytes()`, as `volume_and_file` reads it with `from_le_bytes`.
- Other systems: always false.

- [ ] Write the failing test `a_hard_linked_file_has_more_than_one_name` (a second link: false; removed: true).
- [ ] Write the failing test `a_file_id_is_gone_only_when_no_file_has_it`: renamed, moved into a subfolder, kept as `a.md~`: false. Replaced by rename over it, deleted: true on macOS and Windows, false on Linux. An id with another volume number: false.
- [ ] Implement, run on all three CI systems.
- [ ] Commit `feat: ask whether a file id still exists`.

### Task 3: The narrow pass

**Files:**
- Modify: `crates/brain-index/src/reindex.rs`, `crates/brain-index/src/lib.rs`
- Create: `crates/brain-index/tests/it/narrow.rs` (and its `mod` line in `tests/it/main.rs`)

**Consumes:** Task 1's indexes, Task 2's `file_gone` and `one_name`.
**Produces:**
```rust
pub enum Narrow { Done(Reindexed), NeedsAll }
impl Index {
    /// `rels` are vault-relative `.md` files the walk would yield, in walk order.
    pub fn reindex_paths(&mut self, vault: &Vault, rels: &[PathBuf], now: Timestamp) -> anyhow::Result<Narrow>;
    /// Whether a present record sits under `folder/`, compared ignoring ASCII case.
    pub fn holds_notes_under(&self, root: &Path, folder: &Path) -> anyhow::Result<bool>;
}
```
`Index::reindex` keeps its signature. The per-file stat and read (W1 to W5, the unchanged-file shortcut included) becomes one function both use.

The order of work, each step able to return `NeedsAll` before any write transaction. The condition for writing is the spec's "When a save goes narrow", written as one function that returns whether the batch is proven, not as a list of early returns spread through the pass.
1. Premise: the last full pass of this `Index` succeeded and vault id, shared folder, save folder and `brain_note::RULES` equal what it saw, and `meta.rules` is current. A field on `Index`, cleared at the start of `reindex` and set at its end. The vault id comes from `vaults::by_folder` (read only; `vault_row` opens a write transaction and can hash every note); anything but the saved id is `NeedsAll`.
2. Per path: load present records at it with `COLLATE NOCASE` (any loaded record whose path differs from `p` is unproven), read the file through the shared function, run the three `EXISTS` probes. A file under 64 bytes is probed by path (`p` and `hashed_path(p)`, then its hash), never by `notes_file_hash`, which would walk every empty note (18 ms with 325,000 of them). Load no alias ids by record: `store.ids` has no index on `note`, and a pass that succeeds needs none.
3. `claim` over the loaded records, then the proof: each claim is the note already here or a new note, as the spec says, and the pass's effect is inserts and updates only.
4. Write as `reindex` does: store, then index; `shown_under` for its claims; `main.skipped` rows of its own paths only; no `meta`, no `mend`, no `gone`, no scrub.

The index reads the pass takes whole (`main.notes` twice, the `taken` union) are point lookups on `main.notes(note)`, `store.notes(id)`, `store.ids(id)`.

The probe and load statements are `#[doc(hidden)] pub const`s that the code runs and the test explains, so the test cannot drift from the code. With the path index present, SQLite picks it for the hash probe and reads the whole source, and still says `SEARCH`: write that probe with `+source = ?` (or `INDEXED BY notes_file_hash`).

No CI disk lacks file identity. A debug-build variable (`BRAIN_TEST_NO_FILE_ID`, read where the other test variables are) makes the narrow pass see none.

- [ ] Write `narrow.rs`: one test per probe and per condition, each asserting `NeedsAll` and unchanged note rows, named `probe_hash`, `probe_file`, `probe_frontmatter_id`, `premise_last_pass_failed`, `premise_vault_swapped`, `premise_shared_folder`, `premise_save_folder`, `premise_old_rules`, `unproven_missed_record`, `unproven_other_spelling`, `unproven_no_identity`, `unproven_old_file_still_there` (`mv a.md c.md`, new `a.md`, narrow over `a.md` only), `unproven_id_changed` (added, dropped by `cp` then rewrite, alias), `unproven_second_name` (`ln a.md c.md`, write `a.md`), `unproven_one_identity_twice`, `unproven_skip`, `unproven_purge_owed`. Plus `a_narrow_pass_adds_and_updates` (in-place edit, atomic save on macOS and Windows, new note, new note carrying an unheld id), `a_narrow_pass_destroys_nothing`, `a_file_gone_before_the_read_needs_all`, `the_narrow_path_scans_no_table` (`EXPLAIN QUERY PLAN` of each const names the expected index and its constrained columns, not only the absence of `SCAN`). And the daemon-level `an_unproven_save_takes_the_full_pass` in Task 6. Run, see them fail to compile, then fail.
- [ ] Implement. Each refusal test is shown red by removing its condition, noted in the task report.
- [ ] Run `scripts/test.sh`. Commit `feat: a pass over named files only`.

- [ ] Write the failing test `a_full_pass_says_an_id_moved_to_a_copy`: a note without an id line, a second file carrying the note's id, a full pass: the log and `brain status` name both paths, and no row changes. A plain copy that both files carry says nothing. Implement, commit `feat: say when a copy carries an id its note no longer does`.

### Task 4: Differential test

**Files:**
- Modify: `crates/brain-index/tests/it/narrow.rs`

**Consumes:** `Index::reindex_paths`, `Index::reindex`.

- [ ] Write `narrow_and_full_passes_agree`: from one starting vault and store, apply each edit (write, edit, atomic save, copy, rename, case-only rename, rename then a new file at the old path, hard link then write, delete, delete then restore, swap, move into a private folder, frontmatter id copied between files), and each batch also split in two. Each case copies the data folder twice and runs a full `reindex` on each copy's `Index` before the edit (else the premise declines everything). One copy then runs `reindex_paths` over the changed `.md` files (running `reindex` when it says `NeedsAll`), the other runs `reindex`. Notes, ids, history, confirmed words, purge owed and index rows are equal, new ids and times aside. Assert `Done` for write, edit, atomic save (macOS and Windows) and a new note, so the test fails if narrow always declines. Red by removing the old-file condition (the rename-then-new-file split).
- [ ] Run, fix what differs. Commit `test: narrow and full passes leave the same rows`.

### Task 5: Events to a batch

**Files:**
- Create: `crates/brain/src/batch.rs`, a module of the `brain` library (`src/lib.rs`), so `tests/it` can call it and build its links with `std::os` there
- Modify: `crates/brain/src/daemon.rs` (replace `matters`)
- Modify: `crates/brain-note/src/vault.rs` (a public check that no folder on a relative path is a link)

**Consumes:** `Index::holds_notes_under`, `Vault::walks`.
**Produces:** `enum Batch { Nothing, Paths(BTreeSet<PathBuf>), All }` and `fn batch(vault: &Vault, idx: &Index, events: &[DebounceEventResult]) -> Batch`, implementing the spec's table ("Which events are narrow"), one row each.

- [ ] Probe: run a small watcher over an atomic save, a rename and a folder move on macOS, Linux (CI) and Windows (CI); record paths and kinds in the test module as its inputs.
- [ ] Write the failing tests `an_event_batch_is_read_by_the_table` in `crates/brain/tests/it/` (one case per table row, and 201 paths give `All`), with a `_` folder, the archive, a linked folder and an Emacs lock file (`.#a.md`, a link) among the `Nothing` rows, and a link that is not `.md` among the `All` rows. Red on old: `matters` has no such answer.
- [ ] Implement, run, commit `feat: say which files a batch of events names`.

### Task 6: The daemon takes the narrow path

**Files:**
- Modify: `crates/brain/src/daemon.rs`
- Modify: `crates/brain/tests/it/daemon.rs`

**Consumes:** `batch`, `Index::reindex_paths`.

A batch of `Paths` with no share request, no timed pass due and the folder present runs `reindex_paths` and, on `Done`, prints the `pass N:` line, sets `changed` and `embedding`, clears `heard` and leaves `next`, `took_before`, `tidied`, `owed`, `routine` and `missed` alone. `NeedsAll`, an error, or a timed pass due with the events sets `routine = false` and `heard = true` and runs the full pass through `pass()`.

- [ ] Write the failing test `an_unproven_save_takes_the_full_pass` (`BRAIN_TEST_NO_FILE_ID`, a save: the pass reads the whole vault).
- [ ] Write the failing tests: `a_save_leaves_other_notes_rows_alone` (delete another note's index row, save, wait, the row is still gone; red on old, where the pass rereads a note with no row; it starts the daemon with `Daemon::watching`, since `start_with` has a 2 s backstop that restores the row by itself), `a_miss_is_never_made_narrowly` (insert a `here = 1` record for a file that never existed, then save others with the backstop at 600000: its `missed` stays 0), `the_routine_pass_still_comes_under_steady_saves` (a save every 200 ms, 2 s backstop, a deleted index row returns), `a_narrow_save_moves_no_timer_and_keeps_a_miss`, `a_declined_narrow_pass_is_an_event_pass` (an unreadable file: the `pass N:` line has no "found before the watcher reported it").
- [ ] Failing test `a_save_during_a_routine_pass_is_no_deaf_watch` (a slow pass in a debug build, a save while it runs: no "watcher reported nothing" line, one full pass). Before judging the watcher deaf, read what is queued: if it names notes, they were heard. Those events are then handled as usual.
- [ ] Three tests would stay green and stop testing anything, because their later saves go narrow and never reach the full pass: `a_note_put_back_just_after_a_miss_is_not_called_gone` (the hold), `a_purge_is_done_once_and_later_traces_stay` (narrow never calls `forget`) and `a_failed_update_is_counted_and_tried_once_a_day_not_once_a_pass` (the update check sits in the full-pass block). In each, make the later passes full ones (a new folder, a rename, a share request), and show each red again by removing what it pins.
- [ ] Implement. Move the four timing tests off fixed waits as the spec's "Tests that move with this change" says (a sentinel note for `settled`, routine passes counted for the purge test).
- [ ] Run `scripts/test.sh`; the burst, two-step and put-back tests stay unchanged and green. Commit `feat: a save is indexed without reading the whole vault`.

### Task 7: The embedding round reads only what is pending (already on main: only the checks remain)

Main resets only when `embedded_for` changes and uses `notes_pending` (`embed.rs`, `migrations/index2/0003_pending.sql`). Run the named tests against main; add nothing that already exists.

**Files:**
- Modify: `crates/brain-index/src/embed.rs`, `crates/brain-index/src/db.rs` (`INDEX_MIGRATIONS`)
- Exists on main: `crates/brain-index/migrations/index2/0003_pending.sql`: `CREATE INDEX notes_pending ON notes(id) WHERE embedded = 0;`
- Test: `crates/brain-index/tests/it/embed.rs`, and the applied list in `tests/it/store.rs`

The reset of `embedded` runs only when `meta` key `embedded_for` differs from this model and `embed::RECIPE` (vector rows are never deleted, and `index_row` sets `embedded` by looking for one). The pending choice and count use the partial index.

- [ ] Write the failing tests: `a_round_with_nothing_new_does_not_reset` (set one row `embedded = 1` with no vector after a round: the next round leaves it), `a_new_model_embeds_every_note_again` (stays green on old), `the_pending_statements_use_the_index` (the statements are the hidden consts the code runs; `EXPLAIN QUERY PLAN` of each names `notes_pending`).
- [ ] An older brain meets a newer index, as CODING_STANDARDS asks. Main already carries both migrations, so the older brain is a build from before Stage A (v0.10.0 opens `store.db` and `index-2.db`, and has neither migration): record one run of it over a folder this change has passed, and record what it says.
- [ ] Implement, run `scripts/test.sh`, commit `perf: an embedding round reads only what is pending`.

### Task 8: Measure and say

**Files:**
- Modify: `scripts/perf-bench.py`, `scripts/perf-bench.test.py`
- Modify: ARCHITECTURE.md, `docs/limits.md`, the spec

- [ ] In `bench_daemon_surface` (`scripts/perf-bench.py:746`), which saves new notes only, add the edit, new empty and save-just-after-another modes, lower `daemon_save_to_searchable_p95_ms` from 150 to 120, pick the edit targets from the index's `notes` table (a room copy or a note holding a secret is never indexed, and waiting for one looks like a lost save), and on a missed save copy the daemon's log next to the `--out` report (the temporary folder is removed otherwise) and name it in the error. Tests in `perf-bench.test.py` with the stand-in brain.
- [ ] Measure the finished build on scratch copies at 31k, 156k and 312k: new, edit, new empty, save after save, embeddings off (the gate: p95 under 120 ms) and on (reported). Put the table and the sample in the PR.
- [ ] Update the docs. Commit `docs: what a save costs now`.
