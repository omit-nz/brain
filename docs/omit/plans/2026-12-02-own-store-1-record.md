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
  - migrations only run forward. Guard: test: `a_newer_store_is_refused` (T1).
  - `synchronous = FULL` through the one opener. Guard: test: `a_durable_database_syncs_fully` (T1).
  - a copy a day for seven days. Guard: test: `the_daemon_keeps_seven_daily_copies` (T7).
- "The index stays a cache." (spec:37)
  Guard: test: `a_deleted_index_is_rebuilt_with_every_record_kept` (T5).
- "A pass changes only the fields whose file line changed, inside its own transaction, so it never writes back what a command set since; `capture` upserts its record." (spec:39)
  Guard: test: `a_pass_keeps_what_a_command_set_while_the_line_is_unchanged` (T4). (`capture`'s upsert is plan 3.)
- "Readers and commands never create `store.db` or `index-2.db`: only the migration and setup do, and until they exist brain answers that it is updating its record, never with an empty result." (spec:41)
  - never create. Guard: test: `a_reader_before_the_migration_creates_no_store` (T6).
  - answers that it is updating. Guard: test: `search_before_the_upgrade_says_brain_is_updating` (T6).
- "The new name is one constant, used wherever the index is opened." (spec:43)
  Guard: test: `the_index_is_opened_by_one_name` in `crates/brain-repo-rules/tests/rules.rs` (T5): no `"index.db"` or `"index-2.db"` literal under `crates/*/src` outside `crates/brain-index/src/files.rs`.
- "Before any migration runs, the writer copies the store (`VACUUM INTO`) beside it and keeps that copy until the next start that opens the store cleanly, so a migration that commits wrong data is undone to the minute before it ran, not to the last daily copy." (spec:58)
  Guard: test: `a_migration_is_preceded_by_a_copy` (T1), test: `the_copy_goes_at_the_next_clean_start` (T1).
- "Migrations only add." (spec:59)
  Guard: test: `store_migrations_only_add` in `crates/brain-repo-rules/tests/rules.rs` (T2): every file under `crates/brain-index/migrations/store/` holds no `DROP`, no `ALTER TABLE ... DROP`, no `ALTER TABLE ... RENAME`, and no `UPDATE` or `DELETE` of the told columns (`owner`, `confirmed`, `confirmed_hash`, `review`, `kept`, `status`, `status_at`), and the tables `ids`, `history`, `confirmed_words`, `supersessions`.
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
  - A record is never deleted — Prevents: losing what the person told brain — Binds: T3, T4, T6, T7.
  - Readers attach the store read-write only through `Index::open`, and never create either file — Prevents: an empty answer that reads as "no notes" — Binds: T5, T6, T8.
  - A pass and a command write disjoint fields of a record (a pass the line-mirror and file fields, a command the told fields), except where a changed line is input — Prevents: a pass writing back a stale value over a command — Binds: T4.
  - The one opener sets durability; no store sets its own pragmas after `db::open` — Prevents: a store opened two ways — Binds: T1, T2.
  - Matching is one pure function, called by both the pass and the upgrade — Prevents: the upgrade and the pass giving one file two identities — Binds: T3, T4, T6.
- Registry classes: `hostile-path` (the walk never follows a link, `Vault::read` refuses one; the new file identity read uses `symlink_metadata`, never `metadata`) binds T3, T4. From `CODING_STANDARDS.md`: "A config or state change is safe while the last released daemon still runs" binds T5, T6 (a running 0.6.0 daemon reads `index.db`, never `index-2.db` or `store.db`; T6's test drives that). "A derived copy names every later change of its source" binds T5 (vectors copied from the old index: the copy is keyed by text, so an edit, removal or return of the note is a different text or the same one, and needs no tracking).
- Docs that move with the code: `ARCHITECTURE.md` (Layers: `brain-index`'s index is no longer the only record; Processes: the pass writes the store; the new files), `docs/release.md` (the release notes for 0.7.0 say an open session keeps the old tools until it restarts, and going back costs what the spec's "Going back" says), the spec's Today section (`ensure_id` no longer exists; it went in 0.5.2), `crates/brain/src/mcp.rs` `INSTRUCTIONS` (`file_changed` becomes `changed` and `first_seen`).

## Review Focus

1. **A file that cannot be read on one pass** (locked by an editor, briefly gone during an atomic save, under a folder that failed to read): its record keeps everything and is not counted towards gone. Pinned by test: `an_unreadable_note_keeps_its_record_and_is_not_gone` (T4).
2. **Two files that each carry the same frontmatter id** (a duplicated note), arriving in either walk order: the one the record already sat at keeps it, the copy gets a new record, the copy's id is not recorded in `ids`, and nothing is written into either. Pinned by test: `a_duplicated_id_keeps_the_original_in_either_order` (T3).
3. **A swap of two notes' paths between passes** (`a.md` and `b.md` exchanged): each keeps its own record by its file hash. Pinned by test: `a_swap_of_two_notes_keeps_both_records` (T3).
4. **The upgrade run twice, or killed and run again**: the second run finds `store.db` and does nothing; a killed run leaves no `store.db`. Pinned by test: `the_upgrade_run_twice_changes_nothing` and test: `a_crash_mid_migration_leaves_no_store` (T6).
5. **A reader that opens while the daemon is mid-upgrade** (an MCP search at startup): it says brain is updating, and creates neither file. Pinned by test: `search_before_the_upgrade_says_brain_is_updating` (T6).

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
- After T9: with a `brain mcp` of 0.6.0 still running from before the upgrade, its next search says what the release notes promise (it errors on the missing `index.db` or keeps its open file) and never answers from an empty index. Record what it says; the release notes quote it.

## Handoffs

- brain sync: the store's table and column names as built in T2 (`notes.id` is the record id, `ids`, `history.who` with `sync` allowed, `supersessions`), once T2 merges into this branch, so its seams match the record's shape. Through the chief of staff.
- chief of staff: plans 2 to 4 follow this one, and the release waits for plan 4.

## Library contract

rustix 1.1 (read in `~/.cargo/registry/src/*/rustix-1.1.*/src/fs/`):

| question | answer | library file:line |
|---|---|---|
| which call gives a file system's id for a path, without following a final link | `rustix::fs::statvfs(path)` follows links, so it is called on the parent folder, which the walk has already checked is no link; it returns `StatVfs { f_fsid: u64, .. }` | read at execution in the registry copy of rustix 1.1: the `statvfs` function and the `StatVfs` type |
| what `f_fsid` is on macOS | the first word of `statfs`'s `f_fsid`, stable while the volume is mounted | read at execution; if it is 0 on APFS, step 4 is skipped there and the task says so |
| is `fs` a feature to enable | yes, `features = ["process", "fs"]` | `Cargo.toml` of rustix |

std (Rust 1.93):

| question | answer | library file:line |
|---|---|---|
| file id on Unix | `std::os::unix::fs::MetadataExt::ino()` from `symlink_metadata` | std `os::unix::fs::MetadataExt` |
| birth time | `Metadata::created()`: macOS `st_birthtime`, Linux `statx` when the file system keeps it, an error otherwise | std `fs::Metadata::created` |
| file id on Windows | std's `MetadataExt::file_index` is unstable (`windows_by_handle`), so it is read with windows-sys | std `os::windows::fs::MetadataExt` |
| birth time on Windows | `Metadata::created()` gives the creation time on NTFS and ReFS | std `fs::Metadata::created` |

windows-sys 0.61 (read in the registry copy at execution, features `Win32_Foundation` and `Win32_Storage_FileSystem`):

| question | answer | library file:line |
|---|---|---|
| which call gives a stable file id | `GetFileInformationByHandleEx(handle, FileIdInfo, ..)` fills `FILE_ID_INFO { VolumeSerialNumber: u64, FileId: FILE_ID_128 }`; NTFS and ReFS keep it across a rename within the volume | read at execution: `GetFileInformationByHandleEx`, `FILE_ID_INFO` |
| how to open without following a link | `std::fs::OpenOptions` with `custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)` and `access_mode(0)` (attributes only), so a reparse point is read as itself and no read access is needed | std `os::windows::fs::OpenOptionsExt` |
| which call names the file system | `GetVolumeInformationByHandleW(handle, .., file_system_name, ..)`: `NTFS`, `ReFS`, `FAT`, `FAT32`, `exFAT` | read at execution: `GetVolumeInformationByHandleW` |

File systems with no stable file id: FAT, FAT32 and exFAT on every platform (their ids come from the directory entry, so a rename changes them), and network shares (SMB, CIFS, NFS, WebDAV), whose ids the server may not keep. On those `file_id` returns `None`, and steps 3 and 4 match by bytes alone, as the spec allows ("A step that needs a fact the platform cannot give (birth time, a stable file id) is skipped.", spec:79). Unix names the file system with `rustix::fs::statfs` on the parent folder: macOS `f_fstypename` (`msdos`, `exfat`, `smbfs`, `nfs`, `webdav`), Linux `f_type` (`MSDOS_SUPER_MAGIC` 0x4d44, `EXFAT_SUPER_MAGIC` 0x2011bab0, `SMB_SUPER_MAGIC` 0x517b, `CIFS_SUPER_MAGIC` 0xff534d42, `SMB2_SUPER_MAGIC` 0xfe534d42, `NFS_SUPER_MAGIC` 0x6969).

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
- `crates/brain-platform/src/fs.rs` (modify): `FileId` and `file_id`.
- `crates/brain/src/daemon.rs`, `cli.rs`, `mcp.rs`, `brief.rs`, `calls.rs`, `setup.rs`, `import/archived.rs`, `open.rs` (modify): open by the new name, upgrade under the writer lock, show `changed` and `first_seen`, name lost confirmations.
- Tests: `crates/brain-index/tests/it/store.rs`, `identity.rs`, `upgrade.rs` (create), `crates/brain-index/tests/fixtures/store/` (create), `crates/brain/tests/it/record.rs` (create), `crates/brain-repo-rules/tests/rules.rs` (modify).

---

### Task 1: The opener takes durability, and copies a store before migrating it

**Files:**
- Modify: `crates/brain-index/src/db.rs`
- Modify: `crates/brain-index/src/activity.rs`, `crates/brain-index/src/sessions.rs`, `crates/brain-index/src/lib.rs` (callers of `db::open`)
- Create: `crates/brain-index/tests/it/store.rs` (add `mod store;` to `crates/brain-index/tests/it/main.rs`)

**Interfaces:**
- Produces:
  - `pub enum Durability { Normal, Full }` in `db.rs`. `Normal` is today's `synchronous = NORMAL` and no copy. `Full` is `synchronous = FULL` and, when a migration is about to run on a database whose schema version is at least 1, `VACUUM INTO '<file>.v<version>'` beside it before the migration transaction starts.
  - `pub fn open(path: &Path, migrations: &[&str], durability: Durability) -> anyhow::Result<Connection>`: as today, with durability.
  - `pub fn open_existing(path: &Path, migrations: &[&str], durability: Durability) -> anyhow::Result<Option<Connection>>`: `Ok(None)` when no file is at `path`, creating nothing (no folder, no file); otherwise `open`.
  - The copy `<file>.v<N>` is removed by an `open` with `Full` that runs no migration, in a process that started after the copy was written: the process's start is `static STARTED: LazyLock<SystemTime>`, forced at the top of `open`, and a copy whose modified time is before `STARTED` is removed.

- [ ] **Step 1: Write the failing tests** in `crates/brain-index/tests/it/store.rs`:
  - `a_durable_database_syncs_fully`: `db::open(path, &["CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);"], Durability::Full)` then `PRAGMA synchronous` reads `2`; with `Durability::Normal` it reads `1`.
  - `a_migration_is_preceded_by_a_copy`: open with one migration that creates `meta` and a table `t` and inserts `('a')`; close; open with that migration plus a second one, `INSERT INTO t VALUES ('b');`. Assert `store.db.v1` exists beside it and `SELECT group_concat(x) FROM t` on the copy is `a`, on the store `a,b`. A first open (version 0) makes no copy: assert no `*.v0` file.
  - `the_copy_goes_at_the_next_clean_start`: after the above, set the copy's modified time to one hour ago (`filetime` is not a dependency: use `std::fs::File::set_modified`), open again with both migrations: the copy is gone. A second test, `the_copy_stays_in_the_process_that_migrated`, opens again at once without changing the time: the copy is still there.
  - `a_newer_store_is_refused`: a database whose `meta.schema_version` is 3 opened with two migrations fails with an error whose text holds `newer than this brain's 2`.
  - `open_existing_creates_nothing`: `open_existing(dir/"sub"/"x.db", ...)` returns `None`, and neither `sub` nor the file exists afterwards.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it store::` Expected: FAIL to compile (`Durability` not found).
- [ ] **Step 3: Implement** `Durability`, the new `open` and `open_existing` in `crates/brain-index/src/db.rs`. The copy is made inside `migrate` after the `Immediate` transaction has read the version again and before the first migration runs, outside the transaction: roll the transaction back, run `VACUUM INTO` on the connection (it cannot run inside a transaction), then start an `Immediate` transaction again and read the version once more; if another opener migrated meanwhile, there is nothing to run. Pass `Durability::Normal` from `Index::open`, `Activity::open` and `Sessions::open`.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run -p brain-index` Expected: PASS, every existing test included.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-index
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
    - `notes(id TEXT PRIMARY KEY, source INTEGER NOT NULL REFERENCES sources(id), path TEXT NOT NULL, path_hashed INTEGER NOT NULL DEFAULT 0, volume INTEGER, file_id INTEGER, birth_ns INTEGER, size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL, file_hash BLOB NOT NULL, words_hash BLOB NOT NULL, here INTEGER NOT NULL CHECK (here IN (0, 1)), missed INTEGER NOT NULL DEFAULT 0, gone_at TEXT, made_hash BLOB, kept TEXT CHECK (kept IN ('kept', 'skipped')), status TEXT CHECK (status IN ('open', 'done')), status_at TEXT, owner TEXT, confirmed TEXT, confirmed_hash BLOB, review TEXT, line_owner TEXT, line_confirmed TEXT, line_review TEXT, line_status TEXT, first_seen TEXT NOT NULL, changed TEXT, changed_file_ns INTEGER, said TEXT, said_from TEXT)`, with `CREATE UNIQUE INDEX notes_here ON notes(source, path) WHERE here = 1` and `CREATE INDEX notes_file_hash ON notes(file_hash)`.
    - `ids(id TEXT PRIMARY KEY, note TEXT NOT NULL REFERENCES notes(id))`
    - `history(id INTEGER PRIMARY KEY, note TEXT NOT NULL REFERENCES notes(id), at TEXT NOT NULL, what TEXT NOT NULL CHECK (what IN ('new', 'changed', 'moved', 'gone', 'returned', 'told')), old_path TEXT, new_path TEXT, file_hash BLOB, size INTEGER, file_ns INTEGER, who TEXT NOT NULL CHECK (who IN ('pass', 'command', 'sync')))`
    - `confirmed_words(note TEXT PRIMARY KEY REFERENCES notes(id), title TEXT NOT NULL, body TEXT NOT NULL)`
    - `supersessions(id INTEGER PRIMARY KEY, from_note TEXT NOT NULL REFERENCES notes(id), to_note TEXT NOT NULL REFERENCES notes(id), kind TEXT NOT NULL CHECK (kind IN ('corrects', 'supersedes', 'copy_of')), by TEXT NOT NULL CHECK (by IN ('command', 'proposal')), state TEXT NOT NULL CHECK (state IN ('proposed', 'accepted', 'refused')), at TEXT NOT NULL, UNIQUE (from_note, to_note, kind))`
  - `store.rs`: `pub const MIGRATIONS: &[&str]` (the one file); `pub struct Store { conn: Connection }`; `impl Store { pub fn open(data: &Path) -> anyhow::Result<Store>` (existing only: `Err(Updating)` when `store.db` is missing) `; pub fn record(&self, id: &Uuid) -> anyhow::Result<Option<Record>>; pub fn history(&self, id: &Uuid) -> anyhow::Result<Vec<Change>> }`.
  - `pub struct Record { pub id: Uuid, pub path: String, pub here: bool, pub owner: Option<String>, pub confirmed: Option<Date>, pub review: Option<Date>, pub kept: Option<String>, pub status: Option<String>, pub first_seen: Date, pub changed: Option<Date>, pub said: Option<Date>, pub other_ids: Vec<Uuid> }`; `pub struct Change { pub at: Timestamp, pub what: String, pub old_path: Option<String>, pub new_path: Option<String>, pub who: String }`.
  - `#[derive(Debug)] pub struct Updating;` with `Display` "brain is updating its record of your notes; ask again in a moment", and `impl std::error::Error`.

- [ ] **Step 1: Write the failing tests.**
  - In `crates/brain-index/tests/it/store.rs`, `every_released_store_upgrades_with_what_it_was_told`: for each `crates/brain-index/tests/fixtures/store/<N>.sql` (a schema at version N plus real-shaped rows), load it into a fresh database with `execute_batch`, then `Store::open` it, then assert every row of `notes` (`id, owner, confirmed, confirmed_hash, review, kept, status, status_at`), `ids`, `history`, `confirmed_words` and `supersessions` is as the fixture wrote it (read them from the fixture database before opening, compare after). The fixture `1.sql` is the schema of `0001_store.sql`, `meta.schema_version = 1`, and at least: one vault, one `home` source, three notes (one confirmed with `confirmed_words`, one with an owner and review, one gone with a hashed path), two `ids` rows, four `history` rows, one `supersessions` row of each `kind`.
  - `the_store_refuses_to_open_when_missing`: `Store::open(empty_dir)` is an error that downcasts to `Updating`, and `store.db` does not exist after.
  - In `crates/brain-repo-rules/tests/rules.rs`, `every_store_schema_has_a_fixture`: the count of `include_str!("../migrations/store/` lines in `crates/brain-index/src/store.rs` equals the highest `N` among `crates/brain-index/tests/fixtures/store/<N>.sql`, and every `N` from 1 to it exists.
  - `store_migrations_only_add`: for each file in `crates/brain-index/migrations/store/`, case-insensitively, no `DROP `, no `RENAME`, and no `UPDATE`/`DELETE` statement whose text names a told column or one of `ids`, `history`, `confirmed_words`, `supersessions`. A planted case: the rule's own test function run on a string `"ALTER TABLE notes DROP COLUMN owner;"` reports it (write the check as `fn removes_told(sql: &str) -> bool` and test it on the planted strings and on `0001_store.sql`).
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
- Modify: `crates/brain-platform/src/fs.rs`, `crates/brain-platform/Cargo.toml` (rustix `fs` feature; `windows-sys = { version = "0.61", features = ["Win32_Foundation", "Win32_Storage_FileSystem"] }` under `[target.'cfg(windows)'.dependencies]`)
- Create: `crates/brain-index/src/identity.rs`
- Create: `crates/brain-index/tests/it/identity.rs` (`mod identity;` in `crates/brain-index/tests/it/main.rs`)
- Test: the `brain-platform` test file that tests `fs.rs`, under `crates/brain-platform/tests/it/`

**Interfaces:**
- Produces:
  - `brain_platform::fs::FileId { pub volume: u64, pub file: u128, pub birth_ns: i128 }` (derive `Clone, Copy, Debug, PartialEq, Eq, Hash`) and `pub fn file_id(path: &Path) -> std::io::Result<Option<FileId>>`. Unix: `symlink_metadata` for `ino` and `created()`, `statvfs(parent)` for `f_fsid`, `statfs(parent)` for the file system's name. Windows: the handle opened as the contract says, `FILE_ID_INFO` for volume and file, `created()` for birth, `GetVolumeInformationByHandleW` for the name. `Ok(None)` when `created()` is unsupported, the volume id is 0, or `stable_ids` says no.
  - `pub fn stable_ids(file_system: &str) -> bool`: `false` for the names the contract lists (compared without case; on Linux the magic number is turned into its name first), `true` otherwise. The one list of them, read by both the Unix and Windows paths.
  - `brain_index::identity`:
    - `pub struct Held { pub id: Uuid, pub path: Option<String>, pub file_hash: [u8; 32], pub file: Option<FileId>, pub here_last_pass: bool, pub ids: Vec<Uuid> }` (`path` is `None` once hashed; `ids` are the record's other ids).
    - `pub struct Seen { pub path: String, pub file_hash: [u8; 32], pub size: u64, pub file: Option<FileId>, pub frontmatter_id: Option<Uuid> }`.
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Step { SamePathSameHash, FrontmatterId, SameHashElsewhere, SameFileElsewhere, SamePath, New }`.
    - `pub struct Claimed { pub seen: usize, pub id: Uuid, pub step: Step }`.
    - `pub fn claim(held: &[Held], seen: &[Seen], mut new_id: impl FnMut() -> Uuid) -> Vec<Claimed>`: one `Claimed` per `seen`, in `seen` order. Each step runs over what earlier steps left, in the spec's order (spec:72-77), with these readings:
      1. `SamePathSameHash`: a held record with `path == seen.path` and the same `file_hash`.
      2. `FrontmatterId`: `seen.frontmatter_id` equals a held record's `id` or one of its `ids`, exactly one unclaimed `seen` carries it, and `seen.path` is not the path of a held record with `here_last_pass` (that one is left for step 5).
      3. `SameHashElsewhere`: `seen.size >= 64`, exactly one unclaimed `seen` and exactly one unclaimed held record share the hash, and either no `seen` file is at the record's path, or the record's `file` equals `seen.file`. One reading the spec left open, ruled by the chief of staff on 2 December 2026 under Robin's standing go (Robin can overrule): a record follows the note's identity, not its bytes. When the record's `file` is known and another unclaimed `seen` carries it, step 3 does not take the hash match, because that other file is the note itself (moved and edited) and step 4 gives it the record; a copy made before the edit is then new, as the spec's "A copy gets a new record" says.
      4. `SameFileElsewhere`: both `file` are `Some` and equal, and either no `seen` file is at the record's path, or the `seen` file at that path has a different `file_hash` from the record.
      5. `SamePath`: a held record with `here_last_pass` and `path == seen.path`.
      6. `New`: id is `seen.frontmatter_id` when it is `Some` and no held record has it as `id` or in `ids` and no earlier `Claimed` took it; else `new_id()`.
- [ ] **Step 1: Write the failing tests** in `crates/brain-index/tests/it/identity.rs`, each a call to `claim` with `Held` and `Seen` built inline and `new_id` returning `Uuid::from_u128(1000 + n)`:
  - one per step: `the_same_path_and_bytes_keep_the_record`, `a_frontmatter_id_follows_its_note`, `a_renamed_note_keeps_its_record_by_its_bytes`, `a_moved_and_edited_note_keeps_its_record_by_its_file`, `an_edited_note_keeps_its_record_by_its_place`, `a_new_note_takes_its_own_id_when_free`, each asserting the `Step` and the id.
  - `a_swap_of_two_notes_keeps_both_records`: held `a.md` (hash A), `b.md` (hash B); seen `a.md` with hash B, `b.md` with hash A: each seen gets the record whose hash it has, by `SameHashElsewhere`.
  - `a_rename_with_an_edit_across_a_copy_keeps_the_record_by_its_file`: held `x.md` hash X, file F; seen `y.md` hash X2, file F (the note, renamed and edited), and `x-copy.md` hash X, file G (a copy made before the edit); no file at `x.md`. `y.md` keeps the record by `SameFileElsewhere`; `x-copy.md` is `New`. With file identity unknown (`file: None` on both sides, as on FAT, exFAT or a network share), `x-copy.md` keeps it by `SameHashElsewhere` and `y.md` is `New`: assert both cases.
  - `an_editor_that_replaces_the_file_keeps_the_record`: held `n.md` file F, here last pass; seen `n.md` file G (new inode), new hash: `SamePath`.
  - `a_duplicated_then_edited_original_keeps_its_record`: held `n.md` hash H file F; seen `n.md` hash H2 file F (edited), `n copy.md` hash H file G: `n.md` keeps the record (step 4 on the same path is not "elsewhere"; it is step 5), and `n copy.md` is `New`. Assert both.
  - `a_rotated_note_keeps_its_record`: held `today.md` hash T file F; seen `2026-12-01.md` hash T2 file F, and a new `today.md` hash N file G: the old record follows file F to `2026-12-01.md` by step 4 (its old path now holds a different file), and `today.md` is `New`.
  - `a_branch_switch_and_back_keeps_every_record`: run `claim` three times, feeding each result in as the next `held`: the note's bytes change and change back; the id is the same all three times.
  - `blank_notes_do_not_trade_identities`: two held 10-byte notes with the same hash at `a.md` and `b.md`, both gone; seen one 10-byte file with that hash at `c.md`: it is `New`.
  - `a_duplicated_id_keeps_the_original_in_either_order`: held `a.md` with id U; seen `a.md` (edited, carries U) and `copy.md` (carries U), in both orders: `a.md` gets U, `copy.md` is `New` with a new id, never U.
  - `a_moved_and_rewritten_note_is_one_gone_and_one_new`: held `a.md` file F hash A, here; seen `b.md` file G hash B, no `a.md`: `b.md` is `New`, and the held record is claimed by nothing.
  - `a_new_file_at_a_gone_path_is_new`: held `a.md` not `here_last_pass`; seen `a.md` with another hash and file: `New`.
  - In `brain-platform`'s tests, run on all three CI runners (`macos-15`, `ubuntu-24.04`, `windows-2025`) with no `cfg`: `a_file_keeps_its_id_through_a_rename` (`file_id` is `Some` and equal before and after `fs::rename` within the temp folder: APFS, ext4 and NTFS all keep ids), `a_replaced_file_has_another_id` (write `b`, rename it over `a`: a different `file`), `a_link_is_not_followed` (unix: a symlink's id is not its target's; windows: skipped only where creating a symlink needs a privilege the runner lacks, and the test says so in its output).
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
- Modify: `crates/brain-index/src/reindex.rs`, `crates/brain-index/src/lib.rs`
- Create: `crates/brain-index/migrations/index2/0001_index.sql`
- Create: `crates/brain-index/tests/fixtures/index-0.6.0/` (by `git mv` of the two old migrations)
- Test: `crates/brain-index/tests/it/main.rs`, `crates/brain-index/tests/it/edges.rs`, `crates/brain-index/tests/it/store.rs`

**Interfaces:**
- Consumes: `identity::claim`, `Held`, `Seen` (T3); `brain_platform::fs::file_id` (T3); `files::{STORE, INDEX}` (T2); the store schema (T2).
- Produces:
  - `crates/brain-index/migrations/index2/0001_index.sql`: today's `0001_notes.sql` and `0002_dates.sql` folded into one, with `notes.note TEXT NOT NULL UNIQUE` (the record id) in place of `note_uuid`, `notes.text_hash BLOB NOT NULL`, no `embeddings` table, and `vectors(model TEXT NOT NULL, recipe INTEGER NOT NULL, text_hash BLOB NOT NULL, data BLOB NOT NULL, used TEXT NOT NULL, PRIMARY KEY (model, recipe, text_hash))`. `embedded` stays on `notes` as today. `INDEX_MIGRATIONS` in `db.rs` names this file only. `0001_notes.sql` and `0002_dates.sql` move with `git mv` to `crates/brain-index/tests/fixtures/index-0.6.0/`, where T6's tests build a 0.6.0 index from them; the code never migrates the old index, it reads it with plain SQL.
  - `Index::open(data: &Path) -> anyhow::Result<Index>`: `open_existing` on `files::INDEX` (`Durability::Normal`), then `ATTACH DATABASE 'file:<store>?mode=rw' AS store` with `SQLITE_OPEN_URI`, so a missing store is an error, never a new file; either missing is `Updating`. Then `CREATE TEMP VIEW known AS SELECT n.*, s.owner AS told_owner, s.review AS told_review, s.confirmed, s.confirmed_hash, s.kept, s.status, s.status_at, s.first_seen, s.changed, s.changed_file_ns, s.said AS told_said FROM main.notes n JOIN store.notes s ON s.id = n.note`. (`Index::open(path)` taking a file goes; every caller passes the data folder.)
  - `Index::create(data: &Path) -> anyhow::Result<Index>`: `db::open` on both files (creating them); used only by setup and the upgrade.
  - `Index::reindex(&mut self, vault: &Vault, vault_id: &Uuid, today: Date, now: Timestamp) -> anyhow::Result<Reindexed>`. `Reindexed` keeps `added`, `changed`, `removed`, `skipped`, `gone`, adds `moved: usize`, and loses `unidentified` (every note has a record id now; its readers in `daemon.rs` `summary` and `cli.rs` status go with it, and `Stats::unidentified` with them).
  - `pub const RECIPE: i64 = 1;` in `embed.rs`: the embedding recipe, bumped when `input` changes.
- The pass, in order:
  1. Walk as today. For each note file, stat it (`symlink_metadata` size and mtime, `file_id`). A file whose path, size and mtime equal its held record's is `SamePathSameHash` with no read. Every other file is read and hashed (`Note::parse` as today).
  2. Files the walk skipped as `Unreadable`, and their folders, mark their held records as seen without a claim (today's `seen` set); a skipped `Link`, `TooLarge` or `NotUtf8` file, and a memory copy withheld for a secret, does the same. These records are untouched: no `missed` count, no history.
  3. `claim` over the records of this vault's `home` source and the read files.
  4. In one store transaction per batch of 200, for each claim: `New` inserts a record (`first_seen = today`, `here = 1`, `said` and `said_from` from the note, history `new`); any other step updates `path`, `file_hash`, `words_hash`, `size`, `mtime_ns`, the file identity, `here = 1`, `missed = 0`, and writes history `moved` when the path changed, `changed` when `words_hash` changed (then `changed = today`, `changed_file_ns = mtime_ns`), `returned` when the record was gone. A `frontmatter_id` the record does not hold as `id` or in `ids`, and no other record holds, is inserted into `ids` (spec:83).
  5. The line-mirror rule (spec:97): for each of `owner`, `confirmed`, `review`, `status`, when the file's line differs from `line_<x>`, set `<x>` to the line's value and `line_<x>` to it, with history `told` by `pass`; when the line was removed, clear `<x>` only `WHERE <x> = line_<x>` (the old line's value), and clear `line_<x>`. A field whose line is unchanged is not written, so what a command set stands.
  6. Records of this source not claimed and not seen: `missed = missed + 1`; at `missed = 2`, `here = 0`, `gone_at = now`, history `gone`, and the id goes into `Reindexed.gone`. A vault folder that is missing fails the pass before step 1, as today.
  7. The index: a row per claimed note keyed by `note` (the record id), `path` updated in place on a move (`UPDATE ... SET path` where `note = ?`), so `notes_content` and the vector stay; rows whose record went gone or missed are deleted; `text_hash = sha256(input(title, tags, body))` with `input` from `embed.rs`; `embedded = 1` when `vectors` holds `(model, RECIPE, text_hash)` for the model last used (the `meta` row `model`), else 0.
  8. `Reindexed.gone` also takes ids whose note stopped being shared, as today.
- [ ] **Step 1: Write the failing tests.** Change `Fixture` in `crates/brain-index/tests/it/main.rs`: `db()` reads `files::INDEX`, `index()` calls `Index::create(data)` once and `Index::open(data)` after, `uuid_of` reads `note`. Then add, in `crates/brain-index/tests/it/store.rs`:
  - `a_renamed_note_with_no_id_keeps_its_record_history_and_vector`: put `a.md` (no frontmatter, 200 bytes), reindex, embed with `HashEmbedder`, rename to `b.md`, reindex: the same record id at `b.md`, history `new` then `moved` with `old_path = a.md`, `new_path = b.md`, `vectors` count unchanged and `embedded = 1`, and the second reindex's `Reindexed.moved == 1`.
  - `a_note_whose_title_is_its_file_name_is_embedded_again_after_a_rename`: as above with a note whose title comes from the stem: after the rename, `embedded = 0`.
  - `a_note_is_gone_after_two_passes`: delete `a.md`, reindex once: the record is `here = 1`, `missed = 1`, and `gone` is empty; again: `here = 0`, history `gone`, and `Reindexed.gone` holds its id.
  - `an_unreadable_note_keeps_its_record_and_is_not_gone`: put `a.md`, reindex, `chmod 000` (unix only), reindex twice: `here = 1`, `missed = 0`, no history row after `new`.
  - `a_pass_keeps_what_a_command_set_while_the_line_is_unchanged`: note with `review: 2027-01-01`; reindex; set the record's `review` to `2027-06-01` with SQL (as a command would); edit the note's body only; reindex: `review` is `2027-06-01`. Then change the line to `review: 2027-03-01`; reindex: `2027-03-01`. Then remove the line; reindex: cleared only because the record held `2027-03-01`; a fourth case sets the record to `2027-09-01` before removing the line, and it stays.
  - `an_id_an_older_brain_wrote_is_recorded_on_return`: a note with no id, reindexed; an `id: <uuid>` line added at the same path (as going back to 0.6.0 would write); reindex: the same record (by `SamePath`), and `ids` holds the new uuid for it. A second note given an id that is already another record's id keeps its own record, and nothing goes into `ids`.
  - `history_holds_no_body_text`: a note whose body is the word `xylophonic`, edited, moved and gone: no column of any `history` row holds `xylophonic` (read every column as text with `CAST`).
  - `a_pass_writes_no_file`: a vault of five notes (two with ids, one with broken frontmatter, one empty, one in `0-inbox/`): bytes and modified times of every file are equal before and after two passes.
  - `a_deleted_index_is_rebuilt_with_every_record_kept`: reindex, delete `index-2.db`, `Index::create`, reindex: every record id is the same, no `new` history row was added.
  - Existing tests in `crates/brain-index/tests/it/main.rs` and `edges.rs` that read `note_uuid` read `note`; ones that assert `unidentified` assert instead that every row has a `note`. Name each changed test in the commit.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index` Expected: FAIL.
- [ ] **Step 3: Implement** the schema, `Index::open`, `Index::create` and the pass. Keep `BRAIN_TEST_ABORT_AFTER_NOTES` working: it counts store and index writes alike.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run -p brain-index` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-index
git commit -m "feat: a pass keeps each note's record through a rename, a move or an edit"
```

### Task 5: Readers open by the one name, through the view

**Files:**
- Modify: `crates/brain-index/src/lib.rs`, `search.rs`, `recent.rs`, `embed.rs`
- Modify: `crates/brain/src/daemon.rs`, `cli.rs`, `mcp.rs`, `brief.rs`, `calls.rs`, `setup.rs`, `import/archived.rs`
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain/tests/it/record.rs` (`mod record;` in `crates/brain/tests/it/main.rs`)
- Test: `crates/brain-index/tests/it/search.rs`

**Interfaces:**
- Consumes: `Index::open(data)`, `Index::create(data)`, `Updating` (T2, T4).
- Produces:
  - Every `Index` reader method (`due`, `shown`, `written_since`, `named`, `hit`, `lookup`, `path_of`, `stats`) reads `known` (T4's view) for `owner`, `review`, `said` from the record (`told_owner`, `told_review`, `told_said`), and `note` for the id. `note_uuid` in `Shown`, `Written`, `Noted`, `Due`, `Hit` becomes `note: Uuid`, never optional.
  - Search reads vectors through `JOIN vectors v ON v.text_hash = n.text_hash AND v.model = ?1 AND v.recipe = ?2`.
  - `embed_rounds` writes `vectors` keyed by `(model, RECIPE, text_hash)` with `used = today`, sets `embedded = 1` on every row with that `text_hash`, and records `meta.model`.
  - In `crates/brain`: every `dirs.data.join("index.db")` becomes `Index::open(&dirs.data)` (readers) or `Index::create(&dirs.data)` (setup). A reader that gets `Updating` says its text: MCP tools return it as the tool's text (not an error), the CLI prints it and exits 0, the brief says nothing (a session starts without a brief rather than with a wrong one).
- [ ] **Step 1: Write the failing tests.**
  - In `crates/brain-repo-rules/tests/rules.rs`, `the_index_is_opened_by_one_name`: no file under `crates/*/src` except `crates/brain-index/src/files.rs` contains the string `"index.db"`, `"index-2.db"` or `"store.db"`. Planted case: the rule's function on `r#"dirs.data.join("index.db")"#` reports it.
  - In `crates/brain-index/tests/it/search.rs`, `due_reads_the_record_not_the_line`: a note with `owner: robin` and `review: 2026-01-01`, reindexed; the record's `review` set to `2027-01-01` by SQL; `due("robin", 2026-06-01)` is empty.
  - In `crates/brain/tests/it/record.rs`, `search_finds_a_note_after_it_is_renamed_with_no_daemon`: `Home::init`, put `a.md` with no id, `run(["index"])`, rename to `b.md`, `run(["index"])`, `json(["search", "<a word of it>", "--json"])`: one hit at `b.md`, with the same `id` as before the rename.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-repo-rules -p brain-index -p brain` Expected: FAIL.
- [ ] **Step 3: Implement.** In `crates/brain/src/mcp.rs`, `State::index_of` and `crates/brain/src/cli.rs` `index(dirs)` call `Index::open(&dirs.data)`; `crates/brain/src/brief.rs` opens the index only when `Index::open` succeeds; `crates/brain/src/calls.rs` and `crates/brain/src/import/archived.rs` likewise. `crates/brain/src/daemon.rs` and `cli.rs`'s writers call T6's upgrade first, then `Index::open`.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: read notes through brain's record and its index, opened by one name"
```

### Task 6: The upgrade

**Files:**
- Create: `crates/brain-index/src/upgrade.rs`
- Modify: `crates/brain-index/src/lib.rs` (`pub mod upgrade;`)
- Modify: `crates/brain/src/daemon.rs` (`serve`, before the first pass), `crates/brain/src/cli.rs` (`brain index`, `memory run`, `import learning-loop`, `import clear-review-dates`, each after it takes `writer.lock`), `crates/brain/src/setup.rs` (creates through the same function)
- Create: `crates/brain-index/tests/it/upgrade.rs` (`mod upgrade;` in `crates/brain-index/tests/it/main.rs`)
- Test: `crates/brain/tests/it/record.rs`

**Interfaces:**
- Consumes: `Store`, `files` (T2), `identity::claim` (T3), `Index::create`, `Index::reindex` (T4), `RECIPE`, `input` (T4, T5).
- Produces:
  - `pub struct Upgraded { pub records: usize, pub ids_kept: usize, pub vectors_copied: usize, pub told: usize }`.
  - `pub fn ready(data: &Path, vault: &Vault, vault_id: Option<Uuid>, today: Date, now: Timestamp) -> anyhow::Result<Option<Upgraded>>`, called only by the holder of `writer.lock`. With `store.db` present it removes an `index.db` and its `-wal` and `-shm` if any are there (spec:43, "again whenever a writer finds them") and returns `None`. With it missing and the data folder showing a store existed (`store.made` or `store-copies/` not empty) it calls T7's restore. Otherwise it builds:
    1. Remove a leftover `store.db.building` and its `-wal`/`-shm`; `db::open` `store.db.building` with the store migrations.
    2. One `vaults` row: id `vault_id` or a new UUIDv7; `path` the vault root; `save_folder = '0-inbox'`; `made = 1` when the root holds both `0-inbox/` and `working-memory/` (spec:270), else 0; `shared_folder` NULL. One `sources` row: `kind = 'home'`, `name = 'home'`, `path` the root.
    3. Walk the vault; for each note, a record as T4's step 4 `New` would, except the id: a frontmatter `id` that parses as a UUID is the record's id; of two files with one id, the one whose path `index.db`'s `notes.note_uuid` row holds keeps it, else the first in walk order; the other gets a new id and is not put in `ids` (spec:83). The told fields come from the lines (`owner`, `confirmed`, `review`, `status`) into both `<x>` and `line_<x>`. No `made_hash` (spec:269). History: one `new` row each, `who = 'pass'`.
    4. Commit, close, `rename` `store.db.building` to `store.db`, write `store.made` (empty, owner-only).
    5. `Index::create`, then `reindex` (its claims all hit step 1 or 2, since every record was just made from the same walk).
    6. Copy vectors: open `index.db` read-only with plain `rusqlite::Connection::open_with_flags(SQLITE_OPEN_READ_ONLY)` if it exists; for each `embeddings` row joined to `notes_content`, compute `text_hash = sha256(input(title, tags, body))` and insert into `vectors(model, RECIPE, text_hash, data, used = today)` with `ON CONFLICT DO NOTHING`; then set `embedded = 1` on index rows whose `text_hash` has a vector for that model.
    7. Remove `index.db`, `index.db-wal`, `index.db-shm`.
  - Each writer in `crates/brain` calls `ready(&dirs.data, &vault, None, today, now)` right after it holds `writer.lock` and before its first `reindex`, prints one line when it returns `Some` (`brain upgraded its record of your notes: N notes, M ids kept, K vectors kept`), and opens the index after.
- [ ] **Step 1: Write the failing tests.**
  - In `crates/brain-index/tests/it/upgrade.rs`, with a helper `old_brain(fixture)` that builds an `index.db` with the 0.6.0 schema (`include_str!` of the two old migration files, kept under `crates/brain-index/tests/fixtures/index-0.6.0/` for this) and fills it the way 0.6.0's reindex would (insert rows with SQL: `note_uuid`, `path`, `hash`, the content, an `embeddings` row per note with model `hash`):
    - `an_upgraded_vault_keeps_every_id`: 6 notes (3 with UUID ids, 1 with a non-UUID `id: abc`, 1 duplicate of an id, 1 with none); record each file's bytes and `modified()`; `ready`: every UUID id is a record id, the duplicate's original (the one `index.db` held) keeps it, the copy has a new id absent from `ids`, and every file's bytes and modified time are unchanged.
    - `the_upgrade_embeds_nothing`: after `ready`, `embed_pending` with a `HashEmbedder` that panics if called (a test provider whose `embed_batch` is `unreachable!()`) returns `done = 0`, `pending = 0`.
    - `confirmations_owners_and_reviews_come_from_the_lines`: a note with `owner: robin`, `confirmed: 2026-11-01`, `review: 2027-02-01`, `status: open`: the record holds each, in both `<x>` and `line_<x>`.
    - `the_upgrade_run_twice_changes_nothing`: `ready` twice: the second returns `None`; record and history counts unchanged.
    - `an_old_index_found_later_is_removed`: after `ready`, write an empty `index.db` and `index.db-wal`; `ready` again removes both.
    - `a_crash_mid_migration_leaves_no_store`: run the upgrade in a child process with `BRAIN_TEST_ABORT_AFTER_NOTES=3`, as `crates/brain-index/tests/it/main.rs` drives the existing abort (an `#[ignore]`d `upgrade_child` test run by `--exact --ignored`, its paths in env vars); the abort counter counts the upgrade's record inserts too; after it aborts, `store.db` does not exist, `store.db.building` may; `index.db` is untouched; `ready` again completes.
    - `a_second_computer_migrates`: a vault with a `.brain` file at its root naming id V (written by the test; `.brain` is plan 2's, the upgrade only reads `vault_id` given), and a data folder with `index.db` and no store: `ready(..., Some(V), ...)` builds a store whose vault id is V.
  - In `crates/brain/tests/it/record.rs`:
    - `a_reader_before_the_migration_creates_no_store`: `Home::init`, then delete the data folder's `store.db`, `store.made` and `index-2.db` and build a 0.6.0 `index.db` there with `rusqlite` (already a dependency of `crates/brain`) from the two SQL files under `crates/brain-index/tests/fixtures/index-0.6.0/`, read by path from `CARGO_MANIFEST_DIR`, then run `brain search x`, `brain status`, `brain due` and an MCP `search_my_brain`: none creates `store.db` or `index-2.db`, and `search` and the MCP tool say `brain is updating its record of your notes`.
    - `search_before_the_upgrade_says_brain_is_updating`: the MCP text above, and the tool's result is not an error.
    - `the_daemon_upgrades_before_its_first_pass`: same home, start `Daemon::start_with(h, &[("BRAIN_TEST_EMBEDDER", "1")])`, wait for its first pass: `store.db` exists, `index.db` does not, and the daemon's stderr holds `brain upgraded its record`.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it upgrade:: && cargo nextest run -p brain --test it record::` Expected: FAIL.
- [ ] **Step 3: Implement** `upgrade.rs` and the calls.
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
  - `pub fn copy_today(data: &Path, today: Date) -> anyhow::Result<bool>`: `VACUUM INTO 'store-copies/<today>.db'` (owner-only folder, `create_dir_private`) unless that file exists; removes copies whose day is more than seven days before `today`; `true` when it made one.
  - `pub fn restore(data: &Path) -> anyhow::Result<Restored>`, `pub enum Restored { FromCopy(Date), Fresh }`: tries the copies newest first; the first that opens and passes `PRAGMA integrity_check` is copied (not moved) to `store.db`, and its `vaults.shared_folder` is set to NULL (spec:117: "never restored from a copy"); with none, `Fresh` and `ready` builds a new store as in T6 and says brain started a fresh record.
  - The daemon calls `copy_today` once a day, on the same timer as its hourly work, after a pass.
- [ ] **Step 1: Write the failing tests.**
  - `the_daemon_keeps_seven_daily_copies` (in `crates/brain-index/tests/it/store.rs`, driving `copy_today` over ten days): exactly the last eight days' files remain (today and seven before).
  - `a_lost_store_is_restored_from_the_latest_copy`: make a store, `copy_today`, add a record, delete `store.db`, `ready`: the store holds the copy's records, not the later one, `shared_folder` is NULL though the copy held `notes/`.
  - `an_unreadable_copy_is_passed_over`: the newest copy is ten bytes of garbage; the one before it is restored.
  - `with_no_copy_brain_says_it_starts_fresh`: `store.made` present, no copies, no store: `Restored::Fresh`, and the CLI line in `crates/brain/tests/it/record.rs` `a_lost_store_with_no_copy_is_said` holds `started a fresh record`.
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
- Test: `crates/brain-index/tests/it/latest.rs`, `crates/brain/tests/it/mcp.rs`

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
  - `a_lost_confirmation_is_named_for_seven_days` (in `crates/brain/tests/it/due.rs`): a confirmed note deleted, two passes, `brain due` names it; with the clock (`BRAIN_TEST_NOW`, as the existing due tests set the day) eight days on, it is not named, and its record's path starts `sha256:`.
  - `a_gone_note_with_nothing_told_has_its_path_hashed_when_purged` (in `crates/brain-index/tests/it/store.rs`).
  - `a_hashed_record_returns_by_its_bytes`: the gone note's file put back under another name: the record returns (`returned` history), with its path set again.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index -p brain` Expected: FAIL.
- [ ] **Step 3: Implement**, then update the docs: `ARCHITECTURE.md` Layers (`brain-index` holds the store beside the index; the index is still a cache and is rebuilt from the vault and the store) and Processes (a pass writes the record first; the upgrade runs under `writer.lock` before the first pass); the spec's Today bullet on `ensure_id`; `docs/release.md` gains the 0.7.0 notes paragraph to paste: an open AI session keeps the old tools until it restarts, and going back costs what the spec's Going back says.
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
