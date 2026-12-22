# Brain work graph, phase 1a Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `brain work open --owner <person>` answers what is open with a person from current rows, nodes close on events, and a replaced plan in a room shows as overtaken.

**Architecture:** Six tasks, each one branch and one PR. T1, T2 and T3 touch different code and build side by side in separate sessions; they share only two additive files (`crates/brain-repo-rules/tests/rules.rs`, `Cargo.lock`) in different hunks, and whichever merges second resolves the trivial conflict. T1 (`room post --replaces`) needs neither the write door nor the tables. T2 builds the write door to PR 369's Q6 text as a generic log, version check and transaction around a per-kind applier. T3 creates the `brain_work/` tables, their namespace registration and read queries. T4 (verbs and the applier), T5 (CLI and follow-up posts) and T6 (room-post clearing, read tool, acceptance test) follow in order.

**Tech Stack:** Rust workspace (`rusqlite`, `uuid`, `serde_json`, already in `Cargo.lock`), SQLite in `brain.db`, `cargo nextest`.

**Spec:** `docs/omit/specs/2026-12-21-brain-work-graph-design.md`

## Container check

The spec's `## Container check` stands: a namespace in the existing `brain.db`, rules stay notes, health and "what is open" computed on read, no cache, no new file. This plan adds no filter or layer beyond it; `work_clears` is a table in that namespace and the clearing runs on the daemon's 30 second scheduled-post tick, beside the loop.

## Global Constraints

Codebase care applies to every task. Values below are the spec's, by line.

- Invariants are SQL CHECKs on `work_nodes`, not code paths (spec:128-135). Guard: test: `locked_without_owner_is_refused_by_the_database`, added in T3.
- Every write is `UPDATE ... WHERE id = ? AND version = ?`; zero rows changed refuses with the node as it is (spec:177); storing a follow-up post id is the one write that bumps no version (spec:231). Every version checked is the caller's or one read inside the write's own transaction. Guard: test: `stale_version_write_is_refused_with_current_row`, added in T4.
- A post clears a node only when room, author, time (whole seconds, after `since`) and `work:<node id>` in its text all match (spec:239). Guard: test: `post_naming_another_node_clears_nothing`, added in T6.
- No write leaves an open node with a path of edges to a `done` node, or a `blocked` node on a `done` blocker (spec:175). Guard: test: `done_with_an_open_node_leading_in_is_refused`, added in T4.
- `extensions` is never read by the core (spec:179). Guard: test: `no_core_code_reads_extensions`, added in T3.
- The words `repo`, `branch`, `pr`, `merge`, `deploy`, `commit` do not appear in `crates/brain-work/` schemas, enums or views (spec:179). Guard: test: `work_core_has_no_software_vocabulary`, added in T3, in `crates/brain-repo-rules`, with a planted-word case so it cannot pass on an empty scan.
- Public repo: no client names or figures in code, tests or fixtures; people in tests are made up. Guard: the repo's existing public-word check on the PR.

**Codebase care**
- Layering doc: `docs/rooms.md` for room posts; the CRM design spec of 7 December is not on main, read it with `git show pr369:<its path>` (Q6, Q7).
- Pattern: typed truth crate beside the notes, `crates/brain-hours/migrations/brain_hours/0001_hours_truth.sql`; writes in `BEGIN IMMEDIATE` as `crates/brain-index/src/store.rs:323`; one-shot held post in `crates/brain/src/scheduled.rs`.
- Invariant: only `crates/brain-work/src/applier.rs`, called from the door's transaction, writes `work_*` tables. Rule: a repo test in the shape of `only_the_daemon_grants_a_share` (`rules.rs:984`) holds every `INSERT`, `UPDATE`, `DELETE` on them and on `ruling_links` to that one file, and plants a string in a fixture inside the test to prove it fires. Prevents a second write path that skips the version check. Binds: T2, T3, T4, T5, T6.
- Registry classes: none of `CODING_STANDARDS.md` is bound beyond its general test rules; the implementer reads it.
- Docs that move: `docs/rooms.md` (the `--replaces` flag), a `docs/work.md` page (new, T4), `docs/commands.md`.

## Review Focus

- An answer to a decision releases the node it blocked and never marks that node done; no row survives on a node that is not `locked` or `active` (T4, T6).
- A post by the right author that names no node, or a node other than the waiting one, must not close it (T6).
- A reviewer who owes two nodes in one room: clearing one leaves the other open (T6).
- A `queued` node an event tries to close is refused with its state named and the sweep goes on to the next node (T4, T6).
- A plan replaced twice: the first is overtaken by the second's chain, `room read` shows both marked, none dropped (T1).
- `room read` over a room with no `supersedes` anywhere returns exactly what it returned before the change (T1; principle 7).

## Three misses this plan must name

Each is a thing open, past or near its date, that nobody is moving. Names made up in tests.

- **Work sent to another session with a due time and nobody watching.** 1a catches it when the send is a node with `target_date` and an owner: `work open` marks it `past its date` (a plain compare of `target_date` with `now_ms`, no forecast) and shows how long since it last moved. Nobody has to look first only from 1b, whose At risk flip posts the interrupt. Until 1b the event that would have caught it is the sender's own `work block` on that node, naming a node for the awaited result, with a follow-up time whose held post wakes the sender.
- **Work given to an agent that was out of quota.** 1a does not catch it. The event is "out of quota", and it belongs to whatever tracks agent quota, which would mark that agent's nodes `blocked` with class `tooling_access` through `work block`; 1a stores the class and `work open` shows it, 1b adds "waiting on tooling" to the root cause. Handoff below.
- **Many approvals waiting on a person with nothing saying so.** 1a catches it when each approval is a decision node owned by that person: `work open --owner <person>` sorts oldest-moved first and prints `N open, oldest last moved <date>` on its first line. An adapter that creates a decision node when an approval is raised, and closes it with `work done --evidence adapter:...` when it is answered, is the missing piece. Handoff below.

## Second executor

none

## Not Built

- Health, the view, tiers, the intake classifier: phases 1b to 3 of the spec.
- Guarded verbs and requests: Phase 2 (PR 369's Q7).
- A separate `work list` of all nodes: `work open` and `work show` cover phase 1a; `list` follows with the view.
- An adapter for merges and file changes: those events reach the graph by `work done --evidence adapter:<name>:<ref>` calls until the push slice lands.
- The outbox, requests and approver from PR 369: not part of the door slice (spec:90).

## Live check

none

## Handoffs

- To the CRM spec (PR 369): the door is `records::write` with a per-kind applier, its CRM caller is a thin one, and `record_kind` takes `work`. 369 has no plan yet, so naming this API there keeps two doors from being built. If 369 has not taken it when T2 starts, T2 builds the door.
- To whatever tracks agent quota: raise `work block --class tooling_access` on an agent's nodes when it runs out, after T5 merges.
- To the adapters: make a decision node per approval raised and close it with `adapter:` evidence when answered, after T5 merges.
- To the push slice: write the `adapter:<name>:<ref>` evidence prefix when it calls `work done`, after T5 merges.
- To the final reviewer: the search regression gate (`scripts/eval-search.py`, private cases, Mac only, `docs/release.md:38`) runs on T1's branch before merge; a cloud session cannot run it.

## Library contract

none

---

## Order and what sets each date

T1, T2, T3 start together in separate sessions; T4 starts when T1, T2 and T3 are merged (T1 changes `scheduled::Ask`, which T5 uses); T5 when T4 is; T6 when T5 is. Each is one branch, pushed as a draft. Migration numbers are the next free on the executing branch (the next `store` one on this branch is `0007`), taken after any merge the plan names.

### Task 1: `room post --replaces` and the overtaken mark in `room read`

**Files:**
- Modify: `crates/brain/src/room.rs` (`post`, `read_post`, `Message`), `crates/brain/src/cli.rs:409-430` and `post_lines` (`cli.rs:1625`, `1740`), `crates/brain/src/scheduled.rs` (`Ask`, `Held`), `crates/brain/src/mcp.rs` (`room_post`, `room_read` at `1634`, `fence_post` at `381`), callers of `room::post` (`asks.rs:447`, `slips.rs:562`), `crates/brain-index/src/recent.rs` and `lib.rs` (expose `overtakers` and the `Named` it takes, fields included: both are crate-private inside a private module), `docs/rooms.md`, `docs/commands.md`
- Test: `crates/brain/tests/it/` (the room tests)

**Interfaces:**
- Produces: `brain room post ... --replaces <post uuid>`; MCP `room_post` takes optional `replaces`; the post writes `supersedes: <that uuid>` in its frontmatter; `room post` and the MCP reply print the new post's frontmatter uuid (not its file stem: an addressee copy has the same time and title and so the same stem in another room, and `recent::declarations` links a stem only when exactly one note answers, `recent.rs:222-228`). `Held.replaces: Option<String>` with `#[serde(default)]` so a held file written before this change still parses.
- Consumes: `recent::overtakers` over the posts `room read` lists (one implementation of "overtaken", not two); the mark stands only when the view holds both notes (`recent.rs:264`).

- [ ] **Step 1: Write the failing tests** in the room tests: `room::replaced_plan_is_shown_overtaken_in_room_read` (A, then B with `--replaces <A uuid>`; `room read` marks A overtaken and names B; the marker text is `overtaken by <uuid>`), `room::replaced_twice_marks_both_older`, `scheduled::held_post_keeps_replaces_and_old_held_file_still_parses`, `room::addressee_copies_carry_supersedes`, `room::replacing_a_post_that_has_a_copy_still_marks_the_original`. Controls that pass before and after, not claimed red: `room::room_read_without_supersedes_is_unchanged` (golden bytes over a room of ordinary posts), `room::search_with_rooms_shows_overtaken_post`, and `room::search_without_supersedes_unchanged` (committed, replaces the private search gate for cloud).
- [ ] **Step 2: Run them.** `cargo nextest run -p brain -E 'test(/replaced|replaces|supersedes|overtaken/)'` expects the five named tests FAIL and the controls PASS.
- [ ] **Step 3: Implement** `room::post(..., replaces: Option<&str>)` writing the key and printing the uuid; `scheduled` stores `replaces`; `room read` reads `supersedes` from the posts it lists and marks via `recent::overtakers`. A copy of the old post is marked only by a rule added to `declarations` that follows `copy_of`; this task does not add it, and `docs/rooms.md` says a copy of the old post stays unmarked.
- [ ] **Step 4: Run `cargo nextest run -p brain`; expect PASS.** The Mac search gate is a handoff to the final reviewer.
- [ ] **Step 5: Commit** `feat: a room post can replace an earlier one and room read marks it overtaken`.

### Task 2: the write door, to PR 369's Q6

**Files:**
- Create: `crates/brain-index/migrations/store/NNNN_batches.sql`, `crates/brain-index/src/records.rs`
- Modify: `crates/brain-index/src/store.rs:98-125` (register the migration after line 124), `crates/brain-index/src/lib.rs`, `crates/brain-repo-rules/tests/rules.rs` (the new rule only; the `store` dir is already in `BRAIN_DB_MIGRATIONS`)
- Create: `crates/brain-index/tests/it/records.rs` (beside `fold.rs`)

**Interfaces:**
- Produces: the door is the log, the version check and the transaction; it never touches a record table itself. `trait Applier { fn current(&self, tx: &Transaction, record: &str) -> Result<Option<RecordState>, WriteError>; fn apply(&mut self, tx: &Transaction, batch: &Batch, change: &Change) -> Result<(), WriteError>; fn check(&self, tx: &Transaction) -> Result<(), WriteError>; fn invert(&self, change: &Change) -> Change; }` supplied per `record_kind` by the crate that owns the table (`brain-index` cannot depend on `brain-work`, `tests/it/fold.rs:23`). `records::write(conn: &mut Connection, applier: &mut dyn Applier, writer: Writer, label: &str, changes: impl FnOnce(&Transaction) -> Result<Vec<Change>, WriteError>) -> Result<BatchId, WriteError>`, where `changes` runs inside the write's transaction, so what it reads cannot move before it is written; `records::undo(conn, applier: &mut dyn Applier, batch: &BatchId, by: Writer) -> Result<BatchId, WriteError>`. `Batch { id: BatchId, undoes: Option<BatchId> }`. `Writer { Person, Agent(String), Bridge(String), Import, Daemon }`; `BatchId(String)` a uuid v7. `RecordState { version: i64, body: String }`; `Change { record_kind, record, verb, expect_version: Option<i64>, before: Option<String>, after: Option<String> }`. `WriteError::{Stale { record, current: Option<RecordState> }, LaterBatchTouched { record }, Refused(String), Failed(anyhow::Error)}`. A change is accepted only when `expect_version` equals the version `current` returns, `None` meaning no such record, so only a create goes without one. `apply` leaves the record one version higher, an inverse too: a version is never restored. Tables `batches` and `changes` exactly as 369 Q6 names them.
- Consumes: nothing from earlier tasks.

- [ ] **Step 1: Write the failing tests** against a fixture table `fixture_records(id, version, body)` and a fixture applier in the test file: `write_makes_one_batch_with_its_changes`, `stale_expect_version_is_refused_and_writes_nothing` (zero rows in `batches`), `undo_writes_inverse_batch_in_reverse_order`, `undo_is_refused_when_a_later_batch_touched_the_record`, `two_connections_racing_one_record_give_one_winner`, `agent_may_undo_only_its_own_batch`, `person_may_undo_any_batch`, `two_changes_to_one_record_are_checked_in_turn`, `a_two_change_batch_undoes`, `no_expect_version_on_an_existing_record_is_refused`, `apply_is_told_its_batch_and_the_batch_undone`, `a_refusal_from_apply_or_check_writes_nothing`, and the upgrade fixture following the convention at `store/0001_store.sql:1-3`.
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain-index -E 'test(/records/)'` expects FAIL, "not found".
- [ ] **Step 3: Implement** `records.rs` in one `BEGIN IMMEDIATE` per write: build the changes; then for each in turn check its `expect_version` through `applier.current` just before its `apply` (a second change to one record names the version the first left) and log it; then call `applier.check` once, and commit only if it passes. Undo applies `invert` in reverse order as a new batch with `undoes` set, the door setting each inverse's `expect_version` to the current version just before applying it (`changes` stores none; the later-batch refusal is what protects the record). Outbox, requests and approver are not built.
- [ ] **Step 4: Add the repo rule** `only_the_work_applier_writes_work_tables` in `rules.rs`: the rule scans `crates/*/src` only (tests plant raw SQL), and the allowlist is `crates/brain-work/src/applier.rs`; the test itself plants a fixture string writing `work_nodes` from another file and asserts the rule flags it; it passes on the real tree because no `work_*` writer exists yet.
- [ ] **Step 5: Run `cargo nextest run -p brain-index -p brain-repo-rules`; expect PASS. Commit** `feat: a write door that makes batches and can undo them`.

### Task 3: `brain_work/` tables, namespace registration, read queries and the invariants

**Files:**
- Create: `crates/brain-work/Cargo.toml`, `crates/brain-work/src/lib.rs`, `crates/brain-work/src/store.rs` (`BRAIN_WORK_MIGRATIONS`, as `crates/brain-hours/src/store.rs:21`), `crates/brain-work/src/open.rs`, `crates/brain-work/migrations/brain_work/0001_work.sql`, `crates/brain-work/tests/invariants.rs`
- Modify: `Cargo.lock` (`members = ["crates/*"]` needs no edit), `crates/brain-repo-rules/tests/rules.rs` (`BRAIN_DB_MIGRATIONS` and `BRAIN_DIRS`, so `store_migrations_only_add` checks the new namespace; the `extensions` rule), `crates/brain-repo-rules/tests/source.rs` (add `"brain-work"` after `"brain-hours"` in `LAYERS`, `source.rs:12-27`)

**Interfaces:**
- `crates/brain-work/Cargo.toml` depends on `rusqlite`, `uuid`, `serde_json`, `anyhow` and `brain-index`; it reads no clock, so every caller passes `now_ms`. All stored times are milliseconds except a room post's time and `since`, which are whole seconds and are converted in the sweep. `Work::open_in` follows `Hours::open_in` (`crates/brain-hours/src/store.rs:59`) for opening the store.
- Produces: the tables of spec:100-169 with their CHECKs (SQL comments reworded so the vocabulary lint passes: no `branch`, `merge`, `repo`, `pr`, `deploy`, `commit`); `open::open_for(conn: &Connection, owner: Option<&str>, now_ms: i64) -> OpenList` (`None` is every owner) with `OpenList { nodes: Vec<OpenNode>, oldest_moved: Option<i64> }`, nodes sorted oldest-moved first, `OpenNode { id, owner, title, state, blocker_class: Option<String>, blocker_ref: String, blocker_state: Option<String>, waits_on: Option<WaitsOn { room: String, author: String }>, last_moved: i64, past_date: bool }`, where `past_date` is `target_date < now_ms`, `blocker_state` is the state of the node `blocker_ref` names, and `last_moved` is the newest `work_moves.at`, or `created_at` for a node with no move (`add` writes none); `open::show(conn, id) -> Option<NodeView>`.
- Consumes: nothing from T1 or T2; tests insert rows by raw SQL.

- [ ] **Step 1: Write the failing tests:** `locked_without_owner_is_refused_by_the_database` (and target, date), `locked_without_done_check_is_refused_by_the_database`, `active_without_done_check_is_refused`, `whitespace_done_check_is_refused`, `blocked_without_class_or_follow_up_or_ref_is_refused`, `class_left_after_leaving_blocked_is_refused`, `self_edge_is_refused`, `work_core_has_no_software_vocabulary` plus its planted-word case, `no_core_code_reads_extensions` (in `rules.rs`: every file under `crates/*/src` that is in `brain-work` or names `work_nodes` holds neither the word `extensions` nor a `SELECT *`, with a planted case; `NodeView` leaves the column out, and the first adapter-facing reader is added to the rule by name), `open_for_returns_current_open_rows_only`, `last_moved_is_newest_move`, `a_node_never_moved_reads_its_created_at`, `open_shows_a_dropped_blocker`, `open_and_show_say_who_an_armed_node_waits_on`, `open_with_no_owner_lists_every_owners_nodes`, `open_marks_a_node_past_its_target_date`, `open_sorts_oldest_moved_first_and_counts`, and the upgrade fixture.
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain-work` expects FAIL.
- [ ] **Step 3: Implement** the migration and the two queries; no writer exists in this task.
- [ ] **Step 4: Run `cargo nextest run -p brain-work -p brain-repo-rules`; expect PASS. Commit** `feat: the work graph tables, their invariants and a read of what is open`.

### Task 4: verbs and the applier

**Files:**
- Create: `crates/brain-work/src/applier.rs` (the only writer of `work_*`), `crates/brain-work/src/verbs.rs`, `crates/brain-work/tests/verbs.rs`

**Interfaces:**
- Consumes: T2's `records::{write, undo}`, `Applier`, `Change`, `Writer`, `BatchId`, `WriteError`; T3's tables and `open_for`.
- Produces: `WorkApplier` implementing `Applier` for `record_kind = "work"` (node UPDATE with `WHERE version = ?`, the `work_moves` row carrying the batch id, edges; an inverse removes the moves the undone batch wrote for its node and writes none; transition refusals are `Refused`, raised in `apply`); `verbs::{add, lock, release, start, block, unblock, wait_for, done, drop_node, link, undo}` (`release` is `locked` to `queued`) (`wait_for` is `work await`; `await` is a Rust keyword), each `(conn: &mut Connection, writer: Writer, now_ms: i64, id: &str, expect_version: i64, ...) -> Result<Outcome, WriteError>` with `Outcome { batch: BatchId, cancel_follow_ups: Vec<String> }` (`add` takes no version). Each verb builds its changes inside the door's transaction, the caller's node first with the caller's `expect_version`, so a stale caller reads `Stale` before any refusal; every other node it writes (a released node, the far end of an edge, a blocker) gets its own change with the version read there. Every change names one node and raises its version: an edge is one change on each end, and a `work_clears` row is a change on its node. `add`, `lock` and `start` take the done check, and `lock` and `start` the owner, target and target date, each kept from `add` when not given. `WorkApplier::check` holds, over the whole graph after the last change: no path of edges returns to its start (`blocks` and `serves` together); no node that is not `done` or `dropped` has a path of edges to a `done` node, through `dropped` nodes too; no `blocked` node's `blocker_ref` names a `done` node. No verb repeats these, so `done`, `link`, `undo` and the sweep are all held by it; every way out of `blocked` (`unblock`, `drop_node`, a closing blocker, an `undo`) returns the held post id to cancel and empties `follow_up_post`, and an undo back into `blocked` leaves it empty; the applier deletes a node's `work_clears` row on any move to a state other than `locked` or `active`, in that batch, so no verb does it itself; `done` also moves every node `blocked` with this node as `blocker_ref` back to `active`, in the same batch; `block` refuses a blocker that is `done` or `dropped`, and it always writes a change on the blocking node, whether it adds the `blocks` edge or keeps one already there (from `link` or an earlier block), so a `done` computed before it is stale, and undo removes only an edge its own batch added; `verbs::done(..., evidence: &str)` accepts `room:<post uuid>`, `adapter:<name>:<ref>` or `hand:<session id>` (`brain-work` checks the prefix and that something follows it; the caller supplies the id, since `crate::push` lives in the crate above) and refuses anything else, and closes a `locked` or `active` node only; `block(..., follow_up: { at_ms, room }, ...)` returns `Followup { at_ms, node, room, text }` for the caller to schedule (the room is stored only in the held post) and writes no `work_clears` row; `wait_for(..., room: &str, author: &str)` writes the row, on a `locked` or `active` node only, refuses a second one, and its inverse deletes it; `set_follow_up_post(conn, id, version, post_id)` lives in `applier.rs`, makes no batch and bumps no version (it records where the nudge is held), updates only `WHERE state = 'blocked' AND version = ?`, and on zero rows returns an error so the caller cancels the post; `Outcome` carries the node's new `version` for it. `verbs::undo` returns in `cancel_follow_ups` the post of each node it took out of `blocked`. Every id to cancel is read inside the write's own transaction, by the applier as it applies the change (it keeps them on itself, hence `&mut`), verbs and `undo` alike, so a post stored just before the write is not lost. Undo does not restore a removed `work_clears` row, so the sweep does not close an undone node again; `await` arms it anew.

- [ ] **Step 1: Write the failing tests:** `stale_version_write_is_refused_with_current_row`, `start_is_queued_to_locked_to_active_in_one_batch`, `done_from_locked_or_active_only`, `done_on_queued_or_blocked_node_is_refused_naming_its_state`, `lock_without_a_done_check_is_refused`, `done_with_an_open_node_leading_in_is_refused` (a `link`ed blocker, the edge left after `unblock`, a `serves` child, and each through a `dropped` node in between), `link_of_an_open_node_into_a_done_one_is_refused`, `undo_that_reopens_what_a_done_node_waited_on_is_refused`, `undo_that_blocks_a_node_on_a_done_blocker_is_refused`, `mixed_blocks_and_serves_cycle_is_refused`, `done_releases_each_blocked_node_against_its_own_version` (and undo restores them), `link_and_await_raise_the_node_versions`, `a_block_that_keeps_an_edge_raises_the_blocker_version`, `blocks_cycle_is_refused`, `serves_cycle_is_refused`, `block_with_node_class_must_name_an_existing_node`, `block_with_tooling_class_takes_a_reason`, `block_with_past_follow_up_is_refused`, `moves_log_matches_state_after_every_verb`, `undo_restores_node_and_removes_its_move`, `done_evidence_prefix_is_checked`, `await_writes_the_clears_row_on_locked_or_active_only`, `second_await_on_a_node_is_refused`, `every_move_out_of_locked_or_active_removes_the_clears_row`, `done_on_a_blocker_releases_the_blocked_node_to_active`, `drop_of_a_blocker_releases_nothing`, `block_on_a_closed_blocker_is_refused`, `done_computed_before_a_block_is_stale`, `leaving_blocked_returns_the_post_to_cancel`, `block_again_on_the_same_blocker`, `block_after_link`, `block_then_follow_up_then_undo_returns_the_post_to_cancel`, `follow_up_for_a_node_that_moved_is_refused`, `undo_of_an_event_close_does_not_restore_the_clears_row`, `release_returns_a_locked_node_to_queued`.
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain-work -E 'test(/verbs/)'` expects FAIL.
- [ ] **Step 3: Implement** each verb as one `records::write` with `WorkApplier`; transitions are the list at spec:175.
- [ ] **Step 4: Run `cargo nextest run -p brain-work -p brain-repo-rules`; expect PASS (the T2 rule now sees a real writer in the allowlisted file). Commit** `feat: work verbs write through the door`.

### Task 5: the CLI, registration and follow-up posts

**Files:**
- Create: `crates/brain/src/work_cmd.rs`, `docs/work.md`, `crates/brain/tests/it/work_cmd.rs`
- Modify: `crates/brain/Cargo.toml`, `crates/brain/src/main.rs` (`mod work_cmd`), `crates/brain/src/cli.rs` (one dispatch line), `crates/brain/src/daemon.rs:355` (`writer_index`), `crates/brain/src/usage.rs:437`, `docs/commands.md`

**Interfaces:**
- Consumes: T4's verbs and `Followup`; T1's `scheduled::Ask` with `replaces`; `scheduled::schedule` and `scheduled::cancel` (`scheduled.rs:455` on main).
- Produces: `brain work add|show|open|lock|release|start|block|unblock|await|done|drop|link|undo`, with `await <node> --room <room> --author <name>`, and `open` taking `--owner <name>` or `--all`; `done` with no `--evidence` sends `hand:<crate::push::session()>`, or `hand:person` when there is none; every verb cancels the posts in `cancel_follow_ups`; `block` takes `--follow-up-room <room>` and `--follow-up <time>`; after a block, `scheduled::schedule` with that room and author `brain work`, then `set_follow_up_post`, cancelling the post if that is refused; a cancel that fails because the post already fired is ignored, as the daemon ignores it; `docs/work.md` says an answer counts only when posted after `await`, and that once the blocker has been written again (`await`, `lock`, `link`) the block can no longer be undone and `unblock` is the way out; a `blocked` node is unblocked before `done`; `done` is refused while an open node leads into the node, and a moot edge is cleared by undoing the batch that added it or dropping the node it comes from.

- [ ] **Step 1: Write the failing tests:** `work_cmd::block_schedules_one_held_post_and_unblock_cancels_it`, `work_cmd::block_with_failed_schedule_leaves_node_blocked_and_lists_it`, `work_cmd::work_tables_exist_in_a_real_brain_db_after_daemon_start`, `work_cmd::open_prints_what_the_query_returns`, `work_cmd::open_all_names_each_owner`, `work_cmd::open_lists_a_node_whose_follow_up_was_not_scheduled`, `work_cmd::await_arms_a_clear_without_raw_sql`, `work_cmd::done_by_a_person_with_no_session_is_accepted`, `work_cmd::a_scheduled_block_can_be_undone_and_its_post_is_cancelled`, `work_cmd::unblock_after_the_nudge_fired_succeeds`.
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain -E 'test(/work_cmd/)'` expects FAIL.
- [ ] **Step 3: Implement** `work_cmd.rs` calling the verbs and, after commit, scheduling and recording the follow-up; register `BRAIN_WORK_MIGRATIONS` at `daemon.rs:355` and `usage.rs:437`.
- [ ] **Step 4: Run `cargo nextest run -p brain`; expect PASS. Commit** `feat: brain work commands and follow-up posts`.

### Task 6: room-post clearing, the read tool and the acceptance test

**Files:**
- Create: `crates/brain-work/src/clears.rs`, `crates/brain/tests/it/work_open.rs`
- Modify: `crates/brain/src/daemon.rs` (the 30 second scheduled-post tick, `post_scheduled`), `crates/brain/src/mcp.rs` (a `work` read tool with `open` and `show`)

**Interfaces:**
- Consumes: T4's `verbs::done`; T3's `work_clears`; `room::posts_since`.
- Produces: `trait RoomPosts { fn posts_since(&self, room: &str, since_s: i64) -> anyhow::Result<Vec<RoomPost>> }` (add `anyhow` to `brain-work`; an unreadable room is an error that is logged, never read as no answer, and an unreadable post in it is logged and skipped) with `RoomPost { uuid, author, text, at_s }`, implemented in `brain` over `room::posts_since`; `clears::sweep(conn: &mut Connection, rooms: &dyn RoomPosts, now_s: i64) -> Sweep { closes: Vec<(String, Result<Outcome, WriteError>)>, unread: Vec<(String, anyhow::Error)> }`, where `unread` names each room that could not be read, for the daemon to log. No cursor: each sweep first reads every `work_clears` row with its node's `version`, before it reads any room, and passes that version to `done`; then, for each row, it reads that room's posts after its `since` (whole seconds, the room read is `>=`, so the sweep filters `at_s > since_s` itself and a post at exactly `since` does not count), so a post synced late is still seen; a closed node has its row removed in the same batch; a refused close is blamed on its node and the sweep goes on; a refusal is logged once until that node's state changes, the sweep skips when the vault is away, and the daemon cancels the posts in each `Outcome`'s `cancel_follow_ups` (an error from cancelling a post that already fired is ignored).

- [ ] **Step 1: Write the failing tests** in `work_open.rs`, made-up names. `sam_sees_only_the_two_steps_still_open`: five `locked` steps for Sam; one of the two that stay open is started and `blocked` on a decision node the reviewer owns, which carries a `work_clears` row; three close (a reviewer post naming a step that has its own row, two `adapter:` calls); `work open --owner sam` returns exactly the two with state and blocker, and a call before the events returned five. `answering_the_decision_releases_the_step_and_does_not_close_it`: a reviewer post then names the decision node; it is `done` and Sam's step is `active` and still listed. Each control matches in every way except the one it varies: `wrong_author_clears_nothing`, `post_at_exactly_since_clears_nothing`, `post_before_since_clears_nothing`, `post_naming_no_node_clears_nothing`, `post_naming_another_node_clears_nothing`, `second_node_waiting_on_same_reviewer_stays_open`, `post_synced_late_with_an_old_time_is_seen`, `queued_node_with_a_clears_row_is_refused_and_the_next_node_still_closes` (the row planted by raw SQL, since no verb makes one), `an_answer_for_a_node_with_an_open_blocker_closes_it_only_after_the_blocker_closes`, `sweeping_twice_closes_once`, `a_block_made_while_the_room_is_read_is_not_closed` (a fake `RoomPosts` blocks the node inside `posts_since`; the close is refused as stale), `undone_event_close_is_not_closed_again_by_the_sweep`, `an_unreadable_room_is_reported`, `daemon_tick_closes_node_on_matching_post` (the real `RoomPosts` over real post files, the post dated a second or more after `since`, driven through the daemon with `BRAIN_TEST_SCHEDULED_EVERY_MS`, so removing the call from `daemon.rs` turns it red).
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain -E 'test(/work_open/)'` expects FAIL.
- [ ] **Step 3: Implement** `sweep` and start it from the 30 second scheduled-post tick with the real `RoomPosts`, on its own thread as `raise_slips` is (`daemon.rs`), skipping a tick while the last one still runs, so no save waits on a room read; the read tool wraps `open_for` (owner optional) and `show`.
- [ ] **Step 4: Run `cargo nextest run -p brain -p brain-work`; expect PASS. Commit** `feat: a node closes when its answer is posted and brain work open answers what is left`.
