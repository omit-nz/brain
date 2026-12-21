# Brain work graph, phase 1a Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `brain work open --owner <person>` answers what is open with a person from current rows, nodes close on events, and a replaced plan in a room shows as overtaken.

**Architecture:** Five tasks, each one branch, one PR, no shared files between the first three so they build side by side in separate cloud sessions. T1 (`room post --replaces`) needs neither the write door nor the tables. T2 builds the write door to PR 369's Q6 text. T3 creates the `brain_work/` tables and read queries. T4 (verbs through the door) and T5 (room-post clearing, read tool, acceptance test) follow in order.

**Tech Stack:** Rust workspace (`rusqlite`, `uuid`, `serde_json`, already in `Cargo.lock`), SQLite in `brain.db`, `cargo nextest`.

**Spec:** `docs/omit/specs/2026-12-21-brain-work-graph-design.md`

## Container check

The spec's `## Container check` stands: a namespace in the existing `brain.db`, rules stay notes, health and "what is open" computed on read, no cache, no new file. This plan adds no filter or layer beyond it; `work_clears` is a table in that namespace and the clearing runs on the daemon's existing rooms tick.

## Global Constraints

Codebase care applies to every task. Values below are the spec's, by line.

- Invariants are SQL CHECKs on `work_nodes`, not code paths (spec:128-135). Guard: test: `locked_without_owner_is_refused_by_the_database`, added in T3.
- Every write is `UPDATE ... WHERE id = ? AND version = ?`; zero rows changed refuses with the node as it is (spec:177). Guard: test: `stale_version_write_is_refused_with_current_row`, added in T4.
- A post clears a node only when room, author, time (whole seconds, after `since`) and `work:<node id>` in its text all match (spec:230). Guard: test: `post_naming_another_node_clears_nothing`, added in T5.
- `extensions` is never read by the core, and the words `repo`, `branch`, `pr`, `merge`, `deploy`, `commit` do not appear in `crates/brain-work/` schemas, enums or views (spec:179-181). Guard: test: `work_core_has_no_software_vocabulary`, added in T3, in `crates/brain-repo-rules`.
- Public repo: no client names or figures in code, tests or fixtures; people in tests are made up. Guard: the repo's existing public-word check on the PR.

**Codebase care**
- Layering doc: `docs/rooms.md` for room posts; the CRM design spec of 7 December is not on main, read it with `git show pr369:<its path>` (Q6, Q7).
- Pattern: typed truth crate beside the notes, `crates/brain-hours/migrations/brain_hours/0001_hours_truth.sql`; writes in `BEGIN IMMEDIATE` as `crates/brain-index/src/store.rs:323`; one-shot held post in `crates/brain/src/scheduled.rs`.
- Invariant: only the door writes `work_*` tables. Rule: a repo test in the shape of `only_the_daemon_grants_a_share` holds every `INSERT`, `UPDATE`, `DELETE` on them to the door. Prevents a second write path that skips the version check. Binds: T2, T3, T4, T5.
- Registry classes: none of `CODING_STANDARDS.md` is bound beyond its general test rules; the implementer reads it.
- Docs that move: `docs/rooms.md` (the `--replaces` flag), a `docs/work.md` page (new, T4), the README's command list.

## Review Focus

- A post by the right author that names no node, or a node other than the waiting one, must not close it (T5).
- A reviewer who owes two nodes in one room: clearing one leaves the other open (T5).
- A `queued` node an event tries to close is refused with its state named, not closed (T4).
- A plan replaced twice: the first is overtaken by the second's chain, `room read` shows both marked, none dropped (T1).
- `room read` over a room with no `supersedes` anywhere returns exactly what it returned before the change (T1; principle 7).

## Second executor

none

## Not Built

- Health, the view, tiers, the intake classifier: phases 1b to 3 of the spec.
- Guarded verbs and requests: Phase 2 (PR 369's Q7).
- An adapter for merges and file changes: those events reach the graph by `work done --evidence adapter:<name>:<ref>` calls until the push slice (fleet tooling's S5) lands.
- The outbox, requests and approver from PR 369: not part of the door slice (spec:90).

## Live check

none

## Handoffs

- To the CRM spec's author: "the door serves `work` too, `record_kind` takes `work`", one paragraph in PR 369, due Tue 22 Dec 18:00; if no answer, T2 is built here (chief of staff, 22 Dec 12:01).
- To fleet tooling: the evidence prefixes (`room:`, `adapter:`, `hand:`) the push slice should write when it calls `work done`, after T5 merges.

## Library contract

none

---

## Order and what sets each date

T1, T2, T3 start together on separate Max-seat cloud sessions after the spec walk; T4 starts when T2 and T3 are merged; T5 when T4 is. Each is one branch, pushed as a draft. Migration numbers are the next free on the executing branch, taken after any merge the plan names (T2 in `store`, T3 as `brain_work/0001`).

### Task 1: `room post --replaces` and the overtaken mark in `room read`

**Files:**
- Modify: `crates/brain/src/room.rs`, `crates/brain/src/cli.rs:409-430`, `crates/brain/src/scheduled.rs`, `crates/brain/src/mcp.rs` (the `room_post` tool), `docs/rooms.md`
- Test: `crates/brain/tests/it/` (the room tests)

**Interfaces:**
- Produces: `brain room post ... --replaces <post id>`; MCP `room_post` takes optional `replaces`; the post writes `supersedes: <post id>` in its frontmatter; `room post` prints the new post's id (its file stem).
- Consumes: the existing `overtakers` logic at `crates/brain-index/src/recent.rs:255-274`; mark stands only when the view holds both notes (`recent.rs:264`).

- [ ] **Step 1: Write the failing tests** in the room integration tests: `replaced_plan_is_shown_overtaken_in_room_read` (post A, post B with `--replaces A`; `room read` marks A overtaken and names B), `replaced_twice_marks_both_older`, `room_read_without_supersedes_is_unchanged` (golden output over a room with ordinary posts, same bytes as before), `held_post_keeps_replaces_when_fired`, `addressee_copies_carry_supersedes`, and `search_with_rooms_shows_overtaken_post` as a control that must pass with `supersedes` present and is not claimed red.
- [ ] **Step 2: Run them to see the first four fail.** `cargo nextest run -p brain room_` expects FAIL on the four.
- [ ] **Step 3: Implement.** `room::post` takes `replaces: Option<&str>` and writes the key; `scheduled::Ask` gains `replaces` stored in the held file's JSON; `room read` reads `supersedes` from the posts it lists and marks the named one; copies a post writes into addressee rooms carry the key. A copy of the old post is marked only if copies record the id of the post they copy; if they do not, only the original is marked, and `docs/rooms.md` says so.
- [ ] **Step 4: Run the room tests and the search regression gate.** `cargo nextest run -p brain` and the repo's search gate; expect PASS and the same results for queries with no `supersedes`.
- [ ] **Step 5: Commit** `feat: a room post can replace an earlier one and room read marks it overtaken`.

### Task 2: the write door, to PR 369's Q6

**Files:**
- Create: `crates/brain-index/migrations/store/NNNN_batches.sql`, `crates/brain-index/src/records.rs`
- Modify: `crates/brain-index/src/store.rs:98-110` (register the migration), `crates/brain-index/src/lib.rs`, `crates/brain-repo-rules/tests/rules.rs`
- Test: `crates/brain-index/tests/`

**Interfaces:**
- Produces: `records::write(conn: &mut Connection, writer: Writer, label: &str, changes: Vec<Change>) -> Result<BatchId, WriteError>`; `records::undo(conn, batch: &BatchId, by: Writer) -> Result<BatchId, WriteError>`; `Change { record_kind: String, record: String, verb: String, expect_version: Option<i64>, before: Option<String>, after: Option<String> }`; `WriteError::Stale { record, current }` and `WriteError::LaterBatchTouched`. Tables `batches(id, writer_kind, writer, at, label, request, undoes)` and `changes(id, batch, record_kind, record, verb, before, after)` exactly as `pr369` Q6 names them.
- Consumes: nothing from earlier tasks.

- [ ] **Step 1: Write the failing tests:** `write_makes_one_batch_with_its_changes`, `stale_expect_version_is_refused_and_writes_nothing`, `undo_writes_inverse_batch_in_reverse_order`, `undo_is_refused_when_a_later_batch_touched_the_record`, `two_connections_racing_one_record_give_one_winner`, and the upgrade fixture for the new migration. Assertions use the spec's values: a refused write leaves zero rows in `batches`.
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain-index records` expects FAIL, "not found".
- [ ] **Step 3: Implement** `records.rs` in one `BEGIN IMMEDIATE` per write; undo removes the rows a batch added and writes the inverses as a new batch with `undoes` set (the spec's undo rule, spec:176). The outbox, requests and approver are not built.
- [ ] **Step 4: Add the repo rule** `only_the_door_writes_work_tables`, in the shape of `only_the_daemon_grants_a_share`, over the `work_*` table names; it passes now with no writers and fails when T3 plants one in a fixture.
- [ ] **Step 5: Run `cargo nextest run -p brain-index -p brain-repo-rules`; expect PASS. Commit** `feat: a write door that makes batches and can undo them`.

### Task 3: `brain_work/` tables, read queries and the invariants

**Files:**
- Create: `crates/brain-work/Cargo.toml`, `crates/brain-work/src/lib.rs`, `crates/brain-work/src/open.rs`, `crates/brain-work/migrations/brain_work/0001_work.sql`
- Modify: root `Cargo.toml` (workspace member), `crates/brain-index/src/store.rs` (register the namespace, as `brain_hours/` is), `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain-work/tests/invariants.rs`

**Interfaces:**
- Produces: the tables of spec:99-160 (`work_pools`, `work_nodes`, `work_edges`, `work_moves`, `work_clears`, `ruling_links`) with their CHECKs; `open::open_for(conn: &Connection, owner: &str) -> Vec<OpenNode>` where `OpenNode { id, title, state, blocker_class: Option<String>, blocker_ref: String, last_moved: i64 }`; `open::show(conn, id) -> Option<NodeView>`.
- Consumes: nothing from T1 or T2; tests insert rows by raw SQL, since the door is not yet merged.

- [ ] **Step 1: Write the failing tests:** `locked_without_owner_is_refused_by_the_database` (and the same for target, date), `active_without_done_check_is_refused`, `blocked_without_class_or_follow_up_or_ref_is_refused`, `class_left_after_leaving_blocked_is_refused`, `self_edge_is_refused`, `work_core_has_no_software_vocabulary` (the scoped lint over the crate's schema, enums and view files), `open_for_returns_current_open_rows_only` (done and dropped excluded, blocked row shows its class), `last_moved_is_newest_move`, and the upgrade fixture.
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain-work` expects FAIL.
- [ ] **Step 3: Implement** the migration as written in the spec, `open_for` and `show` as plain queries.
- [ ] **Step 4: Run `cargo nextest run -p brain-work -p brain-repo-rules`; expect PASS. Commit** `feat: the work graph tables, their invariants and a read of what is open`.

### Task 4: verbs through the door

**Files:**
- Create: `crates/brain-work/src/verbs.rs`, `crates/brain/src/work_cmd.rs`, `docs/work.md`
- Modify: `crates/brain/src/cli.rs` (one dispatch line), `README.md`
- Create: `crates/brain-work/tests/verbs.rs`

**Interfaces:**
- Consumes: T2's `records::write`, `records::undo`, `Change`, `WriteError`; T3's tables and `open_for`.
- Produces: `verbs::{add, lock, start, block, unblock, done, drop_node, link, undo}` each taking `&mut Connection`, the writer and the node's expected version, each returning the batch id; CLI `brain work add|show|open|lock|start|block|unblock|done|drop|link|undo`. `verbs::done(conn, writer, id, evidence: &str)` takes `room:<id>`, `adapter:<name>:<ref>` or `hand:<session>` and refuses anything else.

- [ ] **Step 1: Write the failing tests:** `stale_version_write_is_refused_with_current_row`, `start_is_queued_to_locked_to_active_in_one_batch`, `done_from_locked_active_or_blocked_only`, `done_on_queued_node_is_refused_naming_its_state`, `blocks_cycle_is_refused`, `serves_cycle_is_refused`, `block_takes_a_node_id_and_writes_the_edge_in_one_batch`, `block_with_past_follow_up_is_refused`, `moves_log_matches_state_after_every_verb`, `undo_restores_node_and_removes_its_move`, `done_evidence_prefix_is_checked`.
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain-work verbs` expects FAIL.
- [ ] **Step 3: Implement** each verb as one `records::write` call that updates the node with `WHERE version = ?`, appends the `work_moves` row and returns. Transitions are the table in spec:175; a node that ran has a `locked` move. After commit a blocked node schedules its held room post (`scheduled.rs`) and stores the id in `follow_up_post`; leaving `blocked` cancels it.
- [ ] **Step 4: Run `cargo nextest run -p brain-work -p brain`; expect PASS. Commit** `feat: brain work verbs write through the door`.

### Task 5: room-post clearing, the read tool and the acceptance test

**Files:**
- Create: `crates/brain-work/src/clears.rs`
- Modify: `crates/brain/src/daemon.rs` (the existing rooms tick), `crates/brain/src/mcp.rs` (a `work` read tool), `crates/brain/src/work_cmd.rs`
- Create: `crates/brain/tests/it/work_open.rs`

**Interfaces:**
- Consumes: T4's `verbs::done`; T3's `work_clears`; T1's room posts.
- Produces: `clears::sweep(conn, rooms: &RoomsView, now: i64) -> Vec<BatchId>` closing every node whose `work_clears` row matches a post; `brain work open --owner`; MCP tool `work` with `open` and `show`.

- [ ] **Step 1: Write the failing tests**, in `work_open.rs`, with made-up names. `sam_sees_only_the_two_steps_still_open`: five `locked` steps for Sam, one of the open two `blocked` on a reviewer decision with a `work_clears` row; three close (a reviewer post naming one, two `adapter:` calls); `work open --owner sam` returns exactly the two, with state and the blocker on the blocked one, and a call a minute before returned five. Controls, each closing nothing: `wrong_author_clears_nothing`, `post_before_since_clears_nothing`, `post_naming_no_node_clears_nothing`, `post_naming_another_node_clears_nothing`; and `second_node_waiting_on_same_reviewer_stays_open`, `post_synced_from_another_computer_is_seen_by_the_sweep`.
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain work_open` expects FAIL.
- [ ] **Step 3: Implement** `sweep` reading room posts newer than the last sweep, matching room, author, `at_s > since_s` and `work:<id>` in the text, closing through `verbs::done` with evidence `room:<post id>`; the daemon calls it on the tick it already runs over the rooms folder, with no new timer. A node in `queued` is refused, not closed.
- [ ] **Step 4: Run `cargo nextest run -p brain -p brain-work`; expect PASS. Commit** `feat: a node closes when its answer is posted and brain work open answers what is left`.
