# People Identity Store Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps the canonical identity of the people and companies a person deals with (names, handles with history, memberships, links to other systems, outreach declines), behind a floor that a consumer caller cannot pass, and publishes every change through an outbox that a program the person runs can read.

**Architecture:** One more store migration adds the records of the CRM design that identity needs and nothing of deals. One writer, `crm::write`, changes them in one transaction, records who and in which batch, and appends to `outbox` in the same transaction. Every door that shows a person or company goes through the folder policy's `caller_satisfies` with a `[floors] people` value (default `commercial`). A service that must act while the Mac is off reads the outbox through a generic contract and keeps a read-only copy; nothing service-specific lives in this repo.

**Tech Stack:** Rust, rusqlite store migrations (`crates/brain-index/migrations/store/`), the MCP server in `crates/brain`, repo rules in `crates/brain-repo-rules`.

**Spec:** `docs/omit/specs/2026-12-07-brain-crm-design.md` (two cold reviews; not yet on main, see Handoffs). Also `docs/omit/specs/2026-12-03-brain-people.md` and `docs/omit/specs/2026-12-08-people-profiles-design.md`.

## Container check

The CRM spec's `## Container check` has none (it is a design spec), so the plan asks it here. Does an OS boundary or a second store do this with no code? A second people list kept by the service is what exists today, and it drifts: an address captured in brain went stale in the service's copy because the service refuses agent edits to addresses. One store with a one-way copy out removes the drift; no layer is added inside brain beyond the store it already has (`store` database, `crm::write` as its one writer, as `share` and the people fact writer already are). No cache, IPC or storage layer is added.

## Global Constraints

Values copied from the spec and its rulings; each constraint's guard is a task below.

- Ids are uuid v7 text; migrations only add; an upgrade fixture per released schema. Guard: `test: store_upgrade_fixture_keeps_people` (Task 2).
- "A handle is not unique: two live records holding one handle is a proposal." (spec: Q1) Guard: `test: two_records_may_hold_one_handle` (Task 3).
- Every CRM write goes through `crm::write`, one transaction, and the outbox row is written in it. Guard: `test: only_crm_write_changes_crm_tables` repo rule (Task 4), `test: outbox_row_commits_with_the_change` (Task 4).
- Facts are never batch writes and no undo touches one. Guard: `test: undo_leaves_facts` (Task 5).
- An outreach decline is never a recording decline: `may_record` ignores the `outreach` scope. Guard: `test: may_record_ignores_outreach` (Task 5).
- A handle that carries an outreach decline cannot be removed. Guard: `test: declined_handle_cannot_be_removed` (Task 5).
- The outbox carries a closed list of fields only; a planted note body, deal title and recording fact never appear. Guard: `test: outbox_line_carries_only_the_closed_list` (Task 6).
- A caller below the people floor gets what an empty table would give, from every door. Guard: `test: consumer_caller_gets_nothing_from_every_people_door` (Task 1) and `test: every_people_door_is_in_doors` (Task 1).
- Public repo: no client names, no real addresses or numbers in code, tests, docs or commits; fixtures use `Ana Example`, `ana@example.test`, `Example Trading Ltd`, `example.test`. Guard: the existing public-fixture repo rule; Task 3 extends its list to the new fixtures.

Codebase care:

- Layering doc: `docs/visibility.md` for what a caller may see; `crates/brain-index/src/people/mod.rs` for how people code is split.
- Pattern to follow for a gate: how `clients_cmd` and `hours_cmd` judge `Asker::meets` against `[floors] clients` and `[floors] hours` on branch `worktree-brain-folder-policy` (`crates/brain/src/clients_cmd.rs:46`, `crates/brain/src/doors.rs:95`), and how a door is listed in `DOORS`. Copy that shape; add no second gate.
- Pattern for a one-writer rule: `only_the_daemon_grants_a_share` in `crates/brain-repo-rules/tests/rules.rs:682`.
- Invariants: one writer for CRM tables, the people floor on every door, facts outside batches. Each is a constraint above, with the task that guards it.
- Registry classes: none matched; read `CODING_STANDARDS.md` of this repo before Task 2 and add any class it names for migrations.
- Docs that move with the code: `docs/visibility.md` (people floor), the README tool list, the release note line.

## Review Focus

1. A caller that is not the person reads a client address or phone through `person`, `crm`, `search_my_brain` or a note link that names a record. Expected: nothing, same reply as an empty table (Task 1, Task 7).
2. The config file that holds `[floors] people` is edited by a model that can write the vault. Expected: stated plainly in `docs/visibility.md`: config floors carry no accepted record, so a model that can write the config file can loosen them; this is the same limit the folder policy states for `[floors] clients` and `[floors] hours` (Task 1 docs step; pinned by `test: people_floor_limit_is_documented`).
3. A person moves company: the old membership ends and a new one starts in one batch; nothing is re-pointed (Task 4).
4. An address is removed from one person and added to another in one batch, then the batch is undone (Task 5, `test: undo_restores_moved_handle`).
5. A person who declined outreach on one address changes employer; the decline still holds on that address (Task 5, `test: decline_survives_membership_change`).

## Second executor

none

## Not Built

- Deals, pipelines, stages, engagements, relations (spec slice 4): the service keeps them and links by id. Spec non-goal "Sending mail, pitches, marketing or agreements".
- Requests, the window path and the approver (spec slice 2): every guarded verb in this plan is refused to agents and done by the person at a terminal. A request path is a later plan.
- Pairs, merge, unmerge and forget (spec slice 3): the first backfill carries no pair. Duplicates already in the service are carried as separate records with separate links.
- hours reading companies (spec slice 7).
- Notes of the old system as brain-made notes (spec Q10 step 4).
- A screen. Spec non-goal.

## Live check

- `[after merge: owner]` A consumer-plan tool asks `person` for an address that exists only in the people store and gets nothing; a commercial seat finds it.
- `[after merge: owner]` `brain outbox --since 0` on the real store prints one line per backfilled record and no note text.

## Handoffs

- The CRM design spec and the `feat/people-wiring` branch (the `person` and `person_tell` tools) must be on main before Task 7; the folder policy PR must be on main before Task 1. Raised when this plan is walked.
- The folder policy build: Task 1 uses its `Asker::meets`, `DOORS` and the `[floors]` shape (agreed 17 Dec: config shape, no `floor_id` column).
- The service-side plan (a separate document in the service's own repo): consumes Task 6's outbox contract and Task 8's in-format. The line format in `docs/crm-bridge.md` is the only thing the two plans share.

## Library contract

none (rusqlite and the existing store opener only).

---

## File structure

- `crates/brain-index/migrations/store/NNNN_crm_identity.sql`: NNNN is the next free number on the executing branch, taken after any merge the plan names.
- `crates/brain-index/src/crm/mod.rs`, `handle.rs`, `find.rs`, `write.rs`, `facts.rs`, `outbox.rs`: new, one file per responsibility.
- `crates/brain/src/crm_cmd.rs`: the `crm` and `crm_tell` tools and `brain crm` commands.
- `crates/brain/src/doors.rs`, `crates/brain/src/config.rs`: people floor entries (on the folder policy's code).
- `crates/brain-repo-rules/tests/rules.rs`: the one-writer rule.

## Task 1: The people floor (first, nothing else ships without it)

**Files:**
- Modify: `crates/brain/src/config.rs` (add `people` to `FloorsConfig`), `crates/brain/src/doors.rs`, `docs/visibility.md`
- Create: `crates/brain/src/people_gate.rs`
- Create: `crates/brain/tests/it/people_floor.rs`

**Interfaces:**
- Consumes: `FloorsConfig` (folder policy, `config.rs:62`), `Asker::meets(&Floor) -> bool`, `DOORS`.
- Produces: `pub fn people_gate(config: &Config, asker: &Asker) -> Gate` where `Gate::{Open, Closed}`; every door in Tasks 7 and 8 calls it first and answers `Closed` as an empty table. `[floors] people` reads per call; absent means `commercial`, not open.

- [ ] **Step 1: Write the failing tests** in `people_floor.rs`: a store holding `Ana Example` with `ana@example.test`; a consumer-tier MCP caller, an unknown caller and a non-terminal CLI each call every existing people door (`person`, `person_tell`) and get a reply byte-equal to the same call against an empty store; a commercial caller and the person at a terminal get the record. Name: `consumer_caller_gets_nothing_from_every_people_door`. A second test `every_people_door_is_in_doors` fails when a tool, command or hook that reads `people`, `companies` or `person_handles` is not in `DOORS` with `[floors] people` as its enforcing call.
- [ ] **Step 2: Run** `scripts/test.sh -p brain people_floor` and see both fail (no floor exists).
- [ ] **Step 3: Implement** `people_gate` and add `person`, `person_tell` (and later `crm`, `crm_tell`, `brain crm`, `brain outbox`) to `DOORS`. Default is `commercial` when the key is absent. Mutation: change the default to open; the first test goes red.
- [ ] **Step 4: Docs.** Add the people floor to `docs/visibility.md` in the book's voice, naming the config limit (Review Focus 2) and that people records are in no folder, so the folder floors do not reach them. Test `people_floor_limit_is_documented` greps the section.
- [ ] **Step 5: Run** the two tests and `scripts/test.sh -p brain --no-fail-fast`; expect pass. Commit `feat: people records sit behind a floor of their own`.

## Task 2: The identity migration

**Files:**
- Create: `crates/brain-index/migrations/store/NNNN_crm_identity.sql`
- Modify: `crates/brain-index/tests/it/migrations.rs`

**Interfaces:**
- Produces tables (all `id TEXT PRIMARY KEY`, uuid v7): `companies(id, display_name, created_at, version)`, `company_names(id, company, name, folded, origin)`, `person_handles(id, person, kind, value, origin, active, since)`, `company_handles(id, company, kind, value, origin, active, since)`, `links(id, record_kind, record, system, external_id)` unique on `(system, external_id)`, `note_links(id, record_kind, record, note)`, `archived(record_kind, record, at)`, `memberships(id, person, company, role, since, until)`, `batches`, `changes`, `outbox(seq INTEGER PRIMARY KEY AUTOINCREMENT, record_kind, record)`, `handle_facts`, `company_facts`; and `ALTER TABLE people ADD COLUMN version INTEGER NOT NULL DEFAULT 0`.
- `person_handles.active` is 1 for the live value and 0 for a superseded one; superseded rows stay (handle history, so a stale address can be traced). Kinds are open text, read through an enum with an unknown arm.

- [ ] **Step 1: Failing test** `store_upgrade_fixture_keeps_people`: open the released-schema fixture, run migrations, assert `people`, `person_names` and `person_facts` rows are unchanged and the new tables exist and are empty. Also `new_tables_have_no_check_on_open_columns`: inserting an unknown handle kind succeeds.
- [ ] **Step 2: Run** `scripts/test.sh -p brain-index migrations`; expect fail.
- [ ] **Step 3: Write the migration** (add only; no CHECK on `kind`, `scope`, `source`). Index `person_handles(kind, value)`, `company_handles(kind, value)`, `outbox` by `seq`.
- [ ] **Step 4: Run** the migration tests; expect pass. Commit `feat(store): tables for companies, handles, memberships and the outbox`.

## Task 3: Handles and finding

**Files:**
- Create: `crates/brain-index/src/crm/handle.rs`, `crates/brain-index/src/crm/find.rs`
- Create: `crates/brain-index/tests/it/crm_find.rs`

**Interfaces:**
- Produces: `pub fn parse_handle(kind: &str, raw: &str) -> Result<Handle, HandleError>` (email lowercased; domain lowercased without `www.`; profile as host and path; phone in E.164 under the people spec's region rule); `pub fn find_person(&Store, &Query) -> Vec<Candidate>`, `find_company` likewise, with rules in the order of the spec's Q2: exact handle, folded name (candidate only), domain names a company (free mail domains, a closed list in code, name none), two different live phone values block an automatic proposal.
- Finding only reads.

- [ ] **Step 1: Failing tests**, one per rule by name: `exact_handle_returns_that_record`, `two_records_may_hold_one_handle` (both returned), `folded_name_is_a_candidate_not_a_match`, `free_mail_domain_names_no_company`, `two_phones_block_automatic_proposal`, `trailing_legal_word_is_dropped_for_matching_only` (`Example Trading Ltd` and `Example Trading` are candidates of each other; the stored name keeps `Ltd`).
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement** the parser (a table of kinds, an unknown kind passes through trimmed) and the finders; reuse `people::name::fold_chars` for the fold.
- [ ] **Step 4: Run** and pass. Commit `feat(people): find a record by handle, then by name`.

## Task 4: One writer, with batches and the outbox

**Files:**
- Create: `crates/brain-index/src/crm/write.rs`
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain-index/tests/it/crm_write.rs`

**Interfaces:**
- Produces: `pub fn write(store: &mut Store, writer: Writer, changes: Vec<Change>) -> Result<BatchId, WriteError>` with `Writer::{Person, Agent(session), Bridge(name), Import, Daemon}` and verbs: create, rename, add or remove a name, add a handle (supersedes the previous active value of a single-valued kind in the same batch, never deletes it), remove a handle, add a link, start and end a membership, archive. A change naming an older `version` returns `WriteError::Stale(record)` and writes nothing. Creating with a handle one live record holds writes nothing and returns that record; creating with an equal folded name writes and returns the candidate.
- Every successful write inserts `changes` rows (before and after as JSON) and one `outbox` row per touched record, in the same transaction. A creation or change by an agent with no session id is writer `unknown`.

- [ ] **Step 1: Failing tests**: `outbox_row_commits_with_the_change` (kill the transaction after the insert; neither row exists), `stale_version_writes_nothing`, `moving_a_person_ends_one_membership_and_starts_another_in_one_batch`, `a_new_email_supersedes_the_old_one_and_keeps_it`, `create_with_held_handle_returns_the_record_and_writes_nothing`, and the repo rule `only_crm_write_changes_crm_tables` (planted `INSERT INTO companies` outside `crm::write` fails the rule; mutate to show red).
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement** `write`; the repo rule is a lexical guard in the shape of `only_the_daemon_grants_a_share`.
- [ ] **Step 4: Run** and pass. Commit `feat(people): one writer for records, with a batch and an outbox row`.

## Task 5: Undo, and the facts that undo never touches

**Files:**
- Create: `crates/brain-index/src/crm/facts.rs`
- Modify: `crates/brain-index/src/crm/write.rs`, `crates/brain-index/src/people/consent.rs`
- Create: `crates/brain-index/tests/it/crm_facts.rs`

**Interfaces:**
- Produces: `pub fn undo(store, writer, batch: BatchId) -> Result<BatchId, UndoError>` (an agent undoes only its own session's batch; any other is `UndoError::NotYours`, which is refused in this plan, see Not Built); `pub fn note_outreach(store, subject: Subject, state, source: Source)` writing `person_facts`, `company_facts` or `handle_facts` with scope `outreach`, and a `company_facts` scope `ai` for a company marked no-ai; `pub fn may_contact(store, handle: &Handle) -> bool` by the people decision (per source latest by `(at, id)`, decline beating grant at one instant, a `told` grant newest of all lifts), read across a person's memberships since any company decline.
- Fact writes add an outbox row in their own transaction and belong to no batch.

- [ ] **Step 1: Failing tests**: `undo_leaves_facts`, `undo_restores_moved_handle` (Review Focus 4), `decline_survives_membership_change` (Review Focus 5), `declined_handle_cannot_be_removed`, `may_record_ignores_outreach`, `company_decline_covers_a_member_who_left_after_it`, `undo_of_a_create_archives_a_record_holding_a_fact`, `undo_refused_after_a_later_change_names_the_record`, `an_agent_cannot_lift_a_decline` (the verb does not exist for agents), `a_new_decline_reaches_the_outbox`.
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement.** Reuse the decision in `consent.rs`; add the `Outreach` scope arm and keep `may_record` reading only the recording and `ai` scopes.
- [ ] **Step 4: Run** and pass. Commit `feat(people): outreach declines on handles, people and companies, and undo of an agent's own batch`.

## Task 6: The outbox contract

**Files:**
- Create: `crates/brain-index/src/crm/outbox.rs`, `docs/crm-bridge.md`
- Modify: `crates/brain/src/cli.rs` (the `brain outbox` command)
- Create: `crates/brain/tests/it/outbox.rs`

**Interfaces:**
- Produces: `brain outbox [--since <seq>] [--limit N]` prints JSON lines `{"seq", "kind", "id", "state", "name", "names", "handles", "memberships", "links", "client_state"?, "no_ai", "outreach", "merged_into"?}` as each record is now, for each `outbox` row after `seq`. `state` is `live` or `archived`. The closed list is the spec's Q9 out list narrowed to what this plan stores: ids, names, domain and email handles with `active`, current memberships, links, the no-ai mark, outreach facts. A person with an `ai` decline is sent with id, email handles and outreach facts only. The command is a door: it is in `DOORS` and gated by `people_gate`; the person at a terminal and a pinned bridge caller meet it, a consumer caller does not.
- The cursor is the caller's; brain keeps none (a bridge that loses its cursor reads from 0 and the lines are idempotent by `seq`).

- [ ] **Step 1: Failing tests**: `outbox_line_carries_only_the_closed_list` (a planted note linked to the record, a deal title in a note and a recording fact never appear in any line), `person_with_ai_decline_is_sent_thin`, `outbox_since_returns_only_later_rows`, `same_record_changed_twice_sends_its_current_state_each_time`, and a differential: a consumer caller's `brain outbox` equals the output of an empty store.
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement** `outbox::lines(store, since, limit)`; document the line format and the in-format of Task 8 in `docs/crm-bridge.md` with `Ana Example` only.
- [ ] **Step 4: Run** and pass. Commit `feat(people): brain outbox, the lines a bridge reads`.

## Task 7: The tools

**Files:**
- Create: `crates/brain/src/crm_cmd.rs`
- Modify: `crates/brain/src/mcp.rs`, `crates/brain/src/people.rs`, the people-wiring tools (after they merge), `docs/visibility.md`
- Create: `crates/brain/tests/it/crm_tools.rs`

**Interfaces:**
- Produces: `crm` (find a company or person by name or handle; show one with names, handles, links, current and past members, outreach state) and `crm_tell` (one change or a list as one batch: every free verb of Task 4, `undo`). `person` and `person_tell` gain handles, links and memberships. Each calls `people_gate` first. A guarded verb (archive, unarchive, merge, lifting a decline, removing a handle that carries one, ending an engagement by word) returns the plain refusal "the person does this at a terminal" because requests are not built; a marked company and a person with an `ai` decline stay out of every reply.
- The tool descriptions are rehearsed before release as brain's tool changes are.

- [ ] **Step 1: Failing tests** in `crm_tools.rs`: one per tool path through a real MCP server over a temp store: `crm_finds_by_handle`, `crm_tell_batches_one_move`, `guarded_verb_is_refused_with_where_to_go`, `marked_company_is_in_no_reply`, `person_with_ai_decline_is_in_no_reply`, `tools_list_has_no_verb_that_lifts_a_decline`, and the Task 1 differential repeated for `crm` and `crm_tell`.
- [ ] **Step 2: Run**; expect fail.
- [ ] **Step 3: Implement** by calling `crm::find` and `crm::write` only; no SQL in the tool layer (the repo rule from Task 4 holds it).
- [ ] **Step 4: Run** and pass. Commit `feat(people): crm and crm_tell, and handles on person`.

## Task 8: Lines in, and the first load

**Files:**
- Create: `crates/brain-index/src/crm/lines_in.rs`
- Modify: `crates/brain/src/cli.rs` (`brain crm take`, `brain crm import`), `docs/crm-bridge.md`
- Create: `crates/brain/tests/it/crm_take.rs`

**Interfaces:**
- Produces: `brain crm take --bridge <name>` reads JSON lines on stdin, each with its own `line_id`, in one transaction per run. Taken: an outreach decline on a handle or company (fact writer, source `bridge`); a new person or company by handle (through Task 4's create); a link (the service's id for a record brain sent). Refused and counted, the rest of the run taken: archive, merge, lifting anything, a recording or `ai` fact, a no-ai mark. `bridge_lines(bridge, line_id)` keeps every line id taken; a line taken before changes nothing.
- `brain crm import <file> [--dry-run]`: the same line format widened to people, companies, names, handles, memberships and outreach facts, each with its old id as a link under a `system` the person names; `--dry-run` writes nothing and reports counts, the pairs the rules would propose and each line it would refuse; committing needs a terminal and a typed yes, writer `Import`, one batch. Undo of an import batch is refused in this plan.

- [ ] **Step 1: Failing tests**: `a_line_taken_twice_changes_nothing`, `a_refused_line_does_not_stop_the_run`, `a_bridge_line_cannot_mark_no_ai`, `dry_run_writes_nothing`, `import_keeps_old_ids_as_links`, `import_commit_needs_a_terminal`, `a_decline_from_a_form_reaches_the_outbox`.
- [ ] **Step 2: Run**; expect fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** and pass. Commit `feat(people): take a bridge's lines, and load a file of records with their old ids`.

## Task 9: Release line and docs

**Files:** `README.md`, `docs/visibility.md`, the release note source.

- [ ] **Step 1: Failing test** `release_note_names_the_people_floor` greps the release note for the floor line.
- [ ] **Step 2: Write** the README tool list entry for `crm` and `crm_tell`, and the release note line: people and companies are kept in brain behind a floor of their own, set in the config file, `commercial` unless changed.
- [ ] **Step 3: Run** `scripts/test.sh --no-fail-fast`, clippy, `cargo fmt --all --check`; expect clean. Commit `docs: the people floor and the crm tools`.
