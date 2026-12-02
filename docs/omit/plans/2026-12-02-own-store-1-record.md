# brain's own store, plan 1 of 4: the record Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps its own record of every note in `store.db`, knows a note by that record through a rename or move (with or without a frontmatter id), and upgrades an existing brain to it with every id, trace and vector kept and no note rewritten.

**Architecture:** A new store, `store.db`, opened through the one database opener with full sync and a copy before each migration, holds vaults, sources, note records, other ids, history, confirmed words and supersessions. The index moves to a new file, `index-2.db`, whose rows are keyed by record id and whose vectors are keyed by the text they were made from. A pass matches the files it walks to the records it holds in six ordered steps (a pure function), writes the record, then the index; readers attach the store and read through a temp view, and refuse to answer until both files exist.

**Tech Stack:** Rust 2024, rusqlite 0.41 (bundled SQLite), uuid v7, jiff, sha2, rustix 1.1 (`fs` feature, new), windows-sys 0.61 (already in the lockfile; new to `brain-platform`, Windows only), nextest.

**Spec:** `docs/specs/2026-11-30-own-store.md`

## Vision

Serves, from `VISION.md` (draft PR omit-nz/brain#53):

- **5. Local first, and nothing written into notes brain did not create.** The record is where what brain learns goes, so no pass or upgrade writes a file; the upgrade test compares every file's bytes and times.
- **1. It joins what the person already uses.** A note keeps its identity when the person renames or moves it in their own tools, with no id written into it.
- **4. Make it work, then right, then fast.** This plan makes the record work end to end; speed is plan 4.
- **7. A recall regression is a top bug.** A rename keeps the note's vector and history, so search answers what it did before the rename.

Bends ruled by Robin and recorded in the spec's done lines, which this plan holds to:

- **Rename tracking is a 0.7.0 must** (spec done line 10). 0.5.2 gave it up for a note with no id; this plan brings it back, and 0.7.0 does not ship without it.
- **`share`, `close` and `link` are done only with their normal path** (spec done line 9: the window the daemon opens, and agent tools behind one plain permission question). None of the three is in this plan; plans 2 and 3 carry them, and this plan's store only holds their columns.

## The four plans of 0.7.0

0.7.0 is one release built by four plans, run in this order, each walked and reviewed on its own. The release is tagged only after plan 4.

1. **The record** (this plan): the store, who a note is, history, dates, the upgrade, readers joining the two. Spec done lines 2, 5, 10; line 1 for passes and the upgrade.
2. **Privacy and the vault's identity:** the shared folder and its window, `share off`, the upgrade notice, `.brain`, rebinding a moved folder, keying the follow ledger on the vault id. Done lines 3, 4 and `share` in 9.
3. **Commands on the record:** `confirm`, `close`, `update`, `link` and their agent tools, `capture`, `add` and `correct` recording and indexing before the reply, `keep` and `skip` recording, open and done, copies. Done lines 8, the rest of 9, and line 1 for `confirm`.
4. **Fast:** the full fingerprint, cloud-only files, embedding that never holds a save, newest seen, search checking what it returns, the benchmark and the counts. Done line 6.

## Global Constraints

- "It is not a cache." (spec:37)
  Guard: test: `a_reader_before_the_migration_creates_no_store` (T6), and test: `a_lost_store_is_restored_from_the_latest_copy` (T7): no code path deletes or rebuilds `store.db`.
- "It is never rebuilt over or deleted, migrations only run forward, writes commit with `synchronous = FULL` (the one database opener takes this per store), and the daemon keeps a copy a day for seven days." (spec:37)
  - never rebuilt over or deleted. Guard: test: `a_crash_mid_migration_leaves_no_store` (T6), test: `a_lost_store_is_restored_from_the_latest_copy` (T7).
  - migrations only run forward. Guard: test: `a_newer_schema_is_refused` (existing, its text updated in T4), and `db::attach` refuses a newer attached store (T4, test: `an_attached_store_from_a_newer_brain_is_refused`).
  - `synchronous = FULL` through the one opener. Guard: test: `a_durable_database_syncs_fully` (T1).
  - a copy a day for seven days. Guard: test: `the_daemon_keeps_today_and_seven_days_of_copies` (T7).
- "The index stays a cache." (spec:37)
  Guard: test: `a_deleted_index_is_rebuilt_with_every_record_kept` (T4).
- "A pass changes only the fields whose file line changed, inside its own transaction, so it never writes back what a command set since; `capture` upserts its record." (spec:39)
  Guard: test: `a_pass_keeps_what_a_command_set_while_the_line_is_unchanged` (T4). (`capture`'s upsert is plan 3.)
- "Readers and commands never create `store.db` or `index-2.db`: only the migration and setup do, and until they exist brain answers that it is updating its record, never with an empty result." (spec:41)
  - never create. Guard: test: `a_reader_before_the_migration_creates_no_store` (T6).
  - answers that it is updating. Guard: test: `search_before_the_upgrade_says_brain_is_updating` (T6).
- "The new name is one constant, used wherever the index is opened." (spec:43)
  Guard: test: `the_index_is_opened_by_one_name` in `crates/brain-repo-rules/tests/rules.rs` (T5): the text `index.db`, `index-2.db` or `store.db` appears in no file under `crates/*/src` outside `crates/brain-index/src/files.rs`.
- "Before any migration runs, the writer copies the store (`VACUUM INTO`) beside it and keeps that copy until the next start that opens the store cleanly, so a migration that commits wrong data is undone to the minute before it ran, not to the last daily copy." (spec:58)
  Guard: test: `a_migration_is_preceded_by_a_copy` (T1), test: `the_copy_goes_at_the_next_clean_start` (T1).
- "Migrations only add." (spec:59)
  Guard: test: `store_migrations_only_add` in `crates/brain-repo-rules/tests/rules.rs` (T2): every file under `crates/brain-index/migrations/store/` holds no `DROP`, no `RENAME`, no `DELETE FROM notes`, and no `UPDATE` or `DELETE` of the told columns (`owner`, `confirmed`, `confirmed_hash`, `review`, `kept`, `status`, `status_at`), and the tables `ids`, `history`, `confirmed_words`, `supersessions`.
- A test keeps one store from each released schema (spec:60). Guard: test: `every_store_schema_has_a_fixture` in `crates/brain-repo-rules/tests/rules.rs` (T2), and test: `every_released_store_upgrades_with_what_it_was_told` (T2).
- "History is a log of changes and holds no body text: dates, paths, sizes and hashes." (spec:62)
  Guard: test: `history_holds_no_body_text` (T4).
- "Step 3 skips files under 64 bytes, so blank daily notes cannot trade identities." (spec:79)
  Guard: test: `blank_notes_do_not_trade_identities` (T3).
- "brain does not guess by similarity." (spec:83)
  Guard: test: `a_moved_and_rewritten_note_is_one_gone_and_one_new` (T3).
- "An existing note's id becomes its record's id, so everything that names a note today (`note:<id>` in traces, the ledgers, `corrects:`) goes on naming it." (spec:85)
  Guard: test: `an_upgraded_vault_keeps_every_id` (T6).
- "A note with no date of its own has no `said`." (spec:92)
  Guard: test: `an_undated_note_shows_first_seen_and_is_never_latest` (T8).
- No pass, upgrade or restore writes, moves or touches a file in the vault (spec done lines 1 and 5). Guard: test: `an_upgraded_vault_keeps_every_id` compares every file's bytes and modified time before and after (T6), and test: `a_pass_writes_no_file` (T4).

### Codebase care

- Layering doc: `ARCHITECTURE.md` (Layers, Processes). `brain-platform` holds every operating-system call, so the file identity read lives there; `brain-index` holds every database; `brain` calls them.
- Patterns to follow:
  - One database opener: `crates/brain-index/src/db.rs` `open(path, migrations)`; every store has a `MIGRATIONS` const of `include_str!` files, as `crates/brain-index/src/activity.rs` does (`const MIGRATIONS: &[&str] = &[include_str!("../migrations/activity/0001_activity.sql"), ...]`).
  - Writer passes take `writer.lock` with `Lock::try_acquire(&writer_lock(dirs))` (`crates/brain/src/cli.rs` `brain index`), and leave the work to the daemon on `None`.
  - Batched transactions of `BATCH = 200` in a pass, so a killed run keeps whole batches (`crates/brain-index/src/reindex.rs`).
  - Purging traces of ids that are gone goes through `daemon::forget` (`crates/brain/src/daemon.rs`), which spares ids the follow archive names.
- Invariants:
  - A record is never deleted. Prevents: losing what the person told brain. Binds: T3, T4, T6, T7.
  - Readers open the index and attach the store only through `Index::open` and `db::attach`, never create either file, and get `Updating` until both are whole (each is built under another name and renamed). Prevents: an empty answer that reads as "no notes". Binds: T4, T5, T6, T7.
  - A pass and a command write disjoint fields of a record (a pass the line-mirror and file fields, a command the told fields), except where a changed line is input. Prevents: a pass writing back a stale value over a command. Binds: T4.
  - Durability is set only by `db::open` and `db::attach`; no store sets its own pragmas after them. Prevents: a store opened two ways. Binds: T1, T2, T4.
  - The upgrade builds records by the spec's Migration step 1 (its own id rule), and every pass after it, the upgrade's own included, matches files to records only through `claim`. Prevents: the upgrade and the pass giving one file two identities. Binds: T3, T4, T6 (test: `a_pass_after_the_upgrade_changes_no_record`).
  - Every write to a file brain makes beside its databases (a migration's copy, a daily copy, a store or index being built) goes to a temporary name, is made owner-only, and is put in place by `db::seal` (a database) or `replace_file` (a copy). Prevents: a half file read as whole, a stale `-wal` read as the new database's, and `VACUUM INTO` refusing a leftover. Binds: T1, T6, T7.
  - The store is the truth and the index follows it: the store commits first, and every pass begins by deleting index rows the store does not back (P4). Prevents: a process killed between the two files leaving them disagreeing for good. Binds: T4, T6, T7.
- Registry classes: `hostile-path` (the walk never follows a link, `Vault::read` refuses one; the new file identity read uses `symlink_metadata`, never `metadata`) binds T3, T4. From `CODING_STANDARDS.md`: "A config or state change is safe while the last released daemon still runs" binds T5, T6: a running 0.6.0 process reads `index.db`, never `index-2.db` or `store.db`, so it cannot misread them; what it does once a writer removes `index.db` (a 0.6.0 `brain mcp` that opens again makes an empty `index.db`, which the next writer removes) is shown by the recorded run in Live check 2, and the release notes tell people to restart their AI sessions. "A derived copy names every later change of its source" binds T5 (vectors copied from the old index: the copy is keyed by text, so an edit, removal or return of the note is a different text or the same one, and needs no tracking).
- Docs that move with the code: `ARCHITECTURE.md` (Layers: `brain-index`'s index is no longer the only record; Processes: the pass writes the store; the new files), `docs/release.md` (the 0.7.0 notes, T9), the spec's Today section and step 3 (T9), `crates/brain/src/mcp.rs` `INSTRUCTIONS` (`file_changed` becomes `changed` and `first_seen`).

## Review Focus

1. **A file that cannot be read on one pass** (locked by an editor, briefly gone during an atomic save, under a folder that failed to read): its record keeps everything and is not counted towards gone. Pinned by test: `an_unreadable_note_keeps_its_record_and_is_not_gone` (T4).
2. **Two files that each carry the same frontmatter id** (a duplicated note), arriving in either walk order: the one the record already sat at keeps it, the copy gets a new record, the copy's id is not recorded in `ids`, and nothing is written into either. Pinned by test: `a_duplicated_id_keeps_the_original_in_either_order` (T3).
3. **A swap of two notes' paths between passes** (`a.md` and `b.md` exchanged): each keeps its own record by its file hash. Pinned by test: `a_swap_of_two_notes_keeps_both_records` (T3) and, through the store and the index, test: `a_swap_of_two_notes_through_the_pass` (T4).
4. **The upgrade run twice, or killed anywhere and run again**: the second run finishes what the first left and does nothing more; no vector or id is lost. Pinned by test: `the_upgrade_run_twice_changes_nothing`, test: `a_crash_mid_migration_leaves_no_store` and test: `a_crash_after_the_store_keeps_every_vector` (T6).
5. **A reader that opens while the daemon is mid-upgrade, or with no writer running at all** (an MCP search at startup, or after `brain stop`): it says what is happening and how to finish it, and creates neither file. Pinned by test: `search_before_the_upgrade_says_brain_is_updating`, test: `a_reader_sees_updating_until_the_index_is_complete` (T6) and test: `with_no_writer_running_brain_says_how_to_update` (T5).

## Second executor

none

## Not Built

- `items` (gists of connector items): the spec puts gists in "later"; a later migration adds the table, which "Migrations only add" allows.
- Sources other than `home` (`folder`, `memory`, `rooms`, `served`) and the `<source>:<path>` names for them: 0.8.0 in the spec's Releases; the `sources` table and its `kind` check ship now, with one `home` row per vault.
- The shared folder's effect on sharing, `.brain`, rebinding, the follow ledger's key: plan 2. The store's `vaults` row carries `shared_folder` (always NULL until plan 2) and `fs_identity`.
- `confirm`, `close`, `update`, `link`, made-by-brain hashes and `copy_of`: plan 3. This plan writes `owner`, `confirmed`, `review` and `status` into the record only from file lines, as the spec's "A file's lines are input to it".
- The full fingerprint (status change time, the volume's own id for change detection), cloud-only files, embedding batches, the search stat check, the benchmark: plan 4. This plan's file identity (volume, file id, birth time) is what matching steps 3 and 4 need and nothing more.
- Seven-day removal of unused vectors: plan 4 ("Vectors keyed by model, embedding recipe and a hash of the text embedded" is built here, since a rename must keep its vector; the age-out is part of the speed work).

## Live check

- After T9: on the maintainer's Mac, a copy of a brain home made by the released 0.6.0 binary over a synthetic vault of 500 notes (half with frontmatter ids, half without), with traces present: install this branch's build, start the daemon, and check that `brain status` reports every note, no note was embedded (`embedded` count unchanged, no `embedding` lines in the daemon log), every traced id is still found by `brain search`, and no file's bytes or modified time changed (`shasum` and `stat` lists before and after). Then rename 20 notes in Finder, 10 of them with no id, and check each keeps its id in `brain search --json` and nothing is embedded.
- After T9: with a `brain mcp` of 0.6.0 still running from before the upgrade, record exactly what its next search says (it keeps reading its open, deleted `index.db`, or opens again and makes an empty one that answers nothing) and what the next writer pass does with that file. The release notes quote it, and tell people to restart their AI sessions after updating.

## Handoffs

- brain sync: the store's table and column names as built in T2 (`notes.id` is the record id, `ids`, `history.who` with `sync` allowed, `supersessions`), once T2 merges into this branch, so its seams match the record's shape. Through the chief of staff.
- chief of staff: plans 2 to 4 follow this one, and the release waits for plan 4.

## Library contract

rustix 1.1.6 (the registry copy):

| question | answer | library file:line |
|---|---|---|
| which call gives a file system's id for a path, without following a final link | `rustix::fs::statvfs(path)` follows links, so it is called on the parent folder, which the walk has already checked is no link; it returns `StatVfs { f_fsid: u64, .. }` | rustix-1.1.6/src/fs/abs.rs:288 (`statvfs`), src/backend/libc/fs/types.rs:1119 (`f_fsid`) |
| what `f_fsid` is on macOS | the first word of `statfs`'s `f_fsid`, stable while the volume is mounted; nonzero on APFS (16777231 for `/Users/robin/dev` on the maintainer's Mac, read by the cold review) | measured, 2 December 2026 |
| which call names the file system | `rustix::fs::statfs(path)`, on the parent folder | rustix-1.1.6/src/fs/abs.rs:269 |
| is `fs` a feature to enable | yes, `features = ["process", "fs"]` | rustix-1.1.6/Cargo.toml:97 |

std (Rust 1.93):

| question | answer | library file:line |
|---|---|---|
| file id on Unix | `std::os::unix::fs::MetadataExt::ino()` from `symlink_metadata` | std `os::unix::fs::MetadataExt` |
| birth time | `Metadata::created()`: macOS `st_birthtime`, Linux `statx` when the file system keeps it, an error otherwise | std `fs::Metadata::created` |
| file id on Windows | std's `MetadataExt::file_index` is unstable (`windows_by_handle`), so it is read with windows-sys | std `os::windows::fs::MetadataExt` |
| birth time on Windows | `Metadata::created()` gives the creation time on NTFS and ReFS | std `fs::Metadata::created` |

windows-sys 0.61.2 (the registry copy; features `Win32_Foundation` and `Win32_Storage_FileSystem`):

| question | answer | library file:line |
|---|---|---|
| which call gives a stable file id | `GetFileInformationByHandleEx(handle, FileIdInfo, ..)` fills `FILE_ID_INFO { VolumeSerialNumber: u64, FileId: FILE_ID_128 }`; NTFS and ReFS keep it across a rename within the volume | windows-sys-0.61.2/src/Windows/Win32/Storage/FileSystem/mod.rs:186 (`GetFileInformationByHandleEx`), `:1620` (`FILE_ID_INFO`), `:1910` (`FileIdInfo`) |
| how to open without following a link | `std::fs::OpenOptions` with `custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)` and `access_mode(0)` (attributes only), so a reparse point is read as itself and no read access is needed | std `os::windows::fs::OpenOptionsExt`; windows-sys-0.61.2/src/Windows/Win32/Storage/FileSystem/mod.rs:1501 (`FILE_FLAG_OPEN_REPARSE_POINT`) |
| which call names the file system | `GetVolumeInformationByHandleW(handle, .., file_system_name, ..)`: `NTFS`, `ReFS`, `FAT`, `FAT32`, `exFAT` | windows-sys-0.61.2/src/Windows/Win32/Storage/FileSystem/mod.rs:236 |

File systems with no stable file id: FAT, FAT32 and exFAT on every platform (their ids come from the directory entry, so a rename changes them), and network shares (SMB, CIFS, NFS, WebDAV), whose ids the server may not keep. On those `file_id` returns `None`: step 4 is skipped and step 3 gives a record by bytes only where its old path is empty, so two notes that swap names trade records, as in git (Robin, 3 December 2026), and as the spec allows ("A step that needs a fact the platform cannot give (birth time, a stable file id) is skipped.", spec:79). Unix names the file system with `rustix::fs::statfs` on the parent folder: macOS `f_fstypename` (`msdos`, `exfat`, `smbfs`, `nfs`, `webdav`), Linux `f_type` (`MSDOS_SUPER_MAGIC` 0x4d44, `EXFAT_SUPER_MAGIC` 0x2011bab0, `SMB_SUPER_MAGIC` 0x517b, `CIFS_SUPER_MAGIC` 0xff534d42, `SMB2_SUPER_MAGIC` 0xfe534d42, `NFS_SUPER_MAGIC` 0x6969).

---

## File Structure

- `crates/brain-index/src/db.rs` (modify): `Durability`, the copy before a migration, opening only what exists.
- `crates/brain-index/src/files.rs` (create): the file names in the data folder, the one place they are spelled.
- `crates/brain-index/migrations/store/0001_store.sql` (create): the store's first schema.
- `crates/brain-index/migrations/index2/0001_index.sql` (create): the new index's schema (rows keyed by record id, vectors keyed by text).
- `crates/brain-index/src/store.rs` (create): `Store`, records and history, daily copies and restore.
- `crates/brain-index/src/identity.rs` (create): the six matching steps, a pure function.
- `crates/brain-index/src/reindex.rs` (modify): the pass, writing the record and the index.
- `crates/brain-index/src/upgrade.rs` (create): making the store and the new index, from the walk and the old index.
- `crates/brain-index/src/lib.rs`, `search.rs`, `embed.rs`, `recent.rs` (modify): readers through the view, vectors by text, dates.
- `crates/brain-platform/src/fs.rs` (modify): `FileId`, `file_id` and `stable_ids`.
- `crates/brain-note/src/note.rs`, `crates/brain-note/src/dates.rs` (modify): the lines the record mirrors, the note's own title, where each date came from.
- `crates/brain-reflex/src/store.rs` (modify): passes durability to `db::open`.
- `crates/brain/src/daemon.rs`, `cli.rs`, `mcp.rs`, `brief.rs`, `calls.rs`, `setup.rs`, `import/archived.rs`, `open.rs` (modify): open by the new name, upgrade under the writer lock, show `changed` and `first_seen`, name lost confirmations.
- Tests: `crates/brain-index/tests/it/store.rs`, `identity.rs`, `upgrade.rs` (create), `crates/brain-index/tests/fixtures/store/` (create), `crates/brain/tests/it/record.rs` (create), `crates/brain-repo-rules/tests/rules.rs` (modify).

---

### Task 1: The opener takes durability, and copies a store before migrating it

**Files:**
- Modify: `crates/brain-index/src/db.rs`
- Modify: every caller of `db::open`: `crates/brain-index/src/activity.rs`, `crates/brain-index/src/sessions.rs` (`open` and `take_over`), `crates/brain-index/src/lib.rs`, `crates/brain-reflex/src/store.rs` (`Verdicts::open`), and the test `crates/brain-index/tests/it/latest.rs` (until T4 removes that test)
- Create: `crates/brain-index/tests/it/store.rs` (add `mod store;` to `crates/brain-index/tests/it/main.rs`)

**Interfaces:**
- Produces:
  - `pub enum Durability { Normal, Full }` in `db.rs`. `Normal` is today's `synchronous = NORMAL` and no copy. `Full` is `synchronous = FULL` and, when a migration is about to run on a database whose schema version is at least 1, a copy `<file>.v<version>` beside it before the migration transaction starts, written by creating an empty owner-only file `<file>.v<version>.tmp.<pid>` (`ensure_private_file`; `VACUUM INTO` writes into an empty existing file, so the copy is never readable by others, even for a moment), `VACUUM INTO` it, then renaming it over any existing `<file>.v<version>` (with `std::fs::rename` in T1; T6 swaps in `replace_file`).
  - `pub fn open(path: &Path, migrations: &[&str], durability: Durability) -> anyhow::Result<Connection>`: as today, with durability.
  - `pub fn open_existing(path: &Path, migrations: &[&str], durability: Durability) -> anyhow::Result<Option<Connection>>`: `Ok(None)` when no file is at `path`, creating nothing (no folder, no file); otherwise `open`.
  - The copy `<file>.v<N>` is removed by an `open` with `Full` that runs no migration, in a process that started after the copy was written: the process's start is `static STARTED: LazyLock<SystemTime>`, forced at the top of `open`, and a copy whose modified time is before `STARTED` is removed.

- [ ] **Step 1: Write the failing tests** in `crates/brain-index/tests/it/store.rs`:
  - `a_durable_database_syncs_fully`: `db::open(path, &["CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);"], Durability::Full)` then `PRAGMA synchronous` reads `2`; with `Durability::Normal` it reads `1`.
  - `a_migration_is_preceded_by_a_copy`: open with one migration that creates `meta` and a table `t` and inserts `('a')`; close; open with that migration plus a second one, `INSERT INTO t VALUES ('b');`. Assert `store.db.v1` exists beside it and `SELECT group_concat(x) FROM t` on the copy is `a`, on the store `a,b`. A first open (version 0) makes no copy: assert no `*.v0` file.
  - `the_copy_goes_at_the_next_clean_start`: after the above, set the copy's modified time to one hour ago (`filetime` is not a dependency: use `std::fs::File::set_modified`), open again with both migrations: the copy is gone. A second test, `the_copy_stays_in_the_process_that_migrated`, opens again at once without changing the time: the copy is still there.
  - `a_left_copy_does_not_block_the_next_migration`: leave `store.db.v1` and a `store.db.v1.tmp` in place from a run cut short, then open with the second migration again on a fresh version-1 store: it migrates, and the copy holds the version-1 rows. On unix the copy's mode is `0o600`.
  - A newer store is refused by the existing `a_newer_schema_is_refused` (`crates/brain-index/tests/it/main.rs`), whose text T4 changes to `brain's 1`; no new test for it.
  - `open_existing_creates_nothing`: `open_existing(dir/"sub"/"x.db", ...)` returns `None`, and neither `sub` nor the file exists afterwards.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it store::` Expected: FAIL to compile (`Durability` not found).
- [ ] **Step 3: Implement** `Durability`, the new `open` and `open_existing` in `crates/brain-index/src/db.rs`. The copy is made inside `migrate` after the `Immediate` transaction has read the version again and before the first migration runs, outside the transaction: roll the transaction back, run `VACUUM INTO` on the connection (it cannot run inside a transaction), then start an `Immediate` transaction again and read the version once more; if another opener migrated meanwhile, there is nothing to run. Pass `Durability::Normal` from every caller listed above.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run -p brain-index` Expected: PASS, every existing test included.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-index crates/brain-reflex
git commit -m "feat: open a database with full sync and a copy before each migration"
```

### Task 2: The store's schema, `Store`, and an upgrade test per released schema

**Files:**
- Create: `crates/brain-index/migrations/store/0001_store.sql`, `crates/brain-index/src/store.rs`, `crates/brain-index/src/files.rs`
- Create: `crates/brain-index/tests/fixtures/store/1.sql`
- Modify: `crates/brain-index/src/lib.rs` (`pub mod store; pub mod files;`)
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Test: `crates/brain-index/tests/it/store.rs`

**Interfaces:**
- Consumes: `db::open`, `db::open_existing`, `Durability::Full` (T1).
- Produces:
  - `files.rs`: `pub const STORE: &str = "store.db"; pub const INDEX: &str = "index-2.db"; pub const OLD_INDEX: &str = "index.db"; pub const COPIES: &str = "store-copies"; pub const MADE: &str = "store.made";` and nothing else.
  - The schema, `0001_store.sql`, exactly these tables and columns (the record's shape the spec's table gives; sync reads it):
    - `meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)`
    - `vaults(id TEXT PRIMARY KEY, path TEXT NOT NULL, fs_identity TEXT, save_folder TEXT NOT NULL, shared_folder TEXT, made INTEGER NOT NULL CHECK (made IN (0, 1)))`
    - `sources(id INTEGER PRIMARY KEY, vault TEXT NOT NULL REFERENCES vaults(id), kind TEXT NOT NULL CHECK (kind IN ('home', 'folder', 'memory', 'rooms', 'served')), name TEXT NOT NULL, path TEXT NOT NULL, served_at TEXT, served_by TEXT, UNIQUE (vault, name))`
    - `notes(id TEXT PRIMARY KEY, source INTEGER NOT NULL REFERENCES sources(id), path TEXT NOT NULL, path_hashed INTEGER NOT NULL DEFAULT 0, volume INTEGER, file_id BLOB, birth_ns INTEGER, size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL, file_hash BLOB NOT NULL, words_hash BLOB NOT NULL, here INTEGER NOT NULL CHECK (here IN (0, 1)), missed INTEGER NOT NULL DEFAULT 0, gone_at TEXT, purge_owed_at TEXT, made_hash BLOB, kept TEXT CHECK (kept IN ('kept', 'skipped')), status TEXT CHECK (status IN ('open', 'done')), status_at TEXT, owner TEXT, confirmed TEXT, confirmed_hash BLOB, review TEXT, line_owner TEXT, line_confirmed TEXT, line_review TEXT, line_status TEXT, first_seen TEXT NOT NULL, changed TEXT, changed_file_ns INTEGER, said TEXT, said_from TEXT)`, with `CREATE UNIQUE INDEX notes_here ON notes(source, path) WHERE here = 1 AND missed = 0` (a record missed once gives up its path, so a new file there is never refused) and `CREATE INDEX notes_file_hash ON notes(file_hash)`. File identity is stored all three or none: `volume` as the `u64` cast to `i64`, `file_id` as the `u128` in 16 big-endian bytes, `birth_ns` through `i64::try_from` (a time that does not fit stores none of the three). rusqlite 0.41 with `bundled` binds none of `u64`, `u128` or `i128`, so these are the encodings. `claim` compares `FileId` in Rust; no SQL compares or indexes `file_id`.
    - `ids(id TEXT PRIMARY KEY, note TEXT NOT NULL REFERENCES notes(id))`
    - `history(id INTEGER PRIMARY KEY, note TEXT NOT NULL REFERENCES notes(id), at TEXT NOT NULL, what TEXT NOT NULL CHECK (what IN ('new', 'changed', 'moved', 'gone', 'returned', 'told')), old_path TEXT, new_path TEXT, file_hash BLOB, size INTEGER, file_ns INTEGER, who TEXT NOT NULL CHECK (who IN ('pass', 'command', 'sync')))`
    - `confirmed_words(note TEXT PRIMARY KEY REFERENCES notes(id), title TEXT NOT NULL, body TEXT NOT NULL)`
    - `supersessions(id INTEGER PRIMARY KEY, from_note TEXT NOT NULL REFERENCES notes(id), to_note TEXT NOT NULL REFERENCES notes(id), kind TEXT NOT NULL CHECK (kind IN ('corrects', 'supersedes', 'copy_of')), by TEXT NOT NULL CHECK (by IN ('command', 'proposal')), state TEXT NOT NULL CHECK (state IN ('proposed', 'accepted', 'refused')), at TEXT NOT NULL, UNIQUE (from_note, to_note, kind))`
  - `store.rs`: `pub const MIGRATIONS: &[&str]` (the one file); `pub struct Store { conn: Connection }`; `impl Store { pub fn open(data: &Path) -> anyhow::Result<Store> }` (existing only: `Err(Updating)` when `store.db` is missing). T7 and T9 add the methods they call; tests read rows with SQL.
  - `#[derive(Debug)] pub struct Updating;` with `Display` "brain is updating its record of your notes" and `impl std::error::Error`; what a person is told is T5's `updating`.

- [ ] **Step 1: Write the failing tests.**
  - In `crates/brain-index/tests/it/store.rs`, `every_released_store_upgrades_with_what_it_was_told`: for each `crates/brain-index/tests/fixtures/store/<N>.sql` (a schema at version N plus real-shaped rows), load it into a fresh database with `execute_batch`, then `Store::open` it, then assert every row of `notes` (`id, owner, confirmed, confirmed_hash, review, kept, status, status_at`), `ids`, `history`, `confirmed_words` and `supersessions` is as the fixture wrote it (read them from the fixture database before opening, compare after). The fixture `1.sql` is the schema of `0001_store.sql`, `meta.schema_version = 1`, and at least: one vault, one `home` source, three notes (one confirmed with `confirmed_words`, one with an owner and review, one gone with a hashed path), two `ids` rows, four `history` rows, one `supersessions` row of each `kind`. With one released schema nothing migrates yet, so the test also runs its comparison over a planted second migration, `UPDATE notes SET owner = NULL;`, applied through `db::open` with `MIGRATIONS` plus that line, and asserts the comparison fails: the check goes red when a migration loses what was told.
  - `the_store_refuses_to_open_when_missing`: `Store::open(empty_dir)` is an error that downcasts to `Updating`, and `store.db` does not exist after.
  - In `crates/brain-repo-rules/tests/rules.rs`, `every_store_schema_has_a_fixture`: the count of `include_str!("../migrations/store/` lines in `crates/brain-index/src/store.rs` equals the highest `N` among `crates/brain-index/tests/fixtures/store/<N>.sql`, and every `N` from 1 to it exists.
  - `store_migrations_only_add`: for each file in `crates/brain-index/migrations/store/`, case-insensitively, no `DROP `, no `RENAME`, no `DELETE FROM notes`, and no `UPDATE`/`DELETE` statement whose text names a told column or one of `ids`, `history`, `confirmed_words`, `supersessions`. A planted case: the rule's own test function run on a string `"ALTER TABLE notes DROP COLUMN owner;"` reports it (write the check as `fn removes_told(sql: &str) -> bool` and test it on the planted strings and on `0001_store.sql`).
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it store:: && cargo nextest run -p brain-repo-rules` Expected: FAIL (no `Store`, no fixture).
- [ ] **Step 3: Implement** the schema, `files.rs`, `store.rs` with `Durability::Full`, and the fixture `1.sql` (write it by dumping a store made by the code, then add the rows by hand).
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run -p brain-index -p brain-repo-rules` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-index crates/brain-repo-rules
git commit -m "feat: add brain's own store, with a fixture for every schema and a rule that migrations only add"
```

### Task 3: Who a note is: file identity and the six matching steps

**Files:**
- Modify: `crates/brain-platform/src/fs.rs`, `crates/brain-platform/Cargo.toml` (rustix moves from `[target.'cfg(target_os = "macos")'.dependencies]` to `[target.'cfg(unix)'.dependencies]` with `features = ["process", "fs"]`, since Linux CI builds `file_id` too; `windows-sys = { version = "0.61", features = ["Win32_Foundation", "Win32_Storage_FileSystem"] }` under `[target.'cfg(windows)'.dependencies]`)
- Create: `crates/brain-index/src/identity.rs`
- Create: `crates/brain-index/tests/it/identity.rs` (`mod identity;` in `crates/brain-index/tests/it/main.rs`)
- Test: the `brain-platform` test file that tests `fs.rs`, under `crates/brain-platform/tests/it/`

**Interfaces:**
- Produces:
  - `brain_platform::fs::FileId { pub volume: u64, pub file: u128, pub birth_ns: i128 }` (derive `Clone, Copy, Debug, PartialEq, Eq, Hash`) and `pub fn file_id(path: &Path) -> std::io::Result<Option<FileId>>`. Unix: `symlink_metadata` for `ino` and `created()`, `statvfs(parent)` for `f_fsid`, `statfs(parent)` for the file system's name. Windows: the handle opened as the contract says, `FILE_ID_INFO` for volume and file, `created()` for birth, `GetVolumeInformationByHandleW` for the name. `Ok(None)` when `created()` is unsupported, the volume id is 0, or `stable_ids` says no.
  - `pub fn stable_ids(file_system: &str) -> bool`: `false` for the names the contract lists (compared without case; on Linux the magic number is turned into its name first), `true` otherwise. The one list of them, read by both the Unix and Windows paths.
  - `brain_index::identity`:
    - `pub struct Held { pub id: Uuid, pub path: String, pub path_hashed: bool, pub file_hash: [u8; 32], pub file: Option<FileId>, pub here_last_pass: bool, pub ids: Vec<Uuid> }` (`path` is `sha256:<hex>` once hashed, T9; `ids` are the record's other ids). A held record is at a seen path when `path == seen.path`, or when `path_hashed` and `path` is `sha256:` plus the hex of `seen.path`'s SHA-256, so a small gone note put back where it was returns by step 1.
    - `pub struct Seen { pub path: String, pub file_hash: [u8; 32], pub size: u64, pub file: Option<FileId>, pub frontmatter_id: Option<Uuid> }`.
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Step { SamePathSameHash, FrontmatterId, SameHashElsewhere, SameFileElsewhere, SamePath, New }`.
    - `pub struct Claimed { pub seen: usize, pub id: Uuid, pub step: Step }`.
    - `pub fn claim(held: &[Held], seen: &[Seen], mut new_id: impl FnMut() -> Uuid) -> Vec<Claimed>`: one `Claimed` per `seen`, in `seen` order. Each step runs over what earlier steps left, in the spec's order (spec:72-77), with these readings:
      1. `SamePathSameHash`: a held record at `seen.path` with the same `file_hash`. Two held records there with that hash (a gone one and the one here): the one `here_last_pass` takes it.
      2. `FrontmatterId`: `seen.frontmatter_id` equals a held record's `id` or one of its `ids`, exactly one unclaimed `seen` carries it, and `seen.path` is not the path of a held record with `here_last_pass` (that one is left for step 5).
      3. `SameHashElsewhere`: `seen.path` is not the record's path, `seen.size >= 64`, exactly one unclaimed `seen` and exactly one unclaimed held record share the hash, and either no `seen` file is at the record's path, or the record's `file` equals `seen.file`. One reading the spec left open, ruled by the chief of staff on 2 December 2026 under Robin's standing go (Robin can overrule): a record follows the note's identity, not its bytes. When the record's `file` is known and another unclaimed `seen` carries it, step 3 does not take the hash match, because that other file is the note itself (moved and edited) and step 4 gives it the record; a copy made before the edit is then new, as the spec's "A copy gets a new record" says.
      4. `SameFileElsewhere`: `seen.path` is not the record's path, both `file` are `Some` and equal, and either no `seen` file is at the record's path, or the `seen` file at that path has a different `file_hash` from the record.
      5. `SamePath`: a held record with `here_last_pass` and `path == seen.path`.
      6. `New`: id is `seen.frontmatter_id` when it is `Some` and no held record has it as `id` or in `ids` and no earlier `Claimed` took it; else `new_id()`.
- [ ] **Step 1: Write the failing tests** in `crates/brain-index/tests/it/identity.rs`, each a call to `claim` with `Held` and `Seen` built inline and `new_id` returning `Uuid::from_u128(1000 + n)`:
  - one per step: `the_same_path_and_bytes_keep_the_record`, `a_frontmatter_id_follows_its_note`, `a_renamed_note_keeps_its_record_by_its_bytes`, `a_moved_and_edited_note_keeps_its_record_by_its_file`, `an_edited_note_keeps_its_record_by_its_place`, `a_new_note_takes_its_own_id_when_free`, each asserting the `Step` and the id.
  - `a_swap_of_two_notes_keeps_both_records`: held `a.md` (hash A), `b.md` (hash B); seen `a.md` with hash B, `b.md` with hash A: each seen gets the record whose hash it has, by `SameHashElsewhere`.
  - `a_rename_with_an_edit_across_a_copy_keeps_the_record_by_its_file`: held `x.md` hash X, file F; seen `y.md` hash X2, file F (the note, renamed and edited), and `x-copy.md` hash X, file G (a copy made before the edit); no file at `x.md`. `y.md` keeps the record by `SameFileElsewhere`; `x-copy.md` is `New`. With file identity unknown (`file: None` on both sides, as on FAT, exFAT or a network share), `x-copy.md` keeps it by `SameHashElsewhere` and `y.md` is `New`: assert both cases.
  - `an_editor_that_replaces_the_file_keeps_the_record`: held `n.md` file F, here last pass; seen `n.md` file G (new inode), new hash: `SamePath`.
  - `a_duplicated_then_edited_original_keeps_its_record`: held `n.md` hash H file F; seen `n.md` hash H2 file F (edited), `n copy.md` hash H file G: `n.md` keeps the record by `SamePath` (step 4 needs another path), and `n copy.md` is `New`. Assert both `Step`s.
  - `a_rotated_note_keeps_its_record`: held `today.md` hash T file F; seen `2026-12-01.md` hash T2 file F, and a new `today.md` hash N file G: the old record follows file F to `2026-12-01.md` by step 4 (its old path now holds a different file), and `today.md` is `New`.
  - `a_branch_switch_and_back_keeps_every_record`: run `claim` three times, feeding each result in as the next `held`: the note's bytes change and change back; the id is the same all three times.
  - `blank_notes_do_not_trade_identities`: two held 10-byte notes with the same hash at `a.md` and `b.md`, both gone; seen one 10-byte file with that hash at `c.md`: it is `New`.
  - `a_duplicated_id_keeps_the_original_in_either_order`: held `a.md` with id U; seen `a.md` (edited, carries U) and `copy.md` (carries U), in both orders: `a.md` gets U, `copy.md` is `New` with a new id, never U.
  - `a_moved_and_rewritten_note_is_one_gone_and_one_new`: held `a.md` file F hash A, here; seen `b.md` file G hash B, no `a.md`: `b.md` is `New`, and the held record is claimed by nothing.
  - `a_new_file_at_a_gone_path_is_new`: held `a.md` not `here_last_pass`; seen `a.md` with another hash and file: `New`.
  - `a_small_gone_note_put_back_returns_by_its_place_and_bytes`: held with `path_hashed` and the hash of `a.md`, a 20-byte file hash S; seen `a.md` hash S: `SamePathSameHash`.
  - In `brain-platform`'s tests, run on all three CI runners (`macos-15`, `ubuntu-24.04`, `windows-2025`) with no `cfg`: `a_file_keeps_its_id_through_a_rename` (`file_id` is `Some` and equal before and after `fs::rename`, in a folder made with `tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))`, which is on the runner's main disk: APFS, ext4 and NTFS all keep ids and birth times there), `a_replaced_file_has_another_id` (write `b`, rename it over `a`: a different `file`), `a_link_is_not_followed` (unix: a symlink's id is not its target's; windows: skipped only where creating a symlink needs a privilege the runner lacks, and the test says so in its output).
  - `file_systems_without_stable_ids_fall_back_to_bytes`: `stable_ids` is false for `msdos`, `exfat`, `FAT32`, `FAT`, `smbfs`, `cifs`, `nfs`, `webdav` in any case, and true for `apfs`, `ext4`, `NTFS`, `ReFS`; and, in `crates/brain-index/tests/it/identity.rs`, the `file: None` half of `a_rename_with_an_edit_across_a_copy_keeps_the_record_by_its_file` is that fallback's behaviour.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it identity:: && cargo nextest run -p brain-platform` Expected: FAIL to compile.
- [ ] **Step 3: Implement** `file_id` and `claim`. In `claim`, keep `claimed_held: HashSet<usize>` and `claimed_seen: Vec<Option<Claimed>>`, and index both sides by path, hash and file once at the top.
- [ ] **Step 4: Run them to see them pass.** Same command. Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-platform crates/brain-index
git commit -m "feat: tell who a note is by its place, id, bytes and file, in six ordered steps"
```

### Task 4: The pass writes the record

**Files:**
- Modify: `crates/brain-index/src/reindex.rs`, `crates/brain-index/src/lib.rs`, `crates/brain-index/src/db.rs` (`attach`), `crates/brain-index/src/embed.rs` (`input` becomes `pub(crate)`, `RECIPE`), `crates/brain-index/Cargo.toml` (`sha2.workspace = true`)
- Modify: `crates/brain-note/src/note.rs`, `crates/brain-note/src/dates.rs` (the lines the record mirrors, the source of each date)
- Create: `crates/brain-index/migrations/index2/0001_index.sql`
- Create: `crates/brain-index/tests/fixtures/index-0.6.0/` (by `git mv` of `crates/brain-index/migrations/0001_notes.sql` and `0002_dates.sql`)
- Test: `crates/brain-index/tests/it/store.rs`, `crates/brain-note/tests/it/` (the note parsing tests), and every existing brain-index test file that calls `reindex` (`edges.rs`, `embed.rs`, `latest.rs`, `main.rs`, `search.rs` under `crates/brain-index/tests/it/`)

**Interfaces:**
- Consumes: `identity::claim`, `Held`, `Seen`, `Step` (T3); `brain_platform::fs::file_id` (T3); `files` (T2); the store schema (T2); `db::open`, `db::open_existing` (T1).
- Produces:
  - `Note` gains `confirmed: Option<Date>`, `status: Option<String>` (`open` or `done`, anything else `None`), `lines: Lines` where `pub struct Lines { pub owner: Option<String>, pub confirmed: Option<String>, pub review: Option<String>, pub status: Option<String> }` holds each line's raw text as written (so a `review: soon` line is mirrored as `soon` and sets no `review`), `own_title: Option<String>` (the frontmatter `title` or the first `# ` heading, never the stem), and `said_from: Vec<&'static str>` beside `dates`, one of `date`, `created`, `name`, `line`, `memory-line`, `modified` per candidate (`candidates` in `dates.rs` returns `Vec<(Date, &'static str)>`).
  - `words_hash = sha256(own_title.unwrap_or("") + "\n" + body)`: the person's words. A title taken from the file name is not counted, so a pure rename never reads as changed words.
  - `text_hash = sha256(input(title, tags, body))`, `input` from `embed.rs`: what a vector is made from. A title taken from the file name is counted, since the model saw it.
  - `crates/brain-index/migrations/index2/0001_index.sql`: the old two files folded into one, with `notes.note TEXT NOT NULL UNIQUE` (the record id) in place of `note_uuid`, `notes.frontmatter_id TEXT` (the id the file itself holds, for `correct`'s `corrects:` line), `notes.text_hash BLOB NOT NULL`, no `embeddings`, and `vectors(model TEXT NOT NULL, recipe INTEGER NOT NULL, text_hash BLOB NOT NULL, data BLOB NOT NULL, used TEXT NOT NULL, PRIMARY KEY (model, recipe, text_hash))`. `meta` keeps `rules`, and its `vault` row holds the vault id. `INDEX_MIGRATIONS` names this file only.
  - `db::attach(conn: &Connection, path: &Path, schema: &str, migrations: &[&str]) -> anyhow::Result<()>`: refuses a missing file (`Updating`), attaches it under `schema` by a `file:` URI with `mode=rw` whose path is percent-encoded (every byte outside `A-Za-z0-9-._~/`, and on Windows the URI is `file:///C:/...`), sets `PRAGMA <schema>.synchronous = FULL`, and refuses a schema version above `migrations.len()` (`Newer`) or below it (`Updating`: only a writer migrates). The one place an attached store is opened.
  - `Index::open(data: &Path) -> anyhow::Result<Index>`: `open_existing` on `files::INDEX` (`Updating` when missing), then `db::attach` of `files::STORE` as `store` with `store::MIGRATIONS`, then `CREATE TEMP VIEW known AS SELECT n.*, s.owner AS told_owner, s.review AS told_review, s.confirmed, s.confirmed_hash, s.kept, s.status, s.status_at, s.first_seen, s.changed, s.changed_file_ns, s.said AS told_said FROM main.notes n JOIN store.notes s ON s.id = n.note`. `Index::open(path)` over a file goes; every caller passes the data folder.
  - `Index::building(data: &Path) -> anyhow::Result<Index>`: `db::open` on `index-2.db.building` (removing a leftover one and its `-wal` and `-shm` first) with the store attached; only T6's `ready` calls it, and renames the file into place.
  - `Index::reindex(&mut self, vault: &Vault, now: Timestamp) -> anyhow::Result<Reindexed>`, `today` being `now` in the system zone. `Reindexed` keeps `added`, `changed`, `removed`, `skipped`, `gone`; adds `moved`; loses `unidentified` (and `Stats::unidentified`, `daemon.rs` `summary`'s count and `brain status`'s `unidentified` key with it).
  - `pub const RECIPE: i64 = 1;` in `embed.rs`.
- The pass is one decision list. Each row is decided in order, first match wins, and each has one test:

  **Before the walk**

  | # | When | Then | Test |
  |---|---|---|---|
  | P1 | the vault folder is not there | fail, change nothing (today's rule) | test: `a_missing_vault_changes_no_record` |
  | P2 | the store has no `vaults` row whose `path` is the vault root | insert one (new UUIDv7 id, `save_folder = '0-inbox'`, `made` by T6's rule) and its `home` source; a vault row for another path is left as it is, its records neither walked nor marked gone (spec:64) | test: `a_second_vault_leaves_the_first_ones_records` |
  | P3 | the index's `meta.vault` is not this vault's id | delete every index row and set it (today's `belong_to`, by id) | test: `switching_vaults_empties_the_index_not_the_store` |
  | P4 | index rows whose `note` has no record, or whose record is gone or missed, or at another path, or holds another `size` or `mtime_ns` | delete them. The store is the truth and the index follows it: every write of a pass commits to the store before the index, so a process killed between the two files leaves the index behind the store, and this row mends it | test: `index_rows_with_no_record_are_dropped`, test: `a_cut_between_the_two_files_is_mended_by_the_next_pass` |

  **For each entry the walk gives**

  | # | When | Then | Test |
  |---|---|---|---|
  | W1 | `Skipped` as `Unreadable` (the file, or a folder holding it), or a `Note` entry whose stat or read fails | its records are seen: untouched, not missed; index rows kept | test: `an_unreadable_note_keeps_its_record_and_is_not_gone` |
  | W2 | `Skipped` as `Link`, `TooLarge` or `NotUtf8` | records seen and untouched; index row deleted, as today | test: `a_note_that_becomes_too_large_keeps_its_record_but_leaves_search` |
  | W3 | a memory copy that `holds_secret` or `is_withheld` | record seen and untouched; index row deleted; its `confirmed_words` row deleted (spec:62) | test: `a_note_withheld_for_a_secret_keeps_its_record_and_loses_its_words` |
  | W4 | the store holds a record here at this path (`here = 1`, `missed = 0`) whose `size` and `mtime_ns` equal the file's, the index holds a row for that record at this path, and `meta.rules` is current | claimed by `SamePathSameHash` with no read and nothing written | test: `an_unchanged_note_is_not_read` |
  | W5 | anything else | read, hash and parse, and go into `claim` | (the rows below) |

  **For each claim** (all path moves of the pass are written first: one store transaction in two phases, every moving record's `path` set to `"\u{0}" + id`, then each to its new path, so a swap or a rotation never meets a unique index; then the same for the index rows. Content then goes in batches of 200, each batch committed to the store and then to the index)

  | # | When | Then | Test |
  |---|---|---|---|
  | C1 | `New` | insert the record: `first_seen = today`, `here = 1`, `said` the candidates space-separated as the index stores them today, `said_from` their sources in the same order; history `new` | test: `a_new_note_gets_a_record` |
  | C2 | any other step, the path differs | history `moved` (`old_path`, `new_path`) | test: `a_swap_of_two_notes_through_the_pass`, test: `a_rotated_note_through_the_pass` |
  | C3 | `words_hash` differs | `changed = today`, `changed_file_ns`, history `changed` | test: `a_pure_rename_is_moved_not_changed` (one note with a heading, one titled by its file name) |
  | C4 | the record was gone (`here = 0`) | `here = 1`, `missed = 0`, `path_hashed = 0`, path set again, history `returned` | test: `a_hashed_record_returns_by_its_bytes` (T9) |
  | C5 | always, for a claimed record | update the file fields and `missed = 0` | test: `an_edited_note_keeps_its_record` |
  | C6 | the file's `frontmatter_id` is not the record's id or in `ids`, and no record holds it | insert it into `ids` (spec:83) | test: `an_id_an_older_brain_wrote_is_recorded_on_return` |
  | C7 | a line (`owner`, `confirmed`, `review`, `status`) differs from `line_<x>` | set `line_<x>` to it, and `<x>` to its parsed value (or NULL when it does not parse); `status` also sets `status_at = today`; history `told` by `pass` | test: `a_pass_keeps_what_a_command_set_while_the_line_is_unchanged` |
  | C8 | a line was removed | clear `<x>` only `WHERE <x> IS line_<x>` and clear `line_<x>` | (same test, its third and fourth cases) |
  | C9 | always | the index row, keyed by `note`, with `text_hash`; `embedded = 1` when `vectors` holds `(meta.model, RECIPE, text_hash)`, else 0 | test: `a_renamed_note_with_no_id_keeps_its_record_history_and_vector` |

  **Records of this vault's `home` source that no claim and no W1 to W3 saw**

  | # | When | Then | Test |
  |---|---|---|---|
  | G1 | `here = 1`, `missed = 0` | `missed = 1`; its index row deleted (search stops showing a file that is not there); it gives up its path (`notes_here`) | test: `a_note_is_gone_after_two_passes` (first half), test: `a_new_file_at_the_path_of_a_missed_note_is_new` |
  | G2 | `here = 1`, `missed = 1` | `here = 0`, `gone_at = now`, history `gone`, `purge_owed_at` set unless already owed; `confirmed_words` row deleted | (same test, second half) |

  `Reindexed.gone` is read from the store at the end of the pass: every record with `purge_owed_at` set, which a record takes when it goes (G2), when a read note whose index row was `shared` stops being shared, and when a shared note leaves search (W2, W3), each in the store transaction before the index changes, so a kill before the daemon purges loses nothing; `Store::mark_purged` clears it (the chief's ruling, 2026-12-02).

- [ ] **Step 1: Write the failing tests** named in the tables, in `crates/brain-index/tests/it/store.rs`, with these specifics:
  - `an_unreadable_note_keeps_its_record_and_is_not_gone` (unix, skipped with a printed reason when run as root): index `a.md`; set its mtime one minute later, so the pass must read it; `chmod 000`; two passes: `skipped` holds `a.md` as `unreadable`, the record is `here = 1`, `missed = 0`, and history has only `new`.
  - `a_renamed_note_with_no_id_keeps_its_record_history_and_vector`: `a.md` is `# Watering\n\n` plus 200 bytes of text, no frontmatter; index, embed with `HashEmbedder`; rename to `b.md`; pass: the same record at `b.md`, history `new` then `moved` (`a.md` to `b.md`), no `changed` row, `vectors` count unchanged, `embedded = 1`, `moved == 1`.
  - `a_note_titled_by_its_file_name_is_embedded_again_after_a_rename`: as above without the heading: `embedded = 0` after, and still no `changed` history row (C3 by `words_hash`).
  - `a_swap_of_two_notes_through_the_pass` and `a_rotated_note_through_the_pass`: the T3 cases (`a.md` and `b.md` exchanged; `today.md` moved to `2026-12-01.md` and a new `today.md` written) through `reindex`: the pass succeeds, each record keeps its id, `moved` rows are written, and `fts` finds each note's word at its new path.
  - `a_pass_keeps_what_a_command_set_while_the_line_is_unchanged`: four cases as before (body edit keeps the command's value; a changed line wins; a removed line clears the record only while it holds that line's value; a command's later value survives the removal).
  - `a_deleted_index_is_rebuilt_with_every_record_kept`: index five notes; delete `index-2.db`; `Index::building`, rename, pass: every record id is the same, no new history row, `note_count() == 5`, and `fts` finds a word of each.
  - `a_new_file_at_the_path_of_a_missed_note_is_new`: index `a.md`; delete it; pass (missed once); write a different `a.md`; pass: it succeeds, the new file has a new record, and on the next pass the first record is gone.
  - `a_cut_between_the_two_files_is_mended_by_the_next_pass`: index `a.md` and `b.md`; swap them; run the pass's store writes only (`BRAIN_TEST_ABORT_AT=store-committed`, in a child process as T6's abort tests run), then a whole pass: it succeeds, both records keep their ids, and `fts` finds each note at its new path. A second case restores an unchanged file after one missed pass, with the index row already deleted: the next pass reads it and gives it a row.
  - `gone_ids_survive_a_cut_before_the_purge`: a note gone by two passes; `Store::mark_purged` not called (the test calls `reindex` directly); the next `reindex` returns its id in `gone` again; after `mark_purged`, it does not.
  - `a_file_id_round_trips_through_the_store`: a `FileId` with `volume = u64::MAX`, `file = u128::MAX` and a birth time written and read back equal; one whose birth time does not fit in `i64` nanoseconds stores none of the three.
  - `history_holds_no_body_text`, `a_pass_writes_no_file` (a guard: it passes on today's code too, which writes no file since 0.5.2), `an_id_an_older_brain_wrote_is_recorded_on_return` as before.
  - `db::attach`: `an_attached_store_from_a_newer_brain_is_refused` (a store at schema 2 attached by a brain that knows 1 is `Newer`); `an_odd_data_folder_attaches_the_store_and_makes_no_file` (a data folder named `a b#c%d`: `Index::open` attaches the store, the view reads its rows, and the folder holds no file but the two databases and their `-wal`/`-shm`); `the_attached_store_syncs_fully` (`PRAGMA store.synchronous` reads 2 through `Index::open`).
  - In `crates/brain-note/tests/it/`, `the_lines_brain_mirrors_are_read_as_written`: `confirmed: 2026-11-01`, `status: open`, `review: soon` give `confirmed` Some, `status` Some("open"), `review` None, and `lines.review == Some("soon")`; and `a_date_says_where_it_came_from`: a note with `date:` in frontmatter and a date in its name gives `said_from == ["date", "name"]`.
  - The existing tests: `Fixture` in `crates/brain-index/tests/it/main.rs` gains `fn pass(&self, idx: &mut Index) -> Reindexed` (calls `reindex(&self.vault(), now())`), and every `reindex(&f.vault())` in `edges.rs`, `embed.rs`, `latest.rs`, `main.rs`, `search.rs` becomes `f.pass(&mut idx)`; `db()` reads `files::INDEX`; `uuid_of` reads `note`. `search.rs:75` (a note with no id has no `note_uuid`) is rewritten to assert the note has a record id and its `frontmatter_id` is NULL. `an_existing_index_gets_its_dates_on_upgrade` (`latest.rs`) goes: no old index is migrated any more, and T6's `confirmations_owners_and_reviews_come_from_the_lines` reads dates on upgrade. `a_newer_schema_is_refused` (`main.rs`) asserts `brain's 1`. `a_killed_reindex_resumes_clean` keeps its 200: `BRAIN_TEST_ABORT_AFTER_NOTES` counts index rows written, as today. The `unidentified` asserts in `edges.rs` and `main.rs` assert instead that every row has a `note`. The commit message names each changed test.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index -p brain-note` Expected: FAIL.
- [ ] **Step 3: Implement** the decision list in `reindex.rs`, `db::attach`, `Index::open`, `Index::building`, and the `Note` fields.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run -p brain-index -p brain-note` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-index crates/brain-note
git commit -m "feat: a pass keeps each note's record through a rename, a move or an edit"
```

### Task 5: Readers open by the one name, through the view

**Files:**
- Modify: `crates/brain-index/src/lib.rs`, `search.rs`, `recent.rs`, `embed.rs`
- Modify: `crates/brain/src/daemon.rs`, `cli.rs`, `mcp.rs` (and its unit tests that build a `Hit`), `brief.rs`, `calls.rs`, `capture.rs`, `tutorial.rs`, `fence.rs`, `setup.rs`, `import/archived.rs`
- Modify: `crates/brain-platform/src/dirs.rs` (its doc comment names the index file)
- Modify: `scripts/eval-search.py`, `scripts/eval-search.test.py` (they seed from the index file and read `note_uuid`)
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain/tests/it/record.rs` (`mod record;` in `crates/brain/tests/it/main.rs`)
- Test: `crates/brain-index/tests/it/search.rs`, and the brain tests that open the index file directly: `confirm.rs`, `follow.rs`, `import.rs`, `import/clear.rs`, `mcp.rs`, `service.rs`, `setup.rs`, `brief.rs`, `calls.rs` under `crates/brain/tests/it/`

**Interfaces:**
- Consumes: `Index::open(data)`, `Updating` (T2, T4).
- Produces:
  - Every `Index` reader method (`due`, `shown`, `written_since`, `named`, `hit`, `lookup`, `path_of`, `stats`) reads `known` for `owner`, `review`, `said` (`told_owner`, `told_review`, `told_said`) and `note` for the id. `note_uuid: Option<Uuid>` on `Shown`, `Written`, `Noted`, `Due`, `Hit` becomes `note: Uuid`; `Noted` gains `frontmatter_id: Option<Uuid>`, and `capture::correct` writes `corrects:` as the spec says (spec:103): `frontmatter_id` when the file holds one, else the path. `fence_ref` and the MCP attribute helpers take `Uuid`, not `Option<Uuid>`. `tutorial.rs` reads `note`.
  - Search reads vectors with `JOIN vectors v ON v.text_hash = n.text_hash AND v.model = ?1 AND v.recipe = ?2`.
  - `embed_pending(&mut self, provider, batch, today: Date)` and `embed_batch(.., today: Date)`: write `vectors` keyed by `(model, RECIPE, text_hash)` with `used = today`, set `embedded = 1` on every row with that `text_hash`, write `meta.model`.
  - `crates/brain` opens the index only through `Index::open(&dirs.data)`. `Updating` is answered by `updating(dirs: &Dirs) -> String` in `crates/brain/src/out.rs`: with `writer.lock` held (`Lock::is_held`), "brain is updating its record of your notes; ask again in a moment"; with it free, "brain needs to update its record of your notes: start brain with `brain start`, or run `brain index`" (on Linux and Windows, where `brain start` says it is macOS only, the second half alone). MCP tools return it as the tool's text, not an error; the CLI prints it and exits 0; the brief stays silent.
  - In the tests, `Home::index_db()` in `crates/brain/tests/it/main.rs` returns `home/data/<files::INDEX>`, and every test above that opened the old index file by its path calls it; `follow.rs`'s queries name `note` for `note_uuid`.
- [ ] **Step 1: Write the failing tests.**
  - `the_index_is_opened_by_one_name` in `crates/brain-repo-rules/tests/rules.rs`: no file under `crates/*/src` except `crates/brain-index/src/files.rs` contains the text `index.db`, `index-2.db` or `store.db`, quoted or not (suffixed names such as `store.db.building` are built from the constants). Planted cases on `r#"dirs.data.join("index.db")"#` and `"// opens index-2.db"`.
  - `due_reads_the_record_not_the_line` (`crates/brain-index/tests/it/search.rs`), `search_finds_a_note_after_it_is_renamed_with_no_daemon` (`crates/brain/tests/it/record.rs`) as before.
  - `with_no_writer_running_brain_says_how_to_update` (`crates/brain/tests/it/record.rs`): with no store and no daemon, `brain search x` prints `run \`brain index\``.
  - `correct_names_a_note_by_the_id_its_file_holds_else_its_path`: correcting a note with a frontmatter id writes `corrects: <that id>`; one without writes its path.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run --workspace` Expected: FAIL.
- [ ] **Step 3: Implement.** The writers in `daemon.rs` and `cli.rs` call T6's `ready` before `Index::open`.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace && python3 scripts/eval-search.test.py` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates scripts
git commit -m "feat: read notes through brain's record and its index, opened by one name"
```

### Task 6: The upgrade, and making the two files

**Files:**
- Create: `crates/brain-index/src/upgrade.rs`
- Create: `crates/brain-index/tests/it/upgrade.rs` (`mod upgrade;` in `crates/brain-index/tests/it/main.rs`)
- Modify: `crates/brain-index/src/lib.rs` (`pub mod upgrade;`), `crates/brain-index/src/db.rs` (`seal`), `crates/brain-platform/src/fs.rs` (`replace_file`)
- Modify: `crates/brain/src/daemon.rs` (`serve`, before the first pass), `crates/brain/src/cli.rs` (`brain index`, `memory run`, `import learning-loop`, `import clear-review-dates`, each after it takes `writer.lock`), `crates/brain/src/setup.rs`
- Test: `crates/brain/tests/it/record.rs`

**Interfaces:**
- Consumes: `files`, the store schema (T2), `Index::building`, `Index::reindex` (T4), `RECIPE`, `input` (T4).
- Produces:
  - `pub fn ready(data: &Path, vault: &Vault, now: Timestamp) -> anyhow::Result<Option<Upgraded>>`, `pub struct Upgraded { pub records: usize, pub ids_kept: usize, pub vectors_kept: usize }`. Called only by the holder of `writer.lock`, before its first pass. Setup calls it too, taking `writer.lock` with `try_acquire` and, on `None`, leaving the work to the daemon as `brain index` does; setup never makes either file another way.
  - `ready` is one decision list, rows tried in order, each repeated until nothing matches, so a run cut short anywhere is finished by the next:

  | # | When | Then | Test |
  |---|---|---|---|
  | U0 | `store.db` present and no `store.made` | write `store.made` (a run cut between U2's rename and its marker) | test: `a_store_with_no_marker_gets_one` |
  | U1 | no `store.db`, `store.made` or a file in `store-copies/` present, and no `index.db` or one holding no `notes` row (an empty one a 0.6.0 reader made again) | restore (T7) | test: `a_lost_store_is_restored_from_the_latest_copy` (T7), test: `an_empty_old_index_does_not_stop_a_restore` |
  | U2 | no `store.db` | build `store.db.building` (below), rename it to `store.db`, write `store.made`. An `index.db` beside a marker migrates rather than restores (spec:277) | test: `an_upgraded_vault_keeps_every_id`, test: `a_store_marker_beside_an_old_index_migrates` |
  | U3 | no `index-2.db` | `Index::building`; copy vectors from `index.db` if present (below), writing `meta.model` as the model most vectors were made with (others are copied too, and a later embed by another model pends only notes it has no vector for); pass; rename to `index-2.db` | test: `the_upgrade_embeds_nothing`, test: `a_crash_after_the_store_keeps_every_vector` |
  | U4 | `index.db`, `index.db-wal` or `index.db-shm` present (only reached once `index-2.db` exists) | remove them, best effort: on Windows a 0.6.0 process holding `index.db` open keeps it (SQLite opens without `FILE_SHARE_DELETE`), so a failed removal is said once and tried again at the next writer start, and never fails `ready` (spec:43) | test: `an_old_index_found_later_is_removed`, test: `an_old_index_held_open_does_not_stop_the_upgrade` |
  | U5 | leftovers: `store.db.building*`, `index-2.db.building*`, `*.tmp.*` beside the databases | remove them | test: `leftovers_are_cleared` |
  | U6 | none of the above | nothing | test: `the_upgrade_run_twice_changes_nothing` |

  `ready` returns `Some(Upgraded)` only when U2 or U3 ran, else `None`.

  Putting a built file in place (U2, U3, T7's restore) is one function, `db::seal(conn: Connection, built: &Path, to: &Path) -> anyhow::Result<()>`: `PRAGMA wal_checkpoint(TRUNCATE)`, close the connection, remove `to`'s `-wal` and `-shm` if present (a stale `-wal` beside a renamed-in database would be read as its own), remove `built`'s, then `brain_platform::fs::replace_file(built, to)`. `replace_file(from: &Path, to: &Path) -> io::Result<()>` in `crates/brain-platform/src/fs.rs` is `std::fs::rename` (which replaces an existing file on all three platforms), retried for up to five seconds on Windows when another process holds `to` (a sharing violation), and never follows a link at `to`.

  Building the store (U2): remove a leftover `store.db.building` and its `-wal`/`-shm`; `db::open` it with the store migrations; one `vaults` row (id: the vault id plan 2 reads from `.brain` when there is one, else a new UUIDv7; `path`; `save_folder = '0-inbox'`; `made = 1` when the root holds both `0-inbox/` and `working-memory/`, spec:270; `shared_folder` NULL) and its `home` source; then a record for each note the walk gives as T4's W5 reads it. Ids: a frontmatter `id` that is a UUID is the record's id; of two files with one id, the one whose path `index.db` held with that `note_uuid` keeps it, else the first in walk order; the other gets a new id and nothing in `ids` (spec:83, spec:267). Told fields from the lines into both `<x>` and `line_<x>`; a `confirmed` line also sets `confirmed_hash = words_hash` and writes `confirmed_words` with the note's title and body (spec:99, "A confirmation read at upgrade takes the words as they are then"); a `status` line sets `status_at = today`. No `made_hash` (spec:269). History: one `new` row each. The pass in U3 then matches these records through `claim` like any pass (every claim is step 1, 2 or 5).

  Copying vectors (U3): open `index.db` with `SQLITE_OPEN_READ_ONLY`; for each `embeddings` row joined to `notes_content`, insert `(model, RECIPE, sha256(input(title, tags, body)), data, today)` into `vectors` with `ON CONFLICT DO NOTHING`. The pass then sets `embedded = 1` by C9.

  `BRAIN_TEST_ABORT_AT` (debug builds only, read as `BRAIN_TEST_ABORT_AFTER_NOTES` is): `store-records:<n>` aborts after `n` record inserts in U2, `store-renamed` after U2's rename, `index-built` after U3's pass and before its rename; and in any pass, `store-committed` after the moves and the first batch commit to the store and before they commit to the index (T4's cut test).
  - Each writer prints one line when `ready` returns `Some`: `brain upgraded its record of your notes: N notes, M ids kept, K vectors kept`.
- [ ] **Step 1: Write the failing tests.**
  - In `crates/brain-index/tests/it/upgrade.rs`, a helper `old_brain(f: &Fixture, notes)` builds `index.db` from the two SQL files in `crates/brain-index/tests/fixtures/index-0.6.0/` and fills it as 0.6.0's reindex would: the helper writes the note files, parses each with `Note::parse`, and inserts its `note_uuid`, `path`, `hash`, title, tags and body as parsed, and an `embeddings` row per note, model `hash`, so the text the vectors were made from is the text the new pass derives:
    - `an_upgraded_vault_keeps_every_id`: six notes (three with UUID ids, one with `id: abc`, one duplicate of an id, one with none); every file's bytes and modified time recorded; `ready`: each UUID is a record id, the duplicate's original (the one `index.db` held) keeps it, the copy has a new id absent from `ids`, and every file's bytes and time are unchanged.
    - `the_upgrade_embeds_nothing`: after `ready`, `embed_pending` with a provider whose `embed_batch` panics returns `done = 0`, `pending = 0`, and `fts` finds a word of each note.
    - `confirmations_owners_and_reviews_come_from_the_lines`: `owner: robin`, `confirmed: 2026-11-01`, `review: 2027-02-01`, `status: open`: each in `<x>` and `line_<x>`, `confirmed_hash` equals the record's `words_hash`, `confirmed_words` holds the title and body, `status_at` is today.
    - `a_pass_after_the_upgrade_changes_no_record`: upgrade a vault with a duplicated id, then pass: record ids, `ids` rows and history counts unchanged, and the copy keeps its new id.
    - `a_crash_mid_migration_leaves_no_store` (`store-records:3`), `a_crash_after_the_store_keeps_every_vector` (`store-renamed`, and a second run with `index-built`): each in a child process as `crates/brain-index/tests/it/main.rs` drives the existing abort (an `#[ignore]`d `upgrade_child` test run with `--exact --ignored`, its paths in env vars); after the abort, the next `ready` completes, `index.db` is gone only after `index-2.db` exists, `vectors` holds every old vector, and nothing is pending.
    - `a_reader_sees_updating_until_the_index_is_complete`: with `store.db` present and only `index-2.db.building` (the `index-built` abort), `Index::open` is `Updating`.
    - `a_store_with_no_marker_gets_one`, `an_empty_old_index_does_not_stop_a_restore` (a marker, a daily copy, and an `index.db` made by 0.6.0's opener with no rows: the copy is restored), `leftovers_are_cleared`, `an_old_index_held_open_does_not_stop_the_upgrade` (an open `rusqlite` connection on `index.db` while `ready` runs: `ready` is `Ok` on every platform, and on Windows `index.db` is still there and is removed by the next `ready` once the connection closes), `a_stale_wal_does_not_mask_a_sealed_database` (a `-wal` file left beside `index-2.db` before U3 seals: after `ready`, the index holds every note).
    - `the_upgrade_run_twice_changes_nothing`, `an_old_index_found_later_is_removed`, `a_store_marker_beside_an_old_index_migrates` (`store.made` and `index.db` present, no store: the store is built from the walk, not restored).
    - `a_second_computer_migrates`: a data folder with `index.db` and no store, over a vault whose `.brain` names id V: until plan 2 reads `.brain`, the vault id is new; this test asserts the migration runs (`store.db` exists, ids kept) and is extended by plan 2 to assert V.
  - In `crates/brain/tests/it/record.rs`:
    - `a_reader_before_the_migration_creates_no_store`: `Home::init`; delete `store.db`, `store.made`, `index-2.db`; build a 0.6.0 `index.db` with `rusqlite` (a dependency of `crates/brain`) from the fixture SQL, read by path from `CARGO_MANIFEST_DIR`; run `brain search x`, `brain status`, `brain due` and an MCP `search_my_brain`: none creates `store.db` or `index-2.db`, and search and the tool say `brain needs to update its record`.
    - `search_before_the_upgrade_says_brain_is_updating`: the MCP text above, and the tool result is not an error.
    - `the_daemon_upgrades_before_its_first_pass`: the same home, `Daemon::start_with(h, &[("BRAIN_TEST_EMBEDDER", "1")])`: after its first pass `store.db` exists, `index.db` does not, stderr holds `brain upgraded its record`.
    - `a_setup_over_an_old_index_upgrades_it`: the same home, `brain setup --auto` with no daemon: the store holds every old id; no id was lost to an empty store.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it upgrade:: && cargo nextest run -p brain --test it record::` Expected: FAIL.
- [ ] **Step 3: Implement** `upgrade.rs`, the abort points, and the calls.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: upgrade an existing brain to its own record, keeping every id and vector and writing no note"
```

### Task 7: Daily copies, and restoring a lost store

**Files:**
- Modify: `crates/brain-index/src/store.rs`, `crates/brain-index/src/upgrade.rs`, `crates/brain/src/daemon.rs`
- Test: `crates/brain-index/tests/it/store.rs`, `crates/brain/tests/it/record.rs`

**Interfaces:**
- Consumes: `files::{COPIES, MADE}` (T2), `ready` (T6).
- Produces:
  - `pub fn copy_today(data: &Path, today: Date) -> anyhow::Result<bool>`: an empty owner-only `store-copies/<today>.db.tmp.<pid>` (in an owner-only folder, `create_dir_private`), `VACUUM INTO` it, then `replace_file` to `<today>.db`, unless that file exists; removes copies whose day is more than seven days before `today`; `true` when it made one.
  - `pub fn restore(data: &Path) -> anyhow::Result<Restored>`, `pub enum Restored { FromCopy(Date), Fresh }`: tries the copies newest first; the first that opens and passes `PRAGMA integrity_check` is copied (not moved) to `store.db.building`; the copy is then opened through `db::open` with the store migrations (so a copy from an older schema migrates there, never in `store-copies/`), its `vaults.shared_folder` is set to NULL (spec:117: "never restored from a copy"), it is sealed into `store.db` with `db::seal`, and `store.db.building.v*` copies the migration made are removed. `index-2.db` is kept, vectors and all: P4 drops every row whose record the copy does not hold, so no index row outlives its record. With none, `Fresh`: `ready` builds a new store as in U2 and every writer says `brain could not read its record of your notes and started a fresh one`.
  - The daemon calls `copy_today` once a day, on the same timer as its hourly work, after a pass.
- [ ] **Step 1: Write the failing tests.**
  - `the_daemon_keeps_today_and_seven_days_of_copies` (in `crates/brain-index/tests/it/store.rs`, driving `copy_today` over ten days): today's file and the seven days before it remain, eight files, and no `.tmp`.
  - `a_lost_store_is_restored_from_the_latest_copy`: make a store, `copy_today`, add a record, delete `store.db`, `ready`: the store holds the copy's records, not the later one, `shared_folder` is NULL though the copy held `notes/`, and after the pass `fts` finds a word of every note and nothing is pending (the vectors in `index-2.db` were kept).
  - `an_unreadable_copy_is_passed_over`: the newest copy is ten bytes of garbage; the one before it is restored.
  - `with_no_copy_brain_says_it_starts_fresh`: `store.made` present, no copies, no store: `Restored::Fresh`, and the CLI line in `crates/brain/tests/it/record.rs` `a_lost_store_with_no_copy_is_said` holds `started a fresh one`.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it store:: && cargo nextest run -p brain --test it record::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them to see them pass.** Same command. Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: keep a copy of the store a day for seven days, and restore a lost store from the latest"
```

### Task 8: Dates: first seen and changed

**Files:**
- Modify: `crates/brain-index/src/search.rs`, `crates/brain-index/src/recent.rs`, `crates/brain-index/src/lib.rs`
- Modify: `crates/brain/src/mcp.rs` (`render` of a hit, `INSTRUCTIONS`), `crates/brain/src/cli.rs` (`search --json`, the text listing)
- Test: `crates/brain-index/tests/it/latest.rs`, `crates/brain/tests/it/mcp.rs` (its copy of `INSTRUCTIONS` near the top, and the `file_changed` asserts, change with the text)

**Interfaces:**
- Consumes: the record's `first_seen`, `changed`, `changed_file_ns`, `said` (T4).
- Produces:
  - `Hit` loses `modified`; gains `changed: Option<Date>` (the day brain saw the words change), `file_time: Option<Timestamp>` (the file's own time when it changed), `first_seen: Date`.
  - The MCP note attributes: `changed="<day>"` in place of `file_changed`, and `first_seen="<day>"` only when the note has no `said`. `INSTRUCTIONS` line 78 reads: "On a note, said is the day it was written; changed is the day brain saw its words change; first_seen, given only when a note has no date of its own, is when brain first saw it and never when it was written." The CLI `search --json` key `file_changed` becomes `changed` and `first_seen`.
  - Ordering for "latest" stays by `said` only; a note with no `said` keeps its place (`newest_first` already does this), and `first_seen` is never used to order.
- [ ] **Step 1: Write the failing tests.**
  - `an_undated_note_shows_first_seen_and_is_never_latest` in `crates/brain-index/tests/it/latest.rs`: two notes about watering, one dated `2026-10-01` in frontmatter, one undated and first seen today: a "latest decision on watering" search puts the dated one first; the undated hit has `said = None` and `first_seen = today`.
  - `a_restored_folder_does_not_read_as_news`: copy a dated note's file to a new name with a new mtime of today: its `said` is the old date, and `changed` is `None` (no words changed for this new record; `changed` is set only on a change after first seen).
  - In `crates/brain/tests/it/mcp.rs`, `a_hit_says_changed_and_first_seen`: the rendered text holds `changed="` for an edited note, `first_seen="` for an undated one, and never `file_changed`.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it latest:: && cargo nextest run -p brain --test it mcp::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them to see them pass.** Same command. Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: say when brain saw a note change and first saw it, never a file's time as when it was written"
```

### Task 9: A gone note's paths, and naming what was told for seven days

**Files:**
- Modify: `crates/brain-index/src/store.rs`, `crates/brain-index/src/lib.rs`
- Modify: `crates/brain/src/daemon.rs` (`forget`), `crates/brain/src/cli.rs` (`brain status`, `brain due`), `crates/brain/src/mcp.rs` (`due`)
- Modify: `ARCHITECTURE.md`, `docs/specs/2026-11-30-own-store.md` (Today section only: `ensure_id` went in 0.5.2), `docs/release.md`
- Test: `crates/brain-index/tests/it/store.rs`, `crates/brain/tests/it/due.rs`

**Interfaces:**
- Consumes: `Reindexed.gone` (T4), `daemon::forget` (existing).
- Produces:
  - `Store::lost_told(&self, now: Timestamp) -> anyhow::Result<Vec<Lost>>`: gone records holding `confirmed`, `review`, `owner` or a `supersessions` row from them, whose `gone_at` is within seven days; `pub struct Lost { pub id: Uuid, pub path: String, pub what: Vec<&'static str>, pub gone_at: Timestamp }`.
  - `Store::hash_gone_paths(&mut self, purged: &[Uuid], now: Timestamp) -> anyhow::Result<usize>`: for each id in `purged` whose record is gone and either holds nothing told or went more than seven days ago, replace `notes.path` and every `history.old_path`/`new_path` of it with `sha256:<hex of the path>` and set `path_hashed = 1`. Returns how many.
  - `daemon::forget` calls `hash_gone_paths` with the ids it purged, and on each pass also with the told ones whose seven days have passed (`Store::due_for_hashing(now) -> Vec<Uuid>`).
  - `brain status` and `due` (CLI and MCP) list each `Lost` as `brain lost track of <path>, which you had <confirmed|given a review date|owned|corrected>; it went <day>.` until its seven days pass.
- [ ] **Step 1: Write the failing tests.**
  - `a_lost_confirmation_is_named_for_seven_days` (in `crates/brain/tests/it/due.rs`): a confirmed note deleted, two `brain index` runs, `brain due` names it; then the test sets its record's `gone_at` eight days back with SQL on `store.db` (the binary has no test clock, and this plan adds none), runs `brain index` again: it is not named, and its record's path starts `sha256:`. In `crates/brain-index/tests/it/store.rs`, `lost_told_holds_for_seven_days` drives `lost_told` and `hash_gone_paths` with `now` passed in, at six and at eight days.
  - `a_gone_note_with_nothing_told_has_its_path_hashed_when_purged` (in `crates/brain-index/tests/it/store.rs`).
  - `a_hashed_record_returns_by_its_bytes`: the gone note's file put back under another name: the record returns (`returned` history), with its path set again.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index -p brain` Expected: FAIL.
- [ ] **Step 3: Implement**, then update the docs: `ARCHITECTURE.md` Layers (`brain-index` holds the store beside the index; the index is still a cache and is rebuilt from the vault and the store) and Processes (a pass writes the record first; the upgrade runs under `writer.lock` before the first pass); the spec's Today bullet on `ensure_id`, and its step 3 (spec:74) gains the chief's ruling (a record follows the note's file identity; bytes decide only where the file system keeps no stable id); `docs/release.md` gains the 0.7.0 notes paragraph to paste: restart every open AI session after updating, since one started before the update reads the old index (Live check 2 records what it does); going back costs what the spec's Going back says; on FAT, exFAT and network shares a renamed and edited note is matched by its bytes.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates ARCHITECTURE.md docs
git commit -m "feat: name a lost confirmation for seven days, then keep only a hash of a gone note's path"
```

### Task 10: Live check

**Files:** none changed; ledger lines only.

- [ ] **Step 1:** Build a release binary of this branch and of `v0.6.0` (`git worktree` of the tag in the scratchpad, `cargo build --release`).
- [ ] **Step 2:** Run the two items under `## Live check` exactly as written, on a synthetic vault made by a script in the scratchpad (500 notes from a fixed seed, half with ids), never on a real vault.
- [ ] **Step 3:** Ledger each as `Live check: <item>: <what was seen>`, with the counts.
