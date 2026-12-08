# People profiles, slice 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each WhatsApp writer's lines that search shows become a profile of patterns (what they say on two or more days, in their own words), built by brain's own code and shown by the `person` tool.

**Architecture:** A new module `crates/brain-index/src/profiles.rs` reads evidence straight from WhatsApp's store tables through the index connection (which attaches the store as `store`), embeds lines with the bundled embedder, clusters them per writer in a fixed order, and keeps the derived rows in `index-2.db`. The daemon runs the pass after each index pass. Consent is asked at read time through `people::may_record_on`. Nothing is copied into the people store.

**Tech Stack:** Rust, rusqlite, `ll_core` embeddings (bge-small, `HashEmbedder` in tests), rmcp tools.

**Spec:** `docs/omit/specs/2026-12-08-people-profiles-design.md`

**Base:** `main` after pull request 77 (WhatsApp) merges. Until then the executor branches from `origin/feat/whatsapp-source`; every file, table and view named below from WhatsApp is on that branch. `scripts/plan-facts` run on `main` flags the WhatsApp paths (`crates/brain-index/src/whatsapp.rs`, `crates/brain-whatsapp/`) and the `ll_core` paths (a dependency's source) as missing; both exist on the base. A migration is named by purpose, `NNNN_<name>`, NNNN the next free number on the executing branch, taken at execution.

## Global Constraints

- "No model call, local or hosted, writes any part of a profile." (spec:24)
  Guard: test: `profiles_reach_no_network_or_other_model` (Task 5).
- Done means 4 (spec:33, a table row): at most ten patterns, most days first, and how many more.
  - at most ten. Guard: test: `eleven_patterns_show_ten_and_say_one_more` (Task 6).
  - most days first. Guard: test: `patterns_order_by_days_then_last_day` (Task 6).
- "A pattern is kept when its lines fall on at least two days." (spec:89)
  Guard: test: `one_day_makes_no_pattern` (Task 4).
- No real names, numbers or chat text in any test, fixture, commit or PR: invented names (`Ana Example`), numbers in `+64 21 555 01xx`. Guard: the repository's existing gitleaks and fixture rules; the fixture in Task 1 is written by hand.
- No em or en dashes, no emojis in code comments, docs or replies. Guard: the repository's existing dash rule in `crates/brain-repo-rules/tests/rules.rs`.

### Codebase care

- Layering: `ARCHITECTURE.md`. `brain-index` holds the store, index and queries; `brain` holds the daemon, MCP and CLI; `brain-whatsapp` holds the client and session.
- Patterns: read WhatsApp tables through the index connection with `store.` qualified names, as `whatsapp::attach` does (`crates/brain-index/src/whatsapp.rs`, `CREATE TEMP VIEW readable`). Consent through `people::may_record_on(conn, names, scope)`, as `WaTx::may_record` does. A tool reply fences data as `fence` does in `crates/brain/src/mcp.rs:263`.
- Invariants:
  - Evidence is never a line search hides: the evidence query reuses the `withheld` view, never a copy of its rules. Prevents: a profile showing held or withdrawn words. Binds: T3, T6.
  - Nothing derived outlives its line or a hidden writer past the next pass. Prevents: a vector of withdrawn text. Binds: T4.
  - Consent is asked on the store connection's people tables, every read. Prevents: a decline missed by a stale row. Binds: T3, T6.
- Registry: `CODING_STANDARDS.md` derived-copy rule: `profile_patterns`, `pattern_lines` and `evidence_vectors` are derived and rebuilt from the store; nothing is written back. Binds: T2, T4.
- Docs that move: `docs/visibility.md` (a profile section), `docs/usage.md`, `README.md` (as planned until released), `ARCHITECTURE.md` (the module). T7.

## Review Focus

- A writer who becomes a contact mid-history: `sender_name` is overwritten, so a decline under their old name is missed; the spec states this limit. Pin: test `decline_under_old_sent_under_name_is_the_stated_limit` (Task 3) asserts the profile shows and that `docs/visibility.md` says so.
- A group with hundreds of writers and a single line each: no pattern, no vector growth past their lines. Pin: test `one_line_writers_make_no_patterns` (Task 4).
- A pass interrupted after vectors are written and before patterns: the next pass gives the same patterns. Pin: test `a_pass_after_a_half_pass_gives_the_same_patterns` (Task 4).
- `person` called while the daemon has never run a pass: says brain has no profile yet, not "knows nobody". Pin: test `no_pass_yet_is_said` (Task 6).
- An emoji-only or link-only line: under the word floor, never a pattern. Pin: test `a_link_alone_is_not_evidence_text` (Task 4).

## Second executor

none

## Not Built

- Newer wins inside a profile, the phone handle across sources, sources items, calls and search lines: slice 2 (spec, Done 8 to 10).
- Wants said once: Question 1 for the chief, recommended no.
- A `no-ai` tag on a day note: nothing reads it yet (spec, Ruling 5).

## Live check

- [after merge: Robin] On his own Mac, after WhatsApp has been linked a week: `person` on a contact known to repeat something shows that repeat as one pattern with its days. A lane never runs this; the private half names the case.

## Handoffs

- lane-brain-feedback: slice 2 needs newer wins' ordering through a caller that takes text and a day (spec, Ruling 6). Sent 8 Dec 14:12 as a question; slice 1 needs nothing.
- chief of staff: Task 1's report, if the chosen bound does not join the typed line and transcript pairs (spec, Part 3).

## Library contract

| question | answer | library file:line |
|---|---|---|
| Does `EmbeddingProvider::embed` keep any input after it returns? | Read at execution from `ll_core`'s `embed` and `bge_small`; the task records the answer here before Task 4. | `ll_core/src/embed.rs` |
| Are bge-small vectors normalised, so a dot product is the cosine? | Read at execution, as above; Task 1 uses the answer. | `ll_core/src/models/bge_small.rs` |

---

### Task 1: Measure the join bound and the common-speech share

**Files:**
- Create: `crates/brain-index/tests/fixtures/profiles/pairs.json`
- Create: `crates/brain-index/tests/it/profiles_measure.rs`
- Create: `docs/omit/plans/2026-12-08-people-profiles-1-measure.md`
- Modify: `crates/brain-index/tests/it/main.rs`

**Interfaces:**
- Produces: two numbers written into Task 4 as `JOIN_BOUND: f32` and `COMMON_SHARE: f64`, and a report at `docs/omit/plans/2026-12-08-people-profiles-1-measure.md`.

- [ ] **Step 1:** Write `pairs.json` by hand: at least 40 same-meaning pairs and 40 different-meaning pairs, invented, each `{"a": "...", "b": "...", "same": true|false, "kinds": "text-text"|"text-voice"|"other-language"}`; at least 8 `text-voice` pairs (a typed line against a spoken transcript of the same meaning in other words) and 3 `other-language` pairs; plus 12 invented writers of 20 lines each, 4 of which every writer says alike (greetings, thanks).
- [ ] **Step 2:** Write the ignored test `measure_join_bound` that loads bge-small from the path `BRAIN_TEST_MODEL` names, and for bounds 0.70, 0.75, 0.80, 0.85 and 0.90 prints per kind the same pairs joined and different pairs kept apart, as counts. Write the ignored test `measure_common_share` that, at each bound, prints how many patterns of the 12 writers each share of 0.25, 0.4 and 0.5 drops, and whether any dropped pattern is not one of the 4 shared lines.
- [ ] **Step 3:** Run: `BRAIN_TEST_MODEL=<bundled model dir> cargo nextest run -p brain-index --run-ignored only measure_`. Expected: both print tables; no assertion.
- [ ] **Step 4:** Write the report: the tables, the chosen bound (joins every `text-voice` pair, fewest different pairs joined) and share (drops the 4 shared lines, no other), and the embedding time per thousand lines. If no bound joins every `text-voice` pair, the report says so and the plan stops here for the chief (Handoffs).
- [ ] **Step 5:** Commit: `test: measure the profile join bound on a synthetic fixture`.

### Task 2: Profile tables, and the account's own addresses

**Files:**
- Create: `crates/brain-index/migrations/index2/NNNN_profiles.sql`
- Create: `crates/brain-index/migrations/store/NNNN_wa_own.sql`
- Modify: `crates/brain-index/src/whatsapp.rs` (the `WaTx` methods), `crates/brain-whatsapp/src/session.rs`, `crates/brain-index/tests/fixtures/store/` (the upgrade fixture for the new store schema)
- Test: `crates/brain-index/tests/it/store.rs`, `crates/brain-whatsapp/tests/it/session.rs`

**Interfaces:**
- Produces: tables `evidence_vectors(source TEXT, chat INTEGER, sender BLOB, msg_id TEXT, text_hash BLOB, vector BLOB, PRIMARY KEY(source, chat, sender, msg_id))`, `profile_patterns(id INTEGER PRIMARY KEY, writer BLOB, first_day TEXT, last_day TEXT, days INTEGER, sources TEXT)`, `pattern_lines(pattern INTEGER, chat INTEGER, sender BLOB, msg_id TEXT)`, and a `profile_meta(key, value)` row `passed_at`; store table `wa_own(hash BLOB PRIMARY KEY)`. `WaTx::set_own(&self, hashes: &[Vec<u8>]) -> anyhow::Result<()>` replaces the rows; `WaTx::erase` also clears `wa_own`.

- [ ] **Step 1:** Write failing tests: `own_addresses_are_written_at_link_and_start` (session stores a device: `wa_own` holds both hashes; a daemon start with a stored device writes them again), `erase_clears_own_addresses`, and the store upgrade test for the new fixture.
- [ ] **Step 2:** Run `cargo nextest run -p brain-index -p brain-whatsapp own_addresses erase_clears`. Expected: FAIL, no table `wa_own`.
- [ ] **Step 3:** Add both migrations and `set_own`; call it where the session stores its device and at start from `own`, both addresses hashed with the hash `lines.rs` uses for `sender`.
- [ ] **Step 4:** Run the same command and the store upgrade tests. Expected: PASS.
- [ ] **Step 5:** Commit: `feat: keep the account's own addresses for profiles`.

### Task 3: Evidence and who is hidden

**Files:**
- Create: `crates/brain-index/src/profiles.rs`
- Create: `crates/brain-index/tests/it/profiles.rs`
- Modify: `crates/brain-index/src/lib.rs`, `crates/brain-index/tests/it/main.rs`

**Interfaces:**
- Consumes: `whatsapp::attach` views; `people::may_record_on(conn: &Connection, names: &[Name], scope: Scope) -> Verdict`.
- Produces: `pub struct Line { pub chat: i64, pub sender: Vec<u8>, pub msg_id: String, pub day: String, pub at: i64, pub text: String }`; `pub fn evidence(conn: &Connection) -> anyhow::Result<Vec<Line>>` (every writer, ordered by sender, day, at, chat, msg_id); `pub fn hidden(index: &Connection, store: &Connection, writer: &[u8]) -> bool`; `pub fn writer_name(conn: &Connection, writer: &[u8]) -> Option<String>` (address book, else newest `sender_name`, `None` when only a number).

- [ ] **Step 1:** Write failing tests over a store seeded through `WaTx` with invented writers. `evidence`: includes a text line and a done voice line without its `[voice, m:ss]` prefix; excludes a deleted line, a pending voice line, the could-not-read kind, a call line, a photo caption, a line on a `stopped` day, on a day with held words, on a day whose note is in `withheld`, in a chat with a `wa_holds` row (pending included), a line of an own address, and a line on a day with no `wa_days` row; a day in two parts gives each line once (`evidence_matches_what_search_shows`, one assertion per case). `hidden`: a `record` decline under the address-book name, an `ai` decline under the newest `sender_name`, a decline under the number of a writer with no name, a `wa_holds` row equal to the writer's sender, and an unreadable store each hide; a decline under a name two writers share hides both (`shared_name_decline_hides_both`). `decline_under_old_sent_under_name_is_the_stated_limit`. `writer_name` returns `None` for a number-only name.
- [ ] **Step 2:** Run `cargo nextest run -p brain-index profiles`. Expected: FAIL, no module.
- [ ] **Step 3:** Implement. `evidence` joins `store.wa_lines` to `store.wa_days` with an `EXISTS` over parts and `NOT IN (SELECT path FROM withheld)`; `hidden` asks `Scope::Record` and `Scope::Ai` with the names the spec's Ruling 5 lists, treating `Unreadable` as hidden.
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5:** Commit: `feat: profile evidence is what search shows, and consent hides a writer`.

### Task 4: The pattern pass

**Files:**
- Modify: `crates/brain-index/src/profiles.rs`
- Test: `crates/brain-index/tests/it/profiles.rs`

**Interfaces:**
- Consumes: Task 3; `EmbeddingProvider`; Task 1's numbers.
- Produces: `pub const JOIN_BOUND: f32`, `pub const COMMON_SHARE: f64`, `pub const MIN_WORDS: usize = 4`, `pub const MIN_CHARS_UNSPACED: usize = 12`; `pub fn pass(index: &Connection, store: &Connection, provider: &dyn EmbeddingProvider) -> anyhow::Result<Passed>` with `pub struct Passed { pub embedded: usize, pub patterns: usize }`.

- [ ] **Step 1:** Write failing tests with `HashEmbedder` and lines that share words: `three_days_make_one_pattern_shown_as_newest`; `one_day_makes_no_pattern`; `arrival_order_does_not_change_patterns` (same lines inserted in two orders, equal `profile_patterns` and `pattern_lines`); `common_speech_is_in_no_profile`; `one_line_writers_make_no_patterns`; `a_link_alone_is_not_evidence_text`; `an_edit_re_embeds_and_leaves_no_old_vector`; `a_withdrawn_line_leaves_no_vector_or_pattern`; `a_hidden_writer_leaves_no_vector_or_pattern`; `readdress_joins_a_linked_id_into_the_number` (lines under a linked id, then `readdress`: one writer, all lines); `a_pass_after_a_half_pass_gives_the_same_patterns`.
- [ ] **Step 2:** Run `cargo nextest run -p brain-index profiles`. Expected: the new tests FAIL.
- [ ] **Step 3:** Implement `pass`: delete vectors whose key is not in `evidence` or whose `text_hash` differs, and every row of a hidden writer; embed new lines over the floor; per changed writer, rebuild patterns by single link in `evidence` order (a line joins the pattern holding its nearest line when the cosine is at or above `JOIN_BOUND`); drop a pattern whose lines are within the bound of lines from more than `COMMON_SHARE` of writers; keep patterns of two or more days; write `passed_at`. One transaction over `index-2.db`.
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5:** Commit: `feat: a writer's repeats become patterns, by brain's own code`.

### Task 5: The profile module's rule

**Files:**
- Modify: `crates/brain-repo-rules/tests/rules.rs`

- [ ] **Step 1:** Write test `profiles_reach_no_network_or_other_model`: `crates/brain-index/src/profiles.rs` names none of `reaches_out`'s words except `embed`; planted `rerank`, `Command::`, `TcpStream` and `ureq` lines are caught, a planted `provider.embed(&texts)` is not.
- [ ] **Step 2:** Run `cargo nextest run -p brain-repo-rules profiles_reach`. Expected: PASS on the Task 4 code; FAIL when `use crate::rerank;` is added to `profiles.rs` (try it, then remove it).
- [ ] **Step 3:** Commit: `test: the profile module reaches no network and no model but the embedder`.

### Task 6: The `person` tool, its command and the daemon pass

**Files:**
- Modify: `crates/brain/src/mcp.rs`, `crates/brain/src/cli.rs`, `crates/brain/src/daemon.rs`, `crates/brain-index/src/profiles.rs`
- Test: `crates/brain/tests/it/mcp.rs`, `crates/brain/tests/it/daemon.rs`, `crates/brain-index/tests/it/profiles.rs`

**Interfaces:**
- Consumes: Tasks 3 and 4.
- Produces: `pub fn profile(index: &Connection, store: &Connection, name: &str) -> anyhow::Result<Found>` with `pub enum Found { One(Profile), Several(Vec<(String, String)>), None, NotYet }` and `pub struct Profile { pub name: String, pub since: String, pub patterns: Vec<Pattern>, pub more: usize }`, `pub struct Pattern { pub line: String, pub first: String, pub last: String, pub days: usize, pub sources: String }`. MCP tool `person` with argument `name`; `brain person <name>` prints the same reply.

- [ ] **Step 1:** Write failing tests. `profile`: `eleven_patterns_show_ten_and_say_one_more`; `patterns_order_by_days_then_last_day`; `a_name_two_writers_hold_asks_which`; `a_hidden_writer_is_not_listed_or_counted`; `a_number_only_name_shows_as_no_name`; `a_delete_is_out_of_the_next_reply_before_a_pass` (a pattern's newest line deleted: the reply shows the next newest, or no pattern at one day); `an_edit_of_the_newest_line_changes_the_reply`; `no_pass_yet_is_said`. MCP: `person_fences_patterns_as_data` (the reply holds `<person name="Ana Example"` and `<pattern days="3"`), and `the_instructions_fit_what_claude_code_keeps` still passes with the new `<person>` line. Daemon: `the_profile_pass_runs_after_an_index_pass` (a seeded line, one daemon pass with `BRAIN_TEST_EMBEDDER`, then `profile_patterns` has rows).
- [ ] **Step 2:** Run `cargo nextest run -p brain-index -p brain person profile_pass`. Expected: FAIL.
- [ ] **Step 3:** Implement `profile` (re-reads every pattern line through `evidence` and Task 3's `hidden` at reply time), the tool, the command and the pass call after the embed batch in `daemon.rs:764`'s loop, when the provider is loaded. Add the `<person>` line to `INSTRUCTIONS` and trim elsewhere to stay under 2,048 characters.
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5:** Rehearse the trimmed instructions with headless sessions over a scratch copy, as `rehearse-assistant-behaviour-before-release` does, five runs, before and after; ledger the counts.
- [ ] **Step 6:** Commit: `feat: the person tool shows a writer's patterns`.

### Task 7: Docs and the meaning tests on the real model

**Files:**
- Modify: `docs/visibility.md`, `docs/usage.md`, `README.md`, `ARCHITECTURE.md`
- Test: `crates/brain-index/tests/it/profiles.rs`

- [ ] **Step 1:** Write ignored tests `a_typed_line_and_its_transcript_join` and `greetings_drop_as_common_speech_on_the_model`, which load the model from `BRAIN_TEST_MODEL` and use Task 1's fixture.
- [ ] **Step 2:** Run `BRAIN_TEST_MODEL=<dir> cargo nextest run -p brain-index --run-ignored only a_typed_line greetings_drop`. Expected: PASS; ledger the run.
- [ ] **Step 3:** Write the docs: `docs/visibility.md` gains a profiles section (what is shown, what hides it, the two stated limits from the spec's Ruling 5); `README.md` lists `person` as planned until released; `ARCHITECTURE.md` names `profiles.rs`. Run the README cli test (`cargo nextest run -p brain readme`).
- [ ] **Step 4:** Commit: `docs: people profiles`.
