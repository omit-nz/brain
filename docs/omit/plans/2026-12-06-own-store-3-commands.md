# brain's own store, plan 3 of 4: commands on the record Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** What a person tells brain through a command goes into the record, not the file: `confirm` writes no file; `capture`, `add` and `correct` record what brain made and are searchable before they reply; `close`, `update` and `link` exist; `keep` and `skip` are recorded; search and `due` show status, confirmations and what changed since.

**Architecture:** One new file in `brain-index`, `told.rs`, holds every command write to the record, each in one immediate transaction. One new file in `brain`, `save.rs`, is what every command that writes a note does after the write: index it if `writer.lock` is free, upsert its record, and otherwise wait briefly for the daemon. Readers get the new columns through the `known` view, and `overtaken_by` takes the store's `supersessions` rows beside the files' lines. No new migration: every column used was shipped by `0001_store.sql`.

**Tech Stack:** Rust 2024, rusqlite 0.41, `similar` (new, Apache-2.0, the line diff `brain show` prints), nextest.

**Spec:** `docs/specs/2026-11-30-own-store.md`

**Repo:** `~/dev/brain`. Written against `origin/main` at `9541ec7` (#76). Draft or open PRs that touch the same files (#77 WhatsApp adds store migration `0003_whatsapp.sql` and edits `reindex.rs`, `store.rs`, `search.rs`, `mcp.rs`; #35 keep and skip from chat is 0.9.0) are merged in, never rebased over, if they land first; the tool count in the docs and tests is then the sum.

## Vision

Serves, from `VISION.md` (draft PR omit-nz/brain#53):

- **5. Local first, and nothing written into notes brain did not create.** `confirm` stops writing into files; `close`, `link`, `keep` and `skip` record without touching words.
- **3. No commands for the person.** `close`, `update` and `link` are agent tools behind one plain question.
- **7. A recall regression is a top bug.** A capture is found by its words before brain replies.
- **2. Never in the way, always helpful.** A save never fails because brain's record could not be written.
- **8. Say only what a release does.** Replies say the file is unchanged, or when the daemon has yet to index.

## The four plans of 0.8.0

0.8.0 is one release built by four plans, run in order; it is tagged only after plan 4. This is plan 3. Plans 1 (#57) and 2 (#71) are on main. The spec's 0.7.0 header lines in plans 1 and 2 are dated records and stay.

## Rulings made in this plan

- **Call 13 (close and update) is built.** The spec's text says "not yet answered", but Robin approved the whole spec on 2 December and its done lines 8 and 9 name `close`, `update` and `link`.
- **"One plain permission question" is the tool's own words**, as `capture` and `correct` have today ("Only when they agree"): the agent asks in chat. No window: that is for `share`, a grant.
- **No `brain confirm` command.** None exists, and the person runs no commands. `close`, `update` and `link` get commands, as done line 9 says.
- **A command waits for the daemon.** The spec leaves indexing to the daemon when it holds `writer.lock`, and done line 8 says a capture is found before brain replies with or without it. So the command upserts the record and waits up to 5 seconds for the daemon's index row, and only then says the daemon will index it.
- **`due` lists a confirmed note whose words changed**, under its own heading, whatever its review date. A confirmation is of words, and Robin on 3 December: an edited note should not stay confirmed.
- **A copy relation or store row counts only where the view holds both notes**, as a file's line does today. So a shared search never follows a chain through a private note.
- **`update` sets the note's `date` line to today** when it has one, since the words are today's.
- **A note skipped and then gone is not named as lost**: the person put it away.

## Global Constraints

- "A command that changes a record writes it in one store transaction, as `brain transcripts` writes its store today." (spec:39)
  Guard: test: `a_command_write_is_one_transaction` (T1).
- "A pass changes only the fields whose file line changed, inside its own transaction, so it never writes back what a command set since; `capture` upserts its record." (spec:39)
  - a pass never writes back. Guard: test: `a_pass_keeps_what_a_confirm_set` (T3).
  - capture upserts. Guard: test: `a_record_made_by_the_command_first_is_claimed_by_the_pass` (T1).
- "`capture`, `add` and `correct` write the file first, with its id, as today, and then set on that id's record that brain made it, with the hash written." (spec:87)
  Guard: test: `capture_add_and_correct_record_the_hash_they_wrote` (T2).
- "A pass between the two has already made the record from the id; a crash between leaves a note brain treats as the person's." (spec:87)
  - a pass between. Guard: test: `a_record_a_pass_made_first_takes_the_hash` (T1).
  - a crash between. Guard: test: `a_save_that_cannot_record_still_saves` (T2).
- "From 0.8.0, `capture`, `add` and `correct` index the note they wrote before replying when the writer lock is free, and otherwise leave it to the daemon, which the reply says." (spec:196)
  - lock free. Guard: test: `a_capture_is_found_by_words_before_the_reply_with_no_daemon` (T2).
  - left to the daemon, and said. Guard: test: `a_capture_waits_for_the_daemon` and test: `a_save_nobody_indexes_says_so` (T2).
- "A note in the inbox is found by `search_my_brain` and never by a shared search." (spec:196)
  Guard: test: `a_capture_is_found_by_words_before_the_reply_with_no_daemon` asserts both (T2).
- A confirmation is of the title and body: when they change, `due` and search say so, and brain can show what changed against the copy it kept (spec line 99).
  - title and body. Guard: test: `a_frontmatter_edit_keeps_the_confirmation` and test: `a_rename_keeps_the_confirmation` (T4).
  - `due` says it. Guard: test: `due_lists_a_note_changed_since_it_was_confirmed` (T4).
  - search says it. Guard: test: `search_says_confirmed_changed_since` (T4).
  - show what changed. Guard: test: `show_prints_what_changed_since_the_confirmation` (T4).
- "Frontmatter edits do not count." (spec:99)
  Guard: test: `a_frontmatter_edit_keeps_the_confirmation` (T4).
- "A note nobody is named as owning is the person's, in `due` and in open items." (spec:101)
  - `due`. Guard: test: `a_note_nobody_owns_is_due` (T4).
  - open items. Guard: test: `a_note_nobody_owns_is_open` (T4).
- "Where the store has a row from a correcting note, the row is what that note means, and its own line is not resolved by name again, so a new note at the old path is not marked." (spec:103)
  Guard: test: `a_new_note_at_a_corrected_path_is_not_marked` (T6).
- "**Open and done.** An open item is a note with a status, open or done, kept in the record." (spec:188)
  Guard: test: `close_writes_no_file` (T5).
- "A caller may give the status at capture, which sets the record and writes no `status` line, so a file never carries a status that has since gone stale." (spec:188)
  Guard: test: `a_status_given_at_capture_writes_no_line` (T2).
- "**Updating a note brain made.** `update` replaces the words of a note brain made, on an explicit request, only while the file still holds the hash brain wrote or last updated it to; it keeps the note's id and path." (spec:190)
  - only while the file holds the hash. Guard: test: `update_refuses_a_note_the_person_changed` (T7).
  - keeps id and path. Guard: test: `update_keeps_the_id_and_path` (T7).
  - the hash last updated to. Guard: test: `a_note_can_be_updated_twice` (T7).
- "A note brain did not make is never updated, and the same refusal names `correct`." (spec:190)
  Guard: test: `update_refuses_a_note_brain_did_not_make` (T7).
- "A note that is a copy of an overtaken note is overtaken by the same note, resolved when searching and without touching the copy, so one correction reaches every copy that was recorded." (spec:194)
  Guard: test: `a_copy_of_an_overtaken_note_is_overtaken` (T6).
- "Nothing in the store about one note, kept or skipped included, changes who can read it." (spec:111)
  Guard: test: `keep_and_skip_change_no_disclosure_through_the_commands` (T8) and test: `confirm_close_and_link_change_no_disclosure` (T8).
- Done line 1: no command writes a note it does not make. `confirm`, `close`, `link` change no byte and no time of any file. Guard: test: `confirm_writes_no_file` (T3), `close_writes_no_file` (T5), test: `link_writes_no_file` (T6).

### Codebase care

- Layering doc: `ARCHITECTURE.md`. `brain-index` holds every database write; `brain` holds commands and tools; `brain-platform` holds file writes.
- Patterns to follow:
  - One database writer per record change: `Transaction::new(&mut conn, TransactionBehavior::Immediate)`, so a command never loses a race with a pass as `BUSY_SNAPSHOT`.
  - Writer passes take `writer.lock` with `Lock::try_acquire(&daemon::writer_lock(dirs))`, run `daemon::writer_index`, then `daemon::forget` for `Reindexed.gone` (`crates/brain/src/cli.rs`, `brain index`).
  - MCP tools go through `Server::blocking`; arguments are `calls::counted`; a save takes back its gap with `State::withdraw`; words pass `kept_to_dash_rule`.
  - A file brain replaces goes through `brain_platform::fs::replace_unchanged` (refuses a file changed since it was read).
  - Test seams read `cfg!(debug_assertions)` and an `BRAIN_TEST_*` variable (`import::wait_at_gate`).
- Invariants:
  - A command never fails a save that has written the file. Prevents: a retry that makes a second copy. Binds: T2, T7.
  - A command resolves a note through `Index::lookup` (record id or path) and refuses "no note is {target}". Prevents: two resolution rules. Binds: T3, T5, T6, T7.
  - Command writes never touch the line mirrors (`line_owner`, `line_confirmed`, `line_review`, `line_status`). Prevents: a pass reading an old line as new. Binds: T1, T3, T5.
  - Every command write adds a `history` row with `who = 'command'`. Prevents: a change with no account. Binds: T1, T3, T5, T6, T8.
- Registry classes (`CODING_STANDARDS.md`): "A config or state change is safe while the last released daemon still runs" (0.6.0 reads neither database; binds all); "A derived copy names every later change of its source" binds T6 (overtaking is computed at search, nothing copied); `hostile-path` binds T1, T7 (files are read with `Vault::read`, which refuses a link).
- Docs that move with the code: `ARCHITECTURE.md`, `README.md` (tool count, tool sentence, commands list), `docs/release.md` (0.8.0), `docs/usage.md`, the spec's Today section only where it names `confirm` writing into files, `crates/brain/src/mcp.rs` `INSTRUCTIONS` and its copy in `crates/brain/tests/it/mcp.rs`.

## Review Focus

1. The record cannot be written after the file was (store busy, locked, unreadable): the reply says saved and what could not be recorded; nothing is retried by making a second note. Pinned by test: `a_save_that_cannot_record_still_saves` (T2).
2. The daemon is running and busy with a long first embed: the save waits at most 5 seconds and says the daemon will index it. Pinned by test: `a_save_nobody_indexes_says_so` (T2).
3. The person's note changed between the search that showed it and the `confirm`: nothing is recorded and the reply says to search again. Pinned by test: `confirm_refuses_words_brain_has_not_read` (T3).
4. The person saves the file while `update` is replacing it: their save wins and `update` says it changed. Pinned by test: `update_never_overwrites_a_save_made_meanwhile` (T7).
5. `copy_of` rows in a ring, or a copy of a note that corrects it: search answers, marks nothing wrong, and ends. Pinned by test: `a_ring_of_copies_ends` (T6).

## Second executor

none

## Not Built

- `confirm` as a command: none exists (ruling above).
- `unlink`: the spec names no way to take a link back; a wrong one is overtaken by correcting it.
- Counting `close`, `update` and `link` in the usage report: new kinds change the report omit's endpoint accepts, which is a report-schema change of its own.
- Finding copies nobody recorded: the later out-of-date spec.
- `inbox` and `keep` from chat (PR 35), `keep` moving nothing: 0.9.0.
- The speed work (embedding batches, the search stat check, the benchmark): plan 4.

## Live check

- After T9: headless Claude (`claude -p`) over a scratch HOME and BRAIN_HOME holding a synthetic vault, five runs each: asked to "mark the quote for Aroha as done" it asks before `close` and does not call it unasked; asked to "fix the wording of the note you just saved" it uses `update` on a note brain made and `correct` on one it did not. Record counts, not transcripts.
- After T9: with the daemon running over a synthetic 500 note vault, `capture` through an MCP session replies in under 2 seconds and `brain search` finds its words at once.

## Handoffs

- chief of staff: this PR, and that the release waits for plan 4.
- the WhatsApp lane (PR #77), through the chief: plan 3 adds no store migration, so 0003 stays WhatsApp's; both add tools and move the tool count, so whichever merges second sums them.
- brain sync (through the chief): commands now write `history` with `who = 'command'` and `supersessions` rows (`by = 'command'`, `state = 'accepted'`).

## Library contract

similar (the crate `brain show` uses for the diff; take the newest 2.x on crates.io at execution and read its source in the registry before T4):

| question | answer | library file:line |
|---|---|---|
| a line diff of two strings in unified form | `similar::TextDiff::from_lines(old, new).unified_diff().header(a, b).to_string()` | the executor reads it in the registry copy and records the line in the ledger before using it |
| does it allocate per char on long input | `from_lines` compares whole lines; notes are at most 2 MiB | same |

---

### Task 1: What a command writes to the record

**Files:**
- Create: `crates/brain-index/src/told.rs`, `crates/brain-index/tests/it/told.rs`
- Modify: `crates/brain-index/src/reindex.rs` (`insert`, `history`, `file_history`, `words_hash`, a test gate after `records()`), `crates/brain-index/src/lib.rs` (`mod told`, re-exports), `crates/brain-index/src/store.rs` (nothing public changes; `conn` visibility to the crate if needed)
- Test: `crates/brain-index/tests/it/told.rs` (listed in `crates/brain-index/tests/it/main.rs`)

**Interfaces:**
- Produces (all `impl Store` in `told.rs`; each is one immediate transaction; each returns an error naming the note if the record is missing):
  - `Store::record(&mut self, vault: &Vault, rel: &Path, minted: Option<Uuid>, now: Timestamp) -> anyhow::Result<Uuid>`: with `minted`, the record of that id if there is one; without, the record here (`here = 1`, `missed = 0`) at `rel` in the vault's home source; otherwise a new record made from the file as a pass would (`reindex::insert`, `who = 'command'`), its id `minted`, else the file's frontmatter id when no record or alias holds it, else a new v7. With `minted` and a different record still here at `rel`, that one is first marked `missed = 1` (the command saw its path free). The vault is the one `Store::vault_here(vault.root)` names; none is an error.
  - `Store::made(&mut self, id: &Uuid, file_hash: [u8; 32], now) -> Result<()>`: sets `made_hash`.
  - `Store::made_hash(&self, id: &Uuid) -> Result<Option<[u8; 32]>>`.
  - `Store::set_status(&mut self, id: &Uuid, status: Status, today: Date, now) -> Result<()>`, `pub enum Status { Open, Done }` with `as_str`; sets `status`, `status_at = today`.
  - `Store::set_kept(&mut self, id: &Uuid, kept: Kept, now) -> Result<()>`, `pub enum Kept { Kept, Skipped }`.
  - `Store::confirm(&mut self, id: &Uuid, note: &Note, me: &str, today: Date, review: Date, now) -> Result<()>`: sets `confirmed = today`, `confirmed_for = today`, `confirmed_hash = words_hash(note)`, `review`, `owner = me` only where `owner` is NULL, and replaces `confirmed_words` with the note's title and body. The restore gap does not apply to a command (plan 2 T16).
  - `Store::link(&mut self, from: &Uuid, kind: Link, to: &Uuid, now) -> Result<()>`, `pub enum Link { CopyOf, Corrects, Supersedes }` (`as_str`: `copy_of`, `corrects`, `supersedes`): inserts `(from, to, kind, 'command', 'accepted', now)`, or sets an existing row of the three to accepted. `from == to` is an error.
  - `pub fn brain_index::words_hash(n: &Note) -> [u8; 32]` (the existing private fn, re-exported).
  - `Store::words(&self, id) -> Result<[u8;32]>`: the record's `words_hash`.
- Changes in `reindex.rs`: `insert` returns `anyhow::Result<bool>` and takes `who: &str`; its `INSERT` is `INSERT OR IGNORE`; on false nothing else is written and the pass skips that claim's `show` and index row (the next pass reads it as the record it now is). `history` and `file_history` take `who`. A debug-only gate `BRAIN_TEST_PASS_GATE` (the `wait_at_gate` shape: a file renamed to `.waiting`, waited on) sits after the pass reads `records()`.

- [ ] **Step 1: Write the failing tests** (`told.rs`):
  - `a_record_made_by_the_command_first_is_claimed_by_the_pass`: write a note, `record(.., Some(id))`, run `reindex`: one record, id `id`, `history` has one `new` row with `who = 'command'`, `added == 0`, the index holds it.
  - `a_record_a_pass_made_first_takes_the_hash`: reindex first, then `record(.., Some(id))` returns the same id and `made` sets the hash; one record.
  - `a_pass_a_command_beat_does_not_fail`: with the gate, a pass in a thread waits after reading records, the command records the new note, the pass finishes `Ok`, one record at the path, a second pass indexes it. Red on a plain `INSERT` (UNIQUE or PRIMARY KEY error).
  - `a_command_record_over_a_path_a_record_still_holds`: record a note, delete the file (no pass), write a new file at the path with a new id, `record(.., Some(new))`: both rows exist, the old `missed = 1`.
  - `a_command_write_is_one_transaction`: `confirm` on a store whose `confirmed_words` insert fails (drop the table in the test) leaves `confirmed` NULL.
  - `a_command_writes_history_as_a_command`: `set_status`, `set_kept`, `confirm`, `link` each add a row with `who = 'command'` and `what = 'told'`.
  - `a_link_to_itself_is_refused`, `a_link_said_twice_is_one_row`.
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain-index --test it told::` Expected: FAIL (module missing).
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain-index` Expected: PASS.
- [ ] **Step 5: Commit.** `feat: the record takes what a command is told`

### Task 2: capture, add and correct record what they made, and are found before the reply

**Files:**
- Create: `crates/brain/src/save.rs`
- Modify: `crates/brain/src/capture.rs` (`Written` gains `hash: [u8; 32]`; `write` keeps the bytes it wrote), `crates/brain/src/lib.rs`, `crates/brain/src/cli.rs` (`add`, `correct`; `add --status`), `crates/brain/src/mcp.rs` (`capture` gains `status`, both call `save`), `crates/brain/tests/it/mcp.rs` (`the_mcp_server_never_writes_the_index`)
- Test: `crates/brain/tests/it/capture.rs`, `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Consumes: T1's `Store::{record, made, set_status, link}`.
- Produces:
  - `pub fn save::after_write(dirs: &Dirs, vault: &Vault, saved: Saved<'_>, now: Timestamp) -> Settled` where `pub struct Saved<'a> { pub rel: &'a Path, pub id: Uuid, pub hash: [u8; 32], pub status: Option<Status>, pub corrects: Option<Uuid> }` and `pub enum Settled { Found, Later, Unrecorded(String) }`. It never returns an error. Order: try `writer.lock`; if got, `daemon::writer_index`, `reindex`, `daemon::forget` of what it owes; then open the store, `record(vault, rel, Some(id))`, `made`, `set_status` when given, `link(id, Corrects, target)` when given; then, if the lock was not got and `daemon::running`, poll `Index::open` + `lookup(id)` every 20 ms for at most 5 s (`BRAIN_TEST_SAVE_WAIT_MS` shortens it in debug builds). `Updating` and no lock is `Later`; any other record error is `Unrecorded(why)`.
  - `Settled::line(&self) -> Option<String>`: `Later`: `brain will find it by search once its daemon has indexed it.` when a daemon runs, else `brain will find it by search once it next indexes (brain start, or brain index).`; `Unrecorded(why)`: `Saved, but brain could not record it: {why}`.
- MCP `capture` and `correct` append `"\n" + line` to their reply; CLI `add` and `correct` print it to stderr (stdout stays the path alone: `add_output_is_unchanged`). `capture` takes optional `status` (`open` or `done`, any other value refused before writing); `brain add --status`.

- [ ] **Step 1: Write the failing tests:**
  - `a_capture_is_found_by_words_before_the_reply_with_no_daemon` (CLI and MCP): after `add`, `brain search --json` finds it with no `brain index`; a shared search with the whole vault shared does not.
  - `capture_add_and_correct_record_the_hash_they_wrote`: `made_hash` equals sha256 of the file's bytes for each of the four doors.
  - `a_capture_waits_for_the_daemon`: with the daemon running, MCP `capture` then at once `search_my_brain` finds it, and the reply has no "once" line.
  - `a_save_nobody_indexes_says_so`: hold `writer.lock` from the test and `daemon.lock` unheld: the reply names `brain index`; with `daemon.lock` held too and `BRAIN_TEST_SAVE_WAIT_MS=50`, it names the daemon; the file is there, once.
  - `a_save_that_cannot_record_still_saves`: make `store.db` unreadable (a directory in its place): the reply starts `Saved to the inbox`, holds `could not record it`, the file exists, exactly one in the inbox.
  - `a_status_given_at_capture_writes_no_line`: capture with `status: open`: the file holds no `status:`, the record's `status = 'open'`; after a second pass it still is.
  - `a_correction_adds_its_row`: after `correct`, one `supersessions` row from the new id to the target's record id, `corrects`.
  - `the_mcp_server_never_writes_the_index` becomes `a_read_never_writes_the_index_and_a_save_indexes`: a search after writing a file by hand does not index it; `status --json` `notes` counts the capture right after `capture`.
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain --test it capture:: mcp::` Expected: the new tests FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain --test it capture:: mcp:: confirm::` Expected: PASS.
- [ ] **Step 5: Commit.** `feat: a capture is recorded as brain's and found before the reply`

### Task 3: confirm records, and writes no file

**Files:**
- Modify: `crates/brain/src/capture.rs` (`confirm`, delete `confirmed()`), `crates/brain/src/import/review.rs` and `crates/brain/src/import/mod.rs` (delete `rewrite_one`, its export and anything left unused), `crates/brain/src/mcp.rs` (`confirm` reply), `crates/brain/src/tutorial.rs` if its step text says the note changes
- Test: `crates/brain/tests/it/confirm.rs`, `crates/brain/tests/it/tutorial.rs`

**Interfaces:**
- Consumes: T1 `Store::confirm`, `words_hash`, `Store::words`; T2's lock-free pass (move it to `save::current(dirs, vault, now) -> anyhow::Result<()>`, which runs the pass when `writer.lock` is free and does nothing otherwise).
- Produces: `capture::confirm(dirs, vault, index_dirs, me, today, days, target) -> anyhow::Result<(Noted, Date)>` keeps its caller shape. Order: `save::current`, open the index again, `lookup`, the existing place and room refusals, `vault.read`, parse, refuse another person's or an unreadable `owner` line (existing texts), refuse a record owner that is another person, refuse `{path} has changed since brain read it; search for it again, then confirm` when `words_hash(parsed) != Store::words(id)`, then `Store::confirm`. No `import.lock`, no file write, no time change.
- MCP reply: `Confirmed: <note .../>. The file is unchanged. brain asks again on <date>.`

- [ ] **Step 1: Rewrite and add tests:** `confirm_gives_a_note_its_review_date` asserts the record's `review`, `owner` and `due`, and `confirm_writes_no_file` compares bytes and mtime; `a_confirmed_copy_still_follows_its_source` stays; `a_pass_keeps_what_a_confirm_set` (confirm, then a pass and a body-neutral frontmatter edit: `confirmed`, `review` unchanged); `confirm_refuses_words_brain_has_not_read` (hold `writer.lock`, edit the body, confirm: refused, record unchanged); `a_second_confirm_on_one_day_takes_the_new_words`; `confirm_with_no_daemon_reads_the_note_first` (write a note, never index, confirm: works); the owner refusal tests unchanged in what they assert about refusals, with `a_note_whose_record_names_another_owner_is_refused`. `a_refused_confirm_says_so_and_still_follows` and `clearing_leaves_a_confirmed_note_alone` are checked against the new behaviour: a cleared `review` line never clears a confirm's record.
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain --test it confirm:: tutorial::` Expected: FAIL.
- [ ] **Step 3: Implement**, and delete `rewrite_one` (grep `rewrite_one`: its only caller is `confirm`).
- [ ] **Step 4:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain` (check `uptime` first) Expected: PASS.
- [ ] **Step 5: Commit.** `feat: confirm keeps what it was told in the record and writes no file`

### Task 4: search, due and show say what the record holds

**Files:**
- Modify: `crates/brain-index/src/lib.rs` (view gains `s.words_hash AS told_words`; `Due` gains `changed_since: bool`; `due`, new `changed_since_confirmed`, `open_items`; `written_since` leaves out `status = 'done'` and takes unowned notes; `Noted` unchanged), `crates/brain-index/src/search.rs` (`Hit` gains `confirmed: Option<String>`, `changed_since_confirmed: bool`, `status: Option<String>`, `status_at: Option<String>`), `crates/brain/src/mcp.rs` (`fence`, `due_reply`), `crates/brain/src/cli.rs` (search, `due`, `show`), `crates/brain/src/brief.rs`, `crates/brain/Cargo.toml` and `Cargo.toml` (`similar`)
- Test: `crates/brain-index/tests/it/told.rs`, `crates/brain/tests/it/due.rs`, `crates/brain/tests/it/main.rs`, `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Consumes: T1-T3.
- Produces:
  - changed since confirmed: `confirmed IS NOT NULL AND confirmed_hash IS NOT told_words` (a confirmation with no words, after a restore, counts: it asks to be confirmed again).
  - `due(owner, by)` lists notes with `told_owner = owner OR told_owner IS NULL`; `changed_since_confirmed(owner) -> Vec<Due>` lists confirmed notes of those owners whose words changed, in kept and inbox places; `open_items(owner) -> Vec<Open { note, path, title, status_at }>` lists `status = 'open'` notes of those owners, kept and inbox places, newest set first.
  - MCP `due`: after the review part, `Changed since confirmed: N:` lines (`<note .../>`), then `Open: N:` lines with `set <date>`; the existing "left open" headings part leaves out notes whose status is `done` or `open` (open ones are listed above). CLI `due` text and `--json` (`changed_since`, `open_items`) say the same.
  - MCP note attributes: `confirmed="D"`, `changed_since_confirmed="true"`, `status="open|done"`, `status_at="D"`, each only when it applies. CLI search text: `, confirmed D, changed since` / `, confirmed D`, `, done D` / `, open since D` in the parenthesis; `--json` the four fields.
  - `brain show`: before the file, lines `brain: open, set D` / `brain: done, set D`, `brain: confirmed D` or `brain: confirmed D, changed since:` followed by `similar`'s unified diff of the confirmed `title\n\nbody` against today's, headers `as confirmed` and `now`, all through `terminal()`; with no words held: `brain: confirmed D; brain kept no copy of the words, confirm it again`. Nothing when neither applies.
  - The brief's due list marks changed notes `(changed since confirmed)`.

- [ ] **Step 1: Failing tests:** `due_lists_a_note_changed_since_it_was_confirmed`, `a_frontmatter_edit_keeps_the_confirmation`, `a_rename_keeps_the_confirmation`, `words_changed_back_are_confirmed_again`, `a_restored_confirmation_asks_again`, `search_says_confirmed_changed_since` (CLI json and MCP attribute), `search_shows_status_and_day`, `show_prints_what_changed_since_the_confirmation` (assert a removed and an added line), `a_note_nobody_owns_is_due`, `a_note_nobody_owns_is_open`, `a_closed_note_is_not_left_open` (a note under an "Open" heading with status done is not listed), `an_open_capture_is_listed_open`.
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain-index -p brain` Expected: new tests FAIL.
- [ ] **Step 3: Implement**; add `similar` to the workspace dependencies and name its licence in the commit.
- [ ] **Step 4:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain-index -p brain` Expected: PASS.
- [ ] **Step 5: Commit.** `feat: search, due and show say what brain was told, and what changed since (similar, Apache-2.0)`

### Task 5: close

**Files:**
- Create: `crates/brain/tests/it/close.rs`
- Modify: `crates/brain/src/cli.rs` (`Close { target, open: bool }`), `crates/brain/src/mcp.rs` (tool `close`), `crates/brain/src/capture.rs` or `save.rs` (`close`), `crates/brain/tests/it/mcp.rs`
- Test: `crates/brain/tests/it/close.rs` (listed in `crates/brain/tests/it/main.rs`)

**Interfaces:**
- Consumes: T1 `set_status`, T3 `save::current`, T4 readers.
- Produces: `save::close(dirs, vault, target, status: Status, today, now) -> anyhow::Result<Noted>`: `current`, `lookup`, `set_status`. Any note in the index, brain's or not. CLI `brain close <note> [--open]` prints `done: <path>` or `open: <path>`. MCP tool `close { target: String, status: Option<"done"|"open"> }`, description `Mark a note done, or open again. Ask the person one plain question first; call it only when they say yes.`, reply `Marked done: <note .../>. The file is unchanged.`

- [ ] **Step 1: Failing tests:** `close_writes_no_file` (bytes and mtime), `close_works_on_a_note_brain_did_not_make`, `close_with_open_reopens`, `close_follows_a_rename` (close, rename, pass: status kept), `close_of_an_unknown_note_is_refused`, `a_status_line_written_later_wins` (close, then the person adds `status: open`, pass: open), `the_close_tool_asks_first` (description holds "Ask the person").
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain --test it close::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5: Commit.** `feat: close marks a note done or open in the record`

### Task 6: link, and overtaking from the record

**Files:**
- Modify: `crates/brain-index/src/search.rs` (`named` reads the rows), `crates/brain-index/src/recent.rs` (`overtakers`), `crates/brain-index/src/lib.rs` (`written_since` unchanged in shape), `crates/brain/src/cli.rs` (`Link { from, kind, to }`), `crates/brain/src/mcp.rs` (tool `link`), `crates/brain/src/save.rs`
- Test: `crates/brain-index/tests/it/search.rs`, `crates/brain/tests/it/close.rs`

**Interfaces:**
- Consumes: T1 `Store::link`, `Link`.
- Produces:
  - `recent::Named` gains `record: Uuid`; `overtakers(notes: &[Named], rows: &[(Uuid, Link, Uuid)]) -> HashMap<&str, &str>`. A note with an accepted `corrects` row has its `corrects:` line not resolved (the rows are what it means); `corrects` and `supersedes` rows declare `(from, to)` with no date rule; a `copy_of` row `(c, o)` gives `c` every candidate overtaker of `o`, followed through chains with a visited set, except `c` itself; rows count only where both notes are in the view; the existing mutual rule and ranking apply to the union.
  - `Index::links_told(&self) -> Result<Vec<(Uuid, Link, Uuid)>>` reads `store.supersessions WHERE state = 'accepted'`; `mark_overtaken` no longer returns early when only rows declare.
  - CLI `brain link <from> <copy-of|corrects|supersedes> <to>`; tool `link { from, kind: "copy_of"|"corrects"|"supersedes", to }`, description `Record that one note repeats, corrects or replaces another. Ask the person one plain question first; call it only when they say yes.`, reply naming both notes and `The files are unchanged.`

- [ ] **Step 1: Failing tests:** `link_writes_no_file`, `a_copy_of_an_overtaken_note_is_overtaken` (original, a copy linked, a correction of the original: search marks the copy with the correction's path; a copy of that copy too), `a_copy_is_not_overtaken_by_its_own_original`, `a_ring_of_copies_ends`, `a_new_note_at_a_corrected_path_is_not_marked` (correct, move the target, write a new note at its old path, pass: only the moved target is marked), `a_link_follows_a_rename`, `a_supersedes_link_ignores_the_dates`, `a_shared_search_never_follows_a_private_copy_chain`, `a_correct_still_marks_through_its_row_with_no_line` (delete the `corrects:` line from the correction: still marked), `the_link_tool_asks_first`.
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain-index -p brain --test it` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain-index -p brain` Expected: PASS.
- [ ] **Step 5: Commit.** `feat: link records a copy, correction or replacement, and search reads it`

### Task 7: update

**Files:**
- Create: `crates/brain/tests/it/update_note.rs`
- Modify: `crates/brain/src/capture.rs` (`update`), `crates/brain/src/cli.rs` (`Update { target, text, title }`), `crates/brain/src/mcp.rs` (tool `update`), `crates/brain/src/save.rs`
- Test: `crates/brain/tests/it/update_note.rs`

**Interfaces:**
- Consumes: T1 `made_hash`, `made`; T2 `after_write`; T3 `current`.
- Produces: `capture::update(dirs, vault, target, text, title: Option<&str>, today, now) -> anyhow::Result<(Written, Noted)>`: `current`, `lookup`; no `made_hash`: `brain did not make {path}, so it never rewrites it; use correct, which writes a new note and marks this one overtaken`; file bytes hash differs from `made_hash`: `{path} has changed since brain wrote it; use correct, which writes a new note and marks this one overtaken`. The frontmatter is kept byte for byte but for `title` (set only when given) and `date` (set to today when the line is there); the body becomes `text.trim_end()` and a newline; over `MAX_NOTE_BYTES` refused. Written with `replace_unchanged` (a change since the read: `{path} changed while brain was writing it; try again`), then `after_write` with the new hash. A test gate `BRAIN_TEST_UPDATE_GATE` sits between the read and the write.
- CLI `brain update <note> <text> [--title]` prints the path. MCP tool `update { target, text, title }`, description `Replace the words of a note brain saved and the person has not changed since, keeping its id. Only when they ask. Anything else: use correct.`; goes through `kept_to_dash_rule`, `s.withdraw`; reply `Updated: <note .../>`.

- [ ] **Step 1: Failing tests:** `update_keeps_the_id_and_path`, `a_note_can_be_updated_twice`, `update_refuses_a_note_the_person_changed` (message names `correct`, file unchanged), `update_refuses_a_note_brain_did_not_make`, `update_never_overwrites_a_save_made_meanwhile` (gate: edit the file while update waits; the person's bytes stay), `update_is_found_before_the_reply_with_no_daemon`, `update_keeps_other_frontmatter_lines`, `an_updated_confirmed_note_reads_changed_since`, `a_kept_capture_can_still_be_updated` (after `inbox keep`).
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain --test it update_note::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5: Commit.** `feat: update replaces the words of a note brain made while it is as brain wrote it`

### Task 8: keep and skip are recorded, and nothing recorded changes who can read

**Files:**
- Modify: `crates/brain/src/inbox.rs` (`keep`, `skip`), `crates/brain/src/cli.rs`, `crates/brain-index/src/store.rs` (`gone`)
- Test: `crates/brain/tests/it/main.rs`, `crates/brain/tests/it/share.rs` or `due.rs`

**Interfaces:**
- Consumes: T1 `record`, `set_kept`; T3 `current`.
- Produces: `inbox keep` and `inbox skip` call `current`, then `record(vault, rel, None)` and `set_kept` before the move; a record that cannot be written is printed to stderr and the move still happens. `store::gone` leaves out a record with `kept = 'skipped'`.

- [ ] **Step 1: Failing tests:** `keep_records_kept_and_skip_records_skipped` (the record follows the moved file, `kept` set), `keep_of_a_note_not_yet_indexed_records_it` (writer lock held), `a_skipped_note_is_not_named_as_lost`, `keep_and_skip_change_no_disclosure_through_the_commands` (share the whole vault; keep a note; the shared search and `search_my_brain` disclosure equal those of the same state with `kept` set NULL by SQL, and an inbox note stays unshared after `keep` is recorded but before any move would matter), `confirm_close_and_link_change_no_disclosure` (for a shared and a private note: shared-only results identical before and after each command).
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain --test it main:: due::` Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain` Expected: PASS.
- [ ] **Step 5: Commit.** `feat: keep and skip are recorded`

### Task 9: Say what is true: instructions, tool lists, docs

**Files:**
- Modify: `crates/brain/src/mcp.rs` (module doc "Seventeen tools", `INSTRUCTIONS`), `crates/brain/tests/it/mcp.rs` (its copy, `the_server_lists_the_fourteen_tools` renamed `the_server_lists_the_seventeen_tools`, `each_tool` and `no_tool_can_flood_a_session` gain `close`, `update`, `link`), `README.md`, `ARCHITECTURE.md`, `docs/release.md`, `docs/usage.md`

**Interfaces:**
- Consumes: T2-T8.
- Produces: `INSTRUCTIONS` says, within 2048 characters (`the_instructions_fit_what_claude_code_keeps`): when they say a note is done or open again, ask then call `close`; to fix a note brain saved use `update`, else `correct`; `link` for a recorded copy, ask first; `confirmed` is when they last said it was true and `changed_since_confirmed` means its words changed since; `status` is what brain was told. README: seventeen tools, the tool sentence, `## Commands` gains `brain close`, `brain update`, `brain link` and `brain add --status`; the "confirm writes dates into the note" wording anywhere is replaced. `docs/release.md` 0.8.0 gains this plan's paragraph: confirm no longer writes into notes (going back to an older release does not see confirmations made since); capture is searchable at once; close, update, link. `ARCHITECTURE.md` Processes: the "a person's still true rewrites one note" sentences become the record, and commands write the record.

- [ ] **Step 1:** Update the tool tests first; add `the_instructions_say_ask_before_close_and_link`.
- [ ] **Step 2:** `CARGO_BUILD_JOBS=3 cargo nextest run -p brain --test it mcp:: && cargo nextest run -p brain -E 'test(the_readme_names_the_commands_the_cli_has)' && cargo nextest run -p brain-repo-rules` Expected: FAIL then PASS after the edits.
- [ ] **Step 3: Edit the words.**
- [ ] **Step 4:** the same commands, plus `cargo fmt --all --check` and `cargo clippy --all-targets -- -D warnings` for the touched crates. Expected: PASS.
- [ ] **Step 5: Commit.** `docs: what confirm, capture, close, update and link do now`

### Task 10: Live check

**Files:** none changed; ledger lines only.

- [ ] **Step 1:** Build a debug-free release binary of this branch (`CARGO_BUILD_JOBS=3`, check `uptime`).
- [ ] **Step 2:** Run both items under `## Live check` over a scratch HOME and BRAIN_HOME holding a synthetic vault made by a script in the scratchpad.
- [ ] **Step 3:** Ledger each as `Live check: <item>: <what was seen>`, with counts.
