# brain people, slice 1: the consent check Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain remembers that a named person said no, and answers the call recorder's two commands with it, failing closed.

**Architecture:** A `people` module in `brain-index`, which owns the store's connection and migrations. One store migration adds three tables. `people::may_record` is the one reader of consent facts for a decision. The binary answers two hidden commands before anything loads a model, opening the store with a new opener in `db.rs` that never creates or migrates.

**Tech Stack:** Rust, rusqlite, uuid, jiff. `unicode-normalization` is already locked: add it to `brain-index` at the locked version.

**Spec:** `docs/omit/specs/2026-12-03-brain-people.md`

## Global Constraints

- "Every capture source asks one function before it records, and treats any doubt as no." (spec, What it does). Guard: test: `no_answer_is_a_deny` (Task 3). The sources are wired in slice 2.
- "A store that cannot be read, or an unreadable row, is no answer, and no answer is a deny. It is never worded as \"someone declined\"." (spec Q3). Guard: tests `an_unreadable_row_is_no_answer`, `an_unreadable_store_exits_3_with_no_verdict`.
- "`may_record` is read only and the one way a decision reads facts. It touches no model and no network." (spec Q3). Guard: tests `may_record_writes_nothing`, `people_reach_no_model_or_network`.
- "A name match is used only to deny. It never grants" (spec Q2). Guard: test `a_yes_for_one_ana_never_lifts_anothers_no`.
- "Both read one JSON object on stdin, so a name never shows in a process list, and both refuse any argument or unknown field." (spec Q3). Guard: tests `an_argument_is_refused_and_not_echoed`, `a_bad_question_is_refused_without_echoing_it`.
- "Neither starts a process of its own. Neither loads a model or migrates the store." (spec Q3). Guard: tests `people_reach_no_model_or_network`, `people_are_asked_before_a_model_loads`, `a_store_behind_is_not_migrated`.
- Store migrations only add (`store_migrations_only_add`); every released schema has a fixture (`every_store_schema_has_a_fixture`); one connection opener (`one_connection_opener`).
- No clock reads outside `brain_platform::clock` (`clippy.toml`).
- Public repo: names in tests are invented (`Ana Example`). No client, price, personal data or local path. No em or en dashes, no emojis.
- Compat (`CODING_STANDARDS.md`): the store goes to schema 3. The last released binary refuses a newer store (`db::Newer`), as after any store migration.

## Review Focus

- A guest types a declined name in another case, with other accents or spacing.
- Two people share a name and only one declined.
- The store is missing, locked, behind, newer or damaged when a command runs.
- The recorder tells brain the same no once a second.
- A decline lands while the daemon is writing the store.

## Not Built

- Handles (they arrive with the first source that gives one), links to notes, merges, proposals, tombstones, the model.
- Writing a yes, the tools, the window, what is due: slice 2.
- `BRAIN_PEOPLE=1`, the hand-run gate and the capture source rule: slice 2, on top of brain meet watch.
- `person`, `since` and `source` in the verdict: no caller until the `person` tool.
- A test seam to make the binary panic: any exit but 0 and 1 is already no answer.

## Later slices

Each gets its own plan when it starts. No release is cut between 1 and 2: alone, slice 1 stops no recording.

2. Wiring and the way out: `BRAIN_PEOPLE=1` in `meetings::env`; a hand-run gate in the Swift recorder; the capture source rule over every shipped source file; the contract test reading the recorder's fixture file; `person` and `person_tell` (`declined`, `granted`); the lift window (request holds ids and the newest fact read, a newer fact refuses it, one window across sharing and lifting, only the daemon grants, the name goes to the window on stdin); the MCP instructions stay under their length test; README Limits (same typed name holds both, another typed name is not blocked, lifting needs macOS, no answer between an update and the daemon's migration).
3. Forget and tombstones: the key, `hmac`, the lift of a tombstone, `forget` with the log truncated and a scan of every file in the data folder, the notes from before a no.
4. Handles, merges, proposals, links.
5. The local model seam.

---

### Task 1: The store: three tables and an opener that changes nothing

**Files:**
- Create: `crates/brain-index/migrations/store/0003_people.sql`, `crates/brain-index/tests/fixtures/store/3.sql`, `crates/brain-index/tests/it/people_store.rs`
- Modify: `crates/brain-index/src/store.rs`, `crates/brain-index/src/db.rs`, `crates/brain-index/tests/it/main.rs`, `crates/brain-index/tests/it/store.rs`, `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- Produces: tables `people(id TEXT PK, display_name, kind CHECK self|person, made_by CHECK source|user|proposal, created_at)`, `person_names(id TEXT PK "person:folded", person REFERENCES people, name, folded, origin)`, `person_facts(id TEXT PK uuid v7, person REFERENCES people, scope, source, state CHECK declined|granted, at CHECK length 20, evidence_key NOT NULL DEFAULT '')`; indexes `person_names(folded)`, `person_facts(person, scope, source, at)`. `Store::open_current(data: &Path, busy: Duration) -> anyhow::Result<Store>`: `Updating` for a missing or behind store, `db::Newer` for a newer one, never creates, migrates or switches to WAL.

- [ ] **Step 1: Write the failing tests** in `people_store.rs`: `people_tables_have_a_text_primary_key`, `a_fact_state_is_declined_or_granted`, `a_fact_time_has_a_fixed_width`, `a_store_behind_is_not_migrated` (a store at schema 2 gives `Updating`, no `.v2` copy, bytes unchanged), `a_missing_store_is_not_made`, `a_newer_store_is_refused`, `a_store_held_exclusively_is_refused_within_a_second` (a second connection in `locking_mode=EXCLUSIVE` that has written), `an_open_reads_through_a_held_write`. In `rules.rs`, add `UPDATE person_facts SET state = 'granted';` to the planted list of `a_migration_that_loses_what_was_told_is_caught`. Extend `every_released_store_upgrades_with_what_it_was_told` with fixture `3.sql` and its people rows.
- [ ] **Step 2: Run them.** `cargo nextest run -p brain-index -p brain-repo-rules`. Expected: FAIL (no tables, no `open_current`; the planted update is not caught).
- [ ] **Step 3: Implement** the migration, `db::open_current`, `Store::open_current`, and the people tables in `TOLD`.
- [ ] **Step 4: Run them.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): store tables and an opener that changes nothing`.

### Task 2: A decline, and whether brain may record

**Files:**
- Create: `crates/brain-index/src/people/mod.rs`, `crates/brain-index/src/people/name.rs`, `crates/brain-index/src/people/consent.rs`, `crates/brain-index/tests/it/people_consent.rs`
- Modify: `crates/brain-index/src/lib.rs` (`pub mod people;`), `crates/brain-index/src/store.rs` (`conn` is `pub(crate)`), `crates/brain-index/Cargo.toml`, `Cargo.lock`, `crates/brain-index/tests/it/main.rs`, `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- Consumes: Task 1's tables.
- Produces: `people::Name::new(&str) -> Option<Name>` (None when nothing is left after folding); `people::Scope::{Record, Ai}` and `people::Source::{Meet, Whatsapp, Call, Mail, Crm, Told}`, each `FromStr` over its lower-case word; `people::Verdict::{Allow, Declined, Unreadable}`; `people::may_record(store: &Store, names: &[Name], scope: Scope) -> Verdict`; `people::note_decline(store: &Store, name: &Name, scope: Scope, source: Source, evidence: &str, now: Timestamp) -> anyhow::Result<()>`.

`note_decline` is one `BEGIN IMMEDIATE` transaction: every person with the folded name who is not `self` gets the fact; none found makes one (`made_by` source). A person whose latest fact for that scope and source is a decline with the same evidence gets nothing. A fact's `at` is the later of `now` and the person's newest fact.

- [ ] **Step 1: Write the failing tests** (grants and unknown values are planted rows): `a_name_folds_case_marks_and_spaces`, `a_blank_name_is_no_name`, `a_declined_name_is_denied`, `nobody_known_is_allowed`, `every_person_of_a_name_is_checked`, `a_yes_for_one_ana_never_lifts_anothers_no`, `any_sources_latest_decline_denies`, `a_sources_later_yes_retracts_only_its_own_no`, `a_newer_told_grant_lifts_older_declines`, `a_decline_beats_a_grant_at_the_same_instant`, `a_grant_from_an_unknown_source_counts_for_nothing`, `a_decline_with_an_unknown_scope_denies`, `a_record_decline_does_not_deny_ai`, `self_is_never_denied`, `a_decline_in_the_users_own_name_is_a_new_person`, `an_unreadable_row_is_no_answer` (a table dropped on a second connection), `may_record_writes_nothing`, `may_record_uses_the_indexes` (`EXPLAIN QUERY PLAN` has no `SCAN`), `a_repeat_decline_is_a_noop`, `a_decline_after_a_lifting_grant_lands`, `a_decline_is_never_dated_before_what_is_held`, `a_decline_waits_out_another_writer`, `two_writers_lose_no_decline` (two handles, distinct evidence, two rows). In `rules.rs`: `people_reach_no_model_or_network` (no file under `brain-index/src/people` or `brain/src/people.rs` names a socket, an HTTP client, an embedder, a reranker or `Command`; a planted line turns it red).
- [ ] **Step 2: Run them.** `cargo nextest run -p brain-index people -p brain-repo-rules`. Expected: FAIL.
- [ ] **Step 3: Implement** spec Q2 rows 2 and 3 and Q3's order.
- [ ] **Step 4: Run them.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): note a no, and say whether brain may record`.

### Task 3: The recorder's two commands

**Files:**
- Create: `crates/brain/src/people.rs`, `crates/brain/tests/it/people_cli.rs`
- Modify: `crates/brain/src/main.rs` (dispatch `people` beside `hook`, before `runtime::prepare`), `crates/brain/tests/it/main.rs`, `ARCHITECTURE.md` (the module; the two commands; `note-decline` writes the store outside the daemon in one short transaction)

**Interfaces:**
- Consumes: Task 1's `Store::open_current`, Task 2.
- Produces: `brain people may-record` and `brain people note-decline`, the contract in spec Q3. Busy timeout 300 ms for `may-record`, 5 seconds for the `note-decline` write and 100 ms for its copy beside the words. Exit 0 allow or written, 1 deny, 2 usage, 3 no answer. Failures print one fixed line that holds nothing the caller sent.

- [ ] **Step 1: Write the failing tests**, with the contract bodies written out: `the_recorders_question_about_a_stranger_is_allowed`, `a_declined_guest_is_denied_by_pid`, `a_no_told_by_note_decline_denies_the_next_question`, `a_batch_names_only_the_declined`, `a_denied_name_with_no_pid_still_denies`, `no_answer_is_a_deny` (missing store, bad JSON, unknown field, unknown scope or source, a name that folds to nothing: exit 3, no `verdict`), `an_unreadable_store_exits_3_with_no_verdict`, `a_bad_question_is_refused_without_echoing_it`, `an_argument_is_refused_and_not_echoed`, `a_question_with_a_bad_entry_writes_nothing`, `a_locked_store_is_no_answer_within_a_second`, `a_store_behind_is_no_answer_and_stays_behind`, `an_extension_named_people_is_not_run`.
- [ ] **Step 2: Run them.** `cargo nextest run -p brain people_cli`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): the recorder asks brain, and tells it a no`.
