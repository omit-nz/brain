# WhatsApp source Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain links to a person's WhatsApp as a companion device, reads every chat read-only, and keeps one private note per chat per day.

**Architecture:** the Rust port `whatsapp-rust` runs on its own thread, with its own multi-thread tokio runtime, inside the daemon. Its storage traits are written over a table in brain's own store with every value encrypted under a key held only in the macOS Keychain. Events become rows in `wa_lines`; a renderer writes each chat-day note into the save folder from those rows, after the person has had the chance to hold chats.

**Tech Stack:** Rust, `whatsapp-rust` 0.8 (MIT) with default features off, `security-framework` (MIT or Apache-2.0), a QR crate and an Ogg Opus decoder crate chosen in Tasks 5 and 8 by licence and upkeep, SQLite through `brain-index`, `brain meet` (Swift) for transcription.

**Spec:** `docs/omit/specs/2026-12-03-whatsapp-source.md`

## Global Constraints

Read the spec's "Rulings after the second review" first: it holds over any line here, and `.omit/reviews/cold-plan-reviewer-2.md` in the build worktree has the evidence with file and line. Gate before Task 2: the branch carries own-store plan 2's migration `0002` (stacked on `plan/own-store-2` or after its merge). Paths: the code this plan puts under `crates/brain/src/whatsapp/` and `crates/brain/tests/it/whatsapp_*` lives in `crates/brain-whatsapp/src/` and `crates/brain-whatsapp/tests/it/`; only the tool, the CLI, the daemon thread's handle and the purge are in `crates/brain`.

- Read only: no message, reaction, read receipt, presence or typing stanza is ever sent; the outbound set is an allowlist of (tag, type) pairs. Guard: test: `outbound_stanzas_stay_inside_the_allowlist`, added by Task 4.
- No on-demand history request is ever built, and there is one connection. Guard: test: `no_history_request_and_one_connection`, added by Task 4.
- The session is encrypted under a Keychain-held key; no file, log, trace, note or `status` shows the key or session bytes, and no plaintext JID is a session key. Guard: test: `key_and_session_bytes_appear_nowhere`, added by Task 3.
- A held chat's messages reach no table. Guard: test: `held_chat_reaches_no_table`, added by Task 6.
- Chat notes are written only into the save folder, so none is shared. Guard: test: `chat_notes_are_private_by_the_own_store_rule`, added by Task 7.
- Reconnect never loops tight, waits `2^attempt` seconds with jitter capped at 5 minutes (never under half a second), keeps its counter in the store across restarts, and never re-pairs in a loop. Guard: test: `reconnect_backs_off_with_jitter_and_stops_on_logout`, added by Task 4.
- Only one file builds the real network transport. Guard: test: `real_transport_is_built_in_one_file_only`, a `brain-repo-rules` test added by Task 4 that greps the workspace for the port's transport constructor; every other test passes a fake `Transport`.
- Store migrations only add. Guard: test: `store_migrations_only_add` (exists) and `every_store_schema_has_a_fixture` (exists), both bound to Task 2.
- No em or en dashes in `docs/omit` text. Guard: Task 1 extends the dash check in `crates/brain-repo-rules/tests/rules.rs` (`docs/*.md` one level deep today) to `docs/omit/**`, test: `docs_omit_has_no_dashes`. Attribution is guarded by the repo's commit hook, which Task 1 confirms.
- Window and README text name the ban risk and what is read, and say disappearing messages are kept. Guard: test: `window_text_names_the_ban_risk_and_what_is_read`, added by Task 5.
- No test links a real account. Guard: the transport guard above plus Task 11's wait for Robin.

Codebase care:
- Layering: `ARCHITECTURE.md`. Keychain and window code in `brain-platform` (cfg macOS, with an `Unsupported` answer elsewhere, since CI builds Linux and Windows); the store methods in `brain-index` (the store module of brain-index (own-store plan 1 creates it), whose connection is private); the daemon task in `crates/brain/src`.
- Patterns: databases open through `brain_index::db::open`; a command that changes a record writes it in one store transaction, as `brain transcripts` does; `write_atomic` imported by name; a daemon child process runs through `std::process::Command`, never `extension::run` (it replaces the process, `crates/brain-platform/src/process.rs:17`).
- Invariants: A deleted or withdrawn line leaves no text in store free pages (secure_delete, incremental vacuum), index, vectors or traces, the daily store copies aging out in seven days, Prevents: a hold or revoke that keeps the words, Binds: T6, T7. A render never overwrites a file whose hash differs from `wa_days.wrote_hash`, Prevents: clobbering a person's edit, Binds: T7. A released daemon meeting a newer store says it is updating and does not touch it, Binds: T2.
- Registry: `CODING_STANDARDS.md` rules (derived copies, store safety) bind every task; the executor reads it before Task 1.
- Docs that move: `ARCHITECTURE.md`, `README.md` (the tool count at lines 80 and 83, `## Limits` bullets each naming a test, the ban risk in the spec's words), `docs/usage.md`, `plugin/SKILL.md`, `NOTICE` (MIT and BSD-3-Clause attribution for the port), and the exact tool-list assert at `crates/brain/tests/it/mcp.rs:178`.

## Review Focus

- A reply, edit or delete that arrives before its original: parked (7 days) or tombstoned, never dropped, never leaking withdrawn words. Pinned in Task 7.
- A sender with no saved name and no push name: the line shows their number. Pinned in Task 7.
- A chat renamed or a group subject changed mid-day: one folder, header updated. Pinned in Task 7.
- A voice note arriving with brain meet missing, then meet installed: filled in later by fetching again from `media_ref`, one re-render. Pinned in Task 8.
- The person deletes or moves a day note: never recreated, said once, `resume` renders it afresh. Pinned in Task 7.

## Second executor

none

## Not Built

- Sending, replying, reactions, status, newsletters, communities: spec non-goals.
- Fetching a media file on a person's ask: a later release.
- The omit CRM side of the no-ai hold: a handoff, below.
- Go helper: only if Task 1 shows a port failure, and then only on Robin's say.
- Send pacing and send-side ban parking from Postbox: brain never sends.
- A brand option for DeviceProps: a distinctive string is a cohort marker.

## Live check

- [after merge: Robin] The first link on a spare number and phone, after Robin says so: QR shows and refreshes, scan links, the hold screen lists chats, a message from another phone becomes a line, unlinking from the phone stops it and `status` says so. Ledgered by Task 11.
- The real Apple engine transcribes a voice note and the Swift side writes no audio to disk.
- The phone keeps notifying and no blue tick appears on the sender's side while brain is linked (the active IQ the port sends after connect is the thing to watch).
- The Keychain item is read without a prompt after a real signed self-update.

## Handoffs

- chief of staff: before any number with client chats is linked, every client on the old terms is held (Robin, 4 December).

- chief of staff: the CRM no-ai hold feed (`brain whatsapp hold --number <e164>` exists; the omit side per company is a separate lane), sent by Task 10.
- chief of staff: new cases for the private search set `scripts/eval-search.py` reads (a "not found" kind for a withdrawn line), sent by Task 10.

- Also live: the hold screen on a real account's history, a real incoming call, the real `brain-meet` child, a Keychain refusal.

## Library contract

Port paths are relative to the `whatsapp-rust` repository, not brain.

| question | answer | library file:line |
| --- | --- | --- |
| who sent an event | `MessageInfo` carries chat, sender, from-me, an epoch `timestamp` and no time zone | wacore/src/types/message.rs:418 |
| which scopes the handler sees | every event, status and newsletters included; Task 7 filters to direct and group | wacore/src/types/events.rs:1040 |
| a logout | `Event::LoggedOut` is also sent for a locked account and an unknown conflict, so brain reads the run's completion reason instead | src/client/node_io.rs:2629 |
| presence | `PresencePolicy::Manual` is the setting; Task 4 sets it and tests it | src/features/presence.rs:36 |
| after every connect | an active IQ `set_passive(false)`, then the offline drain; no builder option skips it, so it is on the allowlist | src/client/node_io.rs:1798 |
| reconnect | the port has its own; Task 4 turns it off with `set_auto_reconnect(false)`, and `run` then returns on every disconnect with what the server said | src/client/accessors.rs:28, src/client/lifecycle.rs:903 |
| what a login sends | `ib` unified_session and offline_batch; `iq` passive (active), abt, blocklist, privacy, usync (own devices), encrypt, w:sync:app:state and the dirty bit clean; w:m (which hosts have media) before a history chunk that did not come inline is fetched; acks; `receipt` inactive, sender, peer_msg, hist_sync (own account), retry and the call offer; peer `message` to the own account; with the default presence policy also `presence` available | brain: crates/brain-whatsapp/tests/it/client.rs `ALLOWED` |
| device props | not serialized, so a store restores the defaults on load or the device registers with none | wacore/src/store/device.rs:361 |
| signed prekey | the port rotates it by itself at login and from its keepalive when 27 days old | src/features/rotate_key.rs:19 |
| a rate limit | a 429 stream error is told only as `Event::StreamError`: the run ends with no protocol error and no length is named, only five more steps of the port's own backoff. brain waits five minutes, kept in the account's ban columns | src/client/node_io.rs:2723 |
| privacy tokens | on a contact's new identity the port gives them a token again if the store says when one was last given; brain's store keeps no such time. With none kept the port would also give one after any message to a contact, and brain sends none | src/send/tctoken_lifecycle.rs:267 |
| a linked id's number | `get_lid_pn_entry` reads the cache, then the store, and asks no server | src/client/lid_pn.rs:1463 |
| call events | with voip off: `IncomingCall` for every call action, `MissedCall` only for an offer replayed offline, no live missed call and no `CallEndedElsewhere` | src/handlers/call.rs:231, :350, :953 |
| read receipts | an API, not sent automatically | src/receipt.rs:1329 |
| storage | about 108 async methods in five traits, prefix scans and batches included | wacore/src/store/traits.rs:722 |
| what it holds in memory only | the signal cache, flushed to the store; a crash can lose the last ratchet step and the protocol resends | src/store/signal_cache.rs |
| test harness | mock transports are `cfg(test)` and cannot be reached from brain; its handshake test builds a Noise responder inline | tests/handshake_integration.rs |

---

### Task 1: The gate and the harness

**Files:**
- Modify: `Cargo.toml`, `crates/brain/Cargo.toml`, `rust-toolchain.toml` if the port's MSRV needs it, `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain/tests/support/fake_server.rs`, `crates/brain/tests/it/whatsapp_gate.rs`

**Interfaces:**
Done 4 December: the crate exists and the port builds on this Mac with `tokio-runtime`, `tokio-native` and `tokio-transport`, one `libsqlite3-sys`, `rust-version` 1.95. Linux and Windows are checked by CI on the draft PR.

- The harness is `crates/brain-whatsapp/tests/it/fake_server.rs` and needs `wacore-noise` `test-util` as a dev dependency. Every client built in a test or a subprocess test gets a fake transport factory, a fake HTTP client, `with_version` and the skip-verify cert policy; debug builds of the daemon refuse the real ones unless told otherwise. A rules test says the skip policy appears only under `tests/`.
- The docs dash check is the existing `nothing_a_person_reads_holds_a_dash_or_an_emoji` made to walk `docs/` all the way down, with a nested stray.
- Produces: `FakeServer::start(clock) -> FakeServer` (a loopback Noise responder adapted from the port's the port's handshake_integration test, speaking enough of the protocol to pair, deliver a recorded message, an edit, a call, a history sync and a logout, and recording every stanza the client sends as `(tag, type)`), and the dependency line `whatsapp-rust = { version = "=0.8.0", default-features = false, features = [..] }`.

- [x] **Step 1: Write the failing tests** in `whatsapp_gate.rs`: `the_harness_completes_the_ports_own_handshake` (validates the harness against the port with no brain code), `a_message_decrypts_through_the_port_and_the_harness`, and `docs_omit_has_no_dashes` (in `rules.rs`).
- [ ] **Step 2: Run them**: `cargo nextest run -p brain whatsapp_gate` and `-p brain-repo-rules docs_omit`. Expected: FAIL, dependency and harness missing.
- [ ] **Step 3: Add the dependency, default features off, features chosen by name; build the harness.** The commit names the dependency and its licence.
- [ ] **Step 4: Confirm the gate.** Run `cargo tree -d`, `cargo tree -i libsqlite3-sys` and `cargo clippy --workspace -- -D warnings`; check tokio features resolve with the daemon's. Expected: one `libsqlite3-sys`, clean. The Go helper is raised to the chief only for a port failure: it does not compile on macOS, it forces a second SQLite, or it cannot hold a connection to a harness that passed `the_harness_completes_the_ports_own_handshake`. A harness failure is fixed here, not blamed on the port. Nothing else starts until this is green.
- [ ] **Step 5: Commit.**

### Task 2: The store tables and the Keychain

**Files:**
- Create: store migration `0004` and its `store/4.sql` fixture, the whole DDL written here once: `wa_account` (vault, state of `linking|linked|unlinked|attention`, request and when asked, number_tail, reviewed, told, ban code and expiry), `wa_session`, `wa_chats` (the group flag is `is_group`; `group` is a SQL keyword), `wa_folders`, `wa_holds` (jid_hash, held_by, delete_pending), `wa_lines` (chat, sender, msg_id, media_ref encrypted), `wa_pending`, `wa_days`, `wa_pending_lids`, `wa_backoff`, `wa_purge`, `crates/brain-platform/src/keychain.rs`
- Modify: the store module of brain-index (own-store plan 1 creates it) (methods), `crates/brain-platform/src/lib.rs`, `crates/brain-platform/Cargo.toml`

**Interfaces:**
- Produces: `brain_platform::keychain::{Keychain (trait), Key, KeyError::{Missing, Locked, Denied, Unsupported}, MacKeychain}` with separate `get(item)`, `make(item)`, `delete(item)`; `fn item_attributes(item) -> Attributes`, pure, so this-device-only and the signing-identity access rule are testable; `Store::{wa_*}` methods for each table.

- [ ] **Step 1: Write the failing tests**: `keychain_item_is_this_device_only_and_names_the_signing_identity` (over `item_attributes`); `missing_is_not_locked_and_get_never_makes_a_key`; `locked_or_denied_never_deletes_the_session`; `non_macos_answers_unsupported`; the existing `every_store_schema_has_a_fixture` and upgrade tests run green with the new migration; `older_daemon_meeting_this_store_says_updating`.
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Write the migration (adds only), `keychain` (macOS only, item `brain whatsapp`) and the store methods.** Secure delete is set on the connection that deletes lines.
- [ ] **Step 4: Run the tests; expected PASS.**
- [ ] **Step 5: Commit, naming `security-framework` and its licence.**

### Task 3: The port's storage over the store

**Files:**
- Create: `crates/brain/src/whatsapp/session.rs`, `crates/brain/tests/it/whatsapp_session.rs`

**Interfaces:**
- Consumes: Task 2's store methods and `Key`.
- Crates: `aes-gcm`, `hmac` and `sha2`, all already in the tree. The port's traits are `Send + Sync` and `Store` is not `Sync`: a `Mutex` around a store of its own, retrying on busy.
- The port's inbound and history durability hooks write before it acknowledges; a held chat's messages never reach its pending-inbound rows.
- Produces: `SessionStore::new(store, key) -> SessionStore` implementing all five of the port's backend traits, keys namespaced and JIDs hashed with a key derived from the Keychain key, values AES-256-GCM with a fresh nonce stored beside each.

- [ ] **Step 1: Write the failing tests**: `session_round_trips_through_encryption`; `key_and_session_bytes_appear_nowhere` (greps the store file, vault, a captured log and a trace for the key, a plain session byte string and a plain JID); `a_value_that_fails_to_decrypt_reads_as_needs_a_link_again_and_nothing_is_overwritten`; `prefix_scans_and_batches_match_the_in_memory_store` (the port's own in-memory backend as the oracle, same operations on both).
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement the traits.** One generic encrypted key and value layer; each of the 108 methods is a thin map onto it.
- [ ] **Step 4: Run the tests; expected PASS.**
- [ ] **Step 5: Commit.**

### Task 4: The client task, read only, slow to reconnect

**Files:**
- Create: `crates/brain/src/whatsapp/mod.rs`, `crates/brain/src/whatsapp/client.rs`, `crates/brain/src/whatsapp/backoff.rs`, `crates/brain/src/whatsapp/live.rs` (the only file that builds the real transport), `crates/brain/tests/it/whatsapp_client.rs`
- Modify: `crates/brain/src/daemon.rs` (start the thread when `wa_account` is `linked`), `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- Consumes: Task 3's `SessionStore`, Task 1's `FakeServer`.
- First write the outcome table (disconnect reason to: reconnect now, back off, wait until expiry, stop and keep, stop and delete), one test a row, the 515 after pairing included.
- The daemon's `serve` owns a handle: it starts the thread for a linked or requested account and stops and joins it before it returns, so there is never a second connection.
- No history-window setting. Prekey rotation is asserted only as far as the harness can drive it; the rest is a live check.
- Produces: `client::run(Deps)`, `Deps { store, transport: Box<dyn Transport>, clock: Box<dyn Clock>, events: Sender<Event> }`; `Backoff::next(&mut self, rng) -> Duration` (`2^attempt` s capped at 5 min, half the base plus a random half, counter persisted in the store, reset only after 60 s up); `ALLOWED_OUT: &[(&str, &str)]` derived from the recorded connect fixture and listing the active IQ only if Step 4 shows it cannot be skipped.

- [ ] **Step 1: Write the failing tests**: `outbound_stanzas_stay_inside_the_allowlist` (the full harness session; a read receipt of type read, a presence and a chatstate each make it fail); `no_history_request_and_one_connection`; `device_props_blend_in` (Os `Chrome (Linux)`, desktop platform, through `with_device_props`); `signed_prekey_rotates_when_due` (harness, fake clock, drives the port's `RotateKeyJob`); `reconnect_backs_off_with_jitter_and_stops_on_logout` (fake clock; stream-replaced, logged-out and a 409 rejected user agent all stop for good; the counter survives a restart; no re-pair loop); `lid_resolution_falls_back_in_three_steps_and_never_shows_blank` (phone number on the event, then the port's lookup, then `wa_pending_lids` with additive 1 s backoff capped at 30 s; renamed when resolved); `history_window_is_set_at_pairing_if_the_port_exposes_it`; `skipping_the_active_iq_is_possible_or_the_allowlist_says_why` (records what skipping does to the offline drain on the harness); `real_transport_is_built_in_one_file_only` (rules).
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement.** Presence policy `Manual`, `set_auto_reconnect(false)`, reconnect driven by `Backoff`. The thread has its own multi-thread tokio runtime.
- [ ] **Step 4: Run the tests; expected PASS.** Write what the connect fixture shows back into the Library contract.
- [ ] **Step 5: Commit.**

### Task 5: Link, the hold screen, unlink and being unlinked

**Files:**
- Create: `crates/brain/src/whatsapp/link.rs`, `crates/brain-platform/src/qr_window.rs` (a window that shows an image, redraws on each QR the port emits and closes on pair success or timeout, with `Unsupported` off macOS), `crates/brain/tests/it/whatsapp_link.rs`
- Modify: the `whatsapp` tool in `crates/brain/src/mcp.rs` (actions `link`, `status`, `unlink`, `resume`), a CLI `brain whatsapp` in `crates/brain/src/cli.rs`, `crates/brain/tests/it/mcp.rs`, `crates/brain/src/daemon.rs`

**Interfaces:**
- Consumes: Task 4's `Deps`.
- Windows go in `brain_platform::dialog` with the same kind of test stub plan 2 uses. Requests carry an expiry and answer "no daemon", as `share` does.
- Produces: the tool writes `wa_account.request` (`linking`, `unlink`) and the daemon thread polls it each second; `link::on_logged_out`, `link::on_stream_replaced`; the second window screen lists chat names found with a hold tick each and sets `wa_account.reviewed` when closed.

- [ ] **Step 1: Write the failing tests**: `link_asks_one_plain_question_then_shows_the_code` (a no stops everything; a session cannot grant: the tool answers "waiting for the window"); `window_text_names_the_ban_risk_and_what_is_read`; `logged_out_deletes_session_and_key_keeps_notes_and_says_it_once`; `stream_replaced_stops_and_does_not_reconnect`; `unlink_signs_out_and_clears_everything`; `relink_resumes_the_same_chats`; `hold_screen_ticks_delete_lines_before_any_note_exists`; `nothing_renders_before_reviewed`; `the_link_offers_a_notice_to_copy_and_sends_nothing`.
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement; pairing code is the fallback when no image can be shown. Update the tool-list assert, the README tool count and `plugin/SKILL.md`.**
- [ ] **Step 4: Run the tests; expected PASS.**
- [ ] **Step 5: Commit, naming the QR crate and its licence.**

### Task 6: Holds

**Files:**
- Create: `crates/brain/src/whatsapp/hold.rs`, `crates/brain/tests/it/whatsapp_hold.rs`
- Modify: the `whatsapp` tool and CLI (`hold`, `unhold`, `hold --number`)

**Interfaces:**
- A hold from the tool records at once and deletes after a window yes; from the CLI it deletes at once. `unhold` asks. The tool's chat argument is counted, never recorded. Deletion is queued in `wa_purge`; the daemon purges vectors, the index's log and traces, and tests grep the raw files. Number holds cover linked ids, unseen chats and, for `crm`, group lines.
- Produces: `hold::set(store, ChatRef, Held) -> Result<HoldOutcome>` where an ambiguous name returns candidates and holds nothing; `hold::is_held_in(tx, chat) -> bool`, called inside the transaction that inserts a line.

- [ ] **Step 1: Write the failing tests**: `held_chat_reaches_no_table`; `hold_deletes_lines_notes_folder_index_vectors_and_traces_and_hashes_history_paths`; `hold_leaves_no_text_in_the_stores_free_pages`; `hold_and_arriving_message_cannot_race`; `ambiguous_name_holds_nothing_and_lists_candidates`; `hold_by_number_matches_every_chat_with_that_number`; `hold_needs_no_permission_question`; `held_chat_leaves_search_before_any_yes_and_stays_out_after_a_no`; `unhold_does_not_bring_the_past_back`; `held_chat_has_only_jid_and_held_by`.
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement. Delete, never archive (spec R5); secure_delete on, then an incremental vacuum.**
- [ ] **Step 4: Run the tests; expected PASS.**
- [ ] **Step 5: Commit.**

### Task 7: Lines, notes, edits, deletes, media and groups

**Files:**
- Create: `crates/brain/src/whatsapp/lines.rs`, `crates/brain/src/whatsapp/render.rs`, `crates/brain/tests/it/whatsapp_notes.rs`

**Interfaces:**
- Frontmatter has `date:` and `visibility: private`; the inbox listing skips `source: whatsapp`; a day splits before 1 MiB; file names are safe for hostile chat and push names; no record hash is set; `resume` archives first; a restore of the store clears session, lines, pending and `reviewed`. An admin's delete reads `[deleted]`.
- Consumes: Task 4's events, Task 6's `is_held_in`, Task 2's tables.
- Produces: `lines`, which keeps what the port tells (idempotent per `(chat, msg_id)`) and returns no list of days, since triggers `Store` puts on its connection mark each changed day in `wa_stale`; `render::day(store, vault, save, chat, day, now)` writing `<save folder>/whatsapp/<dir>/<yyyy-mm-dd>.md` and recording what it wrote in `wa_days.wrote_hash`. No hash is set on the note's record.

- [ ] **Step 1: Write the failing tests**: `chat_notes_are_private_by_the_own_store_rule`; `a_day_is_one_note_per_chat_in_the_macs_zone`; `frontmatter_names_source_chat_group_participants_and_day`; `me_is_me_and_sender_falls_back_to_push_name_then_number`; `edit_replaces_the_line_and_marks_it`; `edit_or_delete_before_the_original_is_parked_or_tombstoned`; `parked_edits_expire_after_seven_days_and_go_with_a_hold`; `delete_for_everyone_clears_store_note_index_vectors_and_traces`; `delete_for_me_changes_nothing`; `media_is_a_reference_and_never_downloaded`; `reply_shows_the_quoted_start`; `undecryptable_message_is_a_line_and_counted_in_status`; `group_rename_keeps_one_folder`; `a_hand_edited_moved_or_deleted_day_is_never_rewritten_or_recreated_and_status_says_so_once`; `resume_renders_the_day_afresh`; `a_withdrawn_line_in_a_stopped_day_is_said_in_status`; `render_runs_at_most_once_a_second_per_chat`; `a_replayed_history_sync_changes_nothing`; `works_when_the_save_folder_is_0_inbox`; `git_add_all_takes_nothing_from_the_chat_folder`; `a_chat_folder_with_its_own_gitignore_still_ignores_everything`; `no_note_is_written_when_the_ignore_rule_cannot_be`.
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement.** The renderer reads rows and writes the file; it never parses an existing file.
- [ ] **Step 4: Run the tests; expected PASS.**
- [ ] **Step 5: Commit.**

### Task 8: Voice notes

**Files:**
- Create: `crates/brain/src/whatsapp/voice.rs`, `crates/brain/tests/it/whatsapp_voice.rs`, a `transcribe` mode in `plugins/meet/Sources/brain-meet/` whose pure parts live in `plugins/meet/Sources/MeetCore/`, with tests in `plugins/meet/Tests/MeetCoreTests/`
- Modify: `Cargo.toml` (the Ogg Opus decoder)

**Interfaces:**
- Releases do not ship `brain-meet`, and an older one exits 2: stdout is trusted only on exit 0, a pending note gives up after three tries, `main.swift` and `meetings.rs` change too, and the README says voice notes need it.
- Produces: `voice::transcribe(pcm: &[i16], meet: &dyn Meet) -> Result<Option<String>>`, `Meet` run as a child process with PCM on stdin and text on stdout, `None` when meet is not installed or the on-device model is unavailable; the mode never asks the recording question (`crates/brain/src/meetings.rs:28`).

- [ ] **Step 1: Write the failing tests**: `voice_note_becomes_a_line_with_its_words` (fake `Meet`); `rust_side_writes_no_audio_to_disk` (work folder empty afterwards); `no_meet_means_a_not_transcribed_line_then_a_later_fetch_from_media_ref_fills_it_once`; `a_corrupt_opus_stream_is_a_line_not_a_crash`; Swift: `transcribe_arguments_and_pcm_framing_parse` in `MeetCoreTests`.
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement.** Decode, hand PCM over stdin; the Swift edge feeds audio buffers and is covered by the Live check.
- [ ] **Step 4: Run the Rust tests and `swift test` in `plugins/meet`; expected PASS.**
- [ ] **Step 5: Commit, naming the decoder crate and its licence.**

### Task 9: Calls

**Files:**
- Modify: `crates/brain-whatsapp/src/lines.rs`, `crates/brain-index/src/whatsapp.rs`, `crates/brain/src/whatsapp/render.rs`; tests in `crates/brain-whatsapp/tests/it/{client,gate,lines}.rs` and `crates/brain/src/whatsapp/render/tests.rs`

- [ ] **Step 1: Write the failing tests**: `incoming_call_is_a_log_line_with_duration_when_known`, `a_call_nobody_answered_is_a_line_that_does_not_say_missed`, `a_call_offered_while_brain_was_away_is_no_line`, `call_events_fire_with_voip_off_on_the_harness`, `calls_never_send_accept_or_media_stanzas` (the allowlist test over a call session), `a_call_that_names_a_held_address_anywhere_is_no_line`.
- [ ] **Step 2: Run them to see them fail.**
Calls come from `IncomingCall` actions keyed on call id. With call control, which is off, left out, `MissedCall` is told only for an offer replayed offline and `CallEndedElsewhere` never; neither makes a line (spec rulings).

- [ ] **Step 3: Map the offer of `IncomingCall` to a line and the length a `terminate` says onto it; no duration, "missed" or "answered" is invented, and `MissedCall` makes no line. A hold of anyone the offer names keeps the call out.**
- [ ] **Step 4: Run to pass.**
- [ ] **Step 5: Commit.**

### Task 10: Recall, docs and hand-offs

**Files:**
- Modify: `ARCHITECTURE.md`, `README.md`, `docs/usage.md`, `plugin/SKILL.md`, `NOTICE`
- Create: `crates/brain/tests/it/whatsapp_recall.rs`

- [ ] **Step 1: Write the failing tests** in `whatsapp_recall.rs`, over fixture notes through the real index: a day note, an edited line, a voice note and a group are found by their words; a deleted line's words are not found.
- [ ] **Step 2: Run to see them fail.**
`SECURITY.md` and the README's network line change too; NOTICE carries MIT, BSD-3-Clause and Apache-2.0; the README avoids the words its own rules ban.

- [ ] **Step 3: Write the docs: README says only what the release does and the ban risk in the spec's words, and each `## Limits` bullet names a test. SendMessage the chief the two Handoffs.**
- [ ] **Step 4: Run the full suite (`scripts/test.sh`) and `cargo clippy --workspace -- -D warnings`; expected PASS.**
- [ ] **Step 5: Commit.**

### Task 11: The first live link (waits for Robin; never part of an omit run)

- [ ] **Step 1: Stop and ask the chief for Robin's go and the spare number and phone.** Link nothing without it. The main number only when Robin says so after the spare has run a week with no warning.
- [ ] **Step 2: With the go, run each Live check item and ledger it as `Live check: <item>: <what was seen>`.**
- [ ] **Step 3: Fix what the live run shows, each with a regression test that fails on the old code; final review per `~/.claude-bot/templates/final-review-vision.md`; report.**
