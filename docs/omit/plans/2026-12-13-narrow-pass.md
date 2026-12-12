# Narrow Pass Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A saved note's words are searchable within 120 ms (p95) at 31k to 312k notes, with embeddings on, including a save made just after another.

**Architecture:** `reindex` gains a scope: all, or the `.md` files the events named. A narrow pass loads only the records that could be theirs, runs the same `claim`, writes inserts and updates, and otherwise writes nothing and asks for a full pass. The embedding round stops running three whole-table statements per turn.

**Tech Stack:** Rust, rusqlite (SQLite partial indexes), notify, windows-sys.

**Spec:** docs/omit/specs/2026-12-13-narrow-pass-design.md

## Global Constraints

- The narrow pass never sets `missed`, never calls a note gone, never owes a purge, never deletes `confirmed_words` except as `keep_words` does, never deletes a note's index row and never scrubs. Guard: test: `a_narrow_pass_destroys_nothing` (Task 3).
- A narrow pass produces the same rows as a full pass or declines. Guard: test: `narrow_and_full_passes_agree` (Task 4).
- No statement of the narrow path scans a notes table. Guard: test: `the_narrow_path_scans_no_table` (Task 3).
- A narrow pass moves no timer and does not clear a pending miss. Guard: test: `a_narrow_save_moves_no_timer_and_keeps_a_miss` (Task 6).
- No file of the person's is changed. Guard: the existing daemon test `the_daemon_writes_no_id_into_a_note`, unchanged.
- Store migrations only add and ship no earlier than the storage consolidation's first release. Guard: `brain-repo-rules` `store_migrations_only_add` for the first half; the second is the order of release (Handoffs).

### Codebase care

- Layering: ARCHITECTURE.md. Identity rules live once, in `claim` (`crates/brain-index/src/identity.rs`). Platform calls live in `crates/brain-platform`; `std::os` and `set_permissions` are refused outside it.
- Patterns: the pass writes store first, index second, each in its own transaction (`Index::reindex` in `crates/brain-index/src/reindex.rs`). The narrow pass keeps that order.
- Invariants: A purge is owed inside the write that moves the record. Prevents traces outliving a note leaving sharing. Binds: T3 (decided before any write transaction, and declines).
- Docs that move with the code: the spec (numbers), ARCHITECTURE.md (the pass section), `docs/limits.md` (a change the watcher misses is found within 10 minutes; on Linux a save by rename takes the full pass).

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
- A 156k run once ended "not indexed in 180 s, or daemon gone" with its log lost. The hunt (up to an hour of 156k runs) is in the post that carries this plan. The benchmark keeps the daemon's log from now on.
- Guard 8 on Windows, tried on a CI runner (NTFS, two volumes): `OpenFileById` succeeds while the file exists under any name (renamed, moved, kept as a backup), and fails with error 87 once it is replaced by rename, or deleted. Deleted while another handle holds it, it still succeeds, which errs to a full pass. So "gone" is error 87 and nothing else. ReFS and network disks were not tried.

## Review Focus

- A save in a hidden folder, a `_` folder, the archive or behind a linked folder writes nothing (Task 5).
- A file that appears, vanishes or changes between the event and the read: the narrow pass declines, never errors the daemon (Task 3).
- A volume where the old file cannot be asked for (another volume than the record, a network disk): guard 8 declines (Task 2).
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

- Storage consolidation lane: Task 1's migration is named after it and ships after its first release.

## Library contract

| question | answer | library file:line |
|---|---|---|
| Which paths and kinds does the watcher report for an atomic save, a rename, a folder move? | Task 5 step 1 records them on macOS, Linux and Windows before the table is coded | notify-debouncer-full, probed |

---

### Task 1: Two indexes in the store

**Files:**
- Create: `crates/brain-index/migrations/store/NNNN_narrow_indexes.sql` (NNNN is the next free number at execution)
- Modify: `crates/brain-index/src/store.rs` (`MIGRATIONS`)
- Test: `crates/brain-index/tests/it/upgrade.rs`

**Produces:** indexes `notes_source_path` on `notes(source, here, path COLLATE NOCASE)` and `notes_source_file` on `notes(source, file_id) WHERE file_id IS NOT NULL`.

- [ ] Write the failing test `the_narrow_indexes_are_made`: a store upgraded from the previous schema fixture lists both names in `sqlite_master`. Run it, see it fail.
- [ ] Add the migration and the `MIGRATIONS` entry, with the new released-schema fixture the store's upgrade test needs. Run `scripts/test.sh`.
- [ ] Commit `feat: two store indexes for a pass over named files`.

### Task 2: Does a file id still exist

**Files:**
- Modify: `crates/brain-platform/src/fs.rs`, `crates/brain-platform/Cargo.toml` (add the `Win32_Security` feature of windows-sys, which `OpenFileById` needs)
- Test: the tests module of `crates/brain-platform/src/fs.rs`

**Produces:** `pub fn file_gone(near: &Path, id: FileId) -> bool`. True only when the system says no file has that id: `near` is the file now at the record's path. False whenever it cannot tell.

- macOS: `stat` of `/.vol/<device>/<inode>`; gone only on `ENOENT` (`EPERM` and `EACCES` are not gone), and only when the id's volume is the volume of `near` (brain's `volume` is `statvfs` `f_fsid`, the `/.vol` path needs `st_dev`, both read from `near`).
- Windows: `OpenFileById` with `ExtendedFileIdType`, share read, write and delete, hint handle from `near`; gone only on error 87, only when the id's volume serial is that of `near`, and only once `near` itself opens by its own id (else false). `FILE_ID_128` is the id's `to_le_bytes()`, as `volume_and_file` reads it with `from_le_bytes`.
- Other systems: always false.

- [ ] Write the failing test `a_file_id_is_gone_only_when_no_file_has_it`: renamed, moved into a subfolder, kept as `a.md~`: false. Replaced by rename over it, deleted: true on macOS and Windows, false on Linux. An id with another volume number: false.
- [ ] Implement, run on all three CI systems.
- [ ] Commit `feat: ask whether a file id still exists`.

### Task 3: The narrow pass

**Files:**
- Modify: `crates/brain-index/src/reindex.rs`, `crates/brain-index/src/lib.rs`
- Create: `crates/brain-index/tests/it/narrow.rs` (and its `mod` line in `tests/it/main.rs`)

**Consumes:** Task 1's indexes, Task 2's `file_gone`.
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
`Index::reindex` keeps its signature. The per-file read (the W2 to W5 arm: read, secret, room copy, parse) becomes one function both use.

The order of work, each step able to return `NeedsAll` before any write transaction:
1. Guard 1: the last full pass of this `Index` succeeded and vault id, shared folder, save folder and `brain_note::RULES` equal what it saw, and `meta.rules` is current. A field on `Index`, cleared at the start of `reindex` and set at its end.
2. Per path: load present records at it (spec "What it loads and probes"), read the file, run the three `EXISTS` probes. A file under 64 bytes is probed by path (`p` and `hashed_path(p)`, then its hash), never by `notes_file_hash`, which would walk every empty note (18 ms with 325,000 of them).
3. `claim` over the loaded records, then guards 2 to 9. Guard 8 needs both identities (`r.file` and `seen.file`, a missing one declines) and, for a replaced file, the old row's `main.notes.frontmatter_id` still carried.
4. Write as `reindex` does: store, then index; `shown_under` for its claims; `main.skipped` rows of its own paths only; no `meta`, no `mend`, no `gone`, no scrub.

The index reads the pass takes whole (`main.notes` twice, the `taken` union) are point lookups on `main.notes(note)`, `store.notes(id)`, `store.ids(id)`.

- [ ] Write `narrow.rs`: one test per probe and per guard, each asserting `NeedsAll` and unchanged note rows, named `probe_hash`, `probe_file`, `probe_frontmatter_id`, `guard_1_rules_changed`, `guard_2_missed`, `guard_3_moved_or_revived`, `guard_4_skipped`, `guard_5_purge_owed`, `guard_6_one_file_twice`, `guard_7_no_file_id`, `guard_8_old_file_still_there` (the split batch: `mv a.md c.md`, new `a.md`, narrow over `a.md` only), `guard_8_no_identity` (both sides without an id), `guard_8_frontmatter_id_dropped` (`cp a.md c.md`, `a.md` replaced without its id), `guard_9_other_case`. Plus `a_narrow_pass_adds_and_updates`, `a_narrow_pass_destroys_nothing`, `a_narrow_pass_stamps_no_rules`, `a_file_gone_before_the_read_needs_all`, `the_narrow_path_scans_no_table` (`EXPLAIN QUERY PLAN` of each statement shows no `SCAN` of a notes table). Run, see them fail to compile, then fail.
- [ ] Implement. Each refusal test is shown red by removing its guard, noted in the task report.
- [ ] Run `scripts/test.sh`. Commit `feat: a pass over named files only`.

### Task 4: Differential test

**Files:**
- Modify: `crates/brain-index/tests/it/narrow.rs`

**Consumes:** `Index::reindex_paths`, `Index::reindex`.

- [ ] Write `narrow_and_full_passes_agree`: from one starting vault and store, apply each edit (write, edit, copy, rename, case-only rename, delete, delete then restore, swap, move into a private folder, frontmatter id copied between files), and each batch also split in two. Copy the data folder; one copy runs `reindex_paths` over the changed `.md` files (running `reindex` when it says `NeedsAll`), the other runs `reindex`. Notes, ids, history, confirmed words, purge owed and index rows are equal, new ids and times aside. Red by removing guard 8.
- [ ] Run, fix what differs. Commit `test: narrow and full passes leave the same rows`.

### Task 5: Events to a batch

**Files:**
- Modify: `crates/brain/src/daemon.rs` (replace `matters`)
- Modify: `crates/brain-note/src/vault.rs` (a public check that no folder on a relative path is a link)

**Consumes:** `Index::holds_notes_under`, `Vault::walks`.
**Produces:** `enum Batch { Nothing, Paths(BTreeSet<PathBuf>), All }` and `fn batch(vault: &Vault, idx: &Index, events: &[DebounceEventResult]) -> Batch`, implementing the spec's table ("Which events are narrow"), one row each.

- [ ] Probe: run a small watcher over an atomic save, a rename and a folder move on macOS, Linux (CI) and Windows (CI); record paths and kinds in the test module as its inputs.
- [ ] Write the failing unit tests `an_event_batch_is_read_by_the_table` (one case per table row, and 201 paths give `All`), with a `_` folder, the archive and a linked folder among the `Nothing` rows. Red on old: `matters` has no such answer.
- [ ] Implement, run, commit `feat: say which files a batch of events names`.

### Task 6: The daemon takes the narrow path

**Files:**
- Modify: `crates/brain/src/daemon.rs`
- Modify: `crates/brain/tests/it/daemon.rs`

**Consumes:** `batch`, `Index::reindex_paths`.

A batch of `Paths` with no share request, no timed pass due and the folder present runs `reindex_paths` and, on `Done`, prints the `pass N:` line, sets `changed` and `embedding`, clears `heard` and leaves `next`, `took_before`, `tidied`, `owed`, `routine` and `missed` alone. `NeedsAll`, an error, or a timed pass due with the events sets `routine = false` and `heard = true` and runs the full pass through `pass()`.

- [ ] Write the failing tests: `a_save_leaves_other_notes_rows_alone` (delete another note's index row, save, wait, the row is still gone; red on old, the mend puts it back), `a_miss_is_never_made_narrowly`, `the_routine_pass_still_comes_under_steady_saves` (a save every 200 ms, 2 s backstop, a deleted index row returns), `a_narrow_save_moves_no_timer_and_keeps_a_miss`, `a_declined_narrow_pass_is_an_event_pass` (an unreadable file: the `pass N:` line has no "found before the watcher reported it").
- [ ] Failing test `a_save_during_a_routine_pass_is_no_deaf_watch` (a slow pass in a debug build, a save while it runs: no "watcher reported nothing" line, one full pass). Before judging the watcher deaf, read what is queued: if it names notes, they were heard. Those events are then handled as usual.
- [ ] Implement. Move the four timing tests off fixed waits as the spec's "Tests that move with this change" says (a sentinel note for `settled`, routine passes counted for the purge test).
- [ ] Run `scripts/test.sh`; the burst, two-step and put-back tests stay unchanged and green. Commit `feat: a save is indexed without reading the whole vault`.

### Task 7: The embedding round reads only what is pending

**Files:**
- Modify: `crates/brain-index/src/embed.rs`, `crates/brain-index/src/db.rs` (`INDEX_MIGRATIONS`)
- Create: `crates/brain-index/migrations/index2/0003_pending.sql`: `CREATE INDEX notes_pending ON notes(id) WHERE embedded = 0;`
- Test: `crates/brain-index/tests/it/embed.rs`

The reset of `embedded` runs only when `meta` key `embedded_for` differs from this model and `embed::RECIPE` (vector rows are never deleted, and `index_row` sets `embedded` by looking for one). The pending choice and count use the partial index.

- [ ] Write the failing tests: `a_round_with_nothing_new_does_not_reset` (set one row `embedded = 1` with no vector after a round: the next round leaves it), `a_new_model_embeds_every_note_again` (stays green on old), `the_pending_statements_use_the_index` (`EXPLAIN QUERY PLAN`).
- [ ] An older brain meets a newer index: record one run of the last release over a copy with this migration applied (it refuses the index as newer), as CODING_STANDARDS asks. It ships with Task 1's migration, which the old release refuses already.
- [ ] Implement, run, commit `perf: an embedding round reads only what is pending`.

### Task 8: Measure and say

**Files:**
- Modify: `scripts/perf-bench.py`, `scripts/perf-bench.test.py`
- Modify: ARCHITECTURE.md, `docs/limits.md`, the spec

- [ ] In `bench_daemon_surface`, on a missed save keep the daemon's log in the report's folder and name it in the error. Test in `perf-bench.test.py` with the stand-in brain.
- [ ] Measure the finished build on scratch copies at 31k, 156k and 312k: new, edit, new empty, save after save, embeddings off (the gate: p95 under 120 ms) and on (reported). Put the table and the sample in the PR.
- [ ] Update the docs. Commit `docs: what a save costs now`.
