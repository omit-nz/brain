# WhatsApp reader and chat store, safe to start: Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close the faults in the WhatsApp reader and the chat store that must be gone before brain first starts the reader.

**Result:** `scripts/test.sh -p brain-whatsapp -p brain-chats` passes new tests showing that an unlink which WhatsApp did not take keeps the session, an admin's delete removes the words, and a removed word is gone from the database after a restart. Nothing starts the reader yet.

**Architecture:** Changes stay inside `brain-whatsapp-wire`, `brain-whatsapp` and `brain-chats`. The supervisor and the daemon wiring are the next plan.

**Tech Stack:** Rust, whatsapp-rust 0.7.0, rusqlite.

**Reuse:** the reader, spool and store as merged; `brain_index::db::wal_emptied`; the library's `RemoveCompanionDeviceSpec`, `wait_for_connected`, `get_caption`, `get_ephemeral_expiration` and `EditAttribute::AdminRevoke`; the test fixtures in `crates/brain-whatsapp/tests/it/run.rs` and `crates/brain-chats/tests/it/main.rs`.

**Spec:** none. The list of faults comes from the reviews of the earlier reader and store PRs.

## Container check

No spec. No new process, cache, channel or storage layer: each task mends code inside the existing reader, wire and store.

## Global Constraints

- Nothing from a message reaches a log. Guard: test: `the_helper_logs_no_payload_and_prints_nothing`; T1 to T4 run it.
- Made up ids and words only in tests. Guard: ruled by the reviewer, since no test can tell a made up number from a real one.
- The reader sends no message. Guard: the existing source scan in `crates/brain-whatsapp/tests/it/guards.rs`.
- No schema change: the store keeps its one migration. Guard: ruled by the reviewer from the `**Files:**` blocks.
- Every fix has a test that fails on the old code. Guard: each task's "run it, see it fail" step.

**Codebase care**
- Layering: `ARCHITECTURE.md`; each crate's `CONTEXT.md`.
- Patterns: files are written only through `brain_platform::fs`; the store's tests read the folder's bytes through `on_disk` in `crates/brain-chats/tests/it/ingest.rs`.
- Invariants:
  - A removed word is in neither the database nor its log. Prevents: deleted words kept. Binds: T5.
  - The session is deleted only when it is known to be over. Prevents: a phone that still lists a device brain says is gone. Binds: T1.
- Defect classes: see `CODING_STANDARDS.md`; none added.
- Docs: `crates/brain-whatsapp/CONTEXT.md` (T1, T2), `crates/brain-chats/CONTEXT.md` (T5).

## Review Focus

- A phone offline at unlink: the session stays and the exit code is not 0. T1.
- A remote logout arriving while an unlink waits: the session ends as ended. T1.
- A delete by someone who is not an admin that names another author: nothing is removed. T3.
- A group admin's delete that arrives before the message: the words never show. T3.
- A store closed while a reader held the log: the next open removes the words. T5.

## Second executor

none

## Not Built

- A size cap and a time limit on downloads: nothing sends a download. The PR that first sends one adds both.
- Flushing the media folder, reserved Windows names and temp files: same reason.
- A full stdout pipe: the supervisor reads on a thread of its own, so it is pinned in the next plan.
- Words still unacked in the spool after an unlink stay, and are stored at the next link: what was said is kept.
- A failed stdout write or a logout before hello is told at the next start.
- A full disk at logout: the next start asks for a new link code, which clears the account.
- A test for a spool that fails in the last drain: the open file handle can't be made to fail from a test.
- Speed of a batch holding one oversized event.
- Splitting `ingest.rs`: a PR of its own, after the daemon PR.
- A pair with an id that is not a LID or phone: `pair` in the store already refuses it.
- Broadcast and newsletter chats: `normalise` in the store already refuses them.

## Live check

- [after merge: maintainer] Unlink on a linked test account removes the device from the phone's list.
- [after merge: maintainer] An admin's delete and a caption edit in a test group reach the store.

## Handoffs

- Disappearing messages are not stored (T4): the screens work says it when linking.

## Library contract

- What tells a caller the unlink was taken: `logout` returns nothing and hides errors; `execute(RemoveCompanionDeviceSpec)` returns a `Result` (whatsapp-rust 0.7.0, client/lifecycle.rs:871, whatsapp-rust 0.7.0, request.rs:391).
- Which calls fail before the connection is up: the IQ fails without a run loop; `wait_for_connected` resolves only when logged in and ready (whatsapp-rust 0.7.0, client/lifecycle.rs:1331).
- When the run loop ends by itself: auto reconnect off, after a stream conflict, 401, 409, 516 or any connect failure but 500 and 503; the handle resolves with no reason (whatsapp-rust 0.7.0, bot.rs:419).
- Can shutdown hang: yes, `disconnect` has store and socket steps with no time limit (whatsapp-rust 0.7.0, client/lifecycle.rs:935).
- Who is the sender of an admin delete: the envelope's sender; the author is `key.participant` with `key.from_me` false (whatsapp-rust 0.7.0, send/actions.rs:39). The envelope says `EditAttribute::AdminRevoke` (wacore 0.7.0, types/message.rs:154). That the server refuses it from a non admin is assumed, not read.
- What `text_content` leaves out: captions; `get_caption` reads them (wacore 0.7.0, proto_helpers.rs:337).
- How a disappearing message is marked: an ephemeral wrapper or `context_info.expiration` (wacore 0.7.0, proto_helpers.rs:450).
- History progress: optional, from the notification (whatsapp-rust 0.7.0, history_sync.rs:465).

---

### Task 1: Unlink ends the session only when WhatsApp took it

**Files:**
- Modify: `crates/brain-whatsapp/src/run.rs`, `crates/brain-whatsapp/src/client.rs`, `crates/brain-whatsapp/src/main.rs`, `crates/brain-whatsapp/CONTEXT.md`
- Test: `crates/brain-whatsapp/tests/it/run.rs`

**Proof:** `scripts/test.sh -p brain-whatsapp` passes, the new tests included.

**Interfaces:**
- Produces: `Wa::unlink(&self) -> impl Future<Output = bool> + Send`, replacing `logout`; `Exit::UnlinkFailed`; the program exits 3 on it and deletes nothing.

- [ ] **Step 1: Write the failing tests.** The fake gets a field for what `unlink` answers and one that makes it never answer. Change the two existing logout tests to the new method.
  - test: `an_unlink_whatsapp_did_not_take_keeps_the_session` (answer false: `Exit::UnlinkFailed`)
  - test: `an_unlink_that_hangs_keeps_the_session` (paused clock: `Exit::UnlinkFailed`)
  - test: `events_are_spooled_while_an_unlink_waits` (a state event sent during a hanging unlink is read on stdout)
  - test: `a_logout_heard_while_unlinking_ends_the_session` (`Exit::SessionEnded`)
  - test: `stdin_closing_while_unlinking_keeps_the_session` (`Exit::UnlinkFailed`)
- [ ] **Step 2: Run them and see them fail.** `scripts/test.sh -p brain-whatsapp`
- [ ] **Step 3: Implement.** The unlink runs as a task the `select!` loop watches, bounded by `UNLINK_WAIT` of 25 s, under the 30 s the supervisor allows. `client.rs`: `wait_for_connected(20 s)`, then `execute(RemoveCompanionDeviceSpec::new(&pn))`; true only when both are `Ok`. Do not call `logout`.
- [ ] **Step 4: Run the tests, see them pass.**
- [ ] **Step 5: Commit** `fix(whatsapp): end the session only when WhatsApp took the unlink`

### Task 2: The helper notices a stopped or refused client, and always ends

**Files:**
- Modify: `crates/brain-whatsapp/src/lib.rs`, `crates/brain-whatsapp/src/main.rs`, `crates/brain-whatsapp/src/map.rs`, `crates/brain-whatsapp-wire/src/proto.rs`, `crates/brain-whatsapp/CONTEXT.md`
- Create: `crates/brain-whatsapp/src/forward.rs`
- Test: `crates/brain-whatsapp/tests/it/map.rs`, `crates/brain-whatsapp/tests/it/run.rs`

**Proof:** `scripts/test.sh -p brain-whatsapp` passes, the new tests included.

**Interfaces:**
- Produces: `pub async fn forward<E>(library: async_channel::Receiver<E>, stopped: impl Future<Output = ()>, events: async_channel::Sender<Batch>, map: impl FnMut(E) -> Vec<Event>)`; `ConnState::Refused { reason: String }` with kind `refused`.

- [ ] **Step 1: Write the failing tests.**
  - test: `a_client_that_stops_closes_the_events_after_the_last_of_them` (`stopped` ready with one item queued: it arrives, then the channel is closed)
  - test: `an_outdated_client_and_a_failed_connection_map_to_refused` (reasons `outdated` and `failed`)
  - test: `used_up_link_codes_map_to_offline` (`PairingQrCodesExhausted`)
  - test: `a_history_chunk_without_progress_says_nothing_of_syncing`
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.** `forward` replaces the mapper task in `main.rs`; on `stopped` it drains the library's channel, then closes `events`, so `run` errors and the helper exits non zero. `main.rs` ends with `client.disconnect()` under `tokio::time::timeout` of 10 s in place of `running.shutdown()`. `Event::HistorySync` emits `Syncing` only when `progress()` is `Some`.
- [ ] **Step 4: Run the tests, see them pass.**
- [ ] **Step 5: Commit** `fix(whatsapp): leave when the client stops, and say why it was refused`

### Task 3: An admin's delete and a caption edit reach the store

**Files:**
- Modify: `crates/brain-whatsapp-wire/src/proto.rs`, `crates/brain-whatsapp/src/map.rs`, `crates/brain-whatsapp/src/history.rs`, `crates/brain-chats/src/ingest.rs`
- Test: `crates/brain-whatsapp/tests/it/map.rs`, `crates/brain-whatsapp/tests/it/history.rs`, `crates/brain-chats/tests/it/ingest.rs`, `crates/brain-chats/tests/it/main.rs`

**Proof:** `scripts/test.sh -p brain-whatsapp -p brain-chats` passes, the new tests included.

**Interfaces:**
- Produces: `Event::Revoke` gains `author: Option<String>`, `#[serde(default)]`; `Incoming` gains `admin: bool`.

- [ ] **Step 1: Write the failing tests.**
  - test: `an_admins_delete_names_the_author` (`author` set when `info.edit` is `AdminRevoke`, the chat is a group and `key.from_me` is false)
  - test: `a_delete_that_is_not_an_admins_names_no_author`
  - test: `a_caption_edit_maps_to_an_edit` (image, video and document)
  - test: `a_group_line_with_no_sender_is_left_out` (history, `participant` absent and empty, not from me)
  - test: `an_admins_delete_removes_the_members_words` (on disk too)
  - test: `an_admins_delete_that_comes_first_removes_the_words_on_arrival`
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.** In the store, `revoke` is called with `author` when it is set and the chat is a group, else with `sender`. Edit text is `text_content()` or `get_caption()`.
- [ ] **Step 4: Run the tests, see them pass.**
- [ ] **Step 5: Commit** `fix(whatsapp): carry an admin's delete and a caption edit to the store`

### Task 4: Disappearing messages are not stored; a renumbered line still fits

**Files:**
- Modify: `crates/brain-whatsapp/src/map.rs`, `crates/brain-whatsapp-wire/src/spool.rs`, `crates/brain-whatsapp/CONTEXT.md`
- Test: `crates/brain-whatsapp/tests/it/map.rs`, `crates/brain-whatsapp/tests/it/run.rs`

**Proof:** `scripts/test.sh -p brain-whatsapp -p brain-whatsapp-wire` passes, the new tests included.

**Interfaces:** none new.

- [ ] **Step 1: Write the failing tests.**
  - test: `a_disappearing_message_maps_to_its_pair_and_a_delete` (wrapper, `context_info.expiration`, the envelope's mark, view once, own other device)
  - test: `a_history_copy_that_was_timed_is_not_kept` (history's duration, start and end marks)
  - test: `an_edit_of_a_disappearing_message_carries_no_words` (wrapped edit, timed new words)
  - test: `a_reply_carries_none_of_what_it_quotes`
  - test: `a_line_that_only_just_fits_still_fits_once_renumbered` (in `spool.rs`: every pending line after `hello` with a high ack is at most `MAX_LINE`)
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.** A message that disappears or is viewed once maps to a delete of itself with no words, never a `Message`: the store holds that delete and so drops an edit of it that carried no mark. Each message is judged by its own marks, not the chat's setting. `append` refuses a line longer than `MAX_LINE` less 40 bytes, the room two numbers can grow by.
- [ ] **Step 4: Run the tests, see them pass.**
- [ ] **Step 5: Commit** `fix(whatsapp): keep no disappearing message, and leave room to renumber`

### Task 5: Removed words are gone, on a full disk and after a restart

**Files:**
- Modify: `crates/brain-chats/src/ingest.rs`, `crates/brain-chats/src/store.rs`, `crates/brain-chats/CONTEXT.md`
- Test: `crates/brain-chats/tests/it/ingest.rs`

**Proof:** `scripts/test.sh -p brain-chats` passes, the new tests included.

**Interfaces:**
- Produces: `Store::open` scrubs what a last run left marked.

- [ ] **Step 1: Write the failing tests.**
  - test: `words_a_reader_kept_in_the_log_go_at_the_next_open` (hold a read transaction through the delete, drop it and the store, reopen, `on_disk` false)
  - test: `an_obeyed_edit_leaves_no_older_held_edit` (`on_disk` false for the first draft)
  - test: `a_second_delete_of_a_deleted_message_holds_nothing` (from an unpaired id: the `held` table is empty)
  - A test in `ingest.rs` itself, `the_log_is_emptied_even_when_vacuum_fails`: `scrub` takes the vacuum step as a function, the test passes one that fails, and the log is emptied while the mark stays set.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.** `scrub` tries `wal_emptied` whether or not `VACUUM` worked and clears the mark only when both did. In `edit`, the `Same` arm deletes held edits with `at` at or below the new one's. `revoke` returns early on a deleted row.
- [ ] **Step 4: Run the tests, see them pass.**
- [ ] **Step 5: Commit** `fix(chats): leave no removed words after a failed vacuum or a restart`
