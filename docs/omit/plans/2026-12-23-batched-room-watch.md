# Batched room watch Implementation Plan

> **For agentic workers:** Execute this plan task by task with omit:executing-plans. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A room watch and a session's listener wake their reader only for posts that need it, in batches.

**Architecture:** One verdict per post per reader, read from what brain already has (the `For a, b:` address line, the post kind, the post's time). The watch gets a gate: until something is due it prints nothing, so nothing is marked seen and nothing is held in memory or on disk. `brain room watch` and `brain listen` share `room_watch::hear`, so both get the gate.

**Tech Stack:** Rust, `crates/brain`.

**Spec:** none. The measured design is the wake design of 22 Dec (shell waiters live for three readers: 239 to 55 wakes an hour over one hour).

## Container check

The posts, rooms, seen sets and watch loop stay as they are. The waste is that every post wakes every watcher, so the change is in when the watch emits. Two existing answers were checked first: separate rooms (lanes already have their own and still wake on every post in them), and `watch --kind` (it cannot batch, and it marks what it passes over as seen, so those posts are never shown). No new store, service, daemon or file.

## Vision

Serves 2 (never in the way: a session is woken only when a post is useful to it) and 3 (no commands: `room_join` takes `batch`). Bends none.

## Global Constraints

- Without `batch`, a watch and a listener behave as today.
  Guard: test: `without_batch_every_post_prints_at_once`
- A post is marked seen only when printed or passed over by `--ignore` or `--kind`; a gated post stays unseen.
  Guard: test: `a_gated_post_stays_unseen_and_prints_with_the_next_batch`
- Who a post is copied to and who owes it a read do not change: `asks::addressees` is not edited.
  Guard: the branch changes no existing test in `asks.rs`, `slips.rs` or `tests/it/room.rs`.
- A post that raises an unread ask at two hours is due to its reader within one hour.
  Guard: test: `every_addressee_is_due_within_the_ask_hold`
- A listener from the last release reading a follows file with `batch` still delivers, unbatched.
  Guard: live run of the released binary's listener over such a file, ledgered in Task 3.
- No new dependency.
  Guard: the branch names `Cargo.toml` in no task.

Codebase care:
- layering: `ARCHITECTURE.md`; rules: `CODING_STANDARDS.md`.
- patterns: address parsing only in `asks`; what a watch prints is decided once, in `room_watch::hear`; a post's time is `room::posted_at(file)`; test clocks are `--now` and `test_ms`.
- invariants: a post is never lost, at least once delivery (T1, T2); the newest watch under a name wins (T1).
- registry: config or state change safe under the last release (T3).
- docs: `docs/rooms.md` (T1, T3).

## Review Focus

- A due post behind more than `room::PAGE` held posts still wakes (T1).
- A restarted watch measures the window from the post's time, not from its own start (T1).
- Under `--named`, `--peek` or a lost mark, a post the pass would not print never makes anything due (T1).
- A post still being written is not due until it has settled (T1).
- A hand-written post with no frontmatter is held and printed like any other (T1).

## Second executor

none

## Not Built

- `--to` and `--cc` post fields: the address line already carries both, and two sources would drift.
- De-duplicating a post and its copy: a watch on both rooms reads both, so brain copies nothing there; only a reply copied to its asker can show twice to a watch on both, which costs a few lines.
- Fleet holds (PR results, handoff notices, alarms by text, relayed typed lines): those senders post `--kind status` or `--kind red`; brain reads no tool's wording.
- Batching in the Antigravity hook path: it delivers at a step, and at most gives a finishing turn one more; `room_join` says posts are not batched there.
- "For <the person>" waking one reader at once: a sender posts `--kind person` or `red`.
- The job guard's wait line: it lives in the plugin in another repository.
- A settable ask hold: 60 minutes until a day of use says otherwise.

## Live check

- [after merge: room tools] a Claude Code session that joins with `batch_minutes: 5` is woken once by two posts five minutes apart or less.

## Handoffs

- fleet tooling: after the release, `pr watch`, `signing` and `disk guard` post with `--kind`.
- room tools: after the release, the job guard's wait line in the plugin names the batched wait.

## Library contract

none

---

### Task 1: the verdict and the gate on `brain room watch`

One commit: the verdict has no caller without the gate, and the pre-commit clippy fails on dead code.

**Files:**
- Create: `crates/brain/src/wake.rs`
- Modify: `crates/brain/src/asks.rs`, `crates/brain/src/main.rs`, `crates/brain/src/room.rs`, `crates/brain/src/room_watch.rs`, `crates/brain/src/push.rs` (the one `room_watch::Follow` it builds, `batch: None`), `crates/brain/src/cli.rs`, `docs/rooms.md`
- Test: `crates/brain/tests/it/room_watch.rs`

**Interfaces:**
- Produces:
  - `asks::address(body: &str, me: &str) -> (Vec<String>, Vec<String>)`: (to, cc). It splits `addressees` at the first part that is `cc` or starts `cc ` or `copy to `; `cc` holds that part without its marker and all after it. `addressees` is unchanged.
  - `wake::Batch { pub window: SignedDuration, pub red_from: Vec<String> }`
  - `wake::due_at(p: &room::Post, room: &str, reader: &str, batch: &Batch) -> Option<Timestamp>`: when this post alone makes the reader's watch print; `None` never. `Timestamp::MIN` is at once.
  - `wake::ASK_HOLD: SignedDuration` = 60 minutes.
  - CLI: `--batch <SECONDS>` (1 to 3600) and `--red-from <NAME>` (repeatable, requires `--batch`; a wait passes the names its owner trusts).
  - `room_watch::Follow.batch: Option<wake::Batch>`, `room::lane_room` made `pub(crate)`.

Decision list, first match wins. "Named" means `asks::address` puts `asks::name(reader)` in `to`; "addressed" means `asks::addressees` holds it (the rule `slips::asked_of` uses, so what can raise an unread ask); "everyone" means a `to` part is `all`, `every` (what `asks::name` leaves of "every lane") or `everyone`, or starts `all ` or `every `. "FYI" is matched in capitals. Names are compared as `asks::name` reads them, the `red_from` names and a `cc` part after its marker included.

| row | post | result |
|---|---|---|
| 1 | cannot be read (only once `settled`), or no time in its file name | at once |
| 2 | kind `person` | at once |
| 3 | kind `red`, and `red_from` is empty or holds `asks::name(author)` | at once |
| 4 | a slip whose body names the reader, as `keep` reads it | posted + window |
| 5 | kind `status` or first line starts `FYI`, and addressed | posted + `ASK_HOLD` |
| 6 | kind `status` or `FYI`, not addressed | never |
| 7 | named, or everyone | posted + window |
| 8 | addressed but not named (the reader is in `cc` by a form `addressees` counts) | posted + `ASK_HOLD` |
| 9 | in `cc` | never |
| 10 | no `For` line, in any watched room | posted + window |
| 11 | in the reader's own room (`room::lane_room`), naming others | posted + `ASK_HOLD` |
| 12 | anything else | never |

A `red` from a sender `red_from` does not hold falls through to rows 4 to 12 as an ask.

Only rows 6, 9 and 12 never wake: a status or FYI post not for the reader, a cc, and a post for others in a shared room. That is the ruling on the live waiters; each is printed with the next batch and stays unseen until then.

The gate, inside `hear`: a follow with a batch is read on every pass, whichever room changed, and all its unseen posts are read (give `room::page_of` a limit; no second reader of the folder). The pass builds its lines exactly as today (settled, `keep`, own, ignored, peeked, mark still ours). Own and ignored posts are marked seen as today. If no line that would be printed has `due_at` at or before `clock.now()`, on any batched follow, those follows print and mark nothing else, and the loop's sleep also ends at the earliest `due_at`. If one does, every such line is printed, in all batched follows, and marked. The liveness stamp is written either way. A follow without a batch is never gated.

- [ ] **Step 1: Write the failing tests.** In `asks.rs`: `address_splits_off_cc` (and `addressees` of the same body is unchanged; `"For ana, cc the bo, carol: x"` gives `(["ana"], ["bo", "carol"])`; `copy to bo` likewise; `"For copy desk: x"` names `copy desk`). In `wake.rs`: one test per row, `row_1` to `row_12` ("For every lane: x" is a `row_7` input), `an_untrusted_red_is_an_ordinary_ask`, `a_suffixed_reader_is_named`, and `every_addressee_is_due_within_the_ask_hold` (over each kind and each address form, `addressees` holding the reader implies `due_at <= posted + ASK_HOLD`). In `tests/it/room_watch.rs`, posting with no `--now` so posts are new, each gated test first asserting silence for 4 s:
  - `without_batch_every_post_prints_at_once`
  - `a_gated_post_stays_unseen_and_prints_with_the_next_batch`: a `status` post under `--batch 600`; silent; `once(h, &[.., "--peek"])` without batch still gets it; then a `red` post; both print.
  - `the_window_batches_two_posts_into_one_wake`: `--once`, two posts 1 s apart under `--batch 10`, silent for 4 s after the second, then both before exit.
  - `a_red_post_goes_through_at_once` (`--batch 600`)
  - `a_restarted_watch_counts_the_window_from_the_post`: a post file named one hour ago with `put`; a fresh `--batch 600` watch prints it at once.
  - `a_half_written_post_is_not_due_until_it_settles`: an unparsable file beside a held status post; nothing within 1 s, both after it settles.
  - `a_batched_watch_that_lost_its_mark_prints_nothing`: a newer watch takes the name, then a `red` post; the older one exits and prints nothing.
  - `a_due_post_behind_a_full_page_of_held_ones_wakes`: 51 status posts, then one red.
  - `a_post_a_named_batched_watch_would_not_print_wakes_nothing`, the same under `--peek` after one print, and for an empty post.
  - `a_due_post_in_one_room_prints_the_held_ones_of_another`
  - `a_post_with_no_frontmatter_is_batched`
- [ ] **Step 2: Run** `scripts/test.sh -p brain`. Expected: FAIL to compile, `asks::address` not found.
- [ ] **Step 3: Implement**; the gate's arithmetic (earliest due, open or shut) lives in `wake.rs`. `docs/rooms.md` gets the table in prose.
- [ ] **Step 4: Run** `scripts/test.sh -p brain` and `cargo clippy --all-targets -- -D warnings`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rooms): a batched watch wakes only for posts that need its reader`

### Task 2: `room_post` takes a kind

**Files:**
- Modify: `crates/brain/src/mcp.rs`, `docs/rooms.md`
- Test: `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Produces: `RoomPostArgs.kind: Option<String>` (`status`, `ask`, `red`, `person`; anything else refused), passed to the post and to a held post as the CLI's `--kind` is.

- [ ] **Step 1: Write the failing test** `a_post_from_the_tool_carries_its_kind` (`brain room new` shows `[red]`; `kind: "loud"` is refused and nothing is written).
- [ ] **Step 2: Run** `scripts/test.sh -p brain -E 'test(/carries_its_kind/)'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rooms): room_post takes what a post is for`

### Task 3: the listener and `room_join`

**Files:**
- Modify: `crates/brain/src/push.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/room_watch.rs` (the code that destructures `push::Follow`), `docs/rooms.md`
- Test: `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Produces: `RoomJoinArgs.batch_minutes: Option<u32>` (1 to 60; refused outside, with nothing written), `push::Follow::Room.batch_minutes: Option<u32>` (serde default, left out when none; the listener makes it a `wake::Batch` with no `red_from`), and `watch_command(name, reader, named, batch_minutes)` adding `--batch <seconds>`.
- A join with a batch still returns everything new in its reply, and the reply and tool description say posts arrive in batches, not each as it lands. On the Antigravity hook path the reply says posts are not batched there.

- [ ] **Step 1: Write the failing tests** `a_listener_holds_a_status_post_until_one_is_due`, `a_listener_counts_the_batch_in_minutes` (`batch_minutes: 1`, an ordinary ask, silent for 5 s), `the_command_a_join_gives_carries_the_batch_in_seconds`, `a_join_refuses_a_batch_of_none_or_too_long`.
- [ ] **Step 2: Run** `scripts/test.sh -p brain -E 'test(/listener_holds|join_gives|batch_in_seconds|batch_of_none/)'`. Expected: FAIL.
- [ ] **Step 3: Implement**, and say in `docs/rooms.md` that `room_join` takes `batch_minutes`, that a listener from an earlier release delivers unbatched, and that an earlier server rewriting the follows file drops the batch.
- [ ] **Step 4: Run** `scripts/test.sh` and `cargo clippy --all-targets -- -D warnings`; then run the released binary's `listen` over a follows file holding `batch_minutes` and ledger that it delivers. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rooms): room_join takes a batch, and the listener honours it`
