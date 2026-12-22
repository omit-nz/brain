# Batched room watch Implementation Plan

> **For agentic workers:** Execute this plan task by task with omit:executing-plans. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A room watch and a session's listener wake their reader only for posts that need it, in batches.

**Architecture:** One verdict per post per reader, read from what brain already has (the `For a, b:` address line, the post kind, the post's time). The watch gets a gate: until something is due it prints nothing, so nothing is marked seen and nothing is held in memory or on disk. `brain room watch` and `brain listen` share `room_watch::hear`, so both get the gate.

**Tech Stack:** Rust, `crates/brain`.

**Spec:** none. The measured design is the wake design of 22 Dec (shell waiters live for three readers: 239 to 55 wakes an hour over one hour).

## Container check

The posts, rooms, seen sets and watch loop stay as they are. The waste is that every post wakes every watcher, so the change is in when the watch emits. No new store, service, daemon, post field or file.

## Vision

Serves 2 (never in the way: a session is woken only when a post is useful to it) and 3 (no commands: `room_join` takes `batch`). Bends none.

## Global Constraints

- Without `batch`, a watch and a listener behave as today, except that one post copied into two watched rooms is printed once.
  Guard: test: `without_batch_every_post_prints_at_once`
- A post is marked seen only when printed or passed over; a gated post stays unseen.
  Guard: test: `a_gated_post_stays_unseen_and_prints_with_the_next_batch`
- A listener from the last release reading a follows file with `batch` still delivers, unbatched.
  Guard: test: `a_follow_with_fields_it_does_not_know_still_reads`
- No new dependency.
  Guard: the branch names `Cargo.toml` in no task.

Codebase care:
- layering: `ARCHITECTURE.md`; rules: `CODING_STANDARDS.md`.
- patterns: address parsing only in `asks` (`asks::addressees`); posts are read by `room::peek_new` and `room::read_new_stamped`; a post's time is `room::posted_at(file)`; test clocks are `--now` and `test_ms`.
- invariants: a post is never lost, at least once delivery (T2, T3); the newest watch under a name wins (T2).
- registry: config or state change safe under the last release (T3).
- docs: `docs/rooms.md` (T2, T3).

## Review Focus

- A due post behind more than `room::PAGE` held posts still wakes (T2).
- A restarted watch measures the window from the post's time, not from its own start (T2).
- A reader named with a session suffix is still addressed (T1).
- A post that cannot be read is named at once, never held (T1).
- A held post is printed by the next batch even when `--named` is not given (T2).

## Second executor

none

## Not Built

- `--to` and `--cc` post fields: the address line already carries both, and two sources would drift.
- Fleet holds (PR results, handoff notices, alarms by text, relayed typed lines): those senders post `--kind status` or `--kind red`; brain reads no tool's wording.
- "For <the person>" waking one reader at once: a sender posts `--kind person` or `red`.
- The job guard's wait line: it lives in the plugin in another repository.
- A settable ask hold: 60 minutes until a day of use says otherwise.

## Live check

- [after merge: room tools] a Claude Code session that joins with `batch: 5` is woken once by two posts five minutes apart or less.

## Handoffs

- fleet tooling: after the release, `pr watch`, `signing` and `disk guard` post with `--kind`.

## Library contract

none

---

### Task 1: the verdict

**Files:**
- Modify: `crates/brain/src/asks.rs`
- Create: `crates/brain/src/wake.rs`
- Modify: `crates/brain/src/main.rs`

**Interfaces:**
- Produces:
  - `asks::addressees(body, me)` stops at the first list part that is `cc` or starts `cc ` or `copy `; that part and all after it name nobody.
  - `wake::Batch { pub window: SignedDuration, pub red_from: Vec<String> }`
  - `wake::due_at(p: &room::Post, room: &str, reader: &str, batch: &Batch) -> Option<Timestamp>`: when this post alone may wake the reader; `None` never. `Some(Timestamp::MIN)` is at once.
  - `wake::ASK_HOLD: SignedDuration` = 60 minutes.

Decision list, first match wins:

| row | post | result |
|---|---|---|
| 1 | cannot be read | at once |
| 2 | kind `person` | at once |
| 3 | kind `red`, and `red_from` is empty or holds `asks::name(author)` | at once |
| 4 | kind `status`, or first line starts `FYI` | never |
| 5 | a slip naming the reader | posted + window |
| 6 | addressees hold `asks::name(reader)` | posted + window |
| 7 | the first line is a `For` line naming the reader only after `cc` or `copy` | never |
| 8 | no addressees, and `room` is the reader's own (`lane-` and its name, spaces as dashes) | posted + window |
| 9 | addressees name others, and `room` is the reader's own | posted + `ASK_HOLD` |
| 10 | anything else | never |

A group word ("every lane") is an addressee no reader has, so rows 9 and 10 take it; row 8 does not. A post with no time in its file name is at once.

- [ ] **Step 1: Write the failing tests** in `asks.rs` (`cc_names_nobody`: `addressees("For ana, cc bo, carol: x", "") == ["ana"]`, same for `copy bo`) and in `wake.rs`, one test per row named `row_1_unreadable_is_at_once` through `row_10_others_in_a_shared_room_never`, plus `a_suffixed_reader_is_addressed` (`ana [c4e2a9]`, "For ana: x", row 6).
- [ ] **Step 2: Run** `scripts/test.sh -p brain -E 'test(/row_|cc_names|suffixed_reader/)'`. Expected: FAIL, `wake` not found.
- [ ] **Step 3: Implement** both. Make `room::lane_room` `pub(crate)` for row 8.
- [ ] **Step 4: Run** the same command and `scripts/test.sh -p brain -E 'test(/asks|slip/)'`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rooms): one wake verdict per post per reader, and cc names nobody`

### Task 2: the gate on `brain room watch`

**Files:**
- Modify: `crates/brain/src/room.rs`, `crates/brain/src/room_watch.rs`, `crates/brain/src/cli.rs`, `docs/rooms.md`
- Test: `crates/brain/tests/it/room_watch.rs`

**Interfaces:**
- Consumes: `wake::Batch`, `wake::due_at`.
- Produces:
  - CLI: `--batch <SECONDS>` and `--red-from <NAME>` (repeatable, requires `--batch`).
  - `room_watch::Follow.batch: Option<wake::Batch>`.
  - `room::unseen(vault, data, room, reader) -> anyhow::Result<Vec<Post>>`: every unseen post, no page limit, no trace.

Gate, per wake of the loop: over every follow that has a batch, take `unseen`, leave out own and ignored posts, and find the earliest `due_at`. If it is at or before `clock.now()`, the pass reads as today, so every unseen post of every follow is printed. If not, those follows read with a `wanted` that takes only own posts, so the liveness stamp is still written, and the loop's sleep also ends at the earliest due time. A follow without a batch is never gated. Across one pass a post whose `copy_of` or `id` was already printed is marked seen unprinted.

- [ ] **Step 1: Write the failing tests** with `Watch::start` and real seconds:
  - `without_batch_every_post_prints_at_once`
  - `a_gated_post_stays_unseen_and_prints_with_the_next_batch`: `--batch 3 --room lane-ana --as ana`; a `status` post; nothing within 6 s and `new_titles` under `--peek` still has it; then "For ana: go"; both print in one batch.
  - `the_window_batches_two_posts_into_one_wake`: `--once --batch 3`, two posts 1 s apart, both lines before exit.
  - `a_red_post_goes_through_at_once`: `--batch 600`.
  - `an_untrusted_red_waits_the_window`: `--batch 600 --red-from chief`.
  - `a_restarted_watch_counts_the_window_from_the_post`: a post file named one hour ago; `--batch 600` prints at once.
  - `a_due_post_behind_a_full_page_of_held_ones_wakes`: 51 status posts, then one red.
  - `one_post_in_two_watched_rooms_prints_once`
- [ ] **Step 2: Run** `scripts/test.sh -p brain -E 'test(/batch|gated|window|red_|restarted_watch|full_page_of_held|two_watched/)'`. Expected: FAIL, unknown argument `--batch`.
- [ ] **Step 3: Implement** the gate in `room_watch::hear`, the flags, and a `docs/rooms.md` section holding Task 1's table in prose.
- [ ] **Step 4: Run** `scripts/test.sh -p brain`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rooms): a batched watch wakes only for posts that need its reader`

### Task 3: the listener and `room_join`

**Files:**
- Modify: `crates/brain/src/push.rs`, `crates/brain/src/mcp.rs`, `docs/rooms.md`
- Test: `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Produces: `RoomJoinArgs.batch: Option<u32>` (minutes, 1 to 60; refused outside), `push::Follow::Room.batch: Option<u32>` (serde default, left out when none), and `watch_command(name, reader, named, batch)` adding `--batch <seconds>`.
- A join with `batch` still returns everything new in its reply, as today.

- [ ] **Step 1: Write the failing tests** `a_listener_holds_a_status_post_until_one_is_due`, `the_command_a_join_gives_carries_the_batch`, `a_join_refuses_a_batch_of_none_or_too_long`, and in `push.rs` `a_follow_with_fields_it_does_not_know_still_reads`.
- [ ] **Step 2: Run** `scripts/test.sh -p brain -E 'test(/listener_holds|join_gives|batch_of_none|does_not_know/)'`. Expected: FAIL.
- [ ] **Step 3: Implement**, and say in `docs/rooms.md` that `room_join` takes `batch`, and that a listener from an earlier release delivers unbatched.
- [ ] **Step 4: Run** `scripts/test.sh` and `cargo clippy --all-targets -- -D warnings`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rooms): room_join takes a batch, and the listener honours it`
