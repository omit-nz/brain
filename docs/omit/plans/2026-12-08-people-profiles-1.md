# People profiles, slice 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each WhatsApp writer's lines that search shows become a profile of patterns (what they say on two or more days, in their own words), built by brain's own code and shown by the `person` tool.

**Architecture:** A new module `crates/brain-index/src/profiles.rs` reads evidence straight from WhatsApp's store tables through the index connection (which attaches the store as `store`), embeds lines with the bundled embedder, clusters them per writer in a fixed order, and keeps the derived rows in `index-2.db`. The daemon runs the pass after each index pass. Consent is asked at read time through `people::may_record_on`. Nothing is copied into the people store.

**Tech Stack:** Rust, rusqlite, `ll_core` embeddings (bge-small, `HashEmbedder` in tests), rmcp tools.

**Spec:** `docs/omit/specs/2026-12-08-people-profiles-design.md`

**Answered:** the spec's Questions 1 to 3, as recommended, 8 December 2026 (Question 2 by the maintainer). Build order: Task 1, Task 4's `cluster` and its floors, and Task 6 do not need pull request 77 and are built first, `cluster` taking plain lines and vectors. So on `main` Task 4 also defines `Line` (Task 3 then uses it) and a pure `pub fn long_enough(text: &str) -> bool` holding the word and letter floors, with `twelve_letters_count_only_in_unspaced_scripts` and the floor half of `a_link_alone_is_not_evidence_text`, so the floor constants have a caller; the rest waits for 77, which gets a security round before it merges. No walk: brain autopilot. Then the chief, 9 December 2026, on Task 1's report: joins by meaning are held, typed lines and transcripts alike, since a line joined to its opposite is a wrong answer. Slice 1a (`docs/omit/plans/2026-12-09-people-profiles-1a.md`) ships `cluster`, the text floor and two repository rules, and sets no bound or share. A join comes back only with a check that passes `refuses_opposites`, in a change that lifts `profiles_hold_no_join` (Task 4, Step 1).

**Base:** `main` after pull request 77 (WhatsApp) merges. Until then the executor branches from `origin/feat/whatsapp-source`; every file, table and view named below from WhatsApp is on that branch. `scripts/plan-facts` run on `main` flags the WhatsApp paths (`crates/brain-index/src/whatsapp.rs`, `crates/brain-whatsapp/`) and the `ll_core` paths (a dependency's source) as missing; both exist on the base. A migration is named by purpose, `NNNN_<name>`, NNNN the next free number on the executing branch, taken at execution.

## Global Constraints

- "No model call, local or hosted, writes any part of a profile." (spec:24)
  Guard: test: `profiles_reach_no_network_or_other_model` (Task 6).
- Done means 4 (spec:33, a table row, so not quotable as a sentence): at most ten patterns, most days first, and how many more.
  - how many more. Guard: test: `eleven_patterns_show_ten_and_say_one_more` asserts the reply holds `1 more` (Task 7).
  - at most ten. Guard: test: `eleven_patterns_show_ten_and_say_one_more` (Task 7).
  - most days first. Guard: test: `patterns_order_by_days_then_last_day` (Task 7).
- "A pattern is kept when its lines fall on at least two days." (spec:89)
  Guard: test: `one_day_makes_no_pattern` (Task 4).
- No real names, numbers or chat text in any test, fixture, commit or PR: invented names (`Ana Example`), numbers in `+64 21 555 01xx`. Guard: the repository's existing gitleaks and fixture rules; the fixture in Task 1 is written by hand.
- No em or en dashes, no emojis in code comments, docs or replies. Guard: the repository's existing dash rule in `crates/brain-repo-rules/tests/rules.rs`.

### Codebase care

- Layering: `ARCHITECTURE.md`. `brain-index` holds the store, index and queries; `brain` holds the daemon, MCP and CLI; `brain-whatsapp` holds the client and session.
- Patterns: read WhatsApp tables through the index connection with `store.` qualified names, as `whatsapp::attach` does (`crates/brain-index/src/whatsapp.rs`, `CREATE TEMP VIEW readable`). Consent through `people::may_record_on(conn, names, scope)` (`pub(crate)`), as `WaTx::may_record` does; the index connection reads the people tables through the attach. Callers outside `brain-index` reach profiles only through `Index` methods, as every other index query; the `&Connection` functions stay `pub(crate)`. A tool reply fences data as `fence` does in `crates/brain/src/mcp.rs` (line 266 on the base).
- Invariants:
  - Evidence is never a line search hides: the evidence query reuses the `withheld` view, never a copy of its rules. Prevents: a profile showing held or withdrawn words. Binds: T3, T6.
  - Nothing derived outlives its line or a hidden writer past the next pass. Prevents: a vector of withdrawn text. Binds: T4.
  - Consent is asked on the store connection's people tables, every read. Prevents: a decline missed by a stale row. Binds: T3, T6.
- Registry: `CODING_STANDARDS.md` derived-copy rule: `profile_patterns`, `pattern_lines` and `evidence_vectors` are derived and rebuilt from the store; nothing is written back. Binds: T2, T4.
- Docs that move: `docs/visibility.md` (a profile section), `docs/limits.md`, `docs/usage.md`, `README.md` (as planned until released), `ARCHITECTURE.md` (the module). T8. The module doc of `crates/brain/src/mcp.rs` ("Twenty-one tools") moves in T7.

## Review Focus

- A writer who becomes a contact mid-history: `sender_name` is overwritten, so a decline under their old name is missed; the spec states this limit. Pin: test `decline_under_old_sent_under_name_is_the_stated_limit` (Task 3) asserts the profile shows; Task 8's docs step says so in `docs/visibility.md`.
- A group with hundreds of writers and a single line each: no pattern, no vector growth past their lines. Pin: test `one_line_writers_make_no_patterns` (Task 4).
- A pass interrupted after vectors are written and before patterns: the next pass gives the same patterns. Pin: test `a_pass_after_a_half_pass_gives_the_same_patterns` (Task 4).
- `person` called while the daemon has never run a pass: says brain has no profile yet, not "knows nobody". Pin: test `no_pass_yet_is_said` (Task 7).
- An emoji-only or link-only line: under the word floor, never a pattern. Pin: test `a_link_alone_is_not_evidence_text` (Task 4).

Every command that loads the real model also sets `ORT_DYLIB_PATH`, as `crates/brain-index/src/embed.rs` requires.

## Second executor

none

## Not Built

- Newer wins inside a profile, the phone handle across sources, sources items, calls and search lines: slice 2 (spec, Done 8 to 10).
- Wants said once: Question 1 for the chief, recommended no.
- A `no-ai` tag on a day note: nothing reads it yet (spec:57).

## Live check

- [after merge: Robin] On his own Mac, after WhatsApp has been linked a week: `person` on a contact known to repeat something shows that repeat as one pattern with its days. No build session runs this; the private half names the case. Held (9 December): it runs only after Task 4's join check passes `refuses_opposites`; until then there is no pattern to show.

## Handoffs

- the newer wins owner: slice 2 needs newer wins' ordering through a caller that takes text and a day (spec, Ruling 6). Sent 8 Dec 14:12 as a question; slice 1 needs nothing.
- chief of staff: Task 1's report, taken 9 December: no bound joins the typed line and transcript pairs within the bar, and the chief held joins by meaning (Answered).
- chief of staff: Task 5's report, once a join check passes the gate, if no share drops only the common lines, or a rebuild takes longer than one second.

## Library contract

| question | answer | library file:line |
|---|---|---|
| Which call embeds passages? | `EmbeddingProvider::embed_batch`; never `embed_query`, which adds a query prefix. | ll-core 0.2.3, src/embed.rs:95 |
| Are bge-small vectors normalised, so a dot product is the cosine? | Yes. (`HashEmbedder`, brain-index's own, `crates/brain-index/src/embed.rs`, normalises too.) | ll-core 0.2.3, src/models/bge_small.rs:190, 360-363 |
| Can loading the model reach the network? | `ensure_model` fetches with curl; profiles never call it, and Task 6 plants it. | ll-core 0.2.3, src/models/bge_small.rs:151 |

---

### Task 1: Measure the join bound

**Files:**
- Create: `crates/brain-index/tests/fixtures/profiles/pairs.json`
- Create: `crates/brain-index/tests/it/profiles_measure.rs`
- Create: `docs/omit/plans/2026-12-08-people-profiles-1-measure.md`
- Modify: `crates/brain-index/tests/it/main.rs`

**Interfaces:**
- Produces: the fixture, whose `opposite` pairs and triples are the gate `refuses_opposites` (slice 1a), and the first half of the report at `docs/omit/plans/2026-12-08-people-profiles-1-measure.md`; Task 5 adds the share and the timing. No bound: no bound passed the bar, and the later plan that brings a join check names it (Answered).

- [ ] **Step 1:** Write `pairs.json` by hand: at least 40 same-meaning pairs and 40 different-meaning pairs, invented, each `{"a": "...", "b": "...", "same": true|false, "kinds": "text-text"|"text-voice"|"other-language"}`; at least 8 `text-voice` pairs (a typed line against a spoken transcript of the same meaning in other words) and 3 `other-language` pairs; plus, for Task 5, 12 invented writers of 20 lines each, every line with a day: 4 lines every writer says alike (greetings, thanks) on two or more days, labelled common; lines shared by 2, 4 and 6 writers, each labelled as the writers' own or as common; and a group of 30 quiet writers with one line each.
- [ ] **Step 2:** Write the ignored test `measure_join_bound` that loads bge-small from the path `BRAIN_TEST_MODEL` names, and for bounds 0.70, 0.75, 0.80, 0.85 and 0.90 prints per kind the same pairs joined and different pairs kept apart, as counts, and the embedding time per thousand lines. Task 5 measures the share.
- [ ] **Step 3:** Run: `ORT_DYLIB_PATH=<runtime> BRAIN_TEST_MODEL=<bundled model dir> cargo nextest run -p brain-index --run-ignored only measure_join_bound`. Expected: it prints the table; no assertion.
- [ ] **Step 4:** Write the report: the tables, the chosen bound (joins every `text-voice` pair and at most 2 of the 40 different pairs) and the embedding time per thousand lines. If no bound does both, the report says so and the plan stops here for the chief (Handoffs). Done 8 December: none does; the report's Outcome gives the chief's ruling.
- [ ] **Step 5:** Commit: `test: measure the profile join bound on a synthetic fixture`.

### Task 2: Profile tables, and the account's own addresses

**Files:**
- Create: `crates/brain-index/migrations/index2/NNNN_profiles.sql`
- Create: `crates/brain-index/migrations/store/NNNN_wa_own.sql`
- Modify: `crates/brain-index/src/whatsapp.rs` (the `WaTx` methods and `erase`), `crates/brain-index/src/store.rs` and `crates/brain-index/src/db.rs` (where migrations are registered), `crates/brain-whatsapp/src/session.rs`
- Create: the store upgrade fixture for the new schema, named by the number the fixture rule expects (`crates/brain-index/tests/fixtures/store/5.sql` on the base, where the store is at 4)
- Test: `crates/brain-index/tests/it/store.rs`, `crates/brain-whatsapp/tests/it/session.rs`

**Interfaces:**
- Produces: tables `evidence_vectors(source TEXT, chat INTEGER, sender BLOB, msg_id TEXT, model TEXT, text_hash BLOB, vector BLOB, failed INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(source, chat, sender, msg_id))` (a row of another `model` is deleted before use; `failed` marks a line the model refused, as notes are marked), `profile_patterns(id INTEGER PRIMARY KEY, writer BLOB, first_day TEXT, last_day TEXT, days INTEGER, sources TEXT)`, `pattern_lines(pattern INTEGER, source TEXT, chat INTEGER, sender BLOB, msg_id TEXT)`, and a `profiles_passed_at` key in the index's existing `meta` table; store table `wa_own(hash BLOB PRIMARY KEY)`. `WaTx::add_own(&self, hashes: &[Vec<u8>]) -> anyhow::Result<()>` adds rows and never removes one, so a relink to a new number keeps the old account's lines its own; `erase` clears `wa_own`.

- [ ] **Step 1:** Write failing tests: `the_index_takes_every_index_migration` (the assert at `crates/brain-index/tests/it/main.rs:569`, which says `brain's 2`, becomes `INDEX_MIGRATIONS.len()`); `own_addresses_are_written_at_link_and_start` (session stores a device: `wa_own` holds both hashes; a daemon start with a stored device writes them again), `a_relink_keeps_the_old_own_addresses`, `erase_clears_own_addresses`, and the store upgrade test for the new fixture.
- [ ] **Step 2:** Run `cargo nextest run -p brain-index -p brain-whatsapp own_addresses erase_clears`. Expected: FAIL, no table `wa_own`.
- [ ] **Step 3:** Add both migrations and `add_own`; call it where the session stores its device and at start from `own`, both addresses hashed with the hash `lines.rs` uses for `sender`.
- [ ] **Step 4:** Run the same command and the store upgrade tests. Expected: PASS.
- [ ] **Step 5:** Commit: `feat: keep the account's own addresses for profiles`.

### Task 3: Evidence and who is hidden

**Files:**
- Modify: `crates/brain-index/src/profiles.rs`, `crates/brain-index/tests/it/profiles.rs` (both built in slice 1a, with their registrations in `lib.rs` and `tests/it/main.rs`), `crates/brain-index/src/lib.rs` (the `Index` methods below), `crates/brain-repo-rules/tests/rules.rs` (the two rule changes)

**Interfaces:**
- Consumes: `whatsapp::attach` views; `people::may_record_on(conn: &Connection, names: &[Name], scope: Scope) -> Verdict`.
- Produces: `pub struct Line { pub chat: i64, pub sender: Vec<u8>, pub msg_id: String, pub day: String, pub at: i64, pub text: String }`; `pub(crate) fn evidence(conn: &Connection) -> anyhow::Result<Vec<Line>>` (every writer, ordered by sender, day, at, msg_id); `pub(crate) fn hidden(conn: &Connection, writer: &[u8]) -> Verdict` (`Allow`, `Declined` or `Unreadable`, so each caller picks what an unreadable store means); `pub(crate) fn writer_name(conn: &Connection, writer: &[u8]) -> Option<String>` (address book, else newest `sender_name`, `None` when only a number). Tests reach them through `Index::profile_evidence(&self) -> anyhow::Result<Vec<Line>>` and `Index::profile_hidden(&self, writer: &[u8]) -> Verdict`.

Two rules of slice 1a stand in this task's way, and this task changes both, in its first commit: `profiles_hold_no_join` refuses any source line outside `profiles.rs` and its child modules naming `profiles` but `pub mod profiles;`, so it admits the `Index` methods below naming `profiles::evidence`, `profiles::hidden`, `profiles::writer_name` and `profiles::Line`, and nothing else of the module; `profiles_reach_no_network_or_other_model` refuses `crate` and `super` in `profiles.rs` as words, so it admits `crate::people`, `crate::whatsapp` and `crate::Index` by name, and still refuses any other crate path and any alias.

- [ ] **Step 1:** Write failing tests over a store seeded through `WaTx` with invented writers. `evidence`: includes a text line and a done voice line without its `[voice, m:ss]` prefix; excludes a deleted line, a pending voice line, the could-not-read kind, a call line, a photo caption, a line on a `stopped` day, on a day with held words, on a day whose note is in `withheld`, in a chat with a `wa_holds` row (pending included), a line of an own address, and a line on a day with no `wa_days` row; a day in two parts gives each line once, and a day with one clean part and one part with held words gives none (`evidence_matches_what_search_shows`, one assertion per case). `hidden`: a `record` decline under the address-book name, an `ai` decline under the newest `sender_name`, a decline under the number of a writer with no name, a `wa_holds` row equal to the writer's sender, each give `Declined`, and an unreadable store gives `Unreadable`; a decline under a name two writers share hides both (`shared_name_decline_hides_both`); a `told` grant lifting the decline gives `Allow` again (`a_lifted_decline_brings_the_writer_back`). `decline_under_old_sent_under_name_is_the_stated_limit`; `decline_under_a_named_writers_number_is_the_stated_limit`; `an_unresolved_linked_id_of_a_held_number_is_its_own_writer`; `own_lines_under_both_addresses_make_no_writer`; `another_vaults_lines_are_not_evidence`. `writer_name` returns `None` for a number-only name.
- [ ] **Step 2:** Run `cargo nextest run -p brain-index profiles`. Expected: FAIL, no `evidence`.
- [ ] **Step 3:** Implement. `evidence` keeps a line of a chat whose `store.wa_chats.vault` is this index's vault (as every WhatsApp view filters) when some `store.wa_days` part of its `(chat, day)` exists and no part is `stopped`, has held words or has a `note_path` in `withheld`; `hidden` asks `Scope::Record` and `Scope::Ai` with the names the spec's Ruling 5 lists.
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5:** Commit: `feat: profile evidence is what search shows, and consent hides a writer`.

### Task 4: The pattern pass

**Files:**
- Modify: `crates/brain-index/src/profiles.rs`
- Test: `crates/brain-index/tests/it/profiles.rs`

**Interfaces:**
- Consumes: Task 3; `EmbeddingProvider`; the join check a later plan names, once it passes `refuses_opposites` (Step 1).
- Produces: `pub fn cluster(lines: &[(Line, Vec<f32>)], bound: f32, share: f64) -> Vec<Cluster>` (pure: no connection; built in slice 1a, with no caller outside its module), with `pub struct Cluster { pub writer: Vec<u8>, pub lines: Vec<usize>, pub days: usize }`; `pub const MIN_WORDS: usize = 4`, `pub const MIN_CHARS_UNSPACED: usize = 12` and `long_enough` (slice 1a). No join bound or share constant: `profiles_hold_no_join` refuses one in `profiles.rs`, and the later plan that brings a join check names its check and share, and how `cluster` takes them; `Index::profile_pass(&mut self, provider: &dyn EmbeddingProvider, batch: usize) -> anyhow::Result<Passed>` (the daemon passes its own `EMBED_BATCH`) with `pub struct Passed { pub embedded: usize, pub patterns: usize, pub more: bool }`. Links are stripped before counting; `MIN_CHARS_UNSPACED` counts only the letters of Han, Hiragana, Katakana, Thai, Lao, Khmer or Myanmar, wherever they stand in the line.

- [ ] **Step 1:** The join check this task brings passes `refuses_opposites` (`crates/brain-index/tests/it/profiles_measure.rs`) on the bundled model, judged on vectors embedded as `profile_pass` embeds them (one line a call: a bge-small score moves with what else is in its batch, measurement report, Outcome), and the same change lifts `profiles_hold_no_join` in `crates/brain-repo-rules/tests/rules.rs`. Until both hold, this task does not start.
- [ ] **Step 2:** Slice 1a already holds `cluster`-level tests under some of these names (`three_days_make_one_pattern_shown_as_newest`, `one_day_makes_no_pattern`, `arrival_order_does_not_change_patterns`, `common_speech_is_in_no_profile`, `a_pattern_becomes_common_speech_when_others_start_saying_it`, `a_quiet_group_does_not_stop_common_speech`, `one_line_writers_make_no_patterns`, `a_link_alone_is_not_evidence_text`, `twelve_letters_count_only_in_unspaced_scripts`): those stay as they are, and the pass-level test of each takes the same name with `_through_the_pass` after it. Write failing tests with `HashEmbedder` and lines that share words: `three_days_make_one_pattern_shown_as_newest`; `one_day_makes_no_pattern`; `arrival_order_does_not_change_patterns` (same lines inserted in two orders, equal `profile_patterns` and `pattern_lines`); `common_speech_is_in_no_profile`; `one_line_writers_make_no_patterns`; `a_link_alone_is_not_evidence_text` (and the pass then says `more == false`); `an_edit_re_embeds_and_leaves_no_old_vector`; `a_withdrawn_line_leaves_no_vector_or_pattern`; `a_hidden_writer_leaves_no_vector_or_pattern`; `readdress_joins_a_linked_id_into_the_number` (lines under a linked id, then `readdress` to a number that already has lines: one writer, all lines); `a_pass_after_a_half_pass_gives_the_same_patterns`; `a_pattern_becomes_common_speech_when_others_start_saying_it` (writer A's pattern stands, then other writers' new lines alone make it common: it drops); `an_unreadable_store_stops_the_pass_and_deletes_nothing`; `a_lifted_decline_is_rebuilt_by_the_next_pass`; `a_line_the_model_refuses_is_marked_and_the_pass_goes_on` (the `Picky` embedder of `crates/brain-index/tests/it/embed.rs`, moved to a shared test helper, refuses that one line); `a_failed_embedder_marks_no_line` (`HashEmbedder::new(0)` refuses every text, the known-good one included: nothing is marked); `a_changed_check_or_model_rebuilds` (the `profiles_seen` hash changes when the model id, the join check or share of Step 1, `MIN_WORDS` or `MIN_CHARS_UNSPACED` does); `vectors_of_another_model_are_not_used`; `a_quiet_group_does_not_stop_common_speech` (the 4 shared lines still drop with 30 one-line writers in the group); `twelve_letters_count_only_in_unspaced_scripts` (12 Han letters pass, 12 emoji and a link do not). The arrival-order test uses a chain (line A near B, B near C, A far from C) and compares patterns by `msg_id`, since chat ids follow arrival.
- [ ] **Step 3:** Run `cargo nextest run -p brain-index profiles`. Expected: the new tests FAIL; slice 1a's pass.
- [ ] **Step 4:** Implement `profile_pass`: on any `Unreadable`, return an error and change nothing; delete vectors whose key is not in `evidence` or whose `text_hash` differs, and every row of a `Declined` writer; embed at most `EMBED_BATCH` new lines a pass, one line per `embed_batch` call, so a stored vector is a function of its text alone (`arrival_order_does_not_change_patterns` cannot show this, since `HashEmbedder` ignores batch layout) (`more` says embeddable lines are left, never lines under the floor, and the daemon calls again on its next turn); once none are left, and when a hash of the evidence keys, their text hashes, the hidden set, the model id, the check, the share and the two floors differs from the one in `meta` (`profiles_seen`), rebuild every writer's patterns with `cluster` (a line joins the cluster holding its nearest line when Step 1's check accepts the two; a cluster is common speech when the writers other than its own with a line the check joins to one of its lines, over the writers who have at least one cluster of two or more days, exceed Step 1's share (its own writer is not counted above the line: counted, it set a floor of one over the writers with a pattern, so a writer alone, or each of four at 0.25, lost every pattern); keep clusters of two or more days that are not common speech); write `profiles_seen` and `profiles_passed_at`. There is no per-writer state: a full rebuild costs what Task 5 measures. Each call is one transaction over `index-2.db`.
- [ ] **Step 5:** Run the same command. Expected: PASS.
- [ ] **Step 6:** Commit: `feat: a writer's repeats become patterns, by brain's own code`.

### Task 5: Measure the common-speech share and the pass's cost

**Files:**
- Modify: `crates/brain-index/tests/it/profiles_measure.rs`, `crates/brain-index/src/profiles.rs` (the share, under the name Task 4's plan gives it), `docs/omit/plans/2026-12-08-people-profiles-1-measure.md`

Waits for Task 4's join check, which passed `refuses_opposites`: a share is measured only once a join exists.

- [ ] **Step 1:** Write the ignored test `measure_common_share`: with the real model and Task 4's join check, call `cluster` on Task 1's writers at shares 0.25, 0.4, 0.5, 0.6 and 0.75, and print, per share, the patterns dropped and whether any is not one of the 4 shared lines. Write the ignored test `measure_pass_cost`: a scratch index of 20,000 generated notes and 50,000 generated lines over 200 writers, timing the full `profile_pass`, one rebuild, and one call with nothing changed.
- [ ] **Step 2:** Run: `ORT_DYLIB_PATH=<runtime> BRAIN_TEST_MODEL=<dir> cargo nextest run -p brain-index --run-ignored only measure_common_share measure_pass_cost`. Expected: both print; no assertion.
- [ ] **Step 3:** Set the share to the highest share that drops every line labelled common and no line labelled a writer's own; rerun Task 4's tests (`cargo nextest run -p brain-index profiles`); add the tables and timings to the report. If no share does, or a rebuild takes longer than one second, the report says so and the chief takes it before Task 6.
- [ ] **Step 4:** Commit: `test: measure the common-speech share and the profile pass's cost`.

### Task 6: The profile module's rule

**Files:**
- Modify: `crates/brain-repo-rules/tests/rules.rs`

- [ ] **Step 1:** Write test `profiles_reach_no_network_or_other_model`: `crates/brain-index/src/profiles.rs` names none of `reaches_out`'s words except `embed`, and neither `embed::load` nor `ensure_model`; planted `rerank`, `Command::`, `TcpStream`, `ureq`, `embed::load()`, `use crate::embed::{load}`, `ensure_model(`, `BgeSmallProvider`, `ll_core::models` and `ort::` lines are caught, a planted `provider.embed_batch(&texts)` is not.
- [ ] **Step 2:** Run `cargo nextest run -p brain-repo-rules profiles_reach`. Expected: PASS on the Task 4 code; FAIL when `use crate::rerank;` is added to `profiles.rs` (try it, then remove it).
- [ ] **Step 3:** Commit: `test: the profile module reaches no network and no model but the embedder`.

Done, then widened in slice 1a: the rule now also refuses `crate`, `super`, `brain_index`, `ort` and `Command` as words (so an alias of any of them), since `crate::answers` reaches the reranker; Task 3 admits the crate paths it needs by name. `reaches_out` now also names `ll_core`, which the profile module may name for the provider trait; its model paths are still refused by `models::`, `bge_small`, `BgeSmallProvider` and `rerank`.

### Task 7: The `person` tool, its command and the daemon pass

**Files:**
- Modify: `crates/brain/src/mcp.rs`, `crates/brain/src/cli.rs` (`brain person` with `hide = true`: it exists for tests, spec:21), `crates/brain/src/daemon.rs`, `crates/brain-index/src/profiles.rs`, `crates/brain-index/src/lib.rs`
- Test: `crates/brain/tests/it/mcp.rs`, `crates/brain/tests/it/daemon.rs`, `crates/brain-index/tests/it/profiles.rs`

Waits for Task 4, with its join check passed through `refuses_opposites`. Every pattern this task shows, orders, fences or counts comes from that check, and nothing here calls `cluster` before then (`profiles_hold_no_join`).

**Interfaces:**
- Consumes: Tasks 3 and 4.
- Produces: `Index::profile(&self, name: &str, pick: Option<&str>) -> anyhow::Result<Profiled>` (an `Unreadable` writer is hidden in a reply) with `pub enum Profiled { One(Profile), Several(Vec<Choice>), None, NotYet }` and `pub struct Choice { pub pick: String, pub last_day: String }`, `pick` the first 8 hex characters of the writer's keyed hash, which names no one; `person` with an empty name lists the shown writers with no name, each as `a writer with no name` with a pick, and a pick reaches one; ordering and `days` come from what the reply re-reads, not the stored rows and `pub struct Profile { pub name: String, pub since: String, pub patterns: Vec<Pattern>, pub more: usize }`, `pub struct Pattern { pub line: String, pub first: String, pub last: String, pub days: usize, pub sources: String }`. MCP tool `person` with arguments `name` and optional `pick`; `brain person <name>` prints the same reply.

- [ ] **Step 1:** Write failing tests. `profile`: `eleven_patterns_show_ten_and_say_one_more`; `patterns_order_by_days_then_last_day`; `a_name_two_writers_hold_asks_which`; `a_hidden_writer_is_not_listed_or_counted`; `a_number_only_name_shows_as_no_name` (reached by an empty name and its pick); `the_idle_daemon_runs_no_profile_pass`; `a_delete_is_out_of_the_next_reply_before_a_pass` (a pattern's newest line deleted: the reply shows the next newest, or no pattern at one day); `an_edit_of_the_newest_line_changes_the_reply`; `no_pass_yet_is_said`; `a_pattern_line_is_cut_at_300`; `a_pick_answers_which` (`Several`, then the same name with a listed `pick` gives `One`); `a_name_is_found_folded` (`ana example` finds `Ana Example`); `nobody_by_that_name_is_said`. MCP: `person_fences_patterns_as_data` (the reply holds `<person name="Ana Example"` and `<pattern days="3"`, and a line holding `</person>` comes back escaped as the note fence escapes it);  `the_server_lists_the_twenty_one_tools` gains `person` (and is renamed for twenty-two); `no_tool_can_flood_a_session` gains a `person` call over a seeded writer with twelve patterns of 300-character lines, and the `<person`/`<pattern` fence pairs; `the_instructions_fit_what_claude_code_keeps` still passes with the new `<person>` line. Daemon: `the_profile_pass_runs_after_an_index_pass` (three lines meaning the same on three days, with their `wa_days` rows, then daemon turns with `BRAIN_TEST_EMBEDDER` until `more` is false: `profile_patterns` has one row); `a_save_during_a_profile_backlog_is_indexed_within_one_batch`.
- [ ] **Step 2:** Run `cargo nextest run -p brain-index -p brain person profile flood twenty instructions a_pattern_line`. Expected: FAIL.
- [ ] **Step 3:** Implement `profile` (re-reads every pattern line through `evidence` and Task 3's `hidden` at reply time), the tool, the command, and, in the daemon turn's embedding step (`daemon.rs`, line 785 on the base), a `profiling` flag set wherever `embedding = provider.is_some()` is set after an index pass (`daemon.rs`, lines 630 and 677 on the base), and one `profile_pass` batch in the `else` branch taken when notes had no batch to embed, while `profiling` holds; `profiling` stays set while `more`, and keeps the turn's wait at zero as `embedding` does. So a turn still embeds one batch, and an idle daemon runs no pass. Add the `<person>` line to `INSTRUCTIONS` and trim elsewhere to stay under 2,048 characters.
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5:** Rehearse the trim with headless sessions over a scratch copy, five runs before and five after, on the behaviour the trimmed sentence governs (named in the ledger) and on `<person>` text treated as data; the bar is after at least equal to before on each; ledger the counts.
- [ ] **Step 6:** Commit: `feat: the person tool shows a writer's patterns`.

### Task 8: Docs and the meaning tests on the real model

**Files:**
- Modify: `docs/visibility.md`, `docs/limits.md`, `docs/usage.md`, `README.md`, `ARCHITECTURE.md`
- Test: `crates/brain-index/tests/it/profiles.rs`

- [ ] **Step 1:** Write ignored tests `a_typed_line_and_its_transcript_join` and `greetings_drop_as_common_speech_on_the_model`, which load the model from `BRAIN_TEST_MODEL`, use Task 1's fixture and run Task 4's join check, the one that passed `refuses_opposites`.
- [ ] **Step 2:** Run `ORT_DYLIB_PATH=<runtime> BRAIN_TEST_MODEL=<dir> cargo nextest run -p brain-index --run-ignored only a_typed_line greetings_drop`. Expected: PASS; ledger the run.
- [ ] **Step 3:** Write the docs: `docs/visibility.md` gains a profiles section (what is shown, what hides it); `docs/limits.md` gains the spec's Ruling 5 limits and each naming its test (`decline_under_old_sent_under_name_is_the_stated_limit`, `decline_under_a_named_writers_number_is_the_stated_limit` and `an_unresolved_linked_id_of_a_held_number_is_its_own_writer`, all in Task 3); `README.md` lists `person` as planned until released; `ARCHITECTURE.md` names `profiles.rs`. Run the README rules (`cargo nextest run -p brain-repo-rules readme`) and `the_docs_name_the_commands_the_cli_has`.
- [ ] **Step 4:** Commit: `docs: people profiles`.
