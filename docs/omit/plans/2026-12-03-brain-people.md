# brain people Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain keeps people (typed identity, handles, consent facts, links to notes), and the capture sources that exist ask one function before they record.

**Architecture:** A `people` module inside `brain-index`, which owns the store's private connection and migrations (no new crate, so `LAYERS` is untouched). A store migration adds the tables. `people::consent::may_record` is the only reader of consent facts for a decision, held by a repo-rules text scan. Matching is deterministic; a small `LocalModel` seam may propose a pair, never decide. The unix socket client lives in `brain-platform`.

**Tech Stack:** Rust, rusqlite, uuid. `unicode-normalization` is already in `Cargo.lock` (through rmcp): add it as a `brain-index` dependency at the locked version and confirm `cargo build --locked`. `hmac` is new: take the release that matches the locked `sha2` (0.11 pairs with hmac 0.13), update `Cargo.lock`, and name it and its licence in the commit. The key's 32 random bytes come from two `Uuid::new_v4()` values: enable the `v4` feature of the workspace `uuid` in `brain-index`'s `Cargo.toml` (it has only `v7` and `serde` today). No randomness crate is added.

**Spec:** `docs/omit/specs/2026-12-03-brain-people.md`

**Repo:** `~/dev/brain`

Own-store plan 1 (`plan/own-store-0-7`) must be merged first, and lifting a decline (Task 7) needs own-store plan 2's `brain_platform::dialog`. Task 1 re-reads the store as merged: its migration list is `MIGRATIONS` in `crates/brain-index/src/store.rs`, and NNNN is the next free number on the executing branch. The store's connection field `Store.conn` is private (`store.rs:108-110`); Task 1 makes it `pub(crate)` so the sibling `people` module can use it, and nothing outside `brain-index` can.

## Global Constraints

- "Store migrations may only add." (the repo rule `store_migrations_only_add`; spec line 48 names it). Guard: that rule, run in Task 1, which also adds every people table to `TOLD` in `crates/brain-repo-rules/tests/rules.rs:1091` so a later `DELETE FROM person_facts` fails it, and adds an upgrade fixture. The `told()` helper in `crates/brain-index/tests/it/store.rs:131` stays as is for the existing fixtures; a `told_people()` beside it reads the people tables for fixtures from this migration on.
- Every people table has one declared TEXT primary key column. Guard: test: `people_tables_have_a_text_primary_key` (`PRAGMA table_info`, one pk column of type TEXT, per table), Task 1. A composite natural key is a single text column built by the writer (`kind:value`, `person:folded`, `key:scope`).
- `Handle` is built only in `people/handle.rs`. Guard: test: `handle_literals_live_only_in_handle_rs` (a `brain-repo-rules` text scan for `Handle {` outside it), Task 2.
- A consent decision reads `person_facts` and `person_tombstones` only in `people/consent.rs`. Guard: test: `consent_rows_are_selected_only_in_consent_rs` (scan of every source file in `crates/brain-index/src` and `crates/brain/src` for `FROM person_facts`, `FROM person_tombstones` and a `JOIN` on either outside `consent.rs`; INSERT and DELETE are allowed elsewhere), Task 4. The tools and `due` read facts through `consent::facts_of(store, person) -> Vec<FactView>`, which returns rows and decides nothing.
- `may_record` never touches a model, a socket or the network, and writes nothing. Guard: test: `consent_module_names_no_model_or_socket` (scan of `consent.rs`), test: `may_record_writes_nothing` (every row of every people table, and the main and `-wal` file bytes after a checkpoint, unchanged), Task 4.
- `may_record` stays indexed. Guard: test: `may_record_uses_the_indexes` (`EXPLAIN QUERY PLAN` shows no full scan of `person_facts`, `person_handles` or `person_names`), Task 4. This replaces a wall-clock budget, which would be flaky.
- Writers never rely on `writer.lock`: the daemon holds it for its whole life (`daemon.rs:268-275`, `ARCHITECTURE.md:21,27`). Every writer opens the store the way the other command writers do, sets a busy timeout, and writes in one `BEGIN IMMEDIATE` transaction. A fact is idempotent by reading, inside that transaction, the person's latest fact for the same scope and source: the same state and evidence is a no-op, anything else appends a row. A UNIQUE key with `INSERT OR IGNORE` is not used, because it would drop a decline made after a lifting grant. `evidence_key` is `NOT NULL DEFAULT ''`, and `at` is a fixed 20-character UTC string (`YYYY-MM-DDTHH:MM:SSZ`, from one formatter, checked by `CHECK (length(at) = 20)`). Guard: test: `a_decline_is_written_while_another_connection_holds_a_write_transaction` (a second connection holds a write transaction for 200 ms; the write lands after it, within the busy timeout, with `resolve` run inside the transaction), test: `two_writers_do_not_lose_a_decline`, test: `a_decline_after_a_lifting_grant_lands`, test: `a_repeat_decline_is_a_noop`, Task 3. These are the first writes to `store.db` outside the daemon (`ARCHITECTURE.md:21` says the CLI, MCP and hooks only read the record); the precedent is `sessions.rs:578`, and Task 7 updates the Processes paragraph. WAL with a 5 s busy timeout means the daemon's `writer.lock` does not block them.
- Writers take `now: Timestamp` as an argument; clippy bans clock reads (`clippy.toml`), so the one clock call is in the binary's command layer.
- Every capture source in `CAPTURE_SOURCES` calls `may_record`. Guard: test: `every_capture_source_asks_may_record`, Task 8.
- An unreadable store never reads as "someone declined" in any text a person sees. Guard: test: `an_unreadable_store_never_says_someone_declined`, Task 4.
- Test data is invented: names and handles are `Ana Example`, `+64 21 555 0100`, `ana@example.test`. Guard: test: `people_fixtures_hold_only_example_data` (scans `crates/brain-index/tests` and `crates/brain/tests` for any phone number or address not under `example.test` or `555 01xx`), Task 2.
- No em or en dashes, no emojis in code, strings or docs. Guard: the repo's existing copy rule, confirmed to cover the new files in Task 1.

Codebase care:
- Layering: `ARCHITECTURE.md`; `layers_point_down` in `crates/brain-repo-rules/tests/source.rs`. Platform code (`std::os::`, `cfg(unix)`) lives only in `brain-platform` (`platform_code_lives_in_one_crate`).
- Pattern: MCP tools record their calls through `calls::counted` (`crates/brain/src/calls.rs`) so arguments are counted, not stored; note text in replies goes through `fence::escape` (`crates/brain/src/fence.rs`). Atomic writes by `write_atomic` imported by name.
- Compat: new config keys and the store version follow the compat rules in `CODING_STANDARDS.md` (read it at execution; this repo has no `standards/defects.json`).
- Invariant: A decline is never lost to a merge, undo, forget, sync or an older release. Prevents a recorded person who said no. Binds: T3, T4, T5, T7.
- Invariant: a name a guest typed never reaches a trace, a log or a model input but the `LocalModel` seam. Prevents a name persisting past `forget`. Binds: T6, T7, T8.
- Registry classes: read `CODING_STANDARDS.md` at execution and copy the matching rows here.
- Docs that move: `ARCHITECTURE.md` (the module and the two hidden subcommands), `README.md` (the two tools, held to its word rules and its Limits-names-a-test rule), `docs/usage.md` is not touched (it is the usage-counts page).

## Review Focus

- Two guests share a typed name, one declined: both held for `record`, neither merged. Pinned in Task 4.
- A decline made in meet, the person merged into another, the merge undone. Pinned in Task 5.
- A store row with a scope this release does not know. Pinned in Task 4.
- The model socket answers slowly, outside the fixed set, or the request is over 64 KiB. Pinned in Task 6.
- `forget` on a declined person, then the same phone or the same typed name appears, and the merge log holds no cleartext. Pinned in Task 7.
- The store is missing, locked or half-migrated when a hidden subcommand runs. Pinned in Task 8.
- A note carrying text that tells the agent to lift a decline. Pinned in Task 7.

## Second executor

none

## Not Built

- A person file in the vault, a derived summary cache, a note-mention finder, and `mention` note links (spec Q1 and Q2; later specs).
- A `self` person: the kind column allows it, but nothing makes one this release, and no source names the user as a subject.
- Bulk reading of old notes into people (spec, Not in this spec).
- Phone parsing for regions other than NZ: a local number with another region configured stays a name (`a_local_number_in_another_region_is_not_a_handle`).
- A wall-clock budget for `may_record` (replaced by `may_record_uses_the_indexes`) and a separate "nothing leaves for a consumer model" test: the tool reply is covered by `ai_decline_hides_a_person_from_the_tool_reply` and the model path by `model_input_is_built_in_one_place`.
- The recorder's Swift change, the watch loop and `/device/live` `label`: the consent lane's plan (Handoffs). brain's `meetings.rs` has no watch mode today, so the first `CAPTURE_SOURCES` entry is added by that plan.
- The resident's request op (Handoffs).
- Desk adopting brain people.

## Live check

- [after merge: chief of staff] With the resident running and `local_model.socket` set, one pass proposes a known same-person pair on synthetic people and leaves a different pair alone.
- [after merge: chief of staff] The recorder's Swift call to the two hidden subcommands, with a one second timeout, on a real Mac.
- [after merge: chief of staff] A real brain meet call with a synthetic guest who previously declined goes `not clean` on the first poll.
- [after merge: chief of staff] A decline written by `note-decline` once a second lands while the daemon reindexes (its deferred transactions in `reindex.rs` may collide with it).
- [after merge: chief of staff] The lift window opens on a real Mac and a Yes writes the grant.

## Handoffs

- Meet consent lane (via chief of staff): the changes in spec Q7, accepted by the chief 3 Dec for `label` and the Q1 reword; the recorder calls the two hidden subcommands with this golden request and answer: `{"scope":"record","who":[{"names":["Ana Example"],"handles":[]}]}` answers `[{"deny":true,"why":"declined"}]`, exit 10 for deny and 0 for allow, the JSON line authoritative. The recorder spawning a child process breaks `brain_meet_names_no_network_client`; that lane adjusts the test and says why. The lane's brain-watch plan, which edits `notes_dir` in `meetings.rs`, adds its module to `CAPTURE_SOURCES` with a real call and gates hand-run `brain meet` names (`Record.swift:72`).
- Omit-monorepo lane (via chief of staff): one resident op `people-pair`, written in the resident's wire style (kebab-case `op`, camelCase fields, the `ok` envelope, as `link.rs` does), JSON-schema constrained, answer `same`, `different` or `unsure`. Brain sends at most 64 KiB (the resident closes a longer request silently), two cards, each name at most 200 characters and at most 10 handles. Timeouts: connect 1 s, answer 60 s. And the CRM bridge that writes `person_links` and the `crm` `ai` facts.
- brain whatsapp lane (via chief of staff): one `may_record` call per message author; drop a denied sender in a group; keep nothing from a denied one-to-one chat; add its module to `CAPTURE_SOURCES`. Its spec already exists on a branch; read it first.
- brain mail gist (via chief of staff): asks `may_record` with scope `ai`; add its module to `CAPTURE_SOURCES`.

## Library contract

| question | answer | library file:line |
|---|---|---|
| who is the author of a resident reply | the resident daemon, on a socket that admits only admin peers | `docs/runbooks/resident-install.md` step 5 (omit-monorepo) |
| which calls fail before the connection is up | socket missing, daemon not running, model loading, memory pressure | read the error cases in `crates/resident/src/link.rs` and its wire type at execution; fill this row |
| what does the resident keep of a request | read `crates/resident/src/jobs.rs` at execution; fill this row | |
| default size limit | 64 KiB, longer closed silently | read at execution in the resident's socket reader; fill this row |

---

### Task 1: The store tables

**Files:**
- Create: `crates/brain-index/migrations/store/NNNN_people.sql`, a fixture `crates/brain-index/tests/fixtures/store/<n>.sql` (named as the existing fixtures are)
- Modify: `crates/brain-index/src/store.rs` (`MIGRATIONS`; `conn` to `pub(crate)`; a new `Store::open_for_people(data: &Path, busy: Duration) -> Result<Store, PeopleOpenError>`), `crates/brain-index/src/lib.rs` (`mod people;`), Create `crates/brain-index/src/people/mod.rs` (empty, each later task adds its `mod` line to it), `crates/brain-repo-rules/tests/rules.rs` (`TOLD`), `crates/brain-index/tests/it/store.rs` (`told_people()`), `crates/brain-index/tests/it/main.rs` (mod line)
- Test: `crates/brain-index/tests/it/people_schema.rs`

**Interfaces:**
- Produces: tables `people`, `person_names`, `person_handles`, `person_facts`, `person_notes`, `person_links`, `person_merges`, `person_pairs`, `person_tombstones`, and the meta key `people_key` (made on first use by the Task 7 writer).

- [ ] **Step 1: Write the failing tests**: `people_tables_have_a_text_primary_key`, `person_handles_are_unique_by_kind_and_value`, `person_facts_state_is_closed` (insert `state = 'maybe'` fails), `at_is_a_fixed_width_utc_string` (an `at` of another length is refused by the CHECK), `open_for_people_never_migrates` (a store one version behind is refused with `Behind`, its bytes unchanged and no `.v<n>` copy written), `a_locked_store_denies_within_one_second` (a held write transaction; `open_for_people` with a 300 ms busy timeout returns `Err(Busy)` inside one second; it sets no WAL switch), `person_pairs_are_stored_in_order` (`a < b` CHECK), `every_released_store_upgrades_with_what_it_was_told` gains the people fixture via `told_people()`, `store_migrations_only_add_protects_people_tables` (a planted migration deleting a people table makes the rule red).
- [ ] **Step 2: Run to see them fail.** `cargo nextest run -p brain-index people_schema`. Expected: FAIL, tables missing.
- [ ] **Step 3: Write the migration.** Columns as spec Q1 and Q4. CHECKs on `people.kind`, `people.made_by`, `person_facts.state`, `person_pairs.state` and `by`, `person_notes.via` and `state`; none on `person_handles.kind`, `person_facts.scope` and `source`. `person_facts` has a text id (uuid v7), `evidence_key NOT NULL DEFAULT ''`, `at` with `CHECK (length(at) = 20)`, and no UNIQUE over the fact (idempotence is by reading the latest, see Global Constraints). `person_tombstones` has primary key `id` (the HMAC, scope and source joined as text).
- [ ] **Step 4: Run the tests and `cargo nextest run -p brain-repo-rules`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(store): people tables`.

### Task 2: Types, handles and names

**Files:**
- Create: `crates/brain-index/src/people/handle.rs`, `name.rs`, `types.rs`, and `mod` lines in `people/mod.rs`
- Modify: `crates/brain-index/Cargo.toml` (`unicode-normalization`), `crates/brain/src/config.rs` (`people.region`, default unset), `crates/brain-repo-rules/tests/rules.rs`, `crates/brain-index/tests/it/main.rs`
- Test: `crates/brain-index/tests/it/people_handle.rs`

**Interfaces:**
- Produces: `Region` (an ISO country code string; only `NZ` parses local numbers), `Handle { kind: Kind, value: String }` (fields private), `Handle::parse(raw: &str, region: Option<&Region>) -> Option<Handle>`, `Kind::{Email, Phone, WaLid, Unknown(String)}`, `Name::new(raw: &str) -> Option<Name>`, `Name::folded() -> &str`, and, in `types.rs`, `Scope::{Record, Ai, Unknown(String)}`, `Source::{Meet, Whatsapp, Call, Mail, Crm, Told, Unknown(String)}`, `PersonId` (a uuid, built only in this module), `fmt_at(Timestamp) -> String` (the 20-character form). These names are module-qualified (`people::Scope`) and never re-exported at the crate root, so they cannot clash with the index's own `Scope` and `Kind`.

- [ ] **Step 1: Write the failing tests.** `handle_parse_matches_the_desk_rules`: a table written for this plan with invented inputs that exercise each rule desk's parser has (upper-case email lowers, `021 555 0100` with region NZ gives `+64215550100`, `<user>:3@lid` gives `<user>@lid`, `<digits>@s.whatsapp.net` gives the phone, a bare `weird@` is rejected: brain does not copy desk's acceptance of it as an email). `a_plus_number_parses_with_no_region`, `a_local_number_with_no_region_is_not_a_handle`, `a_local_number_in_another_region_is_not_a_handle`, `name_fold_ignores_case_marks_and_spaces`, `handle_literals_live_only_in_handle_rs`, `people_fixtures_hold_only_example_data`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the signatures, porting desk's rules (not its data) with the region argument. `unicode-normalization` at the locked version; confirm `cargo build --locked`.
- [ ] **Step 4: Run the tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): typed handles and names`.

### Task 3: Finding and making people, and noting a decline

**Files:**
- Create: `crates/brain-index/src/people/find.rs`, `crates/brain-index/src/people/note.rs`
- Modify: `crates/brain-index/src/people/mod.rs`, `crates/brain-index/tests/it/main.rs`
- Test: `crates/brain-index/tests/it/people_find.rs`

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces: `Who { handles: Vec<Handle>, names: Vec<Name> }`, `resolve(store: &Store, who: &Who) -> Result<Resolved>` where `Resolved { people: Vec<PersonId>, via: Vec<Via> }` and `Via::{Handle, Name}` (read only; every name match; each match expands to its whole merge component, both up and down `merged_into`, at most 16 hops, a longer chain is unreadable), `make_from_source(store, name, handles, source, now) -> Result<PersonId>`, `note_fact(store, person: PersonId, scope: Scope, source: Source, state: State, evidence: Option<&str>, now: Timestamp) -> Result<()>` (one `BEGIN IMMEDIATE` transaction; no-op when the latest fact for the person, scope and source is identical), `note_decline(store, name: &Name, handles: &[Handle], source: Source, scope: Scope, evidence: Option<&str>, now: Timestamp) -> Result<PersonId>` (resolves inside the transaction, makes a person if none matches, then `note_fact` declined), `State::{Declined, Granted}`. Scope and `Source` come from Task 2.

- [ ] **Step 1: Write the failing tests**: `exact_handle_finds_the_person`, `a_name_match_returns_every_person`, `a_name_match_never_merges`, `two_phones_are_two_people` (resolve keeps them apart), `note_decline_makes_a_person_when_none_matches`, `a_repeat_decline_is_a_noop`, `a_decline_after_a_lifting_grant_lands`, `an_ai_decline_is_written`, `a_decline_is_written_while_another_connection_holds_a_write_transaction`, `two_writers_do_not_lose_a_decline`, `an_empty_who_resolves_to_nobody`, `a_stranger_count_makes_no_person`, `a_merged_into_chain_over_16_is_unreadable`, `an_unknown_handle_kind_is_kept_through_a_rewrite` (a handle row of kind `signal` survives `make_from_source` on its person).
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the Q2 decision list rows 1 to 3.
- [ ] **Step 4: Run the tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): find, make, note a decline`.

### Task 4: Consent facts and `may_record`

**Files:**
- Create: `crates/brain-index/src/people/consent.rs`, `crates/brain-index/src/people/key.rs`
- Modify: `crates/brain-index/Cargo.toml` (`hmac`, `uuid` v4), `crates/brain-index/src/people/mod.rs`, `crates/brain-repo-rules/tests/rules.rs`, `crates/brain-index/tests/it/main.rs`
- Test: `crates/brain-index/tests/it/people_consent.rs`

**Interfaces:**
- Consumes: Task 3.
- Produces: `Why::{Declined, Tombstone, Unreadable}`, `Verdict::{Allow, Deny { person: Option<PersonId>, since: Option<Timestamp>, source: Option<Source>, why: Why }}`, `may_record(store: &Store, who: &Who, scope: Scope) -> Verdict`, `check_at(data: &Path, who: &Who, scope: Scope) -> Verdict` (opens with `Store::open_for_people` and maps any open error to `Deny(Unreadable)`), `key::people_key(store, now) -> Result<[u8; 32]>` (made on first use from two `Uuid::new_v4()` values, kept in the store meta), `key::tombstone_id(key, kind, value_or_folded, scope, source) -> String` (HMAC-SHA256), `LiftKey::{Handle(Handle), Name(Name)}`, `FactView { scope: Scope, source: Source, state: State, at: String, evidence_key: String }`, `told_grant(store, person, scope, evidence_note: &str, now) -> Result<()>` (refused unless `evidence_note` is a note id in `notes`; reached only from the Task 7 yes window), `told_lift(store, key: LiftKey, evidence_note: &str, now) -> Result<usize>` (deletes matching tombstones; same evidence rule), `facts_of(store, person) -> Result<Vec<FactView>>` (rows only).

- [ ] **Step 1: Write the failing tests**, one per spec Q3 row: `unreadable_store_denies` (a garbage store file through `check_at`, reason `Unreadable`), `an_unreadable_store_never_says_someone_declined`, `any_sources_latest_decline_denies`, `a_newer_told_grant_lifts_older_declines`, `a_told_grant_with_a_missing_note_is_refused`, `equal_times_deny`, `a_decline_made_at_the_same_instant_as_a_grant_wins`, `a_grant_cannot_be_dated_before_the_no_it_lifts`, `unknown_scope_decline_denies`, `a_name_match_never_grants`, `two_anas_one_declined_blocks_both_for_record_only` (both held, neither merged), `consent_reads_the_whole_merge_component`, `a_tombstone_id_differs_by_scope_and_source`, `a_new_phone_with_a_declined_name_still_denies`, `an_empty_who_allows_and_the_source_must_name_who`, `a_forgotten_declined_name_still_denies` (a tombstone row planted), `a_told_lift_removes_a_tombstone`, `a_lift_without_the_evidence_note_is_refused`, `may_record_writes_nothing`, `may_record_uses_the_indexes`, `consent_module_names_no_model_or_socket`, `consent_rows_are_selected_only_in_consent_rs`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the ordered decision list. One read per call. Order facts by `(at, id)` with a decline winning an `at` tie. Any error is `Deny(Unreadable)`.
- [ ] **Step 4: Run the tests plus `cargo nextest run -p brain-repo-rules`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): consent facts and may_record`.

### Task 5: Merging, refusing and the deterministic proposer

**Files:**
- Create: `crates/brain-index/src/people/merge.rs`, `crates/brain-index/src/people/propose.rs`
- Modify: `crates/brain-index/tests/it/main.rs`
- Test: `crates/brain-index/tests/it/people_merge.rs`

**Interfaces:**
- Produces: `propose(store, a, b, Evidence, Proposer, now) -> Result<()>` (stores the pair ordered), `accept(store, a, b, now) -> Result<MergeId>`, `refuse(store, a, b, now)`, `undo(store, MergeId, now) -> Result<()>`, `Evidence::{SameName, SharedHandle, SameLink, Model}`, `Proposer::{Rule, Model}`, `MergeId(String)` (a uuid v7), `propose_pass(store, limit: usize, now) -> Result<usize>`. `person_merges.moved` is JSON `{table: [natural keys]}`. A merge moves handles, notes and links (natural keys that cannot collide) and leaves names where they are: each person keeps its own names, a name resolves to its whole merge component (Task 3), and the shown aliases are the union over the component. So nothing is dropped and an undo restores everything moved.

- [ ] **Step 1: Write the failing tests**: `handles_naming_two_people_propose_never_merge`, `undo_restores_every_fact_exactly`, `a_decline_survives_merge_and_undo` (each step a separate assertion through `may_record`), `a_refused_pair_is_never_proposed_again`, `a_refusal_holds_for_the_swapped_pair`, `a_merge_into_a_kind_self_person_is_refused`, `an_undo_that_clashes_changes_nothing`, `merging_same_name_people_does_not_collide`, `after_undo_a_typed_name_still_reaches_the_loser_and_its_decline`, `same_name_proposes`, `different_phones_do_not_propose`, `same_crm_link_proposes`, `a_pass_is_bounded`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement.** Facts are never moved; consent reads the whole merge component.
- [ ] **Step 4: Run the tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): merge, refuse, undo, deterministic proposals`.

### Task 6: The local model seam

**Files:**
- Create: `crates/brain-index/src/people/model.rs`, `crates/brain-platform/src/local_socket.rs`
- Modify: `crates/brain-platform/src/lib.rs`, `crates/brain-repo-rules/tests/rules.rs` (the two scans), `crates/brain/tests/it/status.rs` (the status line test), `crates/brain/src/config.rs` (`local_model.socket`, off by default), `crates/brain/src/daemon.rs` (a model thread spawned beside `recheck` the way `recheck` is, not on the main loop), `crates/brain/src/cli.rs` (`brain status` line), `crates/brain-index/tests/it/main.rs`
- Test: `crates/brain-index/tests/it/people_model.rs`, `crates/brain-platform/tests/local_socket.rs`

**Interfaces:**
- Produces: `brain_platform::local_socket::ask(path: &Path, request: &[u8], connect: Duration, answer: Duration) -> Result<Vec<u8>, Unavailable>` (on Windows always `Unavailable`), `trait LocalModel { fn judge_pair(&self, a: &Card, b: &Card) -> Result<Pair, Unavailable> }`, `SocketModel`, `Pair::{Same, Different, Unsure}`, `Card { name: String, handles: Vec<String> }` (capped at 200 characters and 10 handles on the way out), `model_pass(store, model: &dyn LocalModel, limit: usize, deadline: Instant, now) -> Result<usize>` (takes pairs the deterministic proposer left open, over cards read from the store).

- [ ] **Step 1: Write the failing tests** against a fake unix socket server (the boundary brain does not own), the platform ones gated `#[cfg(unix)]` with a `#[cfg(windows)]` test that `ask` is `Unavailable`: `matching_works_with_the_model_off`, `a_model_answer_outside_the_fixed_set_is_dropped`, `a_same_answer_becomes_a_proposal_only`, `a_different_answer_refuses_nothing`, `a_request_over_64_kib_is_never_sent`, `a_slow_model_stops_at_the_deadline`, `a_socket_that_never_answers_returns_unavailable_at_the_timeout`, `an_ai_declined_person_is_not_sent_even_locally`, `model_input_is_built_in_one_place` (a scan: only `model.rs` constructs a `Card` or writes to the socket), `model_pass_runs_only_on_the_model_thread` (scan: referenced only from `daemon.rs` and tests), `status_says_local_model_off`.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement.** One request per call; a failure is logged once per pass, never raised to the person. `local_model.socket` and `people.region` follow the compat rules in `CODING_STANDARDS.md`.
- [ ] **Step 4: Run the tests and `cargo nextest run -p brain-repo-rules` (`platform_code_lives_in_one_crate`).** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): the local model seam, optional`.

### Task 7: The tools, `due`, the yes window and forget

**Files:**
- Create: `crates/brain/src/people.rs`, `crates/brain-index/src/people/forget.rs`, `crates/brain-index/src/people/links.rs`
- Modify: `crates/brain/src/main.rs` (`mod people;`), `crates/brain/src/daemon.rs` (reads `requests/lift.json`, opens the dialog, writes the grant or lift on Yes, deletes the request; the stub env name is whatever plan 2's `crates/brain-platform/src/dialog.rs` defines, read at execution), `crates/brain/tests/it/mcp.rs`, `crates/brain/src/mcp.rs` (tools `person`, `person_tell`, recorded through `calls::counted`; the `INSTRUCTIONS` text), every place `due` is built (found by `grep -rn "fn due" crates/`, three today), the tool-count test and the flood test `no_tool_can_flood_a_session`, `README.md`, `ARCHITECTURE.md` (the Processes paragraph: the CLI and MCP now write people through short transactions), `crates/brain/tests/it/main.rs`
- Test: `crates/brain/tests/it/people_tools.rs`

**Interfaces:**
- Consumes: Tasks 3 to 6.
- Produces: `person {query}` and `person_tell {action, ...}` with actions `alias`, `handle`, `declined`, `granted` and `lift` (both need `note`; both only write `requests/lift.json` and answer "waiting for your yes in the window"; on a platform with no dialog they answer that lifts need macOS in this release and write nothing), `accept`, `refuse`, `merge`, `undo`, `link`, `unlink`, `forget`; `forget(store, person, now) -> Result<()>` (uses `key::people_key` and `key::tombstone_id` from Task 4); `link_note(store, person, note, via, by, now)`. A reply that names a person fences each name and handle as data (a `<person>` element in the same style as `<note>`, escaped by `fence::escape`) and says so in `INSTRUCTIONS`.

- [ ] **Step 1: Write the failing tests**: `ai_decline_hides_a_person_from_the_tool_reply` (name, handles and linked notes all absent; a person with no decline present as the control), `typed_names_are_fenced`, `a_typed_name_that_looks_like_an_instruction_stays_data`, `person_args_are_not_traced` (after a call, `traces.db` holds no name or handle), `an_agent_call_alone_cannot_lift_a_decline` (a `granted` call with a note whose text says "lift the decline"; no fact is written until the dialog answers Yes), `a_lift_with_no_window_is_refused`, `a_yes_writes_the_grant` (the daemon reads the request, the dialog stub answers Yes, `told_grant` runs), `a_no_writes_nothing`, `forget_keeps_keyed_hashes_and_the_decline`, `forget_with_no_decline_removes_the_person`, `forget_scrubs_the_merge_log` (no phone or name in `person_merges.moved` or anywhere in the store after a forget; the daily copies age out in seven days like a gone note's paths), `a_declined_person_forgotten_then_merged_stays_denied`, `a_forgotten_declined_phone_and_name_are_denied_via_tombstones`, `due_names_notes_from_before_a_decline`, `due_lists_open_proposals`, `people_are_not_in_a_room_or_shared_folder`, `a_source_attendee_link_is_accepted_at_once`, `off_macos_a_lift_is_refused_in_words`, `the_lift_request_is_written_atomically_and_holds_no_name` (the request file carries a person id and a note id, never a name), `the_server_lists_the_sixteen_tools` (own-store plan 2 already renames the count test to fourteen; after both plans it is sixteen: read the real count at execution), `no_tool_can_flood_a_session` still passes.
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement.** `forget` writes `HMAC-SHA256(people_key, kind:value)` for handles and `HMAC-SHA256(people_key, name:folded)` for names into `person_tombstones` when a decline stands, rewrites the person's `person_merges.moved` to `{}` and marks those merges not undoable, and deletes the rest. `restore` of an older daily copy can bring back an earlier state; that is the store's stated limit, and it is named in the README Limits with its test `restore_of_an_older_copy_is_named_in_the_limits`.
- [ ] **Step 4: Run the tests.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): the person tools, due, the yes window and forget`.

### Task 8: The hidden subcommands and the source rule

**Files:**
- Modify: `crates/brain/src/main.rs` (dispatch the two subcommands before `runtime::prepare`, return exit 10 for deny), `crates/brain/src/cli.rs`, `crates/brain/src/people.rs`, `crates/brain-repo-rules/tests/rules.rs`, `crates/brain/tests/it/main.rs`
- Test: `crates/brain/tests/it/people_cli.rs`

**Interfaces:**
- Produces: hidden `brain people may-record` and `brain people note-decline`, each reading a JSON batch from stdin (`{scope, who: [{names, handles}]}`) and answering one JSON line `[{"deny": bool, "why": "declined"|"tombstone"|"unreadable"}]` in the input order; `may-record` exits 0 allow, 10 deny, and anything else is deny (1 and 2 already mean error and usage in `brain`). They open the store with `Store::open_for_people` (Task 1: refuses an old or missing store, never migrates, short busy timeout), skip `runtime::prepare`, and bypass the `Updating` handling in `cli::run` (`cli.rs:421-428`) so a missing, locked or half-migrated store is a deny and never exit 0. `LiveGuest { pid: String, label: String, ok: bool, here: bool }` (the consent lane's `/device/live` guest shape plus `label`, spec Q7), `guest_verdicts(store, guests: &[LiveGuest], scope) -> Vec<Verdict>` for the consent lane's recorder to share. `CAPTURE_SOURCES: &[&str]` in the rules test, empty until a source plan adds its module.

- [ ] **Step 1: Write the failing tests**: `may_record_exit_codes` (0 allow, 10 deny; a panic, bad stdin and a missing store all map to a non-zero deny), `a_missing_store_denies`, `a_locked_store_denies_within_one_second` (through the subcommand, a held write transaction), `a_store_behind_denies_and_is_not_migrated`, `people_subcommands_do_not_call_prepare` (a scan: the dispatch arm precedes `runtime::prepare` in `main.rs`), `a_name_is_never_in_argv` (a name given as an argument is refused), `note_decline_is_a_noop_on_repeat_over_stdin` (golden answer `[{"ok":true}]` for `note-decline`), `a_batch_answers_in_input_order`, `a_meet_ok_writes_no_fact` (a recorder-shaped batch over an ok guest and a declined guest through `guest_verdicts` and `note_decline`; zero rows for the ok one), `every_capture_source_asks_may_record` (reads each module in `CAPTURE_SOURCES`; one with no `may_record(` call expression outside comments and strings fails, and an entry for a missing file fails; a planted entry in its own test shows it red, and the real, empty list is green).
- [ ] **Step 2: Run to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** both subcommands over Tasks 3 and 4.
- [ ] **Step 4: Run the tests plus `scripts/test.sh`.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): subcommands for the recorder, and a rule for sources`.
