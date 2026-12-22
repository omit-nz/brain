# People Identity Store Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps the canonical identity of the people and companies a person deals with (names, handles with history, memberships, links to other systems, outreach declines), behind a floor that a consumer caller cannot pass, and publishes every record change through an outbox that a program the person runs can read, and answers one question at send time: may this address be contacted.

**Architecture:** One more store migration adds the records of the CRM design that identity needs and nothing of deals. One writer, `crm::write`, changes them in one transaction, records who and in which batch, and appends to `outbox` in the same transaction. Every door that shows a person or company goes through the folder policy's `caller_satisfies` with a `[floors] people` value (default `commercial`). A service that must act while the Mac is off reads the outbox through a generic contract and keeps a copy of identity, never of consent: brain is the single owner of consent, a decline from any source (an unsubscribe link, a desk opt-out, a customer's existing CRM) is written into brain as an input line, and the service asks brain before every send (`brain ask`, fail closed). Nothing service-specific lives in this repo.

**Tech Stack:** Rust, rusqlite store migrations (`crates/brain-index/migrations/store/`), the MCP server in `crates/brain`, repo rules in `crates/brain-repo-rules`.

**Spec:** `docs/omit/specs/2026-12-07-brain-crm-design.md` (two cold reviews; not yet on main, see Handoffs). Also `docs/omit/specs/2026-12-03-brain-people.md` and `docs/omit/specs/2026-12-08-people-profiles-design.md`.

**Starts after:** the folder policy PR (the `[floors]` shape, `Asker`, `DOORS`) and the people wiring branch (the `person` and `person_tell` tools) are both on main, and the CRM design spec is on main. The plan does not build any of them. It ships as five PRs, each under the 800 line limit by estimate (tests included): PR 1 is Tasks 1 and 2 (about 500 lines), PR 2 is Tasks 3 and 4 (about 700), PR 3 is Task 5 (about 650), PR 4 is Tasks 6, 6b and 8 (about 750), PR 5 is Tasks 7, 7b and 9 (about 700). Tasks are written in the order they run. The executor measures each PR before opening it and splits at a task boundary if it is over.

## Container check

The CRM spec's `## Container check` has none (it is a design spec), so the plan asks it here. Does an OS boundary or a second store do this with no code? A second people list kept by the service is what exists today, and it drifts: an address captured in brain went stale in the service's copy because the service refuses agent edits to addresses, and a decline in one list is not in the other. One store with a one-way copy of identity out, and consent asked at send time instead of copied, removes both drifts; no layer is added inside brain beyond the store it already has (`store` database, `crm::write` as its one writer, as `share` and the people fact writer already are). No cache, IPC or storage layer is added.

## Global Constraints

Values copied from the spec and its rulings; each constraint's guard is a task below.

- Ids are uuid v7 text. Guard: `test: new_records_get_uuid_v7_ids` (Task 4). Migrations only add and each released schema has a fixture. Guard: `test: store_upgrade_fixture_keeps_people` and the existing `every_store_schema_has_a_fixture` (Task 2).
- "A handle is not unique: two live records holding one handle is a proposal (Q2)." (spec:94) Guard: `test: two_records_may_hold_one_handle` (Task 3).
- Every CRM write goes through `crm::write`, one transaction, and the outbox row is written in it. Guard: `test: only_crm_write_changes_crm_tables` repo rule (Task 4), `test: outbox_row_commits_with_the_change` (Task 4).
- "Every fact (`person_facts` of any scope, `handle_facts`, `company_facts`) is written by the people fact writer, as `note_decline` writes today, outside any batch, and no undo ever touches one." (spec:155) Guard: `test: undo_leaves_facts` (Task 5).
- One fact writer, `people::facts`: every insert into `person_facts`, `handle_facts` and `company_facts` goes through it, and each writes its outbox rows in the same transaction. Guard: the extended repo rule `only_the_fact_writer_writes_facts` replacing `only_the_daemon_lifts_a_no`'s table list, and `test: a_told_ai_decline_reaches_the_outbox` (Task 5).
- An outreach decline is never a recording decline: `may_record` ignores the `outreach` scope. Guard: `test: may_record_ignores_outreach` (Task 5).
- A handle that carries an outreach decline cannot be removed. Guard: `test: declined_handle_cannot_be_removed` (Task 5).
- The outbox carries a closed list of fields only; a planted note body, deal title, recording fact and outreach fact never appear, and no line carries a decline, a stop or a lift. Guard: `test: outbox_line_carries_only_the_closed_list` and `test: an_outreach_decline_adds_nothing_to_the_outbox` (Task 6).
- The send-time ask answers `allowed` only for an address that holds a recorded basis for the asking workspace (kind `express`, `relationship` or `published`, with source and date; for `published`, no refusal statement seen) and that no decline holds (a decline of any source, on the handle, any person holding it, or any company a holder was ever a member of). An address with no basis is refused, whatever else is true. A caller without the ask scope, a store that cannot be read and any other failure answer not allowed, never the empty-table answer. Guard: `test: a_declined_address_is_not_allowed`, `test: an_address_without_a_basis_is_refused`, `test: a_caller_without_the_ask_scope_is_refused_not_allowed` and `test: a_store_error_is_not_allowed` (Task 6b).
- A caller below the people floor gets what an empty table would give from every door that reads, and a narrowing write (a decline or a no-ai mark) is always taken and recorded whatever the floor. Guard: `test: consumer_caller_gets_nothing_from_every_people_door`, `test: a_decline_is_recorded_below_the_floor` and `test: every_people_door_is_in_doors` (Task 1). The one exception is the send-time ask, which answers a refusal, because an empty table would read as `allowed` (Task 6b).
- Public repo: no client names, no real addresses or numbers in code, tests, docs or commits; fixtures use `Ana Example`, `ana@example.test`, `Example Trading Ltd`, `example.test`. Guard: the existing public-fixture repo rule; Task 3 extends its list to the new fixtures.

Codebase care:

- Layering doc: `docs/visibility.md` for what a caller may see; `crates/brain-index/src/people/mod.rs` for how people code is split.
- Pattern to follow for a gate: how the `clients` and `hours` handlers in `mcp.rs` judge `Asker::meets` against `[floors] clients` and `[floors] hours` on branch `worktree-brain-folder-policy` (`crates/brain/src/clients_cmd.rs`, `crates/brain/src/doors.rs`); a people read answers as an empty table, not that closed message. Copy that shape; add no second gate.
- Pattern for a one-writer rule: `only_the_daemon_grants_a_share` in `crates/brain-repo-rules/tests/rules.rs`.
- Invariants: one writer for CRM tables, the people floor on every door, facts outside batches. Each is a constraint above, with the task that guards it.
- Registry classes (`CODING_STANDARDS.md`): an older binary reading a newer store or config; Task 5's upgrade-order note handles it.
- Docs that move with the code: `docs/visibility.md` (people floor), the README tool list, the release note line.

## Requirements from the CRM move (22 Dec)

The owner ruled on 22 Dec that the old CRM is retiring and brain's people replace it, so the rules its lifecycles held become requirements here. This plan stores identity and builds no stage, engagement or relationship status (see Not Built), so these bind the task that first adds one. Each names its guard; the guard is written with that task, and the task does not ship without it.

- A finished engagement is never reopened: no write moves it out of its final state, and a new engagement is a new record. Guard: `test: a_finished_engagement_cannot_be_reopened`, red on any writer that moves it back.
- A record holding a real client's facts (a signed agreement, a paid engagement) never goes back to prospect: the relationship state only moves forward along its table, and a refused move is an error the caller sees, not a silent no-op. Guard: `test: a_real_client_cannot_become_a_prospect`.
- The relationship state is derived from real client facts, never set by a status click: no door, tool, line or terminal verb writes it directly; it is computed from the facts that earn it (an engagement with evidence, a payment fact). Guard: `test: no_door_writes_the_relationship_state` (a repo rule over the writer, as `only_crm_write_changes_crm_tables` does for the tables) and `test: the_state_follows_the_facts`.
- Reuse: each transition is one match in the owning module with a guarded UPDATE that names its source states and checks rows changed, the shape of the slips and sends state machine PR, not a new framework.

## Review Focus

1. A caller that is not the person reads a client address or phone through `person`, `crm` or `search_my_brain`. Expected: nothing, the same reply as an empty table (Task 1, Task 7). Note links are stored here but nothing reads them in this plan (Not Built).
2. The config file that holds `[floors] people` is edited by a model that can write it. Expected: stated plainly in `docs/visibility.md`: config floors carry no accepted record, so such a model can loosen them; this is the limit the folder policy states for `[floors] clients` and `[floors] hours` (Task 1; pinned by `test: people_floor_limit_is_documented`).
3. A person moves company: the old membership ends and a new one starts in one batch; nothing is re-pointed (Task 4).
4. An address is removed from one person and added to another in one batch, then the batch is undone (Task 5, `test: undo_restores_moved_handle`).
5. A person who declined outreach on one address changes employer; the decline still holds on that address (Task 5, `test: decline_survives_membership_change`).

## Second executor

none

## Not Built

- Deals, pipelines, stages, engagements, relations (spec slice 4): the service keeps them and links by id. Spec non-goal "Sending mail, pitches, marketing or agreements". With the old CRM retiring (22 Dec) these move into brain's people in a later plan, which must meet the requirements above; this plan builds none of them.
- Requests, the window path and the approver (spec slice 2): every guarded verb in this plan is refused to agents and done by the person at a terminal. A request path is a later plan.
- Pairs, merge, unmerge and forget (spec slice 3): the first backfill carries no pair. Duplicates already in the service are carried as separate records with separate links.
- Removing a person or company record: archive is the only way out here; removal belongs with forget (slice 3).
- hours reading companies (spec slice 7).
- Notes of the old system as brain-made notes (spec Q10 step 4).
- A screen. Spec non-goal.
- Readers of `note_links`: written by `crm_tell`, read by nothing yet; the note-link gate is a later plan.
- A proposal filed on a folded-name match (spec Q2): finding returns candidates and files nothing, because pairs are not built.
- The spec's hours no-ai clause: the hours `clients` table on main has no `no_ai` column (`crates/brain-hours/migrations/brain_hours/0001_hours_truth.sql`), so the clause is moot until hours moves over.
- Withholding a marked company's members' words from sessions: a later plan with the sources work.
- The import commit as a request (spec Q10): the commit is a terminal and a typed yes, since requests are not built.
- Lifting a decline remotely or from a phone: only `brain crm lift` at a terminal, for a decline of any source.
- Three of the spec's in-lines (spec Q9 "In"): a company decline, an engagement and a link from a service. The first service sends none of them; each is a new `kind` when one does, and until then a line of that kind is refused and counted.
- Reading a decline across a merge component in the ask: merge is not built (spec slice 3); its test goes in with it.
- Hosting the ask for a sender that cannot run `brain ask` itself (a service on a hosted platform): a later plan's; this plan ships the function, the command and the wire contract.

## Live check

- `[after merge: owner]` A consumer-plan tool asks `person` for an address that exists only in the people store and gets nothing; a commercial seat finds it.
- `[after merge: owner]` `brain outbox --since 0` on the real store prints one line per backfilled record and no note text. Imported handles read `confirmed: true`; no unconfirmed handle exists until an agent writes one through `crm_tell` (PR 5).
- `[after merge: owner]` `brain ask` on a declined address with a basis says `declined` (`decline`); on a clean address with a basis `allowed`; on an address with no basis `declined` (`no_basis`); as a caller without the ask scope it prints nothing and exits non-zero.

## Handoffs

- Prerequisites, each with its state at 17 Dec 21:15 and its owner. The order is the maintainers' to set.
  1. Folder policy: branch `worktree-brain-folder-policy` (head `74dcd8b2`, 17 Dec 20:12), no PR open yet. Needed before Task 1.
  2. People wiring (`person` and `person_tell`): branch `feat/people-wiring` (head `9bcfdc57`, 6 Dec). It is not on main: its PR 90 merged into `feat/meet-watch`, whose own PR 61 was closed unmerged, and the chain is 55 commits ahead of main. It needs a fresh PR from `feat/people-wiring` after merging main in, and review. No owner yet. Needed before Task 1's door tests and before Task 5 (it rewrites `consent.rs`).
  3. CRM design spec: branch `worktree-brain-crm-spec` (head `f25b2072`, 7 Dec), docs only, no PR. It needs a docs PR to main. No owner yet. Needed so the plan's **Spec:** path exists.
- The folder policy build: Task 1 uses its `Asker::meets`, `DOORS` and the `[floors]` shape (config shape, no `floor_id` column).
- Client details kept per company (legal name, kind, trading name, business number, address, registration number, signers, billing): whatever takes over the old CRM must be able to read that record. Stated 22 Dec; its shape is not settled, and this plan does not build it.
- The service-side plan (a separate document in the service's own repo): consumes Task 6's outbox lines, Task 8's in-lines and Task 6b's ask. `docs/crm-bridge.md` is the only thing the two plans share.
- The hosted side that will answer the ask for a service on a hosted platform: it calls the same function and keeps the wire contract of Task 6b.

## Open questions only the owner can answer

none. The unknown-address call is settled as the class rule (Task 6b): an address with no recorded basis is refused, per workspace, and declines bite at once.

## Library contract

none (rusqlite and the existing store opener only).

---

## File structure

- `crates/brain-index/migrations/store/NNNN_crm_identity.sql`: NNNN is the next free number on the executing branch, taken after any merge the plan names.
- `crates/brain-index/src/crm/mod.rs`, `handle.rs`, `find.rs`, `write.rs`, `facts.rs`, `outbox.rs`, `lines_in.rs`: new, one file per responsibility.
- `crates/brain-index/src/people/facts.rs`: the one fact writer.
- `crates/brain/src/crm_cmd.rs`: the `crm` and `crm_tell` tools and `brain crm` commands.
- `crates/brain/src/doors.rs`, `crates/brain/src/config.rs`: people floor entries (on the folder policy's code).
- `crates/brain-repo-rules/tests/rules.rs`: the one-writer rules.

## Task 1: The people floor (first, nothing else ships without it)

**Files:**
- Create: `crates/brain/src/people_gate.rs` and `crates/brain/tests/it/people_floor.rs` (with their `mod` lines in `crates/brain/src/lib.rs` and `crates/brain/tests/it/main.rs`)
- Modify: `crates/brain/src/config.rs` (add `people` to `FloorsConfig`, the shape of `clients` and `hours`), `crates/brain/src/doors.rs`, `crates/brain/src/mcp.rs` (the `person` and `person_tell` handlers), `crates/brain/src/people.rs` (the `brain people` CLI), `docs/visibility.md`

**Interfaces:**
- Consumes: `FloorsConfig` (folder policy, `config.rs`), `Asker::meets(&Floor) -> bool`, `DOORS`.
- Produces: `pub fn people_gate(config: &Config, asker: &Asker) -> Gate` where `Gate::{Open, Closed}`; every people door calls it first and answers `Closed` as an empty table. `FloorsConfig::people()` reads per call. It differs from its siblings: an absent key is a floor of tier `commercial` (parsed with the floor parser), never `Floor::open()`; a malformed value is `owner`.
- `brain people may-record`, `note-decline` and the send-time ask (`brain ask`, Task 6b) are exempt from the empty-table rule and listed in `DOORS` as "answers a verdict only": an empty table would answer "allow" for a person who declined. The first two run as an unknown caller; the ask is gated by its own scope (`ask`) and answers any other caller with a refusal.
- A narrowing write through `person_tell` is taken at any floor and answered "Recorded".

- [ ] **Step 1: Write the failing tests** in `people_floor.rs`: a store holding `Ana Example` with `ana@example.test`; a consumer-tier MCP caller, an unknown caller and a non-terminal CLI each call `person` and `person_tell` and get a reply byte-equal to the same call against an empty store; a commercial caller and the person at a terminal get the record (`consumer_caller_gets_nothing_from_every_people_door`). `malformed_people_floor_fails_closed`, `absent_people_floor_is_commercial`. `may_record_answers_by_the_people_rule_below_the_floor`: an unknown caller asks about a person with a recording decline and gets deny, about one with none and gets allow. `a_decline_is_recorded_below_the_floor`: a consumer caller's `person_tell` decline is stored and answered "Recorded". `every_people_door_is_in_doors`: it greps the crate's call sites into `brain_index::people` (and, from Task 3, `brain_index::crm`), maps each to its tool name or CLI dispatch entry, and fails when one is not in `DOORS` with `[floors] people` as its enforcing call or in the test's allow list. `brain people` is dispatched before clap (`main.rs`), so the test lists that dispatch table explicitly.
- [ ] **Step 2: Run** `scripts/test.sh -p brain people_floor` and see them fail (no floor exists).
- [ ] **Step 3: Implement** `people_gate` and list `person`, `person_tell` and the `brain people` verbs in `DOORS`. `brain people` is dispatched before clap, so the existing `every_door_is_in_the_doors_list` takes the word `people` into its command set. Each later task adds the doors it builds. Mutation: change the absent default to open; the first test goes red.
- [ ] **Step 4: Docs.** Add the people floor to `docs/visibility.md` in the book's voice, naming the config limit (Review Focus 2) and that people records are in no folder, so the folder floors do not reach them. Test `people_floor_limit_is_documented` greps the section.
- [ ] **Step 5: Run** `scripts/test.sh -p brain --no-fail-fast`; expect pass. Commit `feat: people records sit behind a floor of their own`.

## Task 2: The identity migration and the store id

**Files:**
- Create: `crates/brain-index/migrations/store/NNNN_crm_identity.sql`
- Modify: `crates/brain-index/src/store.rs` (register the migration; `Store::store_id`; `mark_restored`), `crates/brain-index/tests/it/migrations.rs`, `crates/brain-index/tests/it/store.rs`, `crates/brain-index/tests/fixtures/store/` (the released fixture), `crates/brain-repo-rules/tests/rules.rs` (the `TOLD` list names the new fact tables), `crates/brain-index/src/lib.rs` and `crates/brain-index/tests/it/main.rs` (module lines)

**Interfaces:**
- Produces tables (ids `TEXT PRIMARY KEY`, uuid v7): `companies(id, display_name, created_at, version)`, `company_names(id, company, name, folded, origin)`, `person_handles(id, person, kind, value, origin, primary_flag, active, since)`, `company_handles(id, company, kind, value, origin, primary_flag, active, since)`, `links(id, record_kind, record, system, external_id)` unique on `(system, external_id)`, `note_links(id, record_kind, record, note)`, `archived(record_kind, record, at)`, `memberships(id, person, company, role, since, until)`, `batches(id, writer_kind, writer, at, label)`, `changes(id, batch, record_kind, record, verb, before, after)`, `outbox(seq INTEGER PRIMARY KEY AUTOINCREMENT, record_kind, record)`, `handle_facts(id, kind, value, scope, source, state, at, evidence_key, workspace TEXT, detail TEXT)` (`workspace` and `detail` are set on a `basis` fact only: the workspace it holds for, and the source text; `state` is the basis kind), `company_facts(id, company, scope, source, state, at, evidence_key)`, `bridge_lines(bridge, line_id, kind, address, at, PRIMARY KEY (bridge, line_id))`; and `ALTER TABLE people ADD COLUMN version INTEGER NOT NULL DEFAULT 0`.
- `active` is 1 for a live handle and 0 for a replaced or removed one; those rows stay (handle history). Kinds are open text, read through an enum with an unknown arm. There is no `confirmed` column: Task 6 computes it from `origin`.
- `Store::store_id(&self) -> anyhow::Result<String>`, a `meta` row in the shape of `Activity::store_id` (`activity.rs`): made the first time it is asked for, with `INSERT OR IGNORE`. `mark_restored`, which every restore and rebuild passes through, writes a fresh one with `INSERT ... ON CONFLICT DO UPDATE`.

- [ ] **Step 1: Failing tests** `store_upgrade_fixture_keeps_people` (open the released-schema fixture, run migrations, `people`, `person_names` and `person_facts` rows unchanged, new tables exist and are empty), `new_tables_have_no_check_on_open_columns` (an unknown handle kind inserts), `a_store_has_one_id_across_opens`, `a_restore_mints_a_new_store_id`, `a_rebuilt_store_has_a_new_store_id`.
- [ ] **Step 2: Run** `scripts/test.sh -p brain-index`; expect fail.
- [ ] **Step 3: Write the migration** (add only; no CHECK on `kind`, `scope`, `source`), index `person_handles(kind, value)` and `company_handles(kind, value)`, and the two store id functions.
- [ ] **Step 4: Run**; expect pass. Commit `feat(store): tables for companies, handles, memberships and the outbox`.

## Task 3: Handles and finding

**Files:**
- Create: `crates/brain-index/src/crm/mod.rs`, `crates/brain-index/src/crm/handle.rs`, `crates/brain-index/src/crm/find.rs`
- Create: `crates/brain-index/tests/it/crm_find.rs`

**Interfaces:**
- Produces: `pub fn parse_handle(kind: &str, raw: &str) -> Result<Handle, HandleError>` (email lowercased; domain lowercased without `www.`; profile as host and path; phone in E.164 under the people spec's region rule); `pub fn find_person(&Store, &Query) -> Vec<Candidate>`, `find_company` likewise, with rules in the order of the spec's Q2: exact handle, folded name (candidate only), domain names a company (free mail domains, a closed list in code, name none), two different live phone values block an automatic proposal.
- Finding only reads.

- [ ] **Step 1: Failing tests**, one per rule by name: `exact_handle_returns_that_record`, `two_records_may_hold_one_handle` (both returned), `folded_name_is_a_candidate_not_a_match`, `free_mail_domain_names_no_company`, `two_phones_block_automatic_proposal`, `trailing_legal_word_is_dropped_for_matching_only` (`Example Trading Ltd` and `Example Trading` are candidates of each other; the stored name keeps `Ltd`).
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement** the parser (a table of kinds, an unknown kind passes through trimmed) and the finders; reuse `people::fold_chars` for the fold.
- [ ] **Step 4: Run** and pass. Commit `feat(people): find a record by handle, then by name`.

## Task 4: One writer, with batches and the outbox

**Files:**
- Create: `crates/brain-index/src/crm/write.rs`
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain-index/tests/it/crm_write.rs`

**Interfaces:**
- Produces: `pub fn write(store: &mut Store, writer: Writer, changes: Vec<Change>) -> Result<BatchId, WriteError>` with `Writer::{Person, Agent(session), Bridge(name), Import, Daemon}` and verbs: create, rename, add or remove a name, add, replace or remove a handle, add a link, start and end a membership, archive, unarchive, confirm a handle. A change naming an older `version` returns `WriteError::Stale(record)` and writes nothing. Creating with a handle one live record holds writes nothing and returns that record; creating with an equal folded name writes and returns the candidate. A creation or change by an agent with no session id is writer `unknown`.
- Handle rules. Email, profile and domain have many live values and one `primary`; a second value deactivates nothing, and a new value given `primary` takes the flag from the others. Phone and registry have one live value; a new one needs `replace`. `replace` and remove set the old row `active = 0` and keep it; when the removed or replaced row was primary, the next live value of that kind becomes primary. `confirm` sets `origin` to `person`. A handle's origin is its writer's.
- A reply never names a hidden record (a person with an `ai` decline, a marked company, or any record the floor hides): a create that meets such a holder answers "an existing record holds this handle; ask the person" with no id, name or count and writes nothing, and a stale reply returns no record for one.
- Every successful write inserts `changes` rows (before and after as JSON) and one `outbox` row per touched record, in the same transaction, company rows before person rows, so a company's first row precedes any membership that names it.

- [ ] **Step 1: Failing tests**: `outbox_row_commits_with_the_change` (kill the transaction after the insert; neither row exists), `a_company_row_precedes_its_members_row`, `stale_version_writes_nothing`, `moving_a_person_ends_one_membership_and_starts_another_in_one_batch`, `replace_handle_deactivates_old_and_keeps_it`, `a_second_email_leaves_the_first_active`, `new_primary_email_takes_the_flag`, `a_removed_email_is_inactive_and_primary_moves`, `new_records_get_uuid_v7_ids`, `create_with_held_handle_returns_the_record_and_writes_nothing`, `create_with_a_hidden_holder_names_no_record`, `stale_reply_for_a_hidden_record_names_none`, and the repo rule `only_crm_write_changes_crm_tables`: it names the table list (`companies`, `company_names`, `person_handles`, `company_handles`, `links`, `note_links`, `archived`, `memberships`, `batches`, `changes`, `outbox`, and `people` and `person_names` when a CRM verb writes them; `consent.rs::make` is the people code's own path and is listed as allowed). A planted `INSERT INTO companies` outside `crm::write` fails it; mutate to show red.
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement** `write`; the repo rule is a lexical guard in the shape of `only_the_daemon_grants_a_share`.
- [ ] **Step 4: Run** and pass. Commit `feat(people): one writer for records, with a batch and an outbox row`.

## Task 5: Undo, and the facts that undo never touches

**Files:**
- Create: `crates/brain-index/src/people/facts.rs` (the one fact writer), `crates/brain-index/src/crm/facts.rs` (outreach: what to write and what holds)
- Modify: `crates/brain-index/src/crm/write.rs`, `crates/brain-index/src/people/consent.rs`, `crates/brain-index/src/people/lift.rs` and `crates/brain/src/mcp.rs` (the exhaustive matches on `Scope`), `crates/brain-index/src/sessions.rs` (the `FENCES` list, so handle and company declines are mirrored into the cache and survive a restore), `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain-index/tests/it/crm_facts.rs`

**Interfaces:**
- `Source` gains `Bridge` and `Import` arms; `Scope` gains `Outreach` and `Basis`.
- Produces: `pub fn undo(store, writer, batch: BatchId) -> Result<BatchId, UndoError>` (an agent undoes only its own session's batch; any other is `UndoError::NotYours`, refused in this plan, see Not Built); `pub fn note_outreach(store, subject: Subject, state, source: Source)` writing `person_facts`, `company_facts` or `handle_facts` with scope `outreach`, and a `company_facts` scope `ai` for a company marked no-ai; `pub fn declines(store, person: Option<PersonId>, handle: Option<&Handle>) -> Vec<FactId>`, the ids of the standing declines, by the people decision (per source latest by `(at, id)`, decline beating grant at one instant, a `told` grant newest of all lifts), read across the handle, the person, and every company the person was a member of since its decline. The decision is taken for each subject on its own facts, never over their union, so a lift on one subject leaves a decline on another. `may_contact` is `declines` being empty. Every outreach decline writes a new fact with its own id, a repeat included, so the decision's latest-by-`(at, id)` order stays simple; `brain people note-decline` refuses the `outreach` scope, whose writer skips a repeat.
- A fact of scope `ai` (a person's decline or a company's no-ai mark) adds an outbox row for each record that holds the subject, and a company's also one for every person who was ever its member, in its own transaction; it belongs to no batch, and it is the row that makes the record leave thin or marked. An outreach fact adds no outbox row: nothing about it leaves, and the send-time ask (Task 6b) reads it from the store. A membership change adds the person's row (Task 4). `consent.rs::make` writes an outbox row for the person it creates.
- Upgrade order: the `Scope::Outreach` arm and the exhaustive matches ship in this PR, and no outreach row is written until the release that holds them is installed (the first writer is the backfill, which runs after the update). A binary older than the people floor ignores `[floors] people`, so the release note says to update every seat together, and `brain status` warns about an unpinned tool as the folder policy does. An unpinned tool loses `person` on upgrade; that is intended and said in the release note.

- [ ] **Step 1: Failing tests**: `undo_leaves_facts`, `undo_restores_moved_handle`, `decline_survives_membership_change`, `declined_handle_cannot_be_removed`, `may_record_ignores_outreach`, `company_decline_covers_a_member_who_left_after_it`, `undo_of_a_create_archives_a_record_holding_a_fact`, `undo_refused_after_a_later_change_names_the_record`, `an_agent_cannot_lift_a_decline`, `a_created_person_reaches_the_outbox`, `a_told_ai_decline_reaches_the_outbox`, `a_decline_is_mirrored_to_the_cache`, `an_outreach_decline_adds_no_outbox_row`, `a_company_no_ai_mark_adds_a_row_for_each_member`, `an_import_grant_is_not_lifted`, `a_company_lift_leaves_a_handle_and_a_person_decline`, `a_repeated_decline_gets_a_new_id`, and the repo rule `only_the_fact_writer_writes_facts`.
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement.** Route every fact insert, the existing `note_decline` included, through `people::facts`, and extend the repo rule to all three fact tables. Reuse the decision in `consent.rs`; `may_record` keeps reading only the recording and `ai` scopes.
- [ ] **Step 4: Run** and pass. Commit `feat(people): outreach declines on handles, people and companies, and undo of an agent's own batch`.

## Task 6: The outbox and the bridge's caller

**Files:**
- Create: `crates/brain-index/src/crm/outbox.rs`, `docs/crm-bridge.md`, `crates/brain/tests/it/outbox.rs`
- Modify: `crates/brain/src/cli.rs` (the `brain outbox` command and `callers add`), `crates/brain/src/callers.rs`, `crates/brain/src/doors.rs` (a door for the `outbox` command; the `NOT_DOORS` reason for `callers` becomes "lists digests; `add` prints one new id, at a terminal only")

**Interfaces:**
- `brain callers add <name> --tier T --sessions none`: at a terminal with a typed yes, reusing `callers::mint` and `confirm`; prints the id once and keeps only its digest. The person stores the id in the bridge's environment as `BRAIN_CALLER`, which the CLI reads. `ConnectTool` is not touched.
- `brain outbox [--since <seq>] [--limit N]`: gated by `people_gate`, so a refused caller gets nothing at all. An allowed one gets a header `{"format": 1, "store": "<Store::store_id>", "seq_max": N}` and then, for each `outbox` row after `seq`, the record as it is now.
- A line: `{"seq": int, "kind": "person"|"company", "id": str, "state": "live"|"archived"|"forgotten", "thin": bool, "name"?: str, "handles": [{"kind": str, "value": str, "active": bool, "primary": bool, "confirmed": bool}], "memberships": [{"company": str, "role": str, "since": str, "until"?: str}], "links": [{"system": str, "external_id": str}], "no_ai": bool, "merged_into"?: str}`. No line carries consent: no stop, no lift, no decline. A service asks brain at send time (Task 6b) and keeps no copy. Times are ISO 8601 UTC with milliseconds. `confirmed` is computed from the handle's origin: true for `person`, `import` and `bridge`, false for `agent` and anything else, so a service does not send to an address an agent wrote until the person confirms it.
- The closed list is the spec's Q9 out list narrowed to what this plan stores, plus `primary`, `confirmed` and `active` on a handle, which a sending service needs. A person with an `ai` decline is sent thin: id, and email handles only. The outreach facts do not leave. There is no engagement state: engagements are not built.
- The cursor is the caller's; brain keeps none. A caller that loses it reads from 0.

- [ ] **Step 1: Failing tests** in `outbox.rs`: `outbox_line_carries_only_the_closed_list` (a planted note linked to the record, a deal title in a note and a recording fact never appear), `person_with_ai_decline_is_sent_thin`, `outbox_since_returns_only_later_rows`, `same_record_changed_twice_sends_its_current_state_each_time`, `outbox_header_carries_store_and_seq_max`, `an_outreach_decline_adds_nothing_to_the_outbox` (an outreach decline on a handle, a person and a company each leave `brain outbox` byte-equal to before; an `ai` decline does change the person's line, to thin, as `person_with_ai_decline_is_sent_thin` holds), `a_lift_adds_nothing_to_the_outbox`, `an_agent_handle_line_says_confirmed_false`, `an_import_handle_line_says_confirmed_true`, `a_removed_handle_is_a_line_with_active_false`, `a_bridge_without_a_caller_gets_no_header`, `a_minted_bridge_id_is_printed_once`, `outbox_is_a_door`, and a differential: a consumer caller's `brain outbox` equals the output on an empty store.
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement** `outbox::lines(store, since, limit)`; write the header and line formats in `docs/crm-bridge.md` with `Ana Example` only.
- [ ] **Step 4: Run** and pass. Commit `feat(people): brain outbox, the lines a bridge reads`.

## Task 6b: The send-time ask

**Files:**
- Create: `crates/brain-index/src/crm/ask.rs`, `crates/brain/tests/it/ask.rs`
- Modify: `crates/brain/src/cli.rs` (the `brain ask` command and `--scope` on `callers add`), `crates/brain/src/callers.rs` (the `ask` scope), `crates/brain/src/doors.rs` (a door for the ask, listed as "answers a verdict only"), `crates/brain/src/config.rs` (the optional `[ask] answerer`), `crates/brain-index/src/people/facts.rs` (the `basis` scope and its writer rules), `docs/crm-bridge.md`

**Interfaces:**
- A basis is a fact on a handle: `handle_facts` scope `basis`, `state` one of `express`, `relationship`, `published`, `source` the writer, `detail` the source text (a form, a client record, a public page), `workspace` the workspace it holds for, `at` its date. For `published` the writer requires `refusal_seen: false` and refuses the fact otherwise. A basis is per workspace: one workspace's basis never admits another's send. A basis widens, so it needs the floor, is written by the person, an import or a bridge line (never an agent), and a decline ends none of it but always beats it.
- `pub fn ask(store: &Store, address: &str, workspace: &str) -> Result<Answer, AskError>` with `Answer::{Allowed, Declined(Why)}` and `Why::{Decline, NoBasis}`. `Allowed` only when the handle (or a person holding it, active or not) holds a basis for `workspace` AND `crm::facts::declines` (Task 5) is empty for the handle and every holder: the handle, each holder, and every company a holder was ever a member of since its decline; a handle two records hold is declined when either is. A decline is checked first, so an address with both answers `Decline`. An address with no basis, an address nothing holds, and one that does not parse are `Declined` (`NoBasis`, or `Decline` for the parse failure). Any error is `AskError`, never `Allowed`. There is no mode flag: a sender asks about cold or marketing mail only; mail that is a reply to an enquiry, a requested quote or transaction mail is not asked, and the sender decides that class from content, treating a doubt as marketing.
- `brain ask <address> --workspace <id>` prints one JSON line, `{"answer": "allowed"}` or `{"answer": "declined", "reason": "decline"|"no_basis"}`, and exits 0 for both. An `AskError`, and any caller without the `ask` scope for that workspace, print nothing and exit non-zero, because an empty table would read as `allowed`.
- The ask caller: `brain callers add <name> --scope ask --workspace <id>` mints an id bound to one workspace whose only power is the ask; it reads no people door (`an_ask_only_caller_reads_no_people`), and an id for one workspace cannot ask for another (`an_ask_id_for_one_workspace_cannot_ask_for_another`). Rotation is by overlap: a second id is minted, both work, then the old one is removed (`two_ask_ids_work_during_rotation`). The answering side keeps only the digest.
- The wire contract a hosted answerer keeps, written in `docs/crm-bridge.md`: an HTTPS POST with a bearer token in the `Authorization` header and `{"address": str, "workspace": str}`; an answer of HTTP 200 and one of the two lines above; the answerer maps a non-zero `brain ask` exit to a non-200 status and never to 200 with an empty body; any other outcome is no send by the sender. The answerer reads the live store or a replica it can show to be current, and refuses below-floor and unscoped callers rather than answer from an empty table.
- Decline write-through. With `[ask] answerer` set, every outreach decline (a `person_tell` decline, a `brain crm take` decline line, a window decline) is reported saved only after the answerer has acknowledged it: the fact writer commits locally, posts `{id, address, at, source}` to the answerer, and answers "Recorded" only on its acknowledgement. When the answerer cannot acknowledge, the decline stays recorded locally, the reply says it is not yet saved at the answerer, and the post is retried until it is; a stale answerer must never fail open. A `crm take` line whose post is not acknowledged is counted and retried on the next run. With no answerer configured (the Mac-only phase) a decline is saved locally and the reply says so. Hosting the answerer is the managed side's plan; this plan builds the function, the command, the scopes and the write-through caller.
- The ask reads only; it records nothing, takes no line and appears in no outbox.

- [ ] **Step 1: Failing tests** in `ask.rs`, this one first: `a_declined_address_is_not_allowed` (a handle decline, a person decline and a company decline each, from every source `told`, `bridge` and `import`, on an address that holds a basis). Then `an_address_without_a_basis_is_refused`, `an_address_nothing_holds_is_refused`, `a_basis_for_another_workspace_does_not_admit`, `each_basis_kind_admits` (`express`, `relationship`, `published`), `a_published_basis_with_a_refusal_seen_is_refused_by_the_writer`, `an_agent_cannot_write_a_basis`, `a_decline_beats_a_basis`, `a_company_decline_covers_a_member_including_one_who_left`, `a_handle_two_records_hold_is_declined_when_either_is`, `a_decline_on_an_address_no_record_holds_is_declined`, `a_lift_makes_the_next_ask_allow` (a `told` grant newest of all, basis held), `an_unparseable_address_is_declined`, `an_inactive_holder_still_declines` (a person's decline still covers an address they replaced), `a_caller_without_the_ask_scope_is_refused_not_allowed` (non-zero exit, empty output, and never the empty-store answer; a consumer caller, an unknown caller and a commercial caller without the scope each), `an_ask_only_caller_reads_no_people`, `an_ask_id_for_one_workspace_cannot_ask_for_another`, `two_ask_ids_work_during_rotation`, `a_store_error_is_not_allowed` (an unreadable store: non-zero exit, not `allowed`), `a_decline_taken_a_moment_ago_is_declined_on_the_next_ask` (written through `brain crm take`, no outbox run between), `a_decline_is_saved_only_after_the_answerer_acks`, `an_unreachable_answerer_reports_not_saved_and_retries`, `no_answerer_configured_saves_locally_and_says_so`, `ask_is_a_door`. The case of a decline read across a merge waits for the merge slice; its test `ask_reads_across_a_merge` goes in with it (Not Built).
- [ ] **Step 2: Run** `scripts/test.sh -p brain ask`; expect fail.
- [ ] **Step 3: Implement** `crm::ask::ask` by calling `crm::facts::declines` only for the decline half, no second decision. Mutations: let `AskError` map to `Allowed`; let a missing basis pass. The matching tests go red.
- [ ] **Step 4: Run** and pass. Commit `feat(people): brain ask, the one question a sender asks before it mails`.

## Task 8: Lines in, and the first load

**Files:**
- Create: `crates/brain-index/src/crm/lines_in.rs` (inserts facts only through `people::facts`), `crates/brain/src/crm_cmd.rs`
- Modify: `crates/brain/src/cli.rs` (create `Command::Crm { action: CrmAction }` with `take` and `import`; Task 7b adds its variants), `crates/brain/src/doors.rs` (the `crm` command door), `docs/crm-bridge.md`
- Create: `crates/brain/tests/it/crm_take.rs`

**Interfaces:**
- `brain crm take --bridge <name>` reads JSON lines on stdin, in one transaction per run. A line is `{"line_id": str, "kind": "decline"|"form_lead"|"basis", "address": str, "at": str (cut to whole seconds, as `person_facts.at` holds them), "name"?: str}`, in the time format of Task 6. `line_id` is the sender's: unique per fact and the same every time the fact is sent; `bridge_lines(bridge, line_id)` keeps each one taken and a repeat changes nothing.
- `decline` writes an outreach decline on the handle `address` through the fact writer (source `bridge`), at `at` clamped as `write_decline` clamps: never before the newest fact already held for the handle and never after the time brain takes the line, `at = min(max(line.at, newest_held), now)`, whether or not a record holds it: an unsubscribe link, a desk opt-out or a customer's existing CRM, all the same input. `form_lead` creates a person holding that email through Task 4's create, writer `Bridge`, named `name` or the address, and records an `express` basis for the line's workspace with the form as its source; a handle already held creates nothing new but still takes the basis. `basis` records a basis on a handle (kind `express` or `relationship`, workspace, source text, date; `published` only through import or the terminal, since it needs a person's check for a refusal statement). A `decline` is a narrowing write and is taken at any floor; `form_lead` and `basis` need the floor. The contract also names `engagement` (a signature, with evidence) and `link` (the service's id for a record brain sent); neither is built here. A line of either kind, a lift (only the person lifts, at a terminal with `brain crm lift`), any other kind, or a line whose address does not parse, is refused and counted, and the rest of the run is taken. There is no in-line for archive, merge, a lift, a recording or `ai` fact, or a no-ai mark.
- `brain crm import <file> [--dry-run]`: one JSON object per line for people and companies with names, handles, memberships, outreach facts, basis facts and links (the first backfill gives current clients a `relationship` basis and every other address none, so it is held until a basis is recorded), the old id a link under a `system` the person names. `--dry-run` writes nothing and reports counts, the pairs the rules would propose and each line it would refuse; committing needs a terminal and a typed yes, writer `Import`, one batch. Undo of an import batch is refused in this plan.

- [ ] **Step 1: Failing tests**: `a_line_taken_twice_changes_nothing`, `a_refused_line_does_not_stop_the_run`, `a_bridge_line_cannot_mark_no_ai`, `a_lift_line_is_refused_and_the_decline_holds`, `an_archive_line_is_refused_and_the_rest_taken`, `a_decline_older_than_a_lift_still_declines` (a told grant at L, then a decline line at T before L: the next ask says declined), `a_decline_from_the_future_does_not_outrank_a_lift`, `an_engagement_or_link_line_is_refused_and_counted`, `a_decline_for_an_unknown_address_is_kept`, `a_form_lead_records_an_express_basis`, `a_basis_line_cannot_carry_published`, `import_carries_basis_facts`, `a_form_lead_for_a_held_address_creates_nothing`, `dry_run_writes_nothing`, `import_keeps_old_ids_as_links`, `import_commit_needs_a_terminal`, `a_decline_from_a_form_is_declined_on_the_next_ask`, `a_consumer_caller_is_refused_at_import_and_form_lead_but_its_decline_is_taken`, `a_bad_address_does_not_stop_the_run`.
- [ ] **Step 2: Run**; expect fail.
- [ ] **Step 3: Implement**; document the in-line and the import line in `docs/crm-bridge.md` with `Ana Example` only.
- [ ] **Step 4: Run** and pass. Commit `feat(people): take a bridge's lines, and load a file of records with their old ids`.

## Task 7: The tools

**Files:**
- Modify: `crates/brain/src/crm_cmd.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/people.rs`, `crates/brain/src/doors.rs` (tool doors `crm`, `crm_tell`), the people-wiring tools, `docs/visibility.md`
- Create: `crates/brain/tests/it/crm_tools.rs`

**Interfaces:**
- Produces: `crm` (find a company or person by name or handle; show one with names, handles, links, current and past members, outreach state from `may_contact`) and `crm_tell` (one change or a list as one batch: every free verb of Task 4, and `undo`). `person` and `person_tell` gain handles, links and memberships. Each calls `people_gate` first.
- Who may do what: the floor judges every read first; a narrowing write (decline, no-ai mark) is taken at any floor and answered "Recorded"; a free verb (create, rename, add name or handle, `replace`, memberships, links) is a write above the floor only; a guarded verb (archive, unarchive, lift, remove a handle that carries a decline) returns the plain refusal "the person does this at a terminal: `brain crm ...`". A marked company and a person with an `ai` decline stay out of every reply.
- The tool descriptions are rehearsed before release as brain's tool changes are.

- [ ] **Step 1: Failing tests** in `crm_tools.rs`, through a real MCP server over a temp store: `crm_finds_by_handle`, `crm_show_of_a_hidden_record_equals_show_of_a_missing_id`, `crm_tell_batches_one_move`, `guarded_verb_is_refused_with_where_to_go`, `marked_company_is_in_no_reply`, `person_with_ai_decline_is_in_no_reply`, `tools_list_has_no_verb_that_lifts_a_decline`, `a_consumer_caller_is_refused_at_crm_find`, and the Task 1 differential repeated for `crm` and `crm_tell`.
- [ ] **Step 2: Run**; expect fail.
- [ ] **Step 3: Implement** by calling `crm::find` and `crm::write` only; no SQL in the tool layer (the repo rule from Task 4 holds it).
- [ ] **Step 4: Run** and pass. Commit `feat(people): crm and crm_tell, and handles on person`.

## Task 7b: The terminal verbs

**Files:** Modify `crates/brain/src/cli.rs` (more `CrmAction` variants), `crates/brain/src/crm_cmd.rs`. Create `crates/brain/tests/it/crm_terminal.rs`.

**Interfaces:** `brain crm archive|unarchive|lift|remove-handle|confirm <id or handle>` and `brain crm basis <handle> --kind express|relationship|published --workspace <id> --source <text>` (`published` asks the person to confirm they saw no refusal statement): each needs a terminal and a typed yes with its label (the folder policy's prompt), refuses every non-terminal caller, and writes through `crm::write` or the fact writer as writer `Person`. They sit behind the `crm` command door of Task 8. `lift` writes a `told` grant, the only way an outreach decline ends, whatever its source.

- [ ] **Step 1: Failing tests** `terminal_verbs_refuse_a_pipe`, `lift_ends_a_decline_of_any_source_and_the_next_ask_allows`, `confirm_makes_an_agent_handle_sendable`, `remove_handle_refuses_a_declined_handle_until_lifted`, `archive_is_undone_by_unarchive`, `basis_published_needs_the_refusal_check`.
- [ ] **Step 2: Run**; expect fail. **Step 3: Implement.** **Step 4: Run**; expect pass. Commit `feat(people): the person's own verbs at a terminal`.

## Task 9: Release line and docs

**Files:** `README.md`, `docs/visibility.md`, the release note source.

- [ ] **Step 1: Failing test** `release_note_names_the_people_floor` greps the release note for the floor line.
- [ ] **Step 2: Write** the README tool list entry for `crm` and `crm_tell`, and the release note line: people and companies are kept in brain behind a floor of their own, set in the config file, `commercial` unless changed; update every seat together.
- [ ] **Step 3: Run** `scripts/test.sh --no-fail-fast`, clippy, `cargo fmt --all --check`; expect clean. Commit `docs: the people floor and the crm tools`.
