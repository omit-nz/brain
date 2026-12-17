# People Identity Store Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps the canonical identity of the people and companies a person deals with (names, handles with history, memberships, links to other systems, outreach declines), behind a floor that a consumer caller cannot pass, and publishes every change through an outbox that a program the person runs can read.

**Architecture:** One more store migration adds the records of the CRM design that identity needs and nothing of deals. One writer, `crm::write`, changes them in one transaction, records who and in which batch, and appends to `outbox` in the same transaction. Every door that shows a person or company goes through the folder policy's `caller_satisfies` with a `[floors] people` value (default `commercial`). A service that must act while the Mac is off reads the outbox through a generic contract and keeps a read-only copy; nothing service-specific lives in this repo.

**Tech Stack:** Rust, rusqlite store migrations (`crates/brain-index/migrations/store/`), the MCP server in `crates/brain`, repo rules in `crates/brain-repo-rules`.

**Spec:** `docs/omit/specs/2026-12-07-brain-crm-design.md` (two cold reviews; not yet on main, see Handoffs). Also `docs/omit/specs/2026-12-03-brain-people.md` and `docs/omit/specs/2026-12-08-people-profiles-design.md`.

**Starts after:** the folder policy PR (the `[floors]` shape, `Asker`, `DOORS`) and the people wiring branch (the `person` and `person_tell` tools) are both on main, and the CRM design spec is on main. The plan does not build any of them. It ships as five PRs, each under the 800 line limit by estimate (tests included): PR 1 is Tasks 1 and 2 (about 450 lines), PR 2 is Tasks 3 and 4 (about 700), PR 3 is Task 5 (about 600), PR 4 is Tasks 6 and 8 (about 750), PR 5 is Tasks 7, 7b and 9 (about 700). The executor measures each before opening it and splits at a task boundary if it is over.

## Container check

The CRM spec's `## Container check` has none (it is a design spec), so the plan asks it here. Does an OS boundary or a second store do this with no code? A second people list kept by the service is what exists today, and it drifts: an address captured in brain went stale in the service's copy because the service refuses agent edits to addresses. One store with a one-way copy out removes the drift; no layer is added inside brain beyond the store it already has (`store` database, `crm::write` as its one writer, as `share` and the people fact writer already are). No cache, IPC or storage layer is added.

## Global Constraints

Values copied from the spec and its rulings; each constraint's guard is a task below.

- Ids are uuid v7 text. Guard: `test: new_records_get_uuid_v7_ids` (Task 4). Migrations only add and each released schema has a fixture. Guard: `test: store_upgrade_fixture_keeps_people` and the existing `every_store_schema_has_a_fixture` (Task 2).
- "A handle is not unique: two live records holding one handle is a proposal (Q2)." (spec:94) Guard: `test: two_records_may_hold_one_handle` (Task 3).
- Every CRM write goes through `crm::write`, one transaction, and the outbox row is written in it. Guard: `test: only_crm_write_changes_crm_tables` repo rule (Task 4), `test: outbox_row_commits_with_the_change` (Task 4).
- "Every fact (`person_facts` of any scope, `handle_facts`, `company_facts`) is written by the people fact writer, as `note_decline` writes today, outside any batch, and no undo ever touches one." (spec:155)
  - Facts are never batch writes and no undo touches one. Guard: `test: undo_leaves_facts` (Task 5).
- One fact writer, `people::facts`: every insert into `person_facts`, `handle_facts` and `company_facts` goes through it, and each writes its outbox row in the same transaction. Guard: the extended repo rule `only_the_fact_writer_writes_facts` replacing `only_the_daemon_lifts_a_no`'s table list (Task 5), and `test: a_told_ai_decline_reaches_the_outbox` (Task 5).
- An outreach decline is never a recording decline: `may_record` ignores the `outreach` scope. Guard: `test: may_record_ignores_outreach` (Task 5).
- A handle that carries an outreach decline cannot be removed. Guard: `test: declined_handle_cannot_be_removed` (Task 5).
- The outbox carries a closed list of fields only; a planted note body, deal title and recording fact never appear. Guard: `test: outbox_line_carries_only_the_closed_list` (Task 6).
- A caller below the people floor gets what an empty table would give from every door that reads, and a narrowing write (a decline or a no-ai mark) is always taken and recorded whatever the floor. Guard: `test: consumer_caller_gets_nothing_from_every_people_door` (Task 1), `test: a_decline_is_recorded_below_the_floor` (Task 1) and `test: every_people_door_is_in_doors` (Task 1).
- Public repo: no client names, no real addresses or numbers in code, tests, docs or commits; fixtures use `Ana Example`, `ana@example.test`, `Example Trading Ltd`, `example.test`. Guard: the existing public-fixture repo rule; Task 3 extends its list to the new fixtures.

Codebase care:

- Layering doc: `docs/visibility.md` for what a caller may see; `crates/brain-index/src/people/mod.rs` for how people code is split.
- Pattern to follow for a gate: how the `clients` and `hours` handlers in `mcp.rs` judge `Asker::meets` against `[floors] clients` and `[floors] hours` on branch `worktree-brain-folder-policy` (the closed reply in `crates/brain/src/clients_cmd.rs`, `crates/brain/src/doors.rs:95`); a people read answers as an empty table, not that closed message, and how a door is listed in `DOORS`. Copy that shape; add no second gate.
- Pattern for a one-writer rule: `only_the_daemon_grants_a_share` in `crates/brain-repo-rules/tests/rules.rs:682`.
- Invariants: one writer for CRM tables, the people floor on every door, facts outside batches. Each is a constraint above, with the task that guards it.
- Registry classes (`CODING_STANDARDS.md:6-7`): an older binary reading a newer store or config; the upgrade-order paragraph in Decisions handles it.
- Docs that move with the code: `docs/visibility.md` (people floor), the README tool list, the release note line.

## Review Focus

1. A caller that is not the person reads a client address or phone through `person`, `crm`, `search_my_brain` or Expected: nothing, same reply as an empty table (Task 1, Task 7). Note links are stored here but nothing reads them in this plan (Not Built).
2. The config file that holds `[floors] people` is edited by a model that can write the vault. Expected: stated plainly in `docs/visibility.md`: config floors carry no accepted record, so a model that can write the config file can loosen them; this is the same limit the folder policy states for `[floors] clients` and `[floors] hours` (Task 1 docs step; pinned by `test: people_floor_limit_is_documented`).
3. A person moves company: the old membership ends and a new one starts in one batch; nothing is re-pointed (Task 4).
4. An address is removed from one person and added to another in one batch, then the batch is undone (Task 5, `test: undo_restores_moved_handle`).
5. A person who declined outreach on one address changes employer; the decline still holds on that address (Task 5, `test: decline_survives_membership_change`).

## Decisions the cold review forced (read these before the tasks; where a task body disagrees, this list wins)

Handle kinds, an ordered rule list. Email, profile, domain: many live values, one `primary` flag; a second value never deactivates the first. Phone, registry: one live value; a new one needs the `replace` verb. `replace` marks the old row `active = 0` and keeps it. Tests: `replace_handle_deactivates_old_and_keeps_it`, `a_second_email_leaves_the_first_active`.

Who may do what, an ordered list:
1. The floor judges every read first (Task 1).
2. A narrowing write (decline, no-ai mark) is taken at any floor, recorded, and answered "Recorded" truthfully.
3. A free verb (create, rename, add name or handle, memberships, links, `replace`) is a write above the floor only.
4. A guarded verb (archive, unarchive, lift a decline, remove a handle that carries a decline, remove a person) is done by the person at a terminal with a typed yes: `brain crm archive|unarchive|lift|remove-handle` (Task 7b). No agent door has them; each is a CLI command in `DOORS`, refused to every non-terminal caller. An agent's refusal points there.
5. A handle written by an agent carries `origin = 'agent'` and is not offered to a service as a send address until the person confirms it with `brain crm confirm <handle>` at a terminal, which sets `origin = 'person'`. The outbox line says `confirmed: false` meanwhile. Otherwise an agent could redirect where a service sends.

The bridge's identity: the person mints it once at a terminal with `brain callers add bridge --tier commercial --sessions none` (Task 6; rev 11 allows `--sessions none` above consumer), which prints the caller id once and stores its digest; the person puts the id in the bridge's environment as `BRAIN_CALLER`, which the CLI reads. `ConnectTool` is not touched. The first line `brain outbox` prints to an allowed caller is a header `{"format": 1, "store": "<store id>", "seq_max": N}`; a refused caller gets nothing at all, and a bridge that reads no header stops loudly ("brain refused this caller"). A restore mints a new store id through the store's existing restore path, so the bridge sees the id change and stops until the person accepts it; there is no digest check.

Line format, one JSON object per line, written in `docs/crm-bridge.md` and typed in the test fixture (Task 6): `{"seq": int, "kind": "person"|"company", "id": str, "state": "live"|"archived"|"forgotten", "thin": bool, "name"?: str, "handles": [{"kind": str, "value": str, "active": bool, "primary": bool, "confirmed": bool}], "memberships": [{"company": str, "role": str, "since": str, "until"?: str}], "links": [{"system": str, "external_id": str}], "no_ai": bool, "outreach": [{"fact_id": str, "on": "person"|"company"|"handle", "handle"?: str, "state": "declined"|"granted", "at": str}], "merged_into"?: str}`. A thin line (a person with an `ai` decline) has `thin: true`, no `name`, only email handles and `outreach`. There is no `client_state`: engagements are not built here.

Tables the Task 2 migration adds beyond that list: `bridge_lines(bridge TEXT, line_id TEXT, PRIMARY KEY (bridge, line_id))`, `batches(id, writer_kind, writer, at, label)`, `changes(id, batch, record_kind, record, verb, before, after)`, `handle_facts(id, kind, value, scope, source, state, at, evidence_key)`, `company_facts(id, company, scope, source, state, at, evidence_key)`. The store id is a `meta` row (`0001_store.sql:4`) minted at first open and again on restore. `Source` gains `Bridge` and `Import` arms; `Scope` gains `Outreach`. Registering: `store.rs` lists the migration by `include_str!`, `tests/fixtures/store/N.sql` holds the released fixture, the `TOLD` list in `rules.rs` names the new fact tables.

Upgrade order: the `Scope::Outreach` arm and the exhaustive matches (`lift.rs`, `mcp.rs`) ship in PR 3 with Task 5, and no outreach row is written until the release that holds them is installed; the first writer is the backfill, which runs after the update. A binary older than the people floor ignores `[floors] people`, so the release note says to update every seat together, and `brain status` warns about an unpinned tool as the folder policy does. An unpinned tool loses `person` on upgrade; that is intended and said in the release note.

A reply never names a hidden record. When a create meets a handle held by a record the caller may not see (a person with an `ai` decline, a marked company, or any record the floor hides), it answers "an existing record holds this handle; ask the person" with no id, name or count, and writes nothing; a stale-version reply likewise returns no record for a hidden one. Tests: `create_with_a_hidden_holder_names_no_record` (Task 4), `stale_reply_for_a_hidden_record_names_none` (Task 4), `crm_show_of_a_hidden_record_equals_show_of_a_missing_id` (Task 7).

Round 3 rulings: (1) `brain people may-record` and `note-decline` are exempt from the people floor and listed in `DOORS` as "answers a verdict only", because the recorder runs as an unknown caller and an empty table would answer "allow" for a person who declined; the test `may_record_answers_by_the_people_rule_below_the_floor` pins it, and `every_people_door_is_in_doors` finds readers by listing the tool names and CLI dispatch entries that call into `brain_index::people` or the new `crm` module (a grep in the test of the crates' call sites, with an allow list). (2) A new email with `primary: true` becomes the primary and clears the flag on the other emails without deactivating them (`new_primary_email_is_the_one_core_sends_to`). (3) `consent.rs::make` writes an outbox row (`a_created_person_reaches_the_outbox`). (4) Task 6 Files add `crates/brain/src/callers.rs`, `crates/brain/src/cli.rs` and `crates/brain/src/doors.rs`; tests `a_minted_bridge_id_is_printed_once`, `outbox_and_crm_are_in_doors`. (5) The `Scope` arms land in PR 3 with Task 5, not PR 2. (6) The spec quotes cite lines 94 and 155 after checking.

## Second executor

none

## Not Built

- Deals, pipelines, stages, engagements, relations (spec slice 4): the service keeps them and links by id. Spec non-goal "Sending mail, pitches, marketing or agreements".
- Requests, the window path and the approver (spec slice 2): every guarded verb in this plan is refused to agents and done by the person at a terminal. A request path is a later plan.
- Pairs, merge, unmerge and forget (spec slice 3): the first backfill carries no pair. Duplicates already in the service are carried as separate records with separate links.
- hours reading companies (spec slice 7).
- Notes of the old system as brain-made notes (spec Q10 step 4).
- A screen. Spec non-goal.
- Readers of `note_links`: written by `crm_tell`, read by nothing yet; the note-link gate is a later plan.
- A proposal filed on a folded-name match (spec Q2): finding returns candidates and files nothing, because pairs are not built.
- The spec's hours no-ai clause: the hours `clients` table on main has no `no_ai` column (`crates/brain-hours/migrations/brain_hours/0001_hours_truth.sql:7`), so the clause is moot until hours moves over.
- Withholding a marked company's members' words from sessions: a later plan with the sources work.
- The import commit as a request (spec Q10): the commit is a terminal and a typed yes, since requests are not built.
- Lifting a decline remotely or from a phone: only `brain crm lift` at a terminal.

## Live check

- `[after merge: owner]` A consumer-plan tool asks `person` for an address that exists only in the people store and gets nothing; a commercial seat finds it.
- `[after merge: owner]` `brain outbox --since 0` on the real store prints one line per backfilled record and no note text.

## Handoffs

- Prerequisites, each with its state at 17 Dec 21:15 and its owner. The order is the maintainers' to set.
  1. Folder policy: branch `worktree-brain-folder-policy` (head `74dcd8b2`, 17 Dec 20:12), no PR open yet, built by the model filter lane. Needed before Task 1.
  2. People wiring (`person` and `person_tell`): branch `feat/people-wiring` (head `9bcfdc57`, 6 Dec). It is not on main: its PR 90 merged into `feat/meet-watch`, whose own PR 61 was closed unmerged, and the chain is 55 commits ahead of main. It needs a fresh PR from `feat/people-wiring` after merging main in, and review. No owner yet. Needed before Task 7, and before Task 5 (it rewrites `consent.rs`).
  3. CRM design spec: branch `worktree-brain-crm-spec` (head `f25b2072`, 7 Dec), docs only, no PR. It needs a docs PR to main. No owner yet. Needed so the plan's **Spec:** path exists.
- The folder policy build: Task 1 uses its `Asker::meets`, `DOORS` and the `[floors]` shape (the folder policy lane's own answer: config shape, no `floor_id` column).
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
- Create: `crates/brain/src/people_gate.rs` and `crates/brain/tests/it/people_floor.rs` (with their `mod` lines in `crates/brain/src/lib.rs` and `crates/brain/tests/it/main.rs`)
- Modify: `crates/brain/src/config.rs` (add `people` to `FloorsConfig`, a table of the same shape as `clients` and `hours`), `crates/brain/src/doors.rs`, `crates/brain/src/mcp.rs` (the `person` and `person_tell` handlers), `crates/brain/src/people.rs` (the `brain people` CLI), `docs/visibility.md`
- Create: `crates/brain/src/people_gate.rs`
- Create: `crates/brain/tests/it/people_floor.rs`

**Interfaces:**
- Consumes: `FloorsConfig` (folder policy, `config.rs:62`), `Asker::meets(&Floor) -> bool`, `DOORS`.
- Produces: `pub fn people_gate(config: &Config, asker: &Asker) -> Gate` where `Gate::{Open, Closed}`; every door in Tasks 7 and 8 calls it first and answers `Closed` as an empty table. `[floors] people` reads per call; absent means `commercial`, not open.

- [ ] **Step 1: Write the failing tests** in `people_floor.rs`: a store holding `Ana Example` with `ana@example.test`; a consumer-tier MCP caller, an unknown caller and a non-terminal CLI each call every existing people door (`person`, `person_tell`) and get a reply byte-equal to the same call against an empty store; a commercial caller and the person at a terminal get the record. Name: `consumer_caller_gets_nothing_from_every_people_door`. A malformed `[floors] people` value is held as `owner` (`malformed_people_floor_fails_closed`). `brain people may-record` and `note-decline` are exempt from the floor (Round 3 ruling 1): `may_record_answers_by_the_people_rule_below_the_floor` makes an unknown caller ask about a person with a recording decline and expects deny, and about one with none and expects allow. The CLI is dispatched before clap (`main.rs:56`), so the door test lists that dispatch table explicitly. `a_decline_is_recorded_below_the_floor`: a consumer caller's `person_tell` decline is stored and answered "Recorded". A second test `every_people_door_is_in_doors` fails when a tool, command or hook that reads `people`, `companies` or `person_handles` is not in `DOORS` with `[floors] people` as its enforcing call.
- [ ] **Step 2: Run** `scripts/test.sh -p brain people_floor` and see both fail (no floor exists).
- [ ] **Step 3: Implement** `people_gate` and add `person`, `person_tell` (and later `crm`, `crm_tell`, `brain crm`, `brain outbox`) to `DOORS`. Default is `commercial` when the key is absent. Mutation: change the default to open; the first test goes red.
- [ ] **Step 4: Docs.** Add the people floor to `docs/visibility.md` in the book's voice, naming the config limit (Review Focus 2) and that people records are in no folder, so the folder floors do not reach them. Test `people_floor_limit_is_documented` greps the section.
- [ ] **Step 5: Run** the two tests and `scripts/test.sh -p brain --no-fail-fast`; expect pass. Commit `feat: people records sit behind a floor of their own`.

## Task 2: The identity migration

**Files:**
- Create: `crates/brain-index/migrations/store/NNNN_crm_identity.sql`
- Modify: `crates/brain-index/tests/it/migrations.rs`, `crates/brain-index/src/store.rs` (register the migration; `mark_restored` at `store.rs:616-640` mints a fresh `store_id` by upsert instead of `INSERT OR IGNORE`, test `a_restore_mints_a_new_store_id`), `crates/brain-index/tests/fixtures/store/` (the released fixture), `crates/brain-repo-rules/tests/rules.rs` (the `TOLD` list), `crates/brain-index/src/lib.rs` and `crates/brain-index/tests/it/main.rs` (module lines)

**Interfaces:**
- Produces tables (all `id TEXT PRIMARY KEY`, uuid v7): `companies(id, display_name, created_at, version)`, `company_names(id, company, name, folded, origin)`, `person_handles(id, person, kind, value, origin, active, since)`, `company_handles(id, company, kind, value, origin, active, since)`, `links(id, record_kind, record, system, external_id)` unique on `(system, external_id)`, `note_links(id, record_kind, record, note)`, `archived(record_kind, record, at)`, `memberships(id, person, company, role, since, until)`, `batches`, `changes`, `outbox(seq INTEGER PRIMARY KEY AUTOINCREMENT, record_kind, record)`, `handle_facts`, `company_facts`; and `ALTER TABLE people ADD COLUMN version INTEGER NOT NULL DEFAULT 0`, plus the tables and `store_id` the Decisions section lists. The handle tables also carry `primary_flag`, `confirmed` and `origin`.
- `person_handles.active` is 1 for the live value and 0 for a replaced one; replaced rows stay (handle history, so a stale address can be traced). Kinds are open text, read through an enum with an unknown arm.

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
- [ ] **Step 3: Implement** the parser (a table of kinds, an unknown kind passes through trimmed) and the finders; reuse `people::fold_chars` (the exported name) for the fold.
- [ ] **Step 4: Run** and pass. Commit `feat(people): find a record by handle, then by name`.

## Task 4: One writer, with batches and the outbox

**Files:**
- Create: `crates/brain-index/src/crm/write.rs`
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain-index/tests/it/crm_write.rs`

**Interfaces:**
- Produces: `pub fn write(store: &mut Store, writer: Writer, changes: Vec<Change>) -> Result<BatchId, WriteError>` with `Writer::{Person, Agent(session), Bridge(name), Import, Daemon}` and verbs: create, rename, add or remove a name, add a handle (many live values for email, profile and domain; `replace` for phone and registry, as the Decisions list says; never deletes one), remove a handle, add a link, start and end a membership, archive. A change naming an older `version` returns `WriteError::Stale(record)` and writes nothing. Creating with a handle one live record holds writes nothing and returns that record; creating with an equal folded name writes and returns the candidate.
- Every successful write inserts `changes` rows (before and after as JSON) and one `outbox` row per touched record, in the same transaction. A creation or change by an agent with no session id is writer `unknown`.

- [ ] **Step 1: Failing tests**: `outbox_row_commits_with_the_change` (kill the transaction after the insert; neither row exists), `stale_version_writes_nothing`, `moving_a_person_ends_one_membership_and_starts_another_in_one_batch`, `replace_handle_deactivates_old_and_keeps_it`, `a_second_email_leaves_the_first_active`, `new_records_get_uuid_v7_ids`, `create_with_a_hidden_holder_names_no_record`, `stale_reply_for_a_hidden_record_names_none`, `create_with_held_handle_returns_the_record_and_writes_nothing`, and the repo rule `only_crm_write_changes_crm_tables`: it names the table list (`companies`, `company_names`, `person_handles`, `company_handles`, `links`, `note_links`, `archived`, `memberships`, `batches`, `changes`, `outbox`, and `people` and `person_names` when a CRM verb writes them; `consent.rs::make` is the people code's own path and is listed as allowed). A planted `INSERT INTO companies` outside `crm::write` fails it; mutate to show red.
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement** `write`; the repo rule is a lexical guard in the shape of `only_the_daemon_grants_a_share`.
- [ ] **Step 4: Run** and pass. Commit `feat(people): one writer for records, with a batch and an outbox row`.

## Task 5: Undo, and the facts that undo never touches

**Files:**
- Create: `crates/brain-index/src/crm/facts.rs`
- Modify: `crates/brain-index/src/crm/write.rs`, `crates/brain-index/src/people/consent.rs`, `crates/brain-index/src/people/lift.rs` and `crates/brain/src/mcp.rs` (the exhaustive matches on `Scope`), `crates/brain-index/src/sessions.rs` (the `FENCES` list, so handle and company declines are mirrored into the cache and survive a restore), `crates/brain-repo-rules/tests/rules.rs`
- Create: `crates/brain-index/tests/it/crm_facts.rs`

**Interfaces:**
- Produces: `pub fn undo(store, writer, batch: BatchId) -> Result<BatchId, UndoError>` (an agent undoes only its own session's batch; any other is `UndoError::NotYours`, which is refused in this plan, see Not Built); `pub fn note_outreach(store, subject: Subject, state, source: Source)` writing `person_facts`, `company_facts` or `handle_facts` with scope `outreach`, and a `company_facts` scope `ai` for a company marked no-ai; `pub fn may_contact(store, handle: &Handle) -> bool` by the people decision (per source latest by `(at, id)`, decline beating grant at one instant, a `told` grant newest of all lifts), read across a person's memberships since any company decline.
- Fact writes add an outbox row in their own transaction and belong to no batch.

- [ ] **Step 1: Failing tests**: `undo_leaves_facts`, `undo_restores_moved_handle` (Review Focus 4), `decline_survives_membership_change` (Review Focus 5), `declined_handle_cannot_be_removed`, `may_record_ignores_outreach`, `company_decline_covers_a_member_who_left_after_it`, `undo_of_a_create_archives_a_record_holding_a_fact`, `undo_refused_after_a_later_change_names_the_record`, `an_agent_cannot_lift_a_decline` (a `person_tell granted` and a `crm_tell` lift attempt each return the terminal refusal and write nothing), `a_told_ai_decline_reaches_the_outbox` (the existing `note_decline` path now writes an outbox row), `a_decline_is_mirrored_to_the_cache`, `a_new_decline_reaches_the_outbox`.
- [ ] **Step 2: Run** and see them fail.
- [ ] **Step 3: Implement.** Route every fact insert, including the existing `note_decline`, through `people::facts`, and extend the repo rule to all three fact tables. Reuse the decision in `consent.rs`; add the `Outreach` scope arm and keep `may_record` reading only the recording and `ai` scopes. `crm` show (Task 7) calls `may_contact`.
- [ ] **Step 4: Run** and pass. Commit `feat(people): outreach declines on handles, people and companies, and undo of an agent's own batch`.

## Task 6: The outbox contract and the bridge's caller

**Files:**
- Create: `crates/brain-index/src/crm/outbox.rs`, `docs/crm-bridge.md`
- Modify: `crates/brain/src/callers.rs` and `crates/brain/src/cli.rs` (a new `brain callers add <name> --tier T --sessions none` at a terminal, reusing `callers::mint` and `confirm`; it prints the id once and keeps only its digest, the person stores the id in the bridge's environment), `crates/brain/src/doors.rs` (`outbox`, `crm`, `crm take`, `crm import`, `callers add`)
- Tests also: `a_minted_bridge_id_is_printed_once`, `outbox_and_crm_are_in_doors`, `a_removed_handle_is_a_line_with_active_false`, `an_agent_handle_line_says_confirmed_false`
- Modify: `crates/brain/src/cli.rs` (the `brain outbox` command)
- Create: `crates/brain/tests/it/outbox.rs`

**Interfaces:**
- Produces: `brain outbox [--since <seq>] [--limit N]` prints the header, then the lines of the format in the Decisions section, as each record is now, for each `outbox` row after `seq`. `state` is `live` or `archived`. The closed list is the spec's Q9 out list narrowed to what this plan stores: ids, names, domain and email handles with `active`, current memberships, links, the no-ai mark, outreach facts. A person with an `ai` decline is sent with id, email handles and outreach facts only. The command is a door: it is in `DOORS` and gated by `people_gate`; the person at a terminal and a pinned bridge caller meet it, a consumer caller does not.
- The bridge reaches it as its pinned caller (`BRAIN_CALLER`). Tests of this task: `a_bridge_without_a_caller_gets_no_header`, `a_consumer_caller_is_refused_at_crm_find_take_and_import`.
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

- [ ] **Step 1: Failing tests** in `crm_tools.rs`: one per tool path through a real MCP server over a temp store: `crm_finds_by_handle`, `crm_show_of_a_hidden_record_equals_show_of_a_missing_id`, `crm_tell_batches_one_move`, `guarded_verb_is_refused_with_where_to_go`, `marked_company_is_in_no_reply`, `person_with_ai_decline_is_in_no_reply`, `tools_list_has_no_verb_that_lifts_a_decline`, and the Task 1 differential repeated for `crm` and `crm_tell`.
- [ ] **Step 2: Run**; expect fail.
- [ ] **Step 3: Implement** by calling `crm::find` and `crm::write` only; no SQL in the tool layer (the repo rule from Task 4 holds it).
- [ ] **Step 4: Run** and pass. Commit `feat(people): crm and crm_tell, and handles on person`.

## Task 7b: The terminal verbs

**Files:** Modify `crates/brain/src/crm_cmd.rs`, `crates/brain/src/doors.rs`. Create `crates/brain/tests/it/crm_terminal.rs`.

**Interfaces:** `brain crm archive|unarchive|lift|remove-handle|confirm <id or handle>`: each needs a terminal and a typed yes with its label (the folder policy's prompt), refuses every non-terminal caller, is in `DOORS`, and writes through `crm::write` or the fact writer as writer `Person`. `lift` writes a `told` grant, the only way an outreach decline ends.

- [ ] **Step 1: Failing tests** `terminal_verbs_refuse_a_pipe`, `lift_ends_a_decline_and_reaches_the_outbox`, `confirm_makes_an_agent_handle_sendable`, `remove_handle_refuses_a_declined_handle_until_lifted`, `archive_is_undoable_by_unarchive`.
- [ ] **Step 2: Run**; expect fail. **Step 3: Implement.** **Step 4: Run**; expect pass. Commit `feat(people): the person's own verbs at a terminal`.

## Task 8: Lines in, and the first load

**Files:**
- Create: `crates/brain-index/src/crm/lines_in.rs` (inserts facts only through `people::facts`)
- Modify: `crates/brain/src/cli.rs` (`brain crm take`, `brain crm import`), `docs/crm-bridge.md`
- Create: `crates/brain/tests/it/crm_take.rs`

**Interfaces:**
- Produces: `brain crm take --bridge <name>` reads JSON lines on stdin, each with its own `line_id`, in one transaction per run. Taken: an outreach decline on a handle, company or person (fact writer, source `bridge`; an unsubscribe is a decline on its address); a new person or company by handle (through Task 4's create); a link (the service's id for a record brain sent). Refused and counted, the rest of the run taken: archive, merge, lifting anything, a recording or `ai` fact, a no-ai mark. `bridge_lines(bridge, line_id)` keeps every line id taken; a line taken before changes nothing.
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
