# brain people Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps people (typed identity, handles, consent facts, links to notes), and the capture sources that exist ask one function before they record.

**Architecture:** A `people` module inside `brain-index`, which owns the store's private connection and migrations (no new crate, so `LAYERS` is untouched). A store migration adds the tables. `people::consent::may_record` is the only reader of consent facts, held by a repo-rules text scan. Matching is deterministic; a small `LocalModel` seam may propose, never decide. The unix socket client lives in `brain-platform`.

**Tech Stack:** Rust, rusqlite, uuid v7, `unicode-normalization` and `hmac` (both new to brain's `Cargo.lock`, CI uses `--locked`: add both, name each with its licence in the commit).

**Spec:** `docs/omit/specs/2026-12-03-brain-people.md`

**Repo:** `~/dev/brain`

Own-store plan 1 (`plan/own-store-0-7`) must be merged first. Task 1 re-reads the store as merged: its migration list is `MIGRATIONS` in `crates/brain-index/src/store.rs`, and NNNN is the next free number on the executing branch.

## Global Constraints

- "Store migrations may only add." (the repo rule `store_migrations_only_add`). Guard: the rule itself, run in Task 1, which also adds the people tables to `told()` so the rule protects declines; a `<n>.sql` upgrade fixture is added in the same task.
- Every people table has a declared TEXT primary key. Guard: test: `people_tables_have_a_text_primary_key` (`PRAGMA table_info`: each table has one pk column, type TEXT), Task 1.
- `Handle` is built only in `people/handle.rs`. Guard: test: `handle_literals_live_only_in_handle_rs` (a `brain-repo-rules` text scan for `Handle {` outside it), Task 2.
- `person_facts` and `person_tombstones` are read only in `people/consent.rs`. Guard: test: `consent_rows_are_read_only_in_consent_rs` (scan of all source for the table names outside `consent.rs`, the migration and `forget.rs`'s delete), Task 4. The scan covers `crates/brain-index` and `crates/brain`.
- `may_record` never touches a model, a socket or the network, and writes nothing. Guard: test: `consent_module_names_no_model_or_socket` (scan of `consent.rs`), test: `may_record_writes_nothing` (store file bytes unchanged), Task 4.
- `may_record` stays indexed. Guard: test: `may_record_uses_the_indexes` (`EXPLAIN QUERY PLAN` shows no full scan of `person_facts`, `person_handles` or `person_names`), Task 4.
- Every capture source in `CAPTURE_SOURCES` calls `may_record`. Guard: test: `every_capture_source_asks_may_record`, Task 8.
- No real personal data in tests or fixtures: names and handles are `Ana Example`, `+64 21 555 0100`, `ana@example.test`. Guard: test: `people_fixtures_hold_only_example_data` (scans `crates/brain-index/tests` and `crates/brain/tests` for any phone number or address not under `example.test` or `555 01xx`), Task 2.
- No em or en dashes, no emojis in code, strings or docs. Guard: the repo's existing copy rule, confirmed to cover the new files in Task 1.
- Every writer takes the store's existing `writer.lock`. Guard: test: `two_writers_do_not_lose_a_decline` (two threads each `note_decline`; both rows present), Task 3.

Codebase care:
- Layering: `ARCHITECTURE.md`; `layers_point_down` in `crates/brain-repo-rules/tests/source.rs`. Platform code (`std::os::`, `cfg(unix)`) lives only in `brain-platform` (`platform_code_lives_in_one_crate`).
- Pattern: MCP tools record their calls through `calls::counted` (`crates/brain/src/calls.rs`) so arguments are counted, not stored; note text in replies goes through `fence::escape` (`crates/brain/src/fence.rs`). Atomic writes by `write_atomic` imported by name.
- Invariant: A decline is never lost to a merge, undo, forget, sync or an older release. Prevents a recorded person who said no. Binds: T3, T4, T5, T7.
- Invariant: a fact or a name typed by a guest never reaches a trace, a log or a model input but the `LocalModel` seam. Prevents a name persisting past `forget`. Binds: T6, T7, T8.
- Registry classes: read `CODING_STANDARDS.md` and `standards/defects.json` at execution (`omit-run standards <repo root>`) and copy the matching rows here.
- Docs that move: `ARCHITECTURE.md` (the module and the two hidden subcommands), `README.md` (the two tools, held to its word rules and its Limits-names-a-test rule), the tool-count test.

## Review Focus

- Two guests share a typed name, one declined: both held for `record`, neither merged. Pinned in Task 3.
- A decline made in meet, the person merged into another, the merge undone. Pinned in Task 5.
- A store row with a scope this release does not know. Pinned in Task 4.
- The model socket answers slowly or outside the fixed set. Pinned in Task 6.
- `forget` on a declined person, then the same phone or the same typed name appears. Pinned in Task 7.
- The store is missing or being replaced when a hidden subcommand runs. Pinned in Task 8.

## Second executor

none

## Not Built

- A person file in the vault, and a derived summary cache (spec Q1; a later spec).
- Bulk reading of old notes into people (spec, Not in this spec).
- Phone parsing for regions other than NZ: a local number with another region configured stays a name (v1 limit, `a_local_number_in_another_region_is_not_a_handle`).
- The recorder's Swift change, the watch loop and `/device/live` `label`: the consent lane's plan (Handoffs). brain's `meetings.rs` has no watch mode today, so the first `CAPTURE_SOURCES` entry is added by that plan.
- The resident's request ops (Handoffs).
- Desk adopting brain people.

## Live check

- [after merge: chief of staff] With the resident running and `local_model.socket` set, one pass proposes a known same-person pair on synthetic people and leaves a different pair alone.
- [after merge: chief of staff] The recorder's Swift call to the two hidden subcommands, with a one second timeout, on a real Mac.
- [after merge: chief of staff] A real brain meet call with a synthetic guest who previously declined goes `not clean` on the first poll.

## Handoffs

- Meet consent lane (via chief of staff): the changes in spec Q7 (`label`, Q1 rewording, anti-goal note, new test, the consent page copy for Robin, the not-live-room limit); the recorder calls the two hidden subcommands (JSON on stdin, one second timeout, a timeout is `not clean`); the lane's brain-watch plan, which edits `notes_dir` in `meetings.rs`, adds `crates/brain/src/meetings.rs` or its watch module to `CAPTURE_SOURCES` with a real call, and gates hand-run `brain meet` names (`Record.swift:72`).
- Omit-monorepo lane (via chief of staff): resident request ops `people_pair` (payload `{a: Card, b: Card}`, answer `{"answer": "same"|"different"|"unsure"}`) and `people_mention` (payload `{text, known: [Card]}`, answer `{"indexes": [int]}`), JSON-schema constrained like its link slot (`crates/resident/src/link.rs`), a new `Request` variant each; and the CRM bridge that writes `person_links` and the `crm` `ai` facts.
- brain whatsapp lane (via chief of staff): one `may_record` call per message author; drop a denied sender in a group; keep nothing from a denied one-to-one chat; add its module to `CAPTURE_SOURCES`.
- brain mail gist (via chief of staff): asks `may_record` with scope `ai`; add its module to `CAPTURE_SOURCES`.

## Library contract

| question | answer | library file:line |
|---|---|---|
| who is the author of a resident reply | the daemon, on a socket that admits only admin peers | `docs/runbooks/resident-install.md` step "The local model" (omit-monorepo) |
| when does the resident fail before a connection | socket missing, daemon not running, model loading, memory pressure | same runbook; read the resident's `link.rs` error cases at execution |
| what persists on the resident's side | nothing of brain's: a request is answered and dropped; confirm at execution in `crates/resident/src/jobs.rs` | read at execution |

---

### Task 1: The store tables

**Files:**
- Create: `crates/brain-index/migrations/store/NNNN_people.sql`, an upgrade fixture `crates/brain-index/tests/fixtures/store/<n>.sql` (as the existing fixtures are named)
- Modify: `crates/brain-index/src/store.rs` (`MIGRATIONS` and `told()`)
- Test: `crates/brain-index/tests/it/people_schema.rs` (and its `mod` line)

**Interfaces:**
- Produces: tables `people`, `person_names`, `person_handles`, `person_facts`, `person_notes`, `person_links`, `person_merges`, `person_pairs`, `person_tombstones`, and the meta key `people_key` (32 random bytes, made on first use).

- [ ] **Step 1: Write the failing tests**: `people_tables_have_a_text_primary_key`, `person_handles_are_unique_by_kind_and_value`, `person_facts_state_is_closed` (insert `state = 'maybe'` fails), `person_pairs_are_stored_in_order` (`a < b` CHECK), `every_released_store_upgrades_with_what_it_was_told` gains the people fixture, `an_unknown_kind_read_from_a_newer_release_is_kept` (a handle row with kind `signal` survives a read and rewrite of its person).
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain-index people_schema`. Expected: FAIL, tables missing.
- [ ] **Step 3: Write the migration.** Columns as spec Q1 and Q4. CHECKs on `people.kind`, `people.made_by`, `person_facts.state`, `person_pairs.state` and `by`, `person_notes.via` and `state`. None on `person_handles.kind`, `person_facts.scope` and `source`. Every table has a declared text primary key; tables with a natural key use it (`person_handles(kind, value)` as one `TEXT` key `kind || ':' || value` column named `key`, `person_names(person || ':' || folded)`, and so on), so `person_merges.moved` can name rows by key. Add the table names to `told()`.
- [ ] **Step 4: Run the tests and `cargo nextest run -p brain-repo-rules`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(store): people tables`.

### Task 2: Handles and names

**Files:**
- Create: `crates/brain-index/src/people/mod.rs`, `handle.rs`, `name.rs`
- Modify: `crates/brain-index/src/lib.rs`, `crates/brain-index/Cargo.toml`, `crates/brain/src/config.rs` (`people.region`, default unset)
- Test: `crates/brain-index/tests/it/people_handle.rs`, `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- Produces: `Region` (an ISO country code string, only `NZ` is parsed in this release), `Handle { kind: Kind, value: String }` (fields private), `Handle::parse(raw: &str, region: Option<&Region>) -> Option<Handle>`, `Kind::{Email, Phone, WaLid, Unknown(String)}`, `Name::new(raw: &str) -> Option<Name>`, `Name::folded() -> &str`.

- [ ] **Step 1: Write the failing tests.** `handle_parse_matches_the_desk_vectors`: copy the input and expected-output table from desk's `crates/people/tests/it/handle.rs` (omit-monorepo), with region NZ. `a_plus_number_parses_with_no_region`, `a_local_number_with_no_region_is_not_a_handle`, `a_local_number_in_another_region_is_not_a_handle`, `a_whatsapp_address_is_a_phone`, `name_fold_ignores_case_marks_and_spaces`, `handle_literals_live_only_in_handle_rs`, `people_fixtures_hold_only_example_data`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above, porting desk's rules with the region argument. Add `unicode-normalization` and name its licence in the commit.
- [ ] **Step 4: Run the tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): typed handles and names`.

### Task 3: Finding and making people, and noting a decline

**Files:**
- Create: `crates/brain-index/src/people/find.rs`, `crates/brain-index/src/people/note.rs`
- Test: `crates/brain-index/tests/it/people_find.rs`

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces: `Who { handles: Vec<Handle>, names: Vec<Name> }`, `PersonId` (uuid, built only here), `resolve(store: &Store, who: &Who) -> Result<Resolved>` where `Resolved { people: Vec<PersonId>, by: Vec<By> }` and `By::{Handle, Name}` (read only, every name match, following `merged_into`), `make_from_source(store, name, handles, source) -> Result<PersonId>`, `ensure_self(store, name) -> Result<PersonId>`, `note_decline(store, name: &Name, handles: &[Handle], source: Source, evidence: Option<&str>) -> Result<PersonId>` (resolves, makes a person if none matches, appends a `declined, record` fact, idempotent per person, scope, source and evidence; takes `writer.lock`).

- [ ] **Step 1: Write the failing tests**: `exact_handle_finds_the_person`, `handles_naming_two_people_propose_never_merge`, `a_name_match_returns_every_person`, `a_name_match_never_merges`, `a_new_phone_with_a_declined_name_still_denies` (asserted once Task 4 exists; here: resolve returns the declined person by name), `two_anas_one_declined_blocks_both_for_record_only` (resolve returns both), `two_phones_are_two_people`, `note_decline_makes_a_person_when_none_matches`, `note_decline_is_idempotent`, `two_writers_do_not_lose_a_decline`, `an_empty_who_resolves_to_nobody`, `a_stranger_count_makes_no_person`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the Q2 decision list. `ensure_self` is called by setup when the user's name is first known; `kind = self` people are skipped by consent.
- [ ] **Step 4: Run the tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): find, make, note a decline`.

### Task 4: Consent facts and `may_record`

**Files:**
- Create: `crates/brain-index/src/people/consent.rs`
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Test: `crates/brain-index/tests/it/people_consent.rs`

**Interfaces:**
- Consumes: Task 3.
- Produces: `Scope::{Record, Ai, Unknown(String)}`, `Source::{Meet, Whatsapp, Call, Mail, Crm, Told, Unknown(String)}`, `Why::{Declined, Tombstone, Unreadable}`, `Verdict::{Allow, Deny { person: Option<PersonId>, since: Option<Timestamp>, source: Option<Source>, why: Why }}`, `may_record(store: &Store, who: &Who, scope: Scope) -> Verdict`, `told_grant(store, person, scope, evidence_note: &str) -> Result<()>` (refused unless `evidence_note` is a note id in `notes`), `told_lift(store, key: LiftKey, evidence_note: &str) -> Result<usize>` (deletes matching tombstones).

- [ ] **Step 1: Write the failing tests**, one per spec Q3 row: `unreadable_store_denies` (garbage store file, reason `Unreadable`), `any_sources_latest_decline_denies`, `a_newer_told_grant_lifts_older_declines`, `a_told_grant_with_a_missing_note_is_refused`, `equal_times_deny`, `a_decline_made_at_the_same_instant_as_a_grant_wins`, `a_grant_cannot_be_dated_before_the_no_it_lifts`, `unknown_scope_decline_denies`, `a_meet_ok_writes_no_fact` (run a recorder-shaped call over a guest with consent ok; assert zero rows in `person_facts`), `a_name_match_never_grants`, `a_new_phone_with_a_declined_name_still_denies`, `self_is_never_denied`, `an_empty_who_allows_and_the_source_must_name_who`, `a_forgotten_declined_name_still_denies`, `a_told_lift_removes_a_tombstone`, `a_lift_without_the_evidence_note_is_refused`, `may_record_writes_nothing`, `may_record_uses_the_indexes`, `consent_module_names_no_model_or_socket`, `consent_rows_are_read_only_in_consent_rs`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the ordered decision list. One read per call. Order facts by `(at, id)` with a decline winning an `at` tie. Any error is `Deny(Unreadable)`.
- [ ] **Step 4: Run the tests plus `cargo nextest run -p brain-repo-rules`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): consent facts and may_record`.

### Task 5: Merging, refusing and the deterministic proposer

**Files:**
- Create: `crates/brain-index/src/people/merge.rs`, `crates/brain-index/src/people/propose.rs`
- Test: `crates/brain-index/tests/it/people_merge.rs`

**Interfaces:**
- Produces: `propose(store, a, b, Evidence, By) -> Result<()>` (stores the pair ordered), `accept(store, a, b) -> Result<MergeId>`, `refuse(store, a, b)`, `undo(store, MergeId) -> Result<()>`, `Evidence::{SameName, SharedHandle, SameLink, Model}`, `propose_pass(store, limit: usize) -> Result<usize>`. `person_merges.moved` is JSON `{table: [natural keys]}`.

- [ ] **Step 1: Write the failing tests**: `undo_restores_every_fact_exactly`, `a_decline_survives_merge_undo_forget_and_a_newer_release` (one assertion per step), `a_refused_pair_is_never_proposed_again`, `a_refusal_holds_for_the_swapped_pair`, `a_merge_into_self_is_refused`, `an_undo_that_clashes_changes_nothing`, `same_name_proposes`, `different_phones_do_not_propose`, `same_crm_link_proposes`, `a_pass_is_bounded`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement.** Facts are never moved; consent reads follow `merged_into`.
- [ ] **Step 4: Run the tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): merge, refuse, undo, deterministic proposals`.

### Task 6: The local model seam

**Files:**
- Create: `crates/brain-index/src/people/model.rs`, `crates/brain-platform/src/local_socket.rs`
- Modify: `crates/brain/src/config.rs` (`local_model.socket`, off by default), `crates/brain/src/daemon.rs` (a model thread beside `recheck`: started and joined the way `recheck` is, never on the main loop), `crates/brain/src/cli.rs` (`brain status` line)
- Test: `crates/brain-index/tests/it/people_model.rs`

**Interfaces:**
- Produces: `brain_platform::local_socket::ask(path: &Path, request: &[u8], timeout: Duration) -> Result<Vec<u8>, Unavailable>` (on Windows always `Unavailable`), `trait LocalModel { fn judge_pair(&self, a: &Card, b: &Card) -> Result<Pair, Unavailable>; fn mentions(&self, text: &str, known: &[Card]) -> Result<Vec<usize>, Unavailable> }`, `SocketModel`, `Pair::{Same, Different, Unsure}`, `Card { name, handles, line }`, `MENTION_TEXT_MAX` (the short-text limit, 4,000 characters), `model_pass(store, model: &dyn LocalModel, limit: usize, deadline: Instant) -> Result<usize>`.

- [ ] **Step 1: Write the failing tests** against a fake unix socket server (the boundary brain does not own): `matching_works_with_the_model_off` (the Task 3 and 4 scenarios with no config), `a_model_answer_outside_the_fixed_set_is_dropped`, `a_same_answer_becomes_a_proposal_only`, `a_different_answer_refuses_nothing`, `a_mention_index_outside_the_list_is_dropped`, `a_note_over_the_limit_is_not_sent`, `a_slow_model_stops_at_the_deadline`, `an_ai_declined_person_is_not_sent_even_locally`, `a_socket_that_never_answers_returns_unavailable_at_the_timeout`, `model_pass_runs_only_on_the_model_thread` (a scan: `model_pass` is referenced only from `daemon.rs`'s thread and tests), `status_says_local_model_off`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement.** One new request per call; a failure is logged once per pass, never raised.
- [ ] **Step 4: Run the tests and `cargo nextest run -p brain-repo-rules` (`platform_code_lives_in_one_crate`).** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): the local model seam, optional`.

### Task 7: The tools, `due` and forget

**Files:**
- Create: `crates/brain/src/people.rs`
- Modify: `crates/brain/src/mcp.rs` (tools `person`, `person_tell`, recorded through `calls::counted`), the due listing, `crates/brain-index/src/people/forget.rs`, `crates/brain-index/src/people/links.rs` (`link_note(store, person, note, via, by)`), `README.md`, `ARCHITECTURE.md`
- Test: `crates/brain/tests/it/people_tools.rs` (and its `mod` line); the tool-count test (`the_server_lists_the_twelve_tools`) updated to fourteen

**Interfaces:**
- Produces: `person {query}` and `person_tell {action, ...}` with actions `alias`, `handle`, `declined`, `granted` (needs `note`), `lift` (needs `note`), `accept`, `refuse`, `merge`, `undo`, `link`, `unlink`, `forget`; `forget(store, person) -> Result<()>`; `link_note`.

- [ ] **Step 1: Write the failing tests**: `ai_decline_hides_a_person_from_the_tool_reply` (name, handles and linked notes all absent; a person with no decline present as the control), `typed_names_are_fenced`, `person_args_are_not_traced` (after a call, `traces.db` holds no name or handle), `forget_keeps_keyed_hashes_and_the_decline`, `forget_with_no_decline_removes_the_person`, `a_forgotten_declined_phone_and_name_are_denied_via_tombstones`, `due_names_notes_from_before_a_decline`, `due_lists_open_proposals`, `people_are_not_in_a_room_or_shared_folder`, `a_source_attendee_link_is_accepted_at_once_and_a_mention_waits`, `the_server_lists_the_fourteen_tools`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement.** `forget` writes `HMAC-SHA256(people_key, kind || ':' || value)` for handles and `HMAC-SHA256(people_key, 'name:' || folded)` for names into `person_tombstones` when a decline stands. Add `hmac` and name its licence in the commit.
- [ ] **Step 4: Run the tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): the person tools, due and forget`.

### Task 8: The hidden subcommands and the source rule

**Files:**
- Modify: `crates/brain/src/cli.rs`, `crates/brain/src/people.rs`, `crates/brain-repo-rules/tests/rules.rs`
- Test: `crates/brain/tests/it/people_cli.rs`

**Interfaces:**
- Produces: hidden `brain people may-record` and `brain people note-decline`, each reading a JSON batch from stdin (`{scope, who: [{names, handles}]}`) and answering one JSON line (`[{"deny": bool, "why": ...}]` in the input order); `may-record` exits 0 allow, 1 deny, anything else deny. They bypass the `Updating` handling of `cli::run` (`cli.rs:421-428`), so a missing, locked or half-migrated store is exit 2 and never 0. `CAPTURE_SOURCES: &[&str]` in the rules test, empty until a source plan adds its module.

- [ ] **Step 1: Write the failing tests**: `may_record_exit_codes` (0, 1, a panic, bad stdin and a missing store all map to a non-zero deny), `a_missing_store_denies`, `a_name_is_never_in_argv` (a name given as an argument is refused), `note_decline_is_idempotent_over_stdin`, `a_batch_answers_in_input_order`, `every_capture_source_asks_may_record` (reads each module in `CAPTURE_SOURCES`; one with no `may_record(` call expression outside comments and strings fails, an entry for a missing file fails; with an empty list it is shown red by a planted entry in its own test and green on the real list).
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** both subcommands over Tasks 3 and 4.
- [ ] **Step 4: Run the tests plus `scripts/test.sh`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): subcommands for the recorder, and a rule for sources`.
