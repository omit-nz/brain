# brain's own store, plan 2 of 4: privacy and the vault's identity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Nothing is shared until the person chooses a folder and says yes in a window the daemon opens; the vault has an id in `.brain`, so a renamed, moved or restored folder keeps its record; and the follow ledger keys on that id.

**Architecture:** Sharing becomes one pure function, `Sharing::effective`, that the index's scoped view, the search replies and the pass's purge all call. The choice lives in `store.vaults.shared_folder`, written only by the daemon after a system window answers yes (a session can leave a request and cannot grant). `.brain` holds the vault id and whether brain made the folder; a pure decision list (`recognise`) turns a folder, its `.brain` and the store's vault rows into known, rebound, copy, new or ask. The daemon asks the system where its notes folder went, by the folder's identity, and holds nothing open.

**Tech Stack:** Rust 2024, rusqlite 0.41 (`functions` feature, new, no new crate), rustix 1.1 (`statfs`, already a dependency of `brain-platform`), `fsgetpath` declared in an `unsafe extern "C"` block in `brain-platform` on macOS, toml 0.9 (already in the lockfile), `osascript` on macOS, nextest.

**Spec:** `docs/specs/2026-11-30-own-store.md`

**Repo:** `~/dev/brain`. This plan was written against plan 1's unmerged branch and checked on 4 December 2026 against main after plan 1 merged (PR #57), with #59 and #60 on it. Names this plan takes from plan 1, all present on main: `brain_index::store::{Store, Updating, MIGRATIONS, copy_today, restore}`, `brain_index::files::{STORE, INDEX}`, `Index::open`, `Index::building`, the temp view `known` made in `Index::with_store`, `db::attach`, `upgrade::{ready, build_store}`, the pass's `vault_row` (decision P2) and `shared_before` (the purge), `daemon::writer_index`, `brain_platform::fs::{file_id, FileId, write_atomic, Privacy}`, and the store columns `vaults(id, path, fs_identity, save_folder, shared_folder, made)`, `sources`, `notes`, `meta`. Main differs in two places that this plan now follows: a Windows file identity keeps no creation time (NTFS tunnelling), so T9's Windows folder identity keeps none either; and PR #57 left three items owed to plan 2 (Robin's rulings of 3 December), which are tasks 14 to 16 and run after T7 and before T8.

## Vision

Serves, from `VISION.md` (draft PR omit-nz/brain#53):

- **5. Local first, and nothing written into notes brain did not create.** Nothing is shared until the person says yes in a window, and `.brain` is the only file brain adds to a folder, and it is not a note. A lost, restored or unreadable store shares nothing.
- **3. No commands for the person.** `share` is a tool an agent calls and a window the daemon opens behind it; `brain share` stays for power users and tests (spec done line 9).
- **1. It joins what the person already uses.** A folder renamed or moved in Finder is followed, and a vault restored on another computer keeps its record, with nothing asked of the person where brain can tell.
- **2. Never in the way, always helpful.** The window opens on a thread of its own, a request that went stale never opens one, and a folder that cannot be found is waited for, not stopped on.
- **8. Say only what a release does.** The window, the status notice and the MCP text say what is shared now, and nothing about a team seeing it.

Bends ruled by Robin and recorded in the spec, which this plan holds to:

- **Only a folder you choose is shared** (call 1, yes on 30 November). It breaks today's "shared unless private" for every existing brain; the upgrade notice says so.
- **No per-note private mark** (call 2). Where a note sits and what it says decide.
- **brain writes one hidden file, `.brain`** (call 3).
- **`share` counts as done only through its window** (done line 9, Robin 2 December). The commands, `brain share` and `brain share off`, stay.

## The four plans of 0.7.0

0.7.0 is one release built by four plans, run in order; it is tagged only after plan 4. This is plan 2.

1. The record (built by `own-store-a7`).
2. **Privacy and the vault's identity (this plan):** the shared folder and its window, `share off`, the upgrade notice, `.brain`, rebinding a moved folder, keying the follow ledger on the vault id. Spec done lines 3 and 4, and `share` in line 9.
3. Commands on the record: `confirm`, `close`, `update`, `link`, `capture` and the rest.
4. Fast.

## Global Constraints

- "**A note is shared only because of where the person put it.** Outside the shared folder every note is private, whatever it says." (spec:107)
  Guard: test: `a_note_outside_the_shared_folder_is_private_whatever_it_says` (T3).
- "With no folder chosen, the default, nothing is shared, and `search_company` says no folder is shared yet." (spec:107)
  - nothing is shared. Guard: test: `nothing_is_shared_with_no_folder` (T3).
  - `search_company` says it. Guard: test: `search_company_says_no_folder_is_shared_yet` (T3).
- "Inside the shared folder a note is shared unless: it sits in a folder named `private`, `inbox` or `0-inbox`, at any depth, or in the save folder; or its frontmatter says `private`, says something brain cannot read, or is broken." (spec:109)
  - a folder named `private`, `inbox` or `0-inbox`, at any depth. Guard: test: `a_note_in_a_folder_named_private_at_any_depth_is_not_shared` (T2).
  - the save folder. Guard: test: `the_inbox_and_save_folder_are_never_shared` (T3).
  - frontmatter that says `private`, cannot be read, or is broken. Guard: test: `a_note_whose_visibility_is_private_unreadable_or_broken_is_not_shared` (T2).
- "`listed` works as today." (spec:109)
  Guard: test: `a_listed_note_is_listed_in_the_shared_folder_and_private_outside_it` (T3).
- "Folder names match in any case, as today." (spec:109)
  Guard: test: `folder_names_match_in_any_case` (T2).
- "The index holds what the file's lines and folder names say; the view adds the shared and save folders." (spec:109)
  Guard: test: `only_the_scoped_view_names_shared` in `crates/brain-repo-rules/tests/rules.rs` (T3): the text `disclosure = 'shared'` and `effective_disclosure` appear in no file under `crates/*/src` outside `crates/brain-index/src/sharing.rs`, which holds the view's SQL and the hit's expression as constants that `lib.rs` and `search.rs` only use, and in no migration but `0001_index.sql` (where the old view is defined and `0002` drops it); and test: `the_index_holds_no_unscoped_shared_view` (T3).
- "Nothing in the store about one note, kept or skipped included, changes who can read it." (spec:111)
  Guard: test: `keep_and_skip_change_no_disclosure` (T3).
- "`brain share <folder>` chooses the folder and `brain share off` clears it, at once." (spec:115)
  - `share off` at once. Guard: test: `share_off_clears_at_once_with_no_daemon` (T5).
  - `share <folder>` chooses the folder, only through the window. Guard: test: `a_confirmed_share_sets_the_folder` (T6) and test: `only_the_daemon_grants_a_share` in `crates/brain-repo-rules/tests/rules.rs` (T5): `grant_share(` is called only from `crates/brain/src/daemon.rs` and defined in `crates/brain-index/src/store.rs`, and no file under `crates/*/src` but `store.rs` holds the text `shared_folder =`, `SET shared_folder` or an `INSERT` naming it (so a direct write from a tool or command fails the rule too).
- "Choosing is a grant: brain opens a system window saying how many notes will be shared, so an AI session can ask and cannot grant (the sync spec's rule)." (spec:115)
  - the window says how many. Guard: test: `the_window_says_how_many_notes_will_be_shared` (T6).
  - a session can ask and cannot grant. Guard: test: `a_session_cannot_grant_a_share` (T6).
- "with the daemon stopped, `brain share` says to start it." (spec:115)
  Guard: test: `share_says_to_start_the_daemon` (T5).
- "It is macOS only at first, and Linux and Windows say so." (spec:115)
  Guard: test: `share_outside_macos_says_so` (T5), on Linux and Windows only, as `start_outside_macos_says_so` is.
- "The save folder is private wherever it is, so nothing brain saves is shared until the person moves it." (spec:116)
  Guard: test: `the_inbox_and_save_folder_are_never_shared` (T3), with a save folder that is not `0-inbox`.
- "The choice lives in the store and is never restored from a copy, so a lost, new, restored or unreadable store shares nothing." (spec:117)
  - lost or new. Guard: test: `a_lost_store_shares_nothing` (T3).
  - restored. Guard: test: `a_restored_store_shares_nothing` (T3).
  - unreadable. Guard: test: `an_unreadable_store_shares_nothing` (T3).
- Upgrading to the new rule purges no trace of any note; the purge on stopped being shared applies only to changes made after it (spec:121, the sentence beginning "This change of rule").
  Guard: test: `upgrading_purges_no_trace` (T4).
- "`share` and `share off` purge nothing either, since nothing was sent anywhere; the purge stays for a note that stops being shared by a change to its file or its place." (spec:121)
  - `share` and `share off` purge nothing. Guard: test: `share_and_share_off_purge_nothing` (T4).
  - a change to its file. Guard: test: `a_note_edited_to_private_has_its_traces_purged` (T4).
  - a change to its place. Guard: test: `a_note_moved_out_of_the_shared_folder_has_its_traces_purged` (T4).
- "On upgrade, `brain status` and the first session say once how many notes counted as shared only because they said nothing, and how to share a folder." (spec:121)
  - `brain status` says it once. Guard: test: `status_says_the_upgrade_notice_once` (T7).
  - the first session says it once. Guard: test: `the_first_session_says_the_upgrade_notice_once` (T7).
  - the count is of notes that said nothing. Guard: test: `the_upgrade_counts_only_notes_shared_by_silence` (T7).
- "An unreadable `.brain`, or one with two ids (a sync conflict), is reported and never read as absent." (spec:125)
  - two ids. Guard: test: `a_mark_with_two_ids_is_a_conflict` (T8).
  - unreadable. Guard: test: `an_unreadable_mark_is_not_an_absent_one` (T8).
  - reported. Guard: test: `status_reports_a_mark_it_cannot_read` (T8).
- "The walk skips it as any dot file." (spec:125)
  Guard: test: `the_walk_skips_the_vault_mark` (T8).
- "It does not follow a folder into the Trash." (spec:127)
  Guard: test: `a_folder_moved_into_the_trash_is_not_followed` (T10).
- "On a computer with no store, `.brain` keeps the vault's id and the records start fresh." (spec:130)
  Guard: test: `a_second_computer_migrates` (plan 1 T6; T8 extends it to assert the id).
- "While the folder is missing, nothing is marked gone." (spec:131)
  Guard: test: `a_moved_folder_marks_nothing_gone_before_it_is_found` (T10), beside plan 1's `a_missing_vault_changes_no_record`.
- "A rebind changes paths only and embeds nothing again; files whose identity changed (a copy, a backup, another volume) are read once." (spec:133)
  - changes paths only, embeds nothing. Guard: test: `a_renamed_vault_keeps_every_record_and_embeds_nothing` (T9).
  - a changed identity is read once. Guard: test: `a_rebind_to_another_volume_reads_each_file_once` (T9).
- "The follow ledger and its archive key on the vault id, and setup no longer refuses a folder change because of them." (spec:133)
  - the ledger. Guard: test: `the_ledger_keys_on_the_vault_id` (T11).
  - the archive. Guard: test: `the_archive_keys_on_the_vault_id` (T11).
  - setup no longer refuses. Guard: test: `setup_over_a_moved_folder_is_not_refused_for_the_ledger` (T11).
- No file in the vault is written, moved or touched except `.brain` (spec done line 1: no id or other metadata into a note brain did not make). Guard: test: `an_upgrade_adds_only_the_vault_mark` (T8), which replaces plan 1's byte and time comparison in `an_upgraded_vault_keeps_every_id` for every file but `.brain`.

- "the daemon makes a copy on each day it runs and keeps the newest seven, numbered, so a clock set wrong never deletes one" (spec:37).
  Guard: test: `a_clock_set_wrong_deletes_no_copy` (T14).
- "an unreadable one is first moved aside, never deleted, and `brain status` says so" (spec:277).
  Guard: test: `an_unreadable_store_is_moved_aside_and_restored` and test: `status_says_a_store_was_set_aside` (T15).
- "A confirmation dated after the copy it was restored from has no words to compare against and asks to be confirmed again" (spec:277).
  Guard: test: `a_confirmation_newer_than_the_copy_takes_no_words` (T16).

### Codebase care

- Layering doc: `ARCHITECTURE.md` (Layers, Processes). `brain-platform` holds every operating-system call (the dialog, a folder's identity and where it is now); `brain-note` holds what a note and a vault folder say (`Sharing`, `Mark`); `brain-index` holds the databases and the SQL; `brain` holds commands, the daemon and the MCP tools.
- Patterns to follow:
  - Debug-only test seams read `cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_...")`, as `crates/brain/src/meetings.rs:66` does; no `cfg(target_os)` outside `brain-platform`, which the repo rule `brain-repo-rules` enforces.
  - A file brain writes beside its databases goes through `brain_platform::fs::write_atomic(root, rel, bytes, Privacy::Private)`; a file in the person's folder uses `Privacy::Normal`.
  - A change to config is `Config::update(dirs, |before| ...)` under `config.lock` (`crates/brain/src/config.rs`).
  - A writer is whoever holds `writer.lock` (`daemon::writer_lock`); a command that changes a record writes it in one store transaction (spec:38).
  - Reading a clock goes through `brain_platform::clock` only.
- Invariants:
  - Who is shared is decided by `Sharing::effective` alone; SQL, search replies and the purge call it. Prevents: the view, the reply and the purge disagreeing about one note. Binds: T2, T3, T4.
  - Only the daemon, after a window answers yes, writes a shared folder into the store; no command, tool or hook does. Prevents: an AI session sharing notes. Binds: T5, T6.
  - Anything that cannot be resolved shares nothing: no folder, a folder that no longer exists, a vault row missing, a store that cannot be read. Prevents: a doubt publishing a note. Binds: T3, T5, T6.
  - A vault row's path changes only through `Store::rebind`, and a second row is made only for a vault `recognise` says is new. Prevents: two rows for one vault and records orphaned under the old one. Binds: T9, T10, T11.
  - A folder is followed only to a place its `.brain` agrees with or has none. Prevents: following a folder into another vault. Binds: T9, T10.
  - A request or notice in brain's data folder is written owner-only and read once. Prevents: a second window for one ask and a notice said twice. Binds: T5, T6, T7.
- Registry classes: `hostile-path` (from omit's `defects.json`: a path the person types, or a file another process wrote, is resolved and a link on the way refused; `share <folder>` resolves with `symlink_metadata` on every component, and the daemon resolves a request's folder again before it counts or grants it) binds T5, T6. `untrusted-run-text` (a folder the AI typed is never echoed raw in a refusal: it is escaped as `an_error_never_echoes_the_ais_input_raw` in `crates/brain/tests/it/mcp.rs` requires) binds T5, T6. R11 (a state file another process wrote has a stated behaviour when absent, malformed or stale) binds T6. "A config or state change is safe while the last released daemon still runs" binds T8, T10, T11: a running 0.6.0 daemon walks the vault and skips `.brain` as a dot file, reads `config.toml`'s `vault` and restarts its service on a changed one, and ignores `requests/`. The follow ledger is the one file it rereads that this plan changes, so T11 adds a field and never re-types `vault`, and its Live check runs the 0.6.0 binary over the rekeyed ledger.
- Docs that move with the code: `docs/visibility.md` (rewritten to the shared-folder model), `ARCHITECTURE.md` (Processes: the daemon's request poll and window, finding a moved folder by its identity; Layers: `Sharing`, `Mark`, `dialog`), `docs/release.md` (the 0.7.0 notes: nothing is shared until a folder is chosen, breaking), `crates/brain/src/mcp.rs` (`INSTRUCTIONS`, the `search_company` description), the import report's visibility line (`crates/brain/src/import/report.rs`).

## Review Focus

1. **The shared folder is renamed or deleted after it was chosen.** The stored name no longer matches any file, so nothing is shared (fail closed), and `brain status` says the folder is not there. Every note in it also owes its purge in that pass, because to the pass each moved out of the shared folder (spec:121, a change to its place); this is wanted, since the traces of notes that stopped being shared go. Pinned by test: `a_shared_folder_that_goes_missing_shares_nothing_and_status_says_so` (T5) and test: `renaming_the_shared_folder_owes_a_purge_for_its_notes` (T4).
2. **A folder named in `share` that is a link, sits outside the vault, climbs with `..`, is a never-shared folder, or is spelled in another case than the disk spells it.** It is refused with one sentence, or stored as the disk spells it. Pinned by test: `share_refuses_a_folder_outside_the_vault_or_through_a_link`, test: `share_refuses_a_folder_that_is_never_shared` and test: `share_stores_the_folder_as_the_disk_spells_it` (T5).
3. **A yes arrives after the person turned sharing off, or after the daemon was killed with the window open.** The late yes is ignored, and a killed daemon leaves nothing shared and no half request. Pinned by test: `a_yes_after_share_off_is_ignored` and test: `a_killed_daemon_leaves_nothing_shared` (T6).
4. **A `.brain` that a sync service has merged into two ids, or that cannot be read, in a folder whose store row matches by path.** The pass still indexes and says so; it never reads the file as absent and never overwrites it. A `.brain` that names another vault's id, in a folder matched by path, is reported and not overwritten. Pinned by test: `a_pass_with_a_bad_mark_still_indexes_and_says_so` and test: `a_mark_naming_another_vault_is_reported_not_overwritten` (T8).
5. **The same vault on one volume twice (a copy pointed at while the original is still there), and a vault with no `.brain` that holds half the recorded notes.** The folder with the recorded identity is the vault, the other is new; with neither, or with only the hash overlap, brain asks and does nothing without a yes. Pinned by test: `a_copy_is_new_when_the_original_has_the_identity`, test: `a_copied_vault_is_asked_about` and test: `half_the_recorded_hashes_is_asked_about_never_taken` (T9).

## Second executor

none

## Not Built

- `share` on Linux and Windows: the spec says "macOS only at first, and Linux and Windows say so"; `brain_platform::dialog` returns `Unsupported` there and `share <folder>` says so.
- The window's other forms (`Show`, `Input`, a choice of two): sync's grants need them; this plan builds `Ask::Confirm` only, the one caller it has, with the signature `ask(&Ask) -> io::Result<Answer>` that the sync plan names (the sync plan on PR 55).
- Finding a folder that moved while no daemon ran, on Linux and Windows: it is found by `brain init` in the new place, through `.brain` (T9, which runs on every platform). Linux gives no path for a file-system identity without `open_by_handle_at`, which needs `CAP_DAC_READ_SEARCH`. Windows could (`OpenFileById`), but the spec Robin approved says macOS only (127) and there is no Windows machine to live-check it on, so code that cannot be checked does not ship in 0.7.0. On macOS (`fsgetpath`) the daemon resolves the stored identity itself, at daemon start and on every loop turn (T10).
- A per-note private mark: spec call 2.
- Reading other folders in place, their `.brain` (none is written there), the source names: 0.8.0.
- The sync revision (shared folder does not travel, joining by vault id): a handoff, below.
- `inbox keep` and `skip` recording kept or skipped: plan 3. This plan's `keep_and_skip_change_no_disclosure` sets the two columns by SQL; plan 3 re-runs it through the commands.

## Live check

- After T6, on the maintainer's Mac, from the launchd daemon (`brain start`) over a synthetic brain-made vault: `brain share notes` opens one window in front of other apps, with the count and the folder in its text and the buttons Not now and Share; Not now (and closing it, and letting it sit 300 seconds) leaves `shared_folder` empty; Share sets it; `brain share off` clears it with no window. The same ask, made through an AI session's `share` tool, opens the same window. Recorded in the ledger with what was seen.
- After T10, on the maintainer's Mac with the daemon running over a synthetic brain-made vault of 200 notes opened in Obsidian as a vault (a copy of a real Obsidian vault folder layout, made by a script, never Robin's own): rename the folder in Finder. Check the daemon log says it followed once, `config.toml` names the new path, `brain status` says the folder moved once, `.brain` is not shown in Obsidian's file list, no note was embedded again, and `brain search` finds a word of each of ten notes. Then move it into the Trash: the daemon does not follow it, and says so once.
- After T10: on the same Mac with the daemon stopped (`brain stop`), rename the folder in Finder, then `brain start`: the daemon finds it by its identity, `config.toml` names the new path, every id in `brain search --json` is unchanged and nothing is embedded. Then, with the daemon stopped, rename it again and run `brain init` in the new place: same result through `.brain`.
- After T8: a second computer is out of reach, so keep a copy of the 0.6.0 `index.db` first (the upgrade removes it), then delete `store.db`, `store.made` and `store-copies/`, put the copy back beside the data folder, run the daemon over the vault, and check `.brain`'s id is the store's vault id.
- After T11: with the released 0.6.0 binary run over a home this branch rekeyed (a followed memory folder, the vault folder renamed and followed): record that 0.6.0's next follow tick still sees its copies as its own and copies nothing again, or exactly what it does instead. The release notes quote it. Owner: the executor, at the maintainer's Mac.

Inside an omit run no task runs these; the run's PR body lists them for Robin. Outside a run, T13 runs them.

## Handoffs

- chief of staff: plan 2 is written and reviewed; it builds after plan 1 merges, and the 0.7.0 tag waits for plans 3 and 4. Plan 2 changes `ready`'s `build_store`, the pass's `vault_row`, `Index::with_store` and `daemon::writer_index`, all of which plan 1 owns: these edits start only when `own-store-a7`'s branch is merged, so the two never edit one function at once.
- sync lane (PR 55, `feat/sync-core`): `brain_platform::dialog::{Ask, Answer, ask}` as built in T1 (only `Ask::Confirm { title, text, yes }` and `Answer::{Yes, No}`; sync adds `Show`, `Input` and the choice, keeping `ask`'s signature and the argv-never-spliced rule); `Mark { id, made }` in `brain-note` as the vault id sync keys on; the shared folder is per computer and does not travel; the sync plan's line 142 (`brain_platform::dialog`) names a `dialog::Confirm` without the button label, which T1 adds. Through the chief of staff.
- plan 3's executor: `keep_and_skip_change_no_disclosure` (T3) sets `kept` and `status` by SQL; `inbox keep`, `skip`, `close` and `confirm` re-run it through their commands.
- `own-store-a7` (plan 1): T8 changes three of its tests: `an_upgraded_vault_keeps_every_id` (the file comparison allows `.brain`), `a_pass_writes_no_file` (a pass or `ready` writes `.brain` once and nothing else) and `a_second_computer_migrates` (its `.brain` is written as TOML, which the mark reads). T3 changes the fixtures that assumed shared by default. Told when T3 starts, through the chief of operations.
- chief of operations: this plan's path and its review report paths, after the reviews are folded.

## Library contract

rustix 1.1.6 (the registry copy):

| question | answer | library file:line |
|---|---|---|
| which call gives a directory's two fsid words | `rustix::fs::statfs(path) -> io::Result<StatFs>`; on Apple `StatFs` is `libc::statfs`, whose `f_fsid` is libc's `fsid_t { __fsid_val: [i32; 2] }` with a **private** field, so `.val` does not compile (E0609, probed). The system's own `fsid_t` is `struct { int32_t val[2]; }` (8 bytes), so the two words are read with `std::mem::transmute::<_, [i32; 2]>(statfs(path)?.f_fsid)` behind a size assert. `statvfs`'s `f_fsid` is one `u64` and is what plan 1's `FileId.volume` holds, which is why `DirId` reads both words itself | rustix-1.1.6/src/fs/abs.rs:269; src/backend/libc/fs/types.rs:1081; libc-0.2.191/src/unix/bsd/mod.rs:109; the macOS SDK header for fsid_t (line 31) |
| which call turns an fsid and a directory's inode into its path now | `ssize_t fsgetpath(char *buf, size_t buflen, fsid_t *fsid, uint64_t obj_id)` in libSystem (the macOS SDK header for fsgetpath, line 45), declared `unsafe extern "C" { fn fsgetpath(buf: *mut u8, len: usize, fsid: *mut [i32; 2], obj: u64) -> isize; }` in `brain-platform` behind `cfg(target_os = "macos")` (edition 2024 refuses a bare `extern` block); it returns the bytes written including the NUL, and -1 with `errno` on failure (the `libc` crate 0.2.191 in the lockfile does not carry it, and `brain-platform` has no `libc` dependency). Measured on APFS, 2 December 2026, macOS 27.0.1, on a directory made for the probe: `statfs` gave `f_fsid.val = [16777231, 26]` and the inode was 1266670334; `fsgetpath` returned the directory's path before a rename and the new path after it; after `rmdir` it failed with `ENOENT` | measured on the machine named; the SDK header, line 45 |

`osascript`, macOS 27.0.1 (read 2 December 2026; no window opened to read it):

| question | answer | source |
|---|---|---|
| what a cancelled dialog does | `error number -128` in the script exits 1 and prints `execution error: User cancelled. (-128)` on stderr (sample taken by running a script that raises -128, which opens nothing) | run on the maintainer's Mac, 2 December 2026 |
| how the window answers | by exit status only: 0 is the yes button, 1 with `(-128)` is Not now or the 300 second give-up, anything else is an error. The script is a fixed string and the title, text and button label go in as `argv`, never into the script | T1's script; Live check 1 sees the window itself |

rusqlite 0.41.1:

| question | answer | library file:line |
|---|---|---|
| which feature enables scalar functions | `functions = []`, no dependencies | rusqlite-0.41.1/Cargo.toml:114 |
| which call registers one | `Connection::create_scalar_function(name, n_args, flags, f)`; `FunctionFlags::SQLITE_DETERMINISTIC` lets SQLite reuse a result for equal arguments | rusqlite-0.41.1/src/functions.rs:484, :424 |

---

## File Structure

- Tasks 14 to 16 modify `crates/brain-index/src/store.rs`, `upgrade.rs`, `reindex.rs` and `crates/brain/src/cli.rs`.
- Create: `crates/brain-platform/src/dialog.rs` - the one place a system window opens.
- `crates/brain-platform/src/fs.rs` (modify): `DirId`, `dir_id` and `DirId::resolve`, a folder's identity and where it is now.
- Create: `crates/brain-note/src/sharing.rs` - `Sharing`, `named_private`.
- Create: `crates/brain-note/src/mark.rs` - `.brain`.
- `crates/brain-note/src/note.rs`, `disclosure.rs` (modify): folder names decide disclosure at any depth; `Note::silent`.
- Create: `crates/brain-index/src/sharing.rs` - the SQL function and the scoped temp view, the one place `disclosure = 'shared'` is written.
- `crates/brain-index/migrations/index2/0002_drop_unscoped_view.sql` (create).
- Create: `crates/brain-index/src/vaults.rs` - `recognise`, the decision list over a folder, its mark and the vault rows.
- `crates/brain-index/src/store.rs`, `reindex.rs`, `upgrade.rs`, `lib.rs`, `search.rs` (modify).
- Create: `crates/brain/src/share.rs` - folder resolution, request files, the window text.
- `crates/brain/src/daemon.rs`, `cli.rs`, `mcp.rs`, `brief.rs`, `setup.rs`, `import/mod.rs`, `import/archived.rs`, `import/report.rs` (modify).
- Create: `crates/brain-note/tests/it/sharing.rs` - `Sharing` and folder-name tests.
- Create: `crates/brain-note/tests/it/mark.rs` - `.brain` tests.
- Create: `crates/brain-index/tests/it/sharing.rs` - the scoped view and purge tests.
- Create: `crates/brain-index/tests/it/vaults.rs` - `recognise` and rebind tests.
- Create: `crates/brain/tests/it/share.rs` - `brain share`, the window and the tools.
- Made by plan 1 and merged before this plan starts; listed so the paths resolve, and each is modified here:
- Create: `crates/brain-index/src/store.rs` - plan 1's `Store`.
- Create: `crates/brain-index/src/upgrade.rs` - plan 1's `ready`.
- Create: `crates/brain-index/tests/it/store.rs` - plan 1's store tests.
- Create: `crates/brain-index/tests/it/upgrade.rs` - plan 1's upgrade tests.
- Create: `crates/brain/tests/it/record.rs` - plan 1's record tests.
- Also modified: `crates/brain-platform/tests/it/main.rs`, `crates/brain/tests/it/follow.rs`, `crates/brain/tests/it/setup.rs`, `crates/brain/tests/it/mcp.rs`, `crates/brain/tests/it/daemon.rs`, `crates/brain/tests/it/brief.rs`, `crates/brain/tests/it/import.rs`, `crates/brain-repo-rules/tests/rules.rs`.
- `docs/visibility.md`, `ARCHITECTURE.md`, `docs/release.md` (modify).

---

### Task 1: The system window, built once

Built first so Live check 1 can see the real window as soon as the daemon can open it (T6).

**Files:**
- Create: `crates/brain-platform/src/dialog.rs`
- Modify: `crates/brain-platform/src/lib.rs` (`pub mod dialog;`)
- Test: `crates/brain-platform/tests/it/main.rs`

**Interfaces:**
- Produces, `brain_platform::dialog`:
  - `pub enum Ask<'a> { Confirm { title: &'a str, text: &'a str, yes: &'a str } }`
  - `pub enum Answer { Yes, No }` (`No` is Not now, a close, or the 300 second give-up)
  - `pub fn ask(ask: &Ask<'_>) -> io::Result<Answer>`: macOS runs `osascript` with a fixed script and `title`, `text`, `yes` as its arguments, never spliced into the script. Elsewhere `ErrorKind::Unsupported` with "windows are macOS only at first". A debug build with `BRAIN_TEST_DIALOG=<program>` runs that program with the three strings as arguments instead.
  - `pub fn run(program: &Path, args: &[String], stub: bool) -> io::Result<Answer>`: the exit-status mapping both paths use: 0 is `Yes`; 1 is `No` when `stub` is true or stderr holds `(-128)`; any other status, or a failure to start, is `Err` carrying stderr. `ask` passes `stub = true` only for the debug `BRAIN_TEST_DIALOG` program.
  - `pub fn supported() -> bool`: true on macOS, false elsewhere. The one predicate the commands branch on, so no file outside `brain-platform` tests the operating system.
  - `pub fn osascript_args(ask: &Ask<'_>) -> Vec<String>`: `["-e", SCRIPT, title, text, yes]`.

- [ ] **Step 1: Write the failing tests** in `crates/brain-platform/tests/it/main.rs`:
  - Under `cfg(unix)`, with stub shell scripts made in a `tempdir`: `a_yes_exit_is_yes` (`exit 0`), `a_no_exit_is_no` (`echo '(-128)' >&2; exit 1`, with `stub` false; and `exit 1` with no stderr and `stub` true), `a_bare_exit_one_is_an_error_for_a_real_program` (`exit 1`, no stderr, `stub` false), `any_other_failure_is_an_error` (`exit 2` with `echo boom >&2`: `Err`, its text holds `boom`), `a_missing_program_is_an_error`.
  - `the_text_is_passed_as_arguments_never_spliced` (cfg(unix)): the stub writes its `$2` to a file; `run` with a text of `x" & do shell script "touch pwned" & "` leaves that exact text in the file and no `pwned` file. And, on every platform, `the_script_does_not_depend_on_the_text`: `osascript_args(&a)[1] == osascript_args(&b)[1]` for two asks with different title and text, and the last three arguments are the title, text and label. Red when the text is put into the script.
  - `outside_macos_a_window_is_unsupported` (`cfg(not(target_os = "macos"))`): `ask` is `Err` with kind `Unsupported`, and `supported()` is false; on macOS `supported()` is true.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-platform` Expected: FAIL to compile (no `dialog`).
- [ ] **Step 3: Implement** `dialog.rs`. The script is one constant: `on run argv`, `display dialog` of `item 2 of argv` with title `item 1 of argv`, buttons `{"Not now", item 3 of argv}`, default and cancel button `"Not now"`, `giving up after 300`, then `if gave up of the result then error number -128`. Exit status carries the answer, so nothing parses the window's output.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run -p brain-platform` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-platform
git commit -m "feat: open a system window from one place, with the text passed as arguments"
```

### Task 2: What a note's place says: folder names at any depth, and what it said nothing about

**Files:**
- Create: `crates/brain-note/src/sharing.rs`
- Modify: `crates/brain-note/src/lib.rs`, `crates/brain-note/src/note.rs`, `crates/brain-note/src/disclosure.rs`
- Test: `crates/brain-note/tests/it/sharing.rs` (`mod sharing;` in `crates/brain-note/tests/it/main.rs`)

**Interfaces:**
- Produces, `brain_note::sharing`:
  - `pub fn named_private(rel: &Path) -> bool`: true when any directory component of `rel` (never its file name) is `private`, `inbox` or `0-inbox`, compared without case.
  - `pub struct Sharing { pub shared: Option<PathBuf>, pub save: PathBuf }` (both relative to the vault root).
  - `Sharing::effective(&self, rel: &Path, own: Disclosure) -> Disclosure`: `Private` when `shared` is `None`; `Private` when `rel` is not under `shared` (`vault::under`, any case; `shared` of `.` is the whole vault); `Private` when `rel` is under `save`; else `own`.
  - `Note::silent: bool`: the note is shared today only because its frontmatter says nothing (`disclosure.rs`'s two arms for no frontmatter and no `visibility` key, and the `place` the walk gave is `Kept`). It reads the walk's `place`, not the folder-name override, so a note under a/private/ that 0.6.0 counted as shared still counts as one the upgrade notice names.
  - `RULES` in `disclosure.rs` goes up by one and its pin in `crates/brain-repo-rules/tests/rules.rs` (`RULE_PIN`) with it, since a nested private folder changes what a note parses to; an index built under the old number rereads every note.
  - The folder names are the constants `Layout::default()` already holds (`private`, `0-inbox`) plus one new constant for `inbox`, in `crates/brain-note/src/vault.rs`; `Sharing.shared` holds the empty path for the whole vault (an empty path is under no folder name, so it needs no special case) and the store writes it as the empty string.
- Consumes: `vault::under`, `Disclosure`, `Place`.
- `Note::parse(rel, raw, place)` decides disclosure with `Place::Private` when `place` is `Kept` and `named_private(rel)`; the `Place` it returns to the walk and the index is unchanged, so `due` and the inbox listing keep their meaning.

- [ ] **Step 1: Write the failing tests** in `crates/brain-note/tests/it/sharing.rs`:
  - `a_note_in_a_folder_named_private_at_any_depth_is_not_shared`: `Note::parse` of a no-frontmatter note at a/b/private/x.md, a/inbox/x.md, 0-inbox/x.md, Notes/PRIVATE/x.md: `disclosure` is `Private` for each, `Shared` at a/b/x.md, and `Shared` for a file named `private.md` at a/private.md. Red on today's code (only the top-level `private/` and `0-inbox/` count).
  - `folder_names_match_in_any_case`: `Private/`, `INBOX/`, `0-Inbox/`.
  - `a_note_whose_visibility_is_private_unreadable_or_broken_is_not_shared`: through `Sharing { shared: Some("."), .. }.effective`, notes with `visibility: private`, `visibility: [shared]`, ` visibility: shared` (indented), an unclosed frontmatter fence: each `Private`; one with no frontmatter `Shared`.
  - `effective_is_private_outside_the_shared_folder_and_in_the_save_folder`: `shared = Some("work")`, `save = "work/saved"`: work/a.md shared stays `Shared`; other/a.md `Private`; work/saved/a.md `Private`; Work/a.md (case) `Shared`; works/a.md `Private` (a name that merely starts the same); `shared = None` everything `Private`; `shared = Some("")` (the whole vault) and `save = "0-inbox"`: 0-inbox/a.md `Private`, `x.md` `Shared`.
  - `a_note_that_says_nothing_is_silent`: `silent` true for no frontmatter and for frontmatter with no `visibility` key, at a `Kept` place, including a note at a/private/x.md (0.6.0 shared it); false for `visibility: shared`, `private`, a broken fence, and for a note in `0-inbox/`.
  - `a_change_to_what_a_note_parses_to_moves_the_rules_number`: the existing pin test in `crates/brain-repo-rules/tests/rules.rs` is red until `RULES` and `RULE_PIN` move together.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-note` Expected: FAIL to compile.
- [ ] **Step 3: Implement** the module and the two `Note::parse` changes.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run -p brain-note` Expected: PASS, every existing test included.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-note
git commit -m "feat: a note's folder names decide its disclosure at any depth, and one function says who is shared"
```

### Task 3: The scoped view: what search shares, read from the store's folder

**Files:**
- Create: `crates/brain-index/src/sharing.rs`, `crates/brain-index/migrations/index2/0002_drop_unscoped_view.sql`
- Modify: `crates/brain-index/src/lib.rs` (`Index::with_store` calls `sharing::attach`), `crates/brain-index/src/db.rs` (`INDEX_MIGRATIONS` gains the file), `crates/brain-index/src/search.rs`, workspace `Cargo.toml` (`rusqlite` gains `"functions"`), `crates/brain/src/mcp.rs`, `crates/brain/src/cli.rs`
- Modify, because they assumed a note is shared by default and now set the folder first (`Fixture::share_all()` and `Home::share_all()`, new helpers that set `store.vaults.shared_folder` to the empty string, so every test that means "shared" says so): `crates/brain-index/tests/it/main.rs`, `latest.rs` (`Scope::SharedOnly` cases), `search.rs` (cases that read `Disclosure::Shared`); `crates/brain/tests/it/main.rs` (`--shared-only` cases), `mcp.rs` (its `search_company` cases), `room.rs`, `calls.rs`, `meetings.rs`, `daemon.rs` (`a_purge_is_done_once_and_later_traces_stay`); `crates/brain-note/tests/it/vault.rs`. The list is the result of `grep -rln "SharedOnly\|shared-only\|search_company\|Disclosure::Shared" crates/*/tests`, run when T3 starts; any file it prints is changed the same way.
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Test: `crates/brain-index/tests/it/sharing.rs` (`mod sharing;` in `crates/brain-index/tests/it/main.rs`), `crates/brain/tests/it/mcp.rs`, `crates/brain/tests/it/record.rs`

**Interfaces:**
- Consumes: `Sharing` (T2), `Index::with_store`, the temp view `known` (plan 1).
- Produces:
  - `sharing::attach(conn: &Connection) -> rusqlite::Result<()>`: registers the deterministic scalar `effective_disclosure(path, disclosure, shared, save) -> TEXT`, which builds a `Sharing` and calls `effective`; a NULL `shared` is `None`. It holds the view's SQL and the hit's expression as `pub(crate) const`s, so `lib.rs` and `search.rs` contain neither text. `Index::with_store` calls `attach`, which makes `CREATE TEMP VIEW shared_notes AS SELECT n.* FROM main.notes n JOIN store.vaults v ON v.id = (SELECT value FROM main.meta WHERE key = 'vault') WHERE effective_disclosure(n.path, n.disclosure, v.shared_folder, v.save_folder) = 'shared'`. With no vault in `meta`, or no row, the view is empty.
  - `0002_drop_unscoped_view.sql`: `DROP VIEW IF EXISTS notes_shared;` (the index is a cache; the old view held every `shared` row whatever the folder).
  - `search.rs`: the shared-only config reads `shared_notes`; a `Hit`'s `disclosure` is the hit query's `sharing::EFFECTIVE` expression over its row (the `hit()` select in `search.rs` calls it with the vault's `shared_folder` and `save_folder`; the plan 1 view `known` is left as it is), so `search --json` and the MCP attributes never say `shared` for a note outside the folder.
  - `Index::shared_folder(&self) -> anyhow::Result<Option<String>>`: the index's vault's `shared_folder`.
  - `Index::shared_count(&self, folder: &str) -> anyhow::Result<usize>`: how many notes would be shared were `folder` chosen, by the same function.
  - MCP `search_company` and `brain search --shared-only` with no folder chosen answer "no folder is shared yet; nothing is shared until you choose one" and return no note.

- [ ] **Step 1: Write the failing tests.**
  - `crates/brain-index/tests/it/sharing.rs` (a store and index built through plan 1's `Fixture`, folder set by SQL on `store.vaults`):
    - `nothing_is_shared_with_no_folder`: five notes (a kept note with no frontmatter, one `visibility: shared`, one `listed`, one in `0-inbox/`, one under `private/`); `shared_folder` NULL: a shared-only search for a word of each finds none; a `Scope::Mine` search finds all five. Red on today's code, which shares the first two.
    - `a_note_outside_the_shared_folder_is_private_whatever_it_says`: folder `work`; work/a.md and other/b.md, both `visibility: shared`: only `a` is found shared-only; `b`'s hit under `Scope::Mine` reads `private`.
    - `the_inbox_and_save_folder_are_never_shared`: folder the empty string (the whole vault), save folder set to `brain` by SQL: notes in `brain/`, `0-inbox/`, a/private/, a/inbox/ are not found shared-only and a note at the root is. A second case moves the save folder to `a` and shows a/x.md drops out with no reindex ("a change to the store is seen at once").
    - `a_listed_note_is_listed_in_the_shared_folder_and_private_outside_it`.
    - `keep_and_skip_change_no_disclosure`: for a shared and a private note, set `store.notes.kept` to `kept`, then `skipped`, and `status` to `open`, by SQL: the shared-only results are identical each time. Red when the view reads `kept`.
    - `a_lost_store_shares_nothing`: share `work`, delete `store.db`, `store.made` and `store-copies/` (plan 1 T7's folder), run `ready` and a pass: `shared_folder` is NULL and shared-only finds nothing. `a_restored_store_shares_nothing`: share `work`, `copy_today` (plan 1 T7, not built at `12104de`), delete `store.db`, `ready` restores it: NULL again, nothing shared (plan 1 T7 clears the column; this pins the end result through search).
    - `an_unreadable_store_shares_nothing`: ten bytes of garbage as `store.db`: `Index::open` is an error, and `crates/brain/tests/it/record.rs`'s `search_company_with_an_unreadable_store_returns_no_note` runs the MCP tool and finds no note text in its reply.
    - `the_index_holds_no_unscoped_shared_view`: `SELECT name FROM sqlite_master WHERE name = 'notes_shared'` is empty on a new index, and on an index at version 1 opened by the new code (the migration ran).
    - `shared_count_counts_by_the_same_rule`: `shared_count("work")` equals the number a shared-only search then finds after the folder is set to `work`.
  - `crates/brain/tests/it/mcp.rs`: `search_company_says_no_folder_is_shared_yet`: the reply text holds `no folder is shared yet` and no note.
  - `crates/brain-repo-rules/tests/rules.rs`: `only_the_scoped_view_names_shared`: the text `disclosure = 'shared'` and `effective_disclosure` appear in no file under `crates/*/src` outside `crates/brain-index/src/sharing.rs`, and in no migration but `0001_index.sql`, with planted strings that the check reports (one in `search.rs`, one in a new migration).
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index -p brain-repo-rules && cargo nextest run -p brain --test it mcp:: record::` Expected: FAIL.
- [ ] **Step 3: Implement.** Every reader of `notes_shared`, `n.disclosure` for a reply, or `disclosure` in `search.rs`, `cli.rs` and `mcp.rs` goes through `shared_notes` or `effective`; `grep -rn "notes_shared\|\.disclosure" crates/*/src` lists what to change, and the import report's per-file count is T12's.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS, once the fixtures above set their folder.
- [ ] **Step 5: Commit.**

```bash
git add Cargo.toml Cargo.lock crates
git commit -m "feat: a note is shared only inside the folder the person chose, read from the store at once"
```

### Task 4: The purge follows who is shared now

**Files:**
- Modify: `crates/brain-index/src/reindex.rs`, `crates/brain-index/src/lib.rs` (`Index::sharing`)
- Modify, because they set no folder and expected a note shared by default to owe a purge: plan 1's `a_note_made_private_is_gone_even_across_a_cut`, `a_purge_owed_is_asked_for_until_it_is_done` and `only_a_note_that_leaves_sharing_owes_a_purge` in `crates/brain-index/tests/it/store.rs` (each calls `share_all()` first), and `a_purge_is_done_once_and_later_traces_stay` in `crates/brain/tests/it/daemon.rs`.
- Test: `crates/brain-index/tests/it/sharing.rs`

**Interfaces:**
- Produces: `Index::sharing(&self, vault: &str) -> anyhow::Result<Sharing>` (read through the attached `store`: the vault row's `shared_folder` and `save_folder`; a missing row is `Sharing { shared: None, save: "0-inbox" }`, which shares nothing).
- Consumes: `Sharing::effective` (T2), the pass's `shared_before` and `owe` (plan 1).
- The pass reads `Sharing` once at its start. A record is owed a purge when `effective(old path, old own disclosure)` was `Shared` and `effective(new path, new own disclosure)` is not, for every record the pass claims, moves or misses (where a record is no longer here, the new side is `Private`). This changes the two sites that decide "stops being shared" (the claimed branch and the `unsearched` branch) and nothing else: the line where a missed record goes (`G2`, which owes a purge whatever its sharing, as removal does today, spec:81) is left as plan 1 wrote it. Both sides use the folder as it was at the start of the pass, so a `share`, a `share off` or a different folder chosen between passes owes nothing, and a note that only changed folder membership because the folder changed is never compared.

- [ ] **Step 1: Write the failing tests** in `crates/brain-index/tests/it/sharing.rs`, each over a store and a `traces.db`-free check of `Store`'s `purge_owed_at`:
  - `upgrading_purges_no_trace`: a 0.6.0 home with ten shared-by-silence notes and no folder, run through `ready` and two passes: no record has `purge_owed_at`, and `Reindexed.gone` is empty. Red when the pass compares the index's own `disclosure` before and the effective one after (every note would be owed).
  - `share_and_share_off_purge_nothing`: with a folder set and passes run, set the folder to another by SQL, pass; set it NULL, pass; set it back, pass: `gone` is empty each time.
  - `a_note_edited_to_private_has_its_traces_purged`: in the shared folder, add `visibility: private` to a shared note, pass: its record is owed, once; a second pass owes nothing more.
  - `a_note_moved_out_of_the_shared_folder_has_its_traces_purged`: move work/a.md to other/a.md, pass: owed. A move inside the folder owes nothing.
  - `a_note_deleted_from_the_shared_folder_is_owed_after_two_passes`: unchanged from plan 1's gone rule, now through the effective check.
  - `a_note_that_was_never_shared_is_never_owed_by_a_move_or_an_edit`: moved and edited while outside the folder: nothing owed. (A deleted note owes its purge whatever its sharing, as plan 1's `a_note_is_gone_after_two_passes` has it.)
  - `renaming_the_shared_folder_owes_a_purge_for_its_notes`: rename work to work2 with the store still naming work: every note in it is owed once, and a second pass owes nothing more.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it sharing::` Expected: FAIL.
- [ ] **Step 3: Implement** in `reindex.rs`: `shared_before` and the two comparison sites (the claimed branch and the `unsearched` branch) call `Sharing::effective`.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run -p brain-index` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates/brain-index
git commit -m "feat: owe a purge when a note stops being shared by its file or its place, never by a change of folder"
```

### Task 5: `brain share`, the folder and the request

**Files:**
- Create: `crates/brain/src/share.rs`
- Modify: `crates/brain-index/src/store.rs` (`grant_share`, `clear_share`), `crates/brain/src/cli.rs` (`Share`), `crates/brain/src/main.rs` or `lib.rs` (`mod share;`, as the sibling modules are declared), `crates/brain/src/cli.rs` `status` (shared line)
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Test: `crates/brain/tests/it/share.rs` (`mod share;` in `crates/brain/tests/it/main.rs`), `crates/brain-index/tests/it/store.rs`

**Interfaces:**
- Produces:
  - `Store::grant_share(&self, vault: &str, folder: &str) -> anyhow::Result<()>` and `Store::clear_share(&self, vault: &str, at: Timestamp) -> anyhow::Result<()>`, each one store transaction; `clear_share` also sets `meta` key `share.off_at` to `at`. `Store::share_off_at(&self) -> anyhow::Result<Option<Timestamp>>`.
  - `Store::vault_id(&self, root: &Path) -> anyhow::Result<Option<String>>`: the id of the vault row whose path is `root`; failing that, the row the root's `.brain` names (T8's `read`, so a moved vault found by its mark answers too); else the row whose `meta` key `vault.<id>.was` lists `root` (a root the vault was bound to before a rebind, so a daemon that crashed between its two writes finds its row again); else `None`. The one lookup every caller of a vault id uses: T5 and T6 for the share, T11 for the ledger. `Store::vault_paths(&self, id: &str) -> anyhow::Result<Vec<String>>`: its current path and every path it was at before (a rebind records the old one under `meta` key `vault.<id>.was`, T9).
  - `Store::set_meta(&self, key: &str, value: &str)` and `Store::meta(&self, key: &str)`, the one way `share.off_at`, `share.result` and the notices of T7 are written and read.
  - `share::resolve(vault: &Vault, typed: &str) -> anyhow::Result<String>`: the folder relative to the vault root, as the disk spells it, `/`-separated, the empty string for the vault root. Errors, each with one sentence: not a folder; outside the vault or reached through `..`; a link anywhere on the way (`symlink_metadata` on each component); a folder `named_private` or inside one; the save folder or inside it.
  - `share::Request { folder: String, at: Timestamp }` and `pub const REQUESTS: &str = "requests"`; `share::ask(dirs: &Dirs, vault: &Vault, typed: &str, now: Timestamp) -> anyhow::Result<Asked>` where `Asked` is `Requested`, `NoDaemon`, or `NotMacos` (decided by `brain_platform::dialog::supported()`, T1; no file in `brain` tests the operating system); it writes requests/share.json with `write_atomic(.., Privacy::Private)` and replaces any older one.
  - CLI: `brain share <folder>` runs `share::ask`: `NotMacos` prints "windows are macOS only at first, so nothing can be shared here yet" and exits 1; `NoDaemon` (`writer.lock` free: `Lock::is_held`) prints "brain is not running; start it with `brain start`, then ask again" (the first half alone off macOS) and exits 1; `Requested` prints "brain is asking you in a window on your screen; nothing is shared until you say yes" and exits 0. `brain share off` (the word `off` alone; a folder of that name is `./off`) clears at once on every OS with no window, deletes a pending request, and prints "nothing is shared". A refusal that names the typed folder escapes it as every other error that echoes the AI's input does.
  - `brain share <folder>` also says what the last window did when it did not work: `share.result` (written by the daemon, T6) holding `failed: <why>` is printed before the new ask, and `brain status` shows it under the shared folder line until a window answers.
  - `brain status` gains one line, `shared folder: <name>` or `shared folder: none, nothing is shared`; when the named folder is not a directory, `shared folder: <name> is not there, so nothing is shared`. JSON key `shared_folder`.

- [ ] **Step 1: Write the failing tests.**
  - `crates/brain/tests/it/share.rs`:
    - `share_off_clears_at_once_with_no_daemon`: set a folder by SQL, no daemon, `brain share off` exits 0, `shared_folder` is NULL and shared-only search finds nothing, with no window run (the `BRAIN_TEST_DIALOG` stub is never invoked).
    - `share_says_to_start_the_daemon` (macOS only in this test file's `cfg`): no daemon, `brain share notes` exits 1, stderr holds `brain start`, no request file exists.
    - `share_outside_macos_says_so` (`cfg(not(target_os = "macos"))`): exits 1, says `macOS only`; `share_refusal_does_not_echo_raw_input`: a folder typed with an escape sequence in it is escaped in the refusal and in the MCP tool's reply.
    - `share_stores_the_folder_as_the_disk_spells_it`: with a daemon held by a test lock, `share ./notes/`, `share notes`, `share <absolute path>` and (on macOS) `share NOTES` each write the same request folder, as the disk names it.
    - `share_refuses_a_folder_outside_the_vault_or_through_a_link`: `../x`, an absolute path outside, a symlink to a vault folder, a symlink in the middle of the path: each exits 1 with one sentence and writes no request.
    - `share_refuses_a_folder_that_is_never_shared`: `private`, `a/inbox`, `0-inbox`, the save folder.
    - `a_shared_folder_that_goes_missing_shares_nothing_and_status_says_so` (`share_all()` is not used here): share `work` by SQL, rename `work` to `work2`, pass: shared-only finds nothing and `brain status` says `is not there`.
  - `crates/brain-repo-rules/tests/rules.rs`: `only_the_daemon_grants_a_share`: `grant_share(` appears under `crates/*/src` only in `crates/brain-index/src/store.rs` and `crates/brain/src/daemon.rs`, and `shared_folder =`, `SET shared_folder` and an `INSERT` naming it appear only in `store.rs`, with planted strings the check reports (a `grant_share(` call in `mcp.rs`, an `UPDATE vaults SET shared_folder = 'x'` in `cli.rs`).
  - `crates/brain-index/tests/it/store.rs`: `clear_share_records_when`: `share_off_at` reads what `clear_share` wrote; `grant_share` and `clear_share` each leave one `vaults` row and change no other; `a_vault_is_found_by_its_path_or_its_mark`: `vault_id` of the root answers by path, and for a root with no row but a `.brain` naming one, by the mark; neither gives `None`.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain --test it share:: && cargo nextest run -p brain-index -p brain-repo-rules` Expected: FAIL.
- [ ] **Step 3: Implement.** `resolve` takes the vault's canonical root, joins what was typed, walks the components with `symlink_metadata`, and spells the result from the directory entries the disk returns, so the stored name is the disk's.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: brain share asks and brain share off clears, and only the daemon may grant"
```

### Task 6: The daemon opens the window, and a session can ask

**Files:**
- Modify: `crates/brain/src/daemon.rs`, `crates/brain/src/share.rs`, `crates/brain/src/mcp.rs`
- Test: `crates/brain/tests/it/share.rs`, `crates/brain/tests/it/mcp.rs` (its tool list)

**Interfaces:**
- Consumes: `dialog::ask` (T1), `Index::shared_count` (T3), `Store::grant_share`, `Store::share_off_at` (T5), `share::Request`.
- Produces:
  - `share::window(count: usize, folder: &str) -> (title, text, yes)`: title `Share these notes?`; text names the count and the folder, says notes marked private and the inbox stay private, and says what sharing does in this release and nothing more (that `search_company` answers from them); `yes` is `Share`.
  - In `serve`'s loop: every `REQUEST_EVERY` (1 s; debug builds read `BRAIN_TEST_REQUEST_EVERY_MS`) while no window is open, take requests/share.json by renaming it to `share.taking` first (so a second `brain share` written meanwhile makes a new file and is never deleted unread), then read it. A file that is malformed, names no folder or has an `at` in the future is removed and said once on stderr, and nothing opens. A request older than 10 minutes by the daemon's clock is dropped. The daemon runs `share::resolve` on the folder again and drops a request it refuses (a hand-written or older file can name `../..`). Otherwise count with `shared_count`, and open the window on a thread of its own with `dialog::ask`, holding its receiver in the loop's state; the loop never waits on it. On `Yes` and `request.at` later than `share_off_at`, call `grant_share` (the one caller) and say so on stderr. A `No`, an error or an `Unsupported` grants nothing. Each outcome is written to store `meta` key `share.result` (`yes`, `no` or `failed: <why>`, with the time), so the next `brain share` and `brain status` say it, and a window that keeps failing is never silent.
  - MCP tools `share` (`folder: String`) and `share_off`, calling `share::ask` and the clear path of T5. `share`'s reply is the sentence the CLI prints (never a success the person has not given). The call is recorded like every tool call, folder argument included, and `docs/traces.md` says so (T12). Its description says the person must be asked in chat first and that a window will ask them; `share_off`'s description says the same and that nothing is shared afterwards. `INSTRUCTIONS` (T12) names both.

- [ ] **Step 1: Write the failing tests** in `crates/brain/tests/it/share.rs`, with `Daemon::start_with(h, &[("BRAIN_TEST_DIALOG", stub), ("BRAIN_TEST_REQUEST_EVERY_MS", "50")])` and stubs that record their arguments to a file:
  - `a_confirmed_share_sets_the_folder`: stub exits 0; `brain share work`; within 10 s `shared_folder` is `work`, and a shared-only search finds a note in it and not one outside.
  - `the_window_says_how_many_notes_will_be_shared`: stub records arguments then exits 1; the recorded text holds the exact count of the notes `shared_count("work")` gives, the folder name, and the word `private`.
  - `a_session_cannot_grant_a_share`: stub exits 1 (Not now, run with `stub` true, so a `No`): the MCP tool `share` with `{"folder": "work"}` replies that a window is asking and that nothing is shared until yes; afterwards `shared_folder` is NULL. A second case with no daemon: the reply says brain is not running and no request exists. Red when the tool writes the folder itself.
  - `a_yes_after_share_off_is_ignored`: the stub waits for a gate file; `brain share work`; once the stub has started, run `brain share off`; create the gate file with the stub then exiting 0: `shared_folder` stays NULL.
  - `a_killed_daemon_leaves_nothing_shared`: the stub is `sleep 60`; kill the daemon after the window opens: `shared_folder` is NULL and `requests/` holds no `share.json` or `share.taking`.
  - `a_window_that_fails_is_said_to_the_person`: the stub exits 2 twice in a row: `brain status` says `failed` and the next `brain share` prints it before asking again, both times.
  - `a_malformed_request_opens_no_window`, `a_request_naming_a_folder_the_daemon_refuses_opens_no_window` (a file naming `../..`), `a_request_from_the_future_is_dropped`, `a_second_ask_during_the_read_is_not_lost` (write `share.json` between the daemon's rename and its read: it is opened next).
  - `a_stale_request_opens_no_window`: write requests/share.json with `at` eleven minutes before the real clock (the daemon is a subprocess and reads the system clock) and a stub that records any run: no run is recorded.
  - `one_request_opens_one_window`: `brain share work` once: the stub records exactly one run and a later poll finds no file; `brain share work` twice before the first window closes: exactly one run for the first and one for the second after it closes, never two at once.
  - `the_tool_list_has_share_and_share_off_and_no_other_way_to_grant` in `crates/brain/tests/it/mcp.rs`: the tool names include `share` and `share_off`, and no tool's schema has a `shared_folder` or `grant` field.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain --test it share:: mcp::` Expected: FAIL.
- [ ] **Step 3: Implement.** The loop's `wait` takes the minimum with the time to the next request poll, so a request is seen within a second without a watcher event.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: the daemon opens a window to grant a share, and a session can only ask"
```

### Task 7: The upgrade notice, said once at each door

**Files:**
- Modify: `crates/brain-index/src/upgrade.rs`, `crates/brain-index/src/store.rs`, `crates/brain/src/cli.rs` (`status`), `crates/brain/src/brief.rs`
- Test: `crates/brain-index/tests/it/upgrade.rs`, `crates/brain/tests/it/record.rs`, `crates/brain/tests/it/brief.rs`

**Interfaces:**
- Produces:
  - `Door { Status, Session }` and, on `Store`, `notice(&self, kind: &str, door: Door) -> anyhow::Result<Option<String>>` and `said(&self, kind: &str, door: Door) -> anyhow::Result<()>`. A notice is `meta` key `notice.<kind>` (its text); each door's `said` is `notice.<kind>.said.<door>`. No schema change: both use the store's existing `meta` table.
  - `build_store` (plan 1) writes `notice.silent_shared` with the count of notes whose `Note::silent` is true, only when it is building from an old index and the count is above zero. A new vault, a fresh store and a restore write none.
  - `brain status` prints the notice once, and the session brief (`brief.rs`) says it once at the first session; each door sets its own `said` after showing it, best effort: a failed write is ignored, so neither is ever delayed or failed by it. Copy: `<N> of your notes counted as shared only because they said nothing about it. Nothing is shared now. To share a folder, ask your AI to share it; a window on your screen asks you to say yes.` JSON key `notices`.

- [ ] **Step 1: Write the failing tests.**
  - `the_upgrade_counts_only_notes_shared_by_silence` (`upgrade.rs`): a 0.6.0 home over seven notes: no frontmatter (silent), frontmatter with no `visibility` (silent), a no-frontmatter note at a/private/x.md (0.6.0 shared it, so silent), `visibility: shared`, `private`, a note under `0-inbox/`, a note under the top-level `private/`: `notice.silent_shared` is `3`. Red when it counts every shared note.
  - `a_new_vault_has_no_upgrade_notice` and `a_vault_with_nothing_silent_has_no_notice`.
  - `status_says_the_upgrade_notice_once` (`record.rs`): after the upgrade, `brain status` holds the sentence with the count; the second `brain status` does not.
  - `the_first_session_says_the_upgrade_notice_once` (`brief.rs`): the brief for a session start holds it, the next brief does not; and with `store.db` unwritable (read-only file) the brief still returns, with the notice, inside its time budget.
  - `a_notice_said_at_one_door_is_still_unsaid_at_the_other`.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it upgrade:: && cargo nextest run -p brain --test it record:: brief::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: say once, in status and at the first session, how many notes counted as shared by saying nothing"
```

### Task 8: `.brain`, the vault's own id

**Files:**
- Create: `crates/brain-note/src/mark.rs`
- Modify: `crates/brain-note/src/lib.rs`, `crates/brain-note/Cargo.toml` (`toml.workspace = true`; `Cargo.lock` is unchanged, the crate is already in it), `crates/brain-index/src/upgrade.rs` (`build_store` and `ready`), `crates/brain-index/src/reindex.rs` (`vault_row`), `crates/brain/src/cli.rs` (`status`)
- Modify, because they write or count files: plan 1's `a_pass_writes_no_file` (`crates/brain-index/tests/it/store.rs`), `an_upgraded_vault_keeps_every_id` and `a_second_computer_migrates` (`crates/brain-index/tests/it/upgrade.rs`, whose `.brain` is written as `id: ...` and must be TOML).
- Test: `crates/brain-note/tests/it/mark.rs` (`mod mark;`), `crates/brain-index/tests/it/upgrade.rs`, `crates/brain/tests/it/record.rs`

**Interfaces:**
- Produces, `brain_note::mark`:
  - `pub struct Mark { pub id: Uuid, pub made: bool }`.
  - `pub enum MarkError { Unreadable(String), Conflict }` (`thiserror`).
  - `pub fn read(root: &Path) -> Result<Option<Mark>, MarkError>`: the file `.brain` at `root`, as two TOML keys, `id = "<uuid>"` and `made = true|false`, and nothing else. `Ok(None)` only when the file does not exist. Two `id` lines, a conflict marker line (`<<<<<<<`, `=======`, `>>>>>>>`) or a second `made` is `Conflict`; an I/O error other than not found, non-UTF-8, an invalid id, a missing key or an unknown key is `Unreadable`. A link at `.brain` is `Unreadable`.
  - `pub fn write(root: &Path, mark: &Mark) -> io::Result<()>` with `write_atomic(.., Privacy::Normal)`.
- The vault walk already skips a dot file (`vault.rs` `hidden`); this task only pins it.
- `ready` writes the mark: a new decision row after the store has its name (spec:273) and before U4, "no `.brain` at the root: write it from the store's vault row for this root". So a brain-made vault is marked by the first `ready`, and the pass's own write (below) only covers a vault row made later. `made` in the mark is a label until 0.8.0 reads it for a later `brain setup`.
- `build_store` (U2): the vault id and `made` come from `read(root)` when it is `Ok(Some)`, else a new UUIDv7 and the layout rule (`0-inbox/` and `working-memory/`); an `Err` fails U2 with "brain cannot read `.brain` in <root>: <why>; fix it or take it out, and brain will go on" and builds nothing.
- The pass's `vault_row` (P2), after the row for this root is known: `read(root)`; `Ok(None)` writes the mark from the row (a write that fails, as in a read-only folder, is not fatal: it is the same `mark_problem`); `Ok(Some(m))` with `m.id` the row's id does nothing; `Ok(Some(m))` naming another id is not overwritten and is `mark_problem` (a copy dropped over this folder, or a restore from another computer); an `Err` is not repaired; and none is fatal when a row matched by path: the pass goes on, `Reindexed` gains `mark_problem: Option<String>`, and the daemon prints it once. A row that matches only through the mark is T9's.
- `brain status` reports a mark it cannot read, naming the file and the reason, as it names a withheld note.

- [ ] **Step 1: Write the failing tests.**
  - `crates/brain-note/tests/it/mark.rs`: `a_mark_round_trips`; `a_missing_mark_is_none`; `a_mark_with_two_ids_is_a_conflict` (two `id` lines, and separately a merge with `<<<<<<<` markers); `an_unreadable_mark_is_not_an_absent_one` (not UTF-8, an id that is not a UUID, an unknown key, and on unix a mode 0 file, skipped with a printed reason as root, and a symlink): each `Err`, never `Ok(None)`; `the_walk_skips_the_vault_mark`: a folder named `.brain` holding a note is not walked (the walk returns only `.md` files, so a file `.brain` is skipped anyway; this case can go red), and `hidden` of the name `.brain` is true.
  - `crates/brain-index/tests/it/upgrade.rs`: extend plan 1's `a_second_computer_migrates`: a vault whose `.brain` names id V and says `made = false`, a data folder with `index.db` and no store: the store's vault row has id V and `made = 0`, ids kept. `a_found_mark_is_kept`: the layout rule would say made, the mark says found: found wins. `an_unreadable_mark_stops_the_migration_and_says_why`.
  - `an_upgrade_adds_only_the_vault_mark`: replaces the file comparison in plan 1's `an_upgraded_vault_keeps_every_id`, over `ready` and then one pass: every file that existed before has the same bytes and modified time after, and the set of files after is the set before plus `.brain`. Red when anything else is written. Plan 1's `a_pass_writes_no_file` becomes "a pass writes nothing once `.brain` is there".
  - `crates/brain/tests/it/record.rs`: `a_pass_with_a_bad_mark_still_indexes_and_says_so` (a store row matching by path, `.brain` holding two ids: a note edited after is found by search, `.brain` is byte-identical, stderr of the daemon says it once); `a_pass_writes_the_mark_once_and_never_again` (the second pass leaves its modified time); `status_reports_a_mark_it_cannot_read`; `a_mark_naming_another_vault_is_reported_not_overwritten` (a store row matched by path, `.brain` naming a different id: byte-identical after the pass, and `status` says so); `a_mark_that_cannot_be_written_does_not_stop_a_pass` (a vault folder with no write permission on unix, skipped with a printed reason as root: the pass still indexes and says so once); `the_unreadable_mark_message_is_the_one_a_person_can_act_on` (the sentence names the file and the reason, and removing the file lets the next start build the store).
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-note -p brain-index && cargo nextest run -p brain --test it record::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: give each vault an id in one hidden file, never read an unreadable one as absent"
```

### Task 9: Recognising a vault, and rebinding it to a new place

**Files:**
- Create: `crates/brain-index/src/vaults.rs`
- Modify: `crates/brain-platform/src/fs.rs` (`DirId`, `dir_id`), `crates/brain-index/src/lib.rs`, `crates/brain-index/src/store.rs` (`rebind`, `vaults`), `crates/brain-index/src/reindex.rs` (`vault_row`), `crates/brain/src/cli.rs` (`init`), `crates/brain/src/setup.rs`
- Test: `crates/brain-index/tests/it/vaults.rs` (`mod vaults;`), `crates/brain/tests/it/record.rs`, `crates/brain-platform/tests/it/main.rs` (`dir_id_text_round_trips`, `a_folders_identity_survives_a_rename`)

**Interfaces:**
- Produces:
  - `pub struct Row { pub id: String, pub path: String, pub identity: Option<String>, pub path_is_dir: bool, pub path_identity: Option<String> }` (the store's `vaults` row, and what is on disk at its path now). `path_is_dir` is false only when the path is `NotFound`; any other error (permission denied, an I/O error, a timed-out network mount) reads as true, so V5 asks instead of V2 rebinding a vault whose recorded folder is merely unreadable.
  - `pub enum Recognised { Known(String), Rebind(String), New { id: Option<Uuid> }, Ask(Doubt) }` and `pub enum Doubt { TwoFolders { recorded: String }, Overlap { vault: String, path: String } }`.
  - `pub fn recognise(root: &str, root_identity: Option<&str>, mark: Option<&Mark>, rows: &[Row], overlap: &dyn Fn(&str) -> f64) -> Recognised`, a decision list, rows tried in order, first match wins:

    | # | When | Then | Test |
    |---|---|---|---|
    | V1 | no row but this one records `root_identity` (such a row is the folder, whatever path or mark: V0, the one at `root` first), and a row's `path` is `root` (whatever the mark says; a mark naming another id is T8's `mark_problem`, never a reason to change the row) | `Known` | `a_known_path_is_known`, `a_mark_naming_another_vault_at_a_known_path_is_known` |
    | V2 | the mark names a row, that row's path is not a directory | `Rebind` | `a_moved_folder_is_rebound_by_its_mark` |
    | V3 | the mark names a row whose path is a directory, and `root_identity` equals the row's `identity` (both known; the row's identity unknown and the root's known is V5, never V3) | `Rebind` (the recorded folder is here now) | `the_folder_with_the_recorded_identity_is_the_vault`, `a_known_root_and_an_unknown_recorded_identity_asks` |
    | V4 | the mark names a row whose path is a directory with the row's `identity`, and `root_identity` differs | `New { id: None }` (a copy: a fresh id, and its `.brain` is rewritten by the pass) | `a_copy_is_new_when_the_original_has_the_identity` |
    | V5 | the mark names a row, both folders exist, and neither has the recorded identity or it is unknown | `Ask(TwoFolders)` | `a_copied_vault_is_asked_about` |
    | V6 | the mark names no row | `New { id: Some(mark.id) }` (a second computer or a lost store: the id is kept and the records start fresh) | `a_mark_with_no_row_keeps_its_id` |
    | V7 | no mark, and a row whose path is not a directory has `overlap >= 0.5` | `Ask(Overlap)` | `half_the_recorded_hashes_is_asked_about_never_taken` |
    | V8 | otherwise | `New { id: None }` | `no_mark_and_no_overlap_is_new` |

  - `Store::rebind(&self, vault: &str, root: &str, identity: Option<&str>, reread: bool) -> anyhow::Result<()>`: one transaction sets `vaults.path`, `vaults.fs_identity` and the `home` source's `path`, and records the old path under `meta` key `vault.<id>.was` (a list, kept for the ledger's rekey, T11); when `reread` it also sets `mtime_ns = -1` on every `here` record of the vault, so the next pass reads each file once and refreshes its file identity; embeds nothing, writes no history row (record paths are relative to the root and do not change).
  - The identity text is `DirId`'s (built here; T10 adds `resolve`): macOS `m:<fsid word 0>:<fsid word 1>:<inode>:<birth ns>`, Windows `w:<volume serial>:<128-bit file id>:0` (no creation time, as plan 1's `FileId` there) (read from `FileIdInfo` as `file_id` does, so no new feature; it is only compared, never resolved), Linux `l:<volume>:<inode>:<birth ns>`; the words and ids are hex of their unsigned bit pattern (a negative `i32` word is written as its `u32` and read back with `as i32`), the birth time is decimal. `dir_id` is `None` when the platform gives none, and applies plan 1's `stable_ids` to the file system's name it already reads (`f_fstypename` on macOS), so a network or exFAT folder has no identity and V5 asks instead of guessing. `reread` is true when the folder's identity differs from the recorded one, or either is unknown. That covers another volume and also a same-volume copy, backup or restore, whose files have new file ids (spec:133). T9 reads it with `dir_id(path)` and compares it as text; T10 parses it. T9 owns `brain_platform::fs::{DirId, dir_id}` with `Display` and `FromStr`; the macOS `dir_id` reads the two fsid words as the contract row says and the inode and birth time from the folder's own metadata, the Windows one `FileIdInfo` on a handle to the folder itself, the Linux one `statvfs` and the inode of the folder itself (not its parent, as `file_id` does for a file). The equality check in T10 refuses a reused inode through the birth field; the refresh below is what keeps that field true.
  - `vault_row` (P2) calls `recognise` for a root with no row of its own: `Rebind` runs `Store::rebind` (which a row found through the mark reaches whether or not the folder still holds a `.brain`: the pass writes the mark back when it is absent); `New` inserts the vault (the mark's id when given, `made` from the mark when there is one, else T8's layout rule) and writes `.brain` when absent or naming another id; `Ask` fails the pass with "brain cannot tell which folder is your vault, <a> or <b>; run `brain init` in the one you mean" (V5) or "<path> looks like your vault moved, holding <n>% of its notes; run `brain init` there to say so" (V7), changing nothing. Every pass sets `fs_identity` to the folder's current `dir_id` when the row's path is the root and the stored text differs or is NULL: a folder whose birth time was lowered (macOS lowers a directory's birth time when its mtime is set earlier, as rsync -a and archive extractors do, probed) or that was replaced at the same path (V1 says `Known` whatever is there) must not keep the first folder's identity, or the daemon stops finding it. One `statfs` and one `stat` a pass.
  - `Index::check` (plan 1, `lib.rs`) takes a root whose `.brain` names the index's vault as that vault, so a reader after `init` and before the first pass does not refuse with "still holds".
  - `brain init` and `brain setup` over a folder call `recognise` before `setup::check_vault` and before they write config, and the "notes you already keep" refusal (`is_found`) is skipped when the answer is `Known` or `Rebind` (a vault brain made has no ids in notes it did not write, so it would otherwise be refused in its new place). On `Rebind` they call `Store::rebind` themselves under `writer.lock` when it is free (a running daemon leaves it to its own pass, which `Index::check` above covers). On `Ask` they ask one plain question on the terminal through setup's `ask` (made `pub(crate)`) ("Is this your notes folder, moved?" / "These two folders hold your notes: is this the one?"), and on yes call `Store::rebind` (V7, V5 with this folder) or set the row. A typed no to the moved question (V7) starts a fresh record for this folder, the old one untouched and nothing shared (a folder of notes with no ids still gets the "notes you already keep" answer); no terminal, an empty answer, or a no between two folders leaves everything as it was and says so. On `Rebind` or `Known` they say "kept your record of these notes".

- [ ] **Step 1: Write the failing tests.**
  - `crates/brain-index/tests/it/vaults.rs`: one test per table row, named as above, over `recognise` with `Row`s built inline (no disk); plus `a_mark_naming_no_row_and_a_row_at_the_path_is_known` (V1 before V6) and `an_unknown_identity_asks_rather_than_guesses` (V5 with both identities `None`).
  - Through the store and a pass, in `crates/brain-index/tests/it/vaults.rs` or `crates/brain/tests/it/record.rs`:
    - `a_renamed_vault_keeps_every_record_and_embeds_nothing`: index and embed fifty notes (`HashEmbedder`), rename the folder, a pass on the new root: one vault row with the same id, the new path; every record id unchanged; `vectors` count unchanged; no `embedded = 0` row; no history row added; no second vault row. Red when the pass makes a new vault for the new path.
    - `a_rebind_to_another_volume_reads_each_file_once` and `a_same_volume_copy_reads_each_file_once`: the row's identity set to another volume's, and separately to another folder's on the same volume, before rebinding: after `rebind` every `here` record's `mtime_ns` is `-1`; after the pass each equals its file's time, and the record ids, history and vectors are unchanged; a rebind to the folder with the recorded identity (a plain rename) leaves `mtime_ns` alone.
    - `a_rebind_keeps_traces_and_the_ledger_records` (traces are keyed by record id; this reads a trace row before and after).
    - `a_pass_that_must_ask_changes_nothing`: V5 and V7 fail the pass and leave the rows, files and index as they were.
    - `init_asks_before_taking_a_folder_by_overlap`: `brain init` in a copy holding 60% of the recorded hashes with no `.brain`, no terminal: exits 1 and changes config not; with `yes` on stdin, as `crates/brain/tests/it/setup.rs`'s `setup()` helper answers setup's questions: config names the folder and the row is rebound; with `no`, or stdin closed: nothing changed.
    - `init_in_the_new_place_recognises_the_mark_with_no_question`: a vault of id-less notes (as 0.7.0 leaves them), the daemon stopped, the folder renamed, `brain init --vault <new>`: exits 0 (not refused as notes already kept), says it kept the record, and `brain search` at once finds a note, with every id in `--json` as before and nothing embedded. Red on `check_vault` before `recognise`.
    - `a_rebound_vault_with_its_mark_removed_is_still_found`: `Store::rebind` by hand, `.brain` deleted by the person after the rename: the row is rebound, not a second vault made (T10's daemon does the same rebind; this test stands without it).
    - `a_pass_refreshes_a_stale_folder_identity`: set the row's stored identity text's birth field to another value, run a pass: the text equals `dir_id` of the folder. `a_replaced_folder_at_the_same_path_takes_its_own_identity`: swap the folder for a new one with the same path and notes: after a pass the stored text is the new folder's.
    - `a_permission_denied_recorded_folder_asks_rather_than_rebinds`: over `Row`s in `vaults.rs`, `path_is_dir` stays true for any error but NotFound; on disk, a recorded folder made unreadable (mode 000 on its parent) is not rebound by a pass.
    - in `crates/brain-platform/tests/it/main.rs`: `a_negative_fsid_word_round_trips` (the text built from words `[-1, 26]` parses back to the same value, red on a signed hex parse) and `a_file_system_without_stable_ids_has_no_dir_id` (the `stable_ids` rule over the names `exfat`, `smbfs`, `nfs`, no mount).
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-index --test it vaults:: && cargo nextest run -p brain --test it record::` Expected: FAIL.
- [ ] **Step 3: Implement.** `overlap` reads the vault's `here` record file hashes from the store and the folder's file hashes from a walk, only when V7 is reached.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: tell a vault moved from a vault copied, and keep the record of a moved one"
```

### Task 10: The daemon follows a folder that moved

**Files:**
- Modify: `crates/brain-platform/src/fs.rs`, `crates/brain/src/daemon.rs`, `crates/brain-index/src/store.rs` (`vault_id` reads the `was` list; `rebind` is called here)
- Test: `crates/brain-platform/tests/it/main.rs`, `crates/brain/tests/it/daemon.rs`

**Interfaces:**
- Produces:
  - `DirId::resolve(&self, hint: &Path) -> Option<PathBuf>` (the type, `dir_id`, `Display` and `FromStr` are T9's): the folder's path now. macOS only: `fsgetpath(fsid, inode)` with the contract row's signature, the buffer sized `PATH_MAX`, the bytes up to the NUL; then the answer is accepted only when `dir_id` of it equals `self` as text (a reused inode on another directory is refused through the birth time); `None` for any error (deleted, another volume, a file system that refuses). On Linux and Windows `resolve` is `None` always, so the daemon's follow does nothing there and `brain init` through `.brain` is the one path (the spec says macOS only; Not Built). `fsgetpath` is the one `unsafe extern` and sits in `brain-platform`. `file_id` and `FileId` are unchanged.
  - `Store::vault_identity(&self, vault: &str) -> Option<String>`: `vaults.fs_identity`, which every pass keeps equal to the folder's current identity (T9).
  - `daemon::moved_root(root: &Path, identity: Option<&str>) -> Option<PathBuf>` and its use, all inside `serve`, after `writer.lock` is taken (`run` holds no lock and `Store::rebind` needs it). It replaces the body of `serve`'s `while !root.exists()` wait: each turn it tries `moved_root`, else sleeps and says once "no vault at <path> yet; waiting for it; if you moved it to another disk, run `brain init` in the new place" (a folder moved onto another volume is not found by identity and ends here). The same call is at the top of each loop turn once running, when `vault.root` (the canonical path `Vault::open` made) is not a directory; while it is a directory the cost is the one `stat` the loop already makes. `moved_root` looks the vault id up with `Store::vault_id(root)` (which reads the `was` list), reads `Store::vault_identity`, parses it (none or unparsable: not followed), `resolve`s with `root` as the hint, and follows the path when it is a directory, is not `root` itself, is not under a folder named `.Trash` or `.Trashes`, and its `.brain`, read with T8's `read`, is absent or names this vault's id (a conflict, an unreadable file or another id is not followed and is said once). Following is, in this order: `Store::rebind` (the daemon holds `writer.lock`; found by identity, so `reread` is false on one volume), then `Config::update` whose closure sets `vault` only when it still names the old root (a `brain init --vault Y` made meanwhile is left alone and the daemon follows the config on its next turn), then the `moved` notice (so a crash never says a move that did not finish), then `return Ok(None)` from `serve` so `run` starts a new service on the new root. A `Config::update` that fails is said once and retried next turn, never fatal; a crash between the two writes is found again at the next start because `vault_id` also matches the old root through the `was` list, and `brain init` heals it through T9 (`Known`). A second move between the resolve and the rebind is found by the new service the same way.
  - The daemon prints, once, `your notes folder moved to <path>; brain followed it`, and sets store notice `moved` (T7's mechanism, kind `moved`) with the old and new path for `brain status` and the first session to say once. Said once means once per move, not once per loop turn.
  - While the folder is missing and not found, the loop changes no record (P1 fails the pass, as today).

- [ ] **Step 1: Write the failing tests.**
  - `crates/brain-platform/tests/it/main.rs` (`cfg(target_os = ...)` inside brain-platform's tests, which the repo rule allows there; macOS only): `a_folder_is_found_after_it_moved_while_nothing_held_it`: `dir_id` a folder, drop everything, `fs::rename` it into another folder, `resolve` gives the new path (compared canonicalised: `/var` and `/private/var`) and a second `dir_id` of it equals the first as text; the same test also removes the folder and checks `resolve` is `None` (the ENOENT row; it is red against the `None` stub through its first half). `a_directory_that_took_the_inode_is_refused` (macOS: the stored text's birth field edited to another value: `None`; red when the equality check is removed). `resolve_is_none_off_macos` (Linux and Windows) pins the contract and has no red-first mutation; it is a pin.
  - `crates/brain/tests/it/daemon.rs` (macOS: `cfg(target_os = "macos")`, the file's convention for launchd tests):
    - `a_renamed_folder_is_followed_with_no_rebuild`: the daemon over fifty notes; rename the folder; within 10 s (the rename wakes the loop through the root's FSEvents watch, which the test checks by setting a long `BRAIN_TEST_SESSIONS_EVERY_MS`) `config.toml` names the new path, compared canonicalised,, `store.vaults.path` too, one vault row, every record id the same, no embedding line in stderr after the rename, and `brain search` finds a note.
    - `a_folder_moved_into_the_trash_is_not_followed`: move it to `<home>/.Trash/x`: config unchanged, stderr says it is waiting once.
    - `a_moved_folder_marks_nothing_gone_before_it_is_found`: a pin of plan 1's P1 (it is green on the old code), kept because it fails if the follow ever runs a pass on the missing root before the move is found: after the follow, still no record has `missed` or `gone_at`, and the rebound pass marks none.
    - `a_folder_whose_mark_names_another_vault_is_not_followed`: replace `.brain` with another id after the rename: not followed. `a_renamed_folder_with_no_mark_is_followed_and_rebound`: delete `.brain`, rename: followed, one vault row, records kept, `.brain` written back by the next pass.
    - `a_move_is_said_once`: `brain status` names the move once, the second `brain status` does not.
    - `a_folder_renamed_while_the_daemon_was_stopped_is_followed_at_start`: stop the daemon, rename, start it: it follows from `serve`'s wait with no loop turn needed.
    - `a_crash_between_rebind_and_config_is_followed_again`: `Store::rebind` by hand, config left at the old path, start the daemon: config ends on the new path.
    - `a_failed_config_update_is_not_fatal`: the config file made read-only after the rebind: the daemon says it once, keeps running and succeeds when the file is writable again.
    - `a_config_changed_under_the_daemon_is_not_overwritten`: `config.toml` set to another vault while the daemon waits: the follow leaves it.
    - `a_folder_moved_to_another_volume_says_what_to_do` (a stub `resolve`, no second volume): the waiting line names `brain init`.
    - `a_resolved_path_equal_to_the_root_is_not_followed` (a stat that fails while `resolve` answers the root: no restart loop).
  - The same behaviour with the daemon stopped is `init_in_the_new_place_recognises_the_mark_with_no_question` (T9), on every platform.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain-platform && cargo nextest run -p brain --test it daemon::` Expected: FAIL to compile (no `DirId`), and after a stub that returns `None`, FAIL on the assertions: the macOS find-it test fails first, before `fsgetpath` is called.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: the daemon follows its notes folder when it is renamed or moved"
```

### Task 11: The follow ledger and its archive key on the vault id

**Files:**
- Modify: `crates/brain/src/import/mod.rs`, `crates/brain/src/import/archived.rs`, `crates/brain/src/daemon.rs` (`writer_index`), `crates/brain/src/setup.rs`, and every caller the compiler lists
- Test: `crates/brain/tests/it/follow.rs`, `crates/brain/tests/it/import.rs`, `crates/brain/tests/it/setup.rs`

**Interfaces:**
- Produces:
  - `pub struct VaultId(pub String)` in `crates/brain/src/import/mod.rs` and `VaultId::of(dirs: &Dirs, vault: &Vault) -> anyhow::Result<VaultId>`: `Store::vault_id(root)` (T5), so a vault found through its mark answers; `Updating` when there is no store.
  - `LedgerEntry` keeps `vault: Option<PathBuf>` as it is (the last path the entry was recorded at, which a release before this one still compares) and gains `vault_id: Option<String>`, a new key that 0.6.0 ignores. An entry matches a vault when its `vault_id` is the vault's id, or when it has no `vault_id` and its `vault` path is the vault's path or one of `Store::vault_paths(id)`; an entry naming no vault still counts as this one, as today. `Ledger::of`, `current`, `holds_memory`, `moved_on`, `behind`, `keys_of`, `rewrite` and `reads`, and `Archive::files`, `keys_of`, `rewrite`, `waiting`, `src_hash_of`, `add`, `reconcile` and `restore`, take `&VaultId` where they took the vault's path. An entry that names no vault still counts as this one, as today.
  - `import::rekey(dirs: &Dirs, vault: &Vault, id: &VaultId, paths: &[String]) -> anyhow::Result<usize>`: for each ledger entry and archive record with no `vault_id` whose `vault` path resolves (`setup::resolved`) to the vault's root or to one of `paths`, set `vault_id` and the current path; returns how many; idempotent. It runs after the writer's pass, not before: `daemon::writer_index` is before the first pass, when a moved vault's row has not been rebound yet, so the daemon and every command that takes `writer.lock` call `rekey` after their first pass, under `import.lock`, with `Store::vault_paths(id)`. Until then entries match by their old path through `vault_paths`, so nothing reads a moved vault's copies as another vault's.
  - `setup`'s `notes_folder` no longer refuses a changed folder because `holds_memory`; the refusal text goes with it.

- [ ] **Step 1: Write the failing tests.**
  - `the_ledger_keys_on_the_vault_id` (`follow.rs`): follow a memory folder; each ledger entry holds the vault's id as `vault_id` and its `vault` path still; rename the vault folder and let the daemon follow (or `brain init` in the new place): `brain memory follow` status still counts the copies as this vault's, nothing is reported as a conflict, and no copy is written afresh with a new id. Red on today's code (each entry carries the old path and counts as no record).
  - `an_older_reader_still_reads_a_rekeyed_ledger`: the rekeyed ledger, read by a struct shaped as 0.6.0's `LedgerEntry` (only `vault: Option<PathBuf>`, from the 0.6.0 source at the tag), loads and its entries still match the unrenamed vault's path. The Live check runs the real 0.6.0 binary.
  - `the_archive_keys_on_the_vault_id`: archive a copy (source gone twice), rename the vault, return the source: the copy is restored under the same id.
  - `a_ledger_from_an_older_release_is_rekeyed_once`, and `a_ledger_of_a_renamed_vault_is_rekeyed_after_the_first_pass`: a ledger and archive holding old `vault` paths (one set naming the vault's path before it was renamed), one entry for another vault: after the first pass, this vault's entries hold the id, the other vault's keep their path, and a second call rekeys none.
  - `setup_over_a_moved_folder_is_not_refused_for_the_ledger` (`setup.rs`): with memory copies recorded, `brain setup --vault <moved folder> --auto` succeeds (no "stop following" refusal); the existing refusal test is rewritten to this.
  - `a_ledger_entry_with_no_vault_still_counts_as_this_one`.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain --test it follow:: import:: setup::` Expected: FAIL.
- [ ] **Step 3: Implement.** The compiler lists the callers; the readers, writers and clearers of the entry's `vault` field are every `LedgerEntry { .. vault .. }` construction and every `.of(`, found by `grep -rn "\.vault\b\|\.of(" crates/brain/src/import`.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates
git commit -m "feat: key the follow ledger and its archive on the vault id, so a moved folder keeps its copies"
```

### Task 12: Say what is true: visibility, instructions, reports, docs

**Files:**
- Modify: `docs/visibility.md`, `ARCHITECTURE.md`, `docs/release.md`, `docs/traces.md` (line 25, `stops being shared`, and that a `share` call's folder is recorded like every tool argument), `plugin/SKILL.md` (line 11, the plugin's own instruction to the AI), `README.md` (lines 80 and 83: the tool count goes from twelve to fourteen and `search_company` is described as the shared folder), `crates/brain/src/mcp.rs` (`INSTRUCTIONS`, the `search_company` description), `crates/brain/tests/it/mcp.rs` (its copy of `INSTRUCTIONS`, and `the_server_lists_the_twelve_tools`, renamed `the_server_lists_the_fourteen_tools`), `crates/brain/src/import/report.rs`, `crates/brain/src/cli.rs` (`--shared-only` help). The README's own tests in `crates/brain-repo-rules/tests/rules.rs` (`the_readme_*`) are run with the change; plan 3 adds its tools and moves the count again.
- Test: `crates/brain/tests/it/mcp.rs`, `crates/brain/tests/it/import.rs`

**Interfaces:**
- `docs/visibility.md` says: nothing is shared until a folder is chosen; inside it a note is shared unless a folder name, the save folder or its frontmatter says otherwise; the three disclosures and the doubt rules stay; `kept` and `skipped` never decide it; the window. Its "A team brain is shared by default" opening goes.
- `INSTRUCTIONS` and the `search_company` description say: `search_company` searches the notes in the folder the person chose to share, and none when no folder is chosen; to share a folder, call `share` after asking the person, and a window asks them; `share_off` after asking. Nothing says a team can read them.
- The import report's line (`report.rs`) says `visibility: <n> shared, <l> listed, <p> private` of what the files say, so its wording becomes `visibility in the files: <n> say shared, ...`, since nothing is shared until a folder is chosen.
- `docs/release.md` gains the 0.7.0 paragraph for this plan: breaking, nothing is shared until a folder is chosen; what the upgrade notice says; `brain share` and `brain share off`; `.brain`; a folder renamed in Finder is followed while the daemon runs; going back to an older release counts every note outside `0-inbox/` and `private/` with no `visibility` line as shared again (spec: Going back).
- `ARCHITECTURE.md` Layers (`brain-platform`: the one window; `brain-note`: `Sharing` and `Mark`) and Processes (the daemon's request poll, the window on its own thread, the daemon finding a moved folder by its identity, the notice mechanism).

- [ ] **Step 1: Write the failing tests.**
  - `crates/brain/tests/it/mcp.rs`: `the_instructions_say_search_company_reads_the_shared_folder` (the text holds `folder` and `share`, and not `notes that are not private`); `no_instruction_says_a_team_can_read_notes` (no `team` or `everyone` in `INSTRUCTIONS` or any tool description; `colleague's message`, the `<post>` line of `INSTRUCTIONS`, is another session's post and stays, so the test names the words it bans and not that one).
  - `crates/brain/tests/it/import.rs`: `the_report_does_not_say_notes_are_shared` (the line says `in the files`, and no bare `N shared`).
  - `crates/brain-repo-rules/tests/rules.rs`: `visibility_doc_names_the_shared_folder` (`docs/visibility.md` holds `shared folder` and not `shared by default`).
- [ ] **Step 2: Run them to see them fail.** Run: `cargo nextest run -p brain --test it mcp:: import:: && cargo nextest run -p brain-repo-rules` Expected: FAIL.
- [ ] **Step 3: Implement** the text and the docs.
- [ ] **Step 4: Run them to see them pass.** Run: `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.**

```bash
git add crates docs ARCHITECTURE.md
git commit -m "docs: say a note is shared only inside the folder the person chose"
```

### Task 13: Live check

**Files:** none changed; ledger lines only.

- [ ] **Step 1:** Build a release binary of this branch (`cargo build --release`) and a synthetic brain-made vault of 200 notes from a fixed seed by a script in the scratchpad, never a real vault; make one more copy laid out as an Obsidian vault (an `.obsidian/` folder with a `app.json`) for Obsidian to open.
- [ ] **Step 2:** Run the five items under `## Live check` exactly as written, with Robin at the machine for the window items. Outside an omit run T13 runs them; inside one, the run's PR body lists them and T13 is skipped.
- [ ] **Step 3:** Ledger each as `Live check: <item>: <what was seen>`, with the counts.

### Task 14: Copies are numbered, and the newest seven are kept

**Files:**
- Modify: `crates/brain-index/src/store.rs` (`copy_today`, `restore`, `day_of`)
- Test: `crates/brain-index/tests/it/store.rs`

**Interfaces:**
- A copy is `store-copies/<n>.<date>.db`, `n` one above the highest there. `copy_today(data, today)` makes none when the highest numbered copy is dated `today`, then removes all but the seven highest numbered, and any `.tmp.` leftover. `restore` tries copies from the highest number down. No release has made a date-named copy (0.7.0 is untagged), so nothing reads the old names.

- [ ] **Step 1: Write the failing tests:** `a_clock_set_wrong_deletes_no_copy` (copies on seven days, then one dated 2062, then one dated the first day again: the seven highest numbers remain, whatever their dates), `the_newest_seven_copies_are_kept`, `one_copy_a_day`, `restore_takes_the_highest_numbered_copy_that_reads`. The plan 1 tests that pin ageing out by date are rewritten to these.
- [ ] **Step 2:** `cargo nextest run -p brain-index` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `cargo nextest run -p brain-index` Expected: PASS.
- [ ] **Step 5: Commit.** `feat: number the daily copies and keep the newest seven, so a wrong clock deletes none`

### Task 15: An unreadable store is moved aside and restored

**Files:**
- Modify: `crates/brain-index/src/upgrade.rs` (`ready`), `crates/brain-index/src/store.rs`, `crates/brain/src/cli.rs` (`status`)
- Test: `crates/brain-index/tests/it/upgrade.rs`, `crates/brain/tests/it/record.rs`

**Interfaces:**
- `ready`, before U1: a `store.db` that SQLite says is not a database, is corrupt, or fails `PRAGMA quick_check` is renamed, with its `-wal` and `-shm`, to `store.db.unreadable-<unix seconds>`; U1 then restores as for a lost store. Any other failure to open (busy, permission, a newer brain's schema) is returned and nothing moves.
- `store::set_aside(data) -> Vec<String>`: the unreadable stores there. `brain status` names each: `brain could not read its record of your notes and set it aside as <name>; it went on from the newest copy that read, or a fresh record`. JSON key `store_unreadable`.

- [ ] **Step 1: Write the failing tests:** `an_unreadable_store_is_moved_aside_and_restored` (garbage over the store after a copy: `ready` succeeds, the aside file holds the garbage bytes, the records are the copy's, no shared folder), `an_unreadable_store_with_no_copy_starts_fresh_and_keeps_the_file`, `a_store_from_a_newer_brain_is_not_moved_aside`, `status_says_a_store_was_set_aside`.
- [ ] **Step 2:** `cargo nextest run -p brain-index --test it upgrade:: && cargo nextest run -p brain --test it record::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `cargo nextest run --workspace` Expected: PASS.
- [ ] **Step 5: Commit.** `feat: move an unreadable record aside and go on from its newest copy`

### Task 16: After a restore, a confirmation newer than the copy takes no words

**Files:**
- Modify: `crates/brain-index/src/store.rs` (`restore`), `crates/brain-index/src/upgrade.rs`, `crates/brain-index/src/reindex.rs` (`keep_words`)
- Test: `crates/brain-index/tests/it/upgrade.rs`

**Interfaces:**
- `restore(data, today)` records `meta` key `restored.gap` as `<copy day> <today>` in the restored store. `keep_words`, for a day from the copy's day to the restore's day inclusive, keeps no words: it clears `confirmed_hash`, `confirmed_for` and the `confirmed_words` row, so the note asks to be confirmed again (plan 3 shows it, and `brain confirm` sets the words itself). A line the copy already held is never read as new, so it keeps its words. A confirmation dated after the restore takes the words as ever.

- [ ] **Step 1: Write the failing tests:** `a_confirmation_newer_than_the_copy_takes_no_words` (a record and a new note, each given a `confirmed:` line after the copy and then edited: after restore and a pass, no `confirmed_hash` and no `confirmed_words`), `a_confirmation_in_the_copy_keeps_its_words`, `a_confirmation_after_the_restore_takes_its_words`.
- [ ] **Step 2:** `cargo nextest run -p brain-index --test it upgrade::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `cargo nextest run -p brain-index` Expected: PASS.
- [ ] **Step 5: Commit.** `feat: after a restore, ask again for a confirmation the copy never saw`
