# Proposed supersessions Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain proposes likely replacements between notes that disagree on a price or a percentage, ranks the newer first while a proposal is open, and lets the person accept or refuse it with one call.

**Architecture:** A proposal batch in `brain-index` reads store history rows past a watermark, decides pairs from the index (#120's subject words, the notes' dates and values), and writes the batch's proposals, drops and new watermark in one store transaction. Search places a proposal's newer note above the older and marks the older `older_than`; a refused row stops #120 marking that pair. The daemon runs batches on their own thread while the watermark is behind; `brain index` runs them to the end.

**Tech Stack:** Rust workspace, rusqlite, cargo nextest. Every test run sets `ORT_DYLIB_PATH` (from `scripts/fetch-ort.sh aarch64-apple-darwin <dir>`), as CI does.

**Spec:** `docs/omit/specs/2026-12-09-proposed-supersessions-design.md`

One cold plan review folded in (`.omit/reviews/cold-plan-reviewer-1.md`, findings I1 to I15, M1 to M12).

## Global Constraints

- "The proposal pass reads those rows past a meta key holding the last history id it read, checks those notes, and moves the key." (spec:48)
  - Guard: test: `a_capture_is_checked_by_the_next_batch` (T3), test: `a_backfill_reads_from_the_first_history_row` (T3), test: `a_note_saved_before_it_is_indexed_is_not_skipped` (T3)
- "It is never marked `overtaken_by` and never hidden." (spec:20)
  - Guard: test: `a_proposed_pair_marks_older_than_never_overtaken_by` (T4)
- "The pass never accepts a proposal on its own." (spec:23)
  - Guard: test: `batches_write_only_proposed_rows` (T3)
- "Keeps 9: no model call; the proposal rule reads words and numbers the index already holds." (spec:15)
  - Guard: `propose::batch` takes no provider and runs only SQL over the index and the store; no test can see a model call that is not there, so the signature is the guard (T3).
- "It runs in batches of at most 200 notes." (spec:50)
  - Guard: test: `a_batch_checks_at_most_its_limit` (T3); `propose::BATCH = 200` is the one constant the daemon and `brain index` use (T5).
- The server instructions do not change: refuse is a field on the existing link tool and command (spec:22).
  - Guard: the instructions copy compared whole in `crates/brain/tests/it/mcp.rs` and test: `the_instructions_fit_what_claude_code_keeps`.

### Codebase care

- Layering: `ARCHITECTURE.md` (brain-index owns search and the store; brain owns commands, MCP and the daemon).
- Patterns to follow:
  - A store write is one `self.write(|tx| ...)` transaction (`crates/brain-index/src/told.rs:274-288`); a command's change adds a `told` history row (`told.rs:304-313`); rows the pass writes add none.
  - Long daemon work runs on a spawned thread with its own `Index::open`, tracked by `Option<JoinHandle<..>>` and not restarted until `is_finished()` (`recheck`, `crates/brain/src/daemon.rs:895-920`). The proposal thread returns its result through the handle.
  - Store meta keys: `Store::meta`, `Store::set_meta` (`crates/brain-index/src/store.rs:359-376`).
- Invariants:
  - Proposal rows never reach `overtaken_by`. Prevents a guess reading as a ruling. Binds: T3, T4.
  - A row a person set (`by = 'command'`, or any `accepted` or `refused` row) is never changed or deleted by the pass. Prevents the pass undoing a yes or a no. Binds: T2, T3.
  - Posts never pair with notes (#120, `search.rs:566-571`). Binds: T3, T4.
  - `Index::subject` keeps its behaviour (the gate measured #120 with it); T3 may extract its per word loop into a helper both use. Binds: T3.
  - 0.8.0 reading a store this build wrote is safe: it reads only `accepted` rows (`store.rs:112-114`, `lib.rs:294`) and ignores the new meta key. Binds: T2.
- Registry classes: run `omit-run standards ~/dev/brain/.claude/worktrees/shape-d` at T1 and ledger its `## Codebase fit` rules; each task is held to them.
- Docs that move: `docs/commands.md`, `docs/features.md`, `ARCHITECTURE.md`, `docs/specs/2026-11-30-own-store.md`, the MCP `due` and `link` descriptions, the CLI `Due` and `Link` doc comments (T6, T7).

## The pair rule, as an ordered decision list

`propose::pair(index, a, b) -> Option<Pair>` decides one pair of notes; every caller uses it, and each row has one named test in T3.

1. Either note gone, or undated: no pair. test: `undated_or_gone_notes_never_pair`
2. Same `said` day: no pair. test: `same_day_notes_never_pair`
3. Newer is the later `said` day, older the earlier.
4. One a room post and the other not: no pair. test: `a_post_never_pairs_with_a_note`
5. The newer's title (its file stem when untitled) has fewer than two words `every_word` keeps that some note holds: no pair. test: `a_one_word_title_makes_no_pair`
6. The older is not in `subject(newer's title)`: no pair. The subject is always the newer's, whichever note was touched. test: `the_subject_is_the_newer_notes_whichever_arrives_last`
7. A `corrects:` or `supersedes:` line in either note names the other: no pair. test: `a_corrects_line_stops_a_proposal`
8. `values::differing(older, newer)` is `None`: no pair. test: `notes_that_agree_or_state_one_price_are_not_proposed`
9. Otherwise a pair (newer, older, the differing values).

The batch, for each touched note N in watermark order:

- A. The index does not hold N at the words the store recorded: stop the batch here; the watermark stays before N. test: `a_note_saved_before_it_is_indexed_is_not_skipped`
- B. Candidates: `subject(N's title)` minus N. For each candidate C, `pair(N, C)` (whichever is newer). Keep pairs with no `supersessions` row in either direction; take the 3 nearest to N by date. test: `a_note_proposes_at_most_three`, test: `a_pair_stored_the_other_way_is_not_written`
- C. Every `proposed` row with N on either side is decided again by `pair` alone, with no row check: kept when it still holds, dropped when not. test: `an_edit_that_keeps_the_difference_keeps_the_row`, test: `an_edit_that_agrees_drops_only_a_proposed_row`, test: `an_edit_to_the_older_note_keeps_a_valid_pair`
- D. The batch's proposals, drops and the new watermark are written in one transaction.

## Review Focus

1. A broad note with many prices on a common subject: capped at 3, nearest dates first. Pinned: test: `a_note_proposes_at_most_three` (T3).
2. A newer note quoting the old price beside the new one: still differs. Pinned: test: `a_quoted_old_price_beside_a_new_one_still_differs` (T1).
3. One amount written several ways: agree. Pinned: test: `money_forms_of_one_amount_agree` (T1). Two currencies with one number: differ. Pinned: test: `two_currencies_never_agree` (T1).
4. A proposal whose note is deleted: not listed in `due`, listed again once restored. Pinned: test: `a_proposal_with_a_gone_note_is_not_listed` (T6).
5. `due` with proposals and a near full reply: whole entries are cut, never over `DUE_BYTES` (`crates/brain/src/mcp.rs:166`). Pinned: test: `due_lists_at_most_five_proposals_within_its_room` (T6).

## Second executor

none

## Not Built

- Auto accept: spec Not goals; no rule safe without a judge.
- Dates as a value class: spec rule 4.
- A model judge: spec Not goals, principle 9.
- Sessions as a side of a pair: spec Not goals.

## Live check

- [after merge: brain ranking] On the live vault after the update: the backfill finishes, its time, the count of proposals, 20 read by hand for wrong pairs, and a capture during the backfill is saved, not "later".

## Handoffs

- chief of staff (chief-inbox): the PR number and its merge script line (brain merges are Robin's).
- chief of staff (chief-inbox): the 16 Dec score from T8.

## Library contract

none

---

### Task 1: Value reader

**Files:**
- Create: `crates/brain-index/src/values.rs`
- Modify: `crates/brain-index/src/lib.rs` (`mod values;`)
- Test: `crates/brain-index/src/values.rs` (unit tests module, as `recent.rs` keeps its own)

**Interfaces:**
- Produces: `pub(crate) struct Value { pub class: Class, pub currency: Option<&'static str>, pub hundredths: u64 }` with `Class::{Money, Percent}`; `pub(crate) fn values(text: &str) -> BTreeSet<Value>`; `pub(crate) fn differing(older: &BTreeSet<Value>, newer: &BTreeSet<Value>) -> Option<(Vec<String>, Vec<String>)>`: for the first class both sides state in which the newer holds a value the older does not, `(older's values the newer lacks, newer's values the older lacks)`, each shown as the note wrote its currency (`NZ$1,100`, `US$40`, `$900`, `£40`, `5%`).
- Currency: `NZ$` and `NZD` are `NZD`, `US$` and `USD` are `USD`, `A$` and `AUD` are `AUD`, `£` and `GBP` are `GBP`, `€` and `EUR` are `EUR`; a bare `$` or the word `dollars` is no currency, and equals a dollar currency of the same amount.

- [ ] **Step 1: Write the failing tests**
  - `money_forms_of_one_amount_agree`: `NZ$1,100 a month`, `$1100`, `1,100 NZD`, `1100 dollars`: `differing` of any two is `None`.
  - `two_currencies_never_agree`: `US$40` against `NZ$40` is `Some((vec!["US$40"], vec!["NZ$40"]))`.
  - `a_quoted_old_price_beside_a_new_one_still_differs`: older `NZ$1,500 floor`, newer `was NZ$1,500, now NZ$1,100` gives `Some((vec![], vec!["NZ$1,100"]))`; older `NZ$1,480 a month` against newer `NZ$1,100 a month` gives `Some((vec!["NZ$1,480"], vec!["NZ$1,100"]))`; older `was NZ$1,500, now NZ$1,100` against newer `NZ$1,100` gives `None`.
  - `percentages_are_their_own_class`: `5% of net revenue` against `10% of net revenue` differs; `5%` against `NZ$5` is `None`.
  - `a_bare_number_or_a_date_is_no_value`: `call on 16 Dec at 12:45, 3 notes, 2026` holds no value.
- [ ] **Step 2: Run** `cargo nextest run -p brain-index values`: fails to compile.
- [ ] **Step 3: Implement** by hand scanning or a regex crate only if `Cargo.lock` already carries one.
- [ ] **Step 4: Run** `cargo nextest run -p brain-index values`: PASS.
- [ ] **Step 5: Commit** `feat: brain reads prices and percentages from a note's words`

### Task 2: Proposal rows in the store

**Files:**
- Modify: `crates/brain-index/src/told.rs`
- Test: `crates/brain-index/tests/it/told.rs`

**Interfaces:**
- Produces on `Store`:
  - `pub fn touched_since(&self, after: i64, limit: usize) -> anyhow::Result<Vec<(i64, Uuid)>>`: per note, `MAX(history.id)` over rows `what IN ('new', 'changed')` with `id > after`, ordered by that max id, at most `limit`.
  - `pub fn write_proposals(&mut self, propose: &[(Uuid, Uuid)], drop: &[(Uuid, Uuid)], read_to: i64, now: Timestamp) -> anyhow::Result<()>`: one transaction: `INSERT ... (newer, older, 'supersedes', 'proposal', 'proposed', now) ON CONFLICT DO NOTHING`; `DELETE ... WHERE by = 'proposal' AND state = 'proposed'` for each drop; meta `PROPOSALS_READ` set to `read_to`. No history rows.
  - `pub fn proposals_owed(&self) -> anyhow::Result<bool>`: `PROPOSALS_READ` (absent is 0) below `MAX(history.id)`.
  - `pub fn refuse(&mut self, newer: &Uuid, older: &Uuid, now: Timestamp) -> anyhow::Result<()>`: refuses from equal to, both must be held (`must_hold`); upsert `kind 'supersedes'`, `by 'command'`, `state 'refused'`, setting `by`, `state`, `at` on conflict; a `told` row when it changed.
  - `pub const PROPOSALS_READ: &str = "proposals.read"`.

- [ ] **Step 1: Write the failing tests**
  - `touched_since_reads_each_note_once_past_the_mark`: rows A `new` (1), B `new` (2), A `changed` (3), B `told` (4): `touched_since(0, 1)` is `[(2, B)]`; `touched_since(2, 5)` is `[(3, A)]`; nothing is lost when reading in steps of 1 from 0.
  - `write_proposals_is_one_transaction`: a drop naming an accepted row and a refused row leaves both; a proposal over an existing accepted row leaves it accepted; the meta key reads `read_to`.
  - `refuse_turns_a_proposal_refused_and_writes_one_told_row`; `refuse_needs_both_notes_held`.
  - `proposals_owed_follows_the_watermark`.
- [ ] **Step 2: Run** `cargo nextest run -p brain-index told`: FAIL.
- [ ] **Step 3: Implement** beside `link` (`told.rs:274-338`).
- [ ] **Step 4: Run** `cargo nextest run -p brain-index told store`: PASS, `every_released_store_upgrades_with_what_it_was_told` included.
- [ ] **Step 5: Commit** `feat: the store holds proposed and refused replacements and a watermark`

### Task 3: The proposal batch

**Files:**
- Create: `crates/brain-index/src/propose.rs`
- Create: `crates/brain-index/tests/it/propose.rs`
- Modify: `crates/brain-index/src/lib.rs` (`pub mod propose;`), `crates/brain-index/src/search.rs` (`subject`, `config` and a per word helper extracted from `subject` become `pub(crate)`)
- Test: `crates/brain-index/tests/it/main.rs` (`mod propose;`)

**Interfaces:**
- Consumes: T1, T2; `Index::subject` (`search.rs:531`); `recent::said`.
- Produces: `pub const BATCH: usize = 200`; `pub struct Batch { pub checked: usize, pub written: usize, pub dropped: usize, pub more: bool }`; `pub fn batch(data: &Path, limit: usize, today: Date, now: Timestamp) -> anyhow::Result<Batch>`, which opens its own `Index` and `Store`, decides with the pair rule and batch steps A to D above, and writes once.

- [ ] **Step 1: Write the failing tests**: every test named in the pair rule and batch steps above, plus:
  - `two_dated_notes_that_disagree_on_a_price_are_proposed`: "Widget plan price" 1 Dec `NZ$900`, "Widget plan price" 8 Dec `NZ$1,200`: one row from the 8 Dec note to the 1 Dec note, `supersedes`, `proposal`, `proposed`.
  - `an_older_note_arriving_late_is_checked_as_the_older_side`.
  - `a_capture_is_checked_by_the_next_batch`: a note saved through `Store::saved` (who `command`) and then indexed is checked.
  - `a_note_saved_before_it_is_indexed_is_not_skipped`: `Store::saved` writes the row, a batch runs before the index holds the file: `checked == 0`, the watermark unmoved; after the pass the next batch proposes.
  - `a_backfill_reads_from_the_first_history_row`: no `PROPOSALS_READ` key: every note is checked.
  - `a_batch_checks_at_most_its_limit`: 5 touched notes, limit 2: `checked == 2`, `more == true`; three batches end with `more == false`.
  - `batches_write_only_proposed_rows`: after the tests' batches, with no command run, every row is `by 'proposal'`, `state 'proposed'`.
  Fixtures use invented subjects and prices.
- [ ] **Step 2: Run** `cargo nextest run -p brain-index propose`: FAIL.
- [ ] **Step 3: Implement** `propose.rs`.
- [ ] **Step 4: Run** `cargo nextest run -p brain-index`: PASS, the newer wins tests unchanged.
- [ ] **Step 5: Commit** `feat: brain proposes a newer note that disagrees on a price as replacing the older`

### Task 4: Search honours proposed and refused rows

**Files:**
- Modify: `crates/brain-index/src/search.rs` (`search_remembering`, `newer_first`), `crates/brain-index/src/lib.rs` (`links_open` beside `links_told`)
- Test: `crates/brain-index/tests/it/newer.rs`

**Interfaces:**
- Produces: `pub fn links_open(&self) -> anyhow::Result<Vec<(Uuid, Uuid, bool)>>` on `Index`: `(newer, older, refused)` for `supersedes` rows in state `proposed` or `refused`.
- `place_proposed(&self, hits: &mut Vec<Hit>, q: &Query<'_>)` runs after `newer_first` and before `one_post_per_room` (`search.rs:387-396`), skipped when `recent::latest` or `recent::about_past` holds, run whether or not the search was reranked. Placement as `mark_overtaken` does it (`search.rs:737-754`), adding the newer with `added: true` when not listed, setting `older_than`.
- `newer_first` leaves a hit unmarked and in place when its pair with the newest has a refused row, either direction.

- [ ] **Step 1: Write the failing tests**, each searching with `rerank: false` so #120's `newer_first` does not run (`search.rs:387`) and a mark can come only from this task:
  - `a_proposed_pair_marks_older_than_never_overtaken_by`: older carries `older_than = newer path`, `overtaken_by = None`, newer directly above.
  - `a_proposed_newer_note_not_found_is_added_above`.
  - `a_proposal_waits_on_a_question_about_the_past`.
  - `a_proposal_accepted_shows_overtaken_by_only`: after `link` accepts the row.
  - `a_refused_pair_is_not_marked_by_the_subject_rule`: reranked (`ORT_DYLIB_PATH` set), a pair #120 marks without the row, unmarked with it.
- [ ] **Step 2: Run** `cargo nextest run -p brain-index newer`: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo nextest run -p brain-index`: PASS.
- [ ] **Step 5: Commit** `feat: search places a proposed newer note first and keeps a refused pair apart`

### Task 5: The daemon and `brain index` run batches

**Files:**
- Modify: `crates/brain/src/daemon.rs` (`proposing: Option<JoinHandle<anyhow::Result<Batch>>>` beside `rechecking`; `fn propose(data: &Path, clock: Arc<dyn Clock>) -> JoinHandle<anyhow::Result<Batch>>`), `crates/brain/src/cli.rs` (`fn reindex` at `:1014`: after `forget`, `propose::batch(.., propose::BATCH, ..)` until `!more`)
- Test: `crates/brain/tests/it/daemon.rs`, `crates/brain/tests/it/due.rs`

**Interfaces:**
- Consumes: T3 `propose::batch`, `Batch`, `BATCH`; T2 `Store::proposals_owed`.
- The loop starts a batch when none runs and `proposals_owed()` is true; when a finished batch said `more`, the loop's wait is zero. It logs `proposals: {written} written, {dropped} dropped` only when either is above zero, and the error as `recheck` does.

- [ ] **Step 1: Write the failing tests**
  - `brain_index_runs_the_proposal_pass`: two dated notes differing on a price, `brain index`, then `brain due --json`: `proposals` holds the pair (the JSON key is T6's; this test lands with T6 if T5 is built first, and T5 asserts the store row through a test helper reading `supersessions`).
  - `the_daemon_proposes_after_a_change`: start the daemon, put two such notes, `until` stderr contains `proposals: 1 written`.
  - `the_daemon_backfills_without_waiting_a_turn`: 450 dated notes already indexed and no watermark; the daemon reaches `proposals_owed() == false` within 30 s.
- [ ] **Step 2: Run** `cargo nextest run -p brain propos`: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo nextest run -p brain`: PASS.
- [ ] **Step 5: Measure** one 200 note batch on a copy of the live data folder (scratch `BRAIN_HOME`, `brain index`); if a batch holds the store over 1 s, lower `BATCH` and ledger both figures.
- [ ] **Step 6: Commit** `feat: the daemon and brain index run the proposal pass`

### Task 6: The person's yes and no, and `due`

**Files:**
- Modify: `crates/brain/src/mcp.rs` (`LinkArgs.refuse: Option<bool>`, the link description and reply, the `due` description at `:1312` and `due_reply` at `:264`), `crates/brain/src/cli.rs` (`Link --refuse`, its reply, `Due` doc at `:204-205`, the `due` text and JSON at `:1600-1680`), `crates/brain/src/save.rs` (`link` gains `refuse: bool`), `crates/brain-index/src/lib.rs` (`open_proposals`)
- Test: `crates/brain/tests/it/close.rs`, `crates/brain/tests/it/due.rs`, `crates/brain/tests/it/mcp.rs`

**Interfaces:**
- Produces: `pub struct Proposal { pub newer: Noted, pub older: Noted, pub newer_said: Date, pub older_said: Date, pub differing: (Vec<String>, Vec<String>) }`; `Index::open_proposals(&self, limit: usize) -> anyhow::Result<Vec<Proposal>>`: `proposed` rows whose notes are both present, by newer `said` descending then row id descending, `differing` recomputed with T1.
- `save::link(.., refuse: bool)`: with `refuse`, kind must be `supersedes`, else an error naming supersedes; calls `Store::refuse`.
- Link description: "Record that one note repeats, corrects or replaces another. Call it when they say yes; with refuse, when they say no to brain's proposal that one replaces the other." Replies: MCP `Refused: <newer> does not replace <older>.`, CLI `refused: <newer> supersedes <older>`.
- `due` line (MCP and CLI text): `brain thinks the newer replaces the older; ask them, then link supersedes, or link with refuse.` then one entry per proposal: both titles, both dates, the differing values. JSON key `proposals`: `[{newer, older, newer_said, older_said, older_values, newer_values}]`. The MCP part takes room after the lost part and cuts whole entries.

- [ ] **Step 1: Write the failing tests**
  - `link_with_refuse_writes_a_refused_row` (MCP and CLI), with the replies above.
  - `link_supersedes_accepts_a_proposal`.
  - `refuse_needs_supersedes`.
  - the link description test in `close.rs` updated to the new words.
  - `due_lists_open_proposals` (MCP text, CLI text, CLI JSON): titles, dates, `NZ$900`, `NZ$1,200`, the line above.
  - `due_lists_at_most_five_proposals_within_its_room`: 8 proposals: 5 listed; with the reply nearly full, fewer whole entries, under `DUE_BYTES`.
  - `a_proposal_with_a_gone_note_is_not_listed`: delete the older note: not listed; restore it: listed.
- [ ] **Step 2: Run** `cargo nextest run -p brain link refuse due`: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo nextest run -p brain`: PASS, the instructions tests included.
- [ ] **Step 5: Commit** `feat: a person accepts or refuses a proposal, and due lists the open ones`

### Task 7: Docs and the gate

**Files:**
- Modify: `docs/commands.md`, `docs/features.md`, `ARCHITECTURE.md`, `docs/specs/2026-11-30-own-store.md` (`:261`, `:313`, `:339`)

- [ ] **Step 1:** Docs: `link --refuse`, `due` proposals, `propose` in the brain-index line of `ARCHITECTURE.md`; own-store `:261` to the no-model rule, its non-goal marked taken up by this spec. Nothing stated as released.
- [ ] **Step 2:** `cargo clippy --workspace --all-targets -- -D warnings` and `cargo nextest run --workspace`: clean, all pass.
- [ ] **Step 3:** The gate: `brain misses cases --into ~/.claude-bot/reports/brain-search-test-set.jsonl`, `cargo build --release -p brain`, `scripts/eval-search.py ~/.claude-bot/reports/brain-search-test-set.jsonl --candidate target/release/brain --last 0.8.0`: not blocked. Ledger the line.
- [ ] **Step 4: Commit** `docs: link refuse, due proposals, and the own-store spec takes up undeclared pairs`
- [ ] **Step 5:** Final review (opus, adversarial), fold, push once the push hold is lifted, PR with a Vision section, a head pinned merge script from `~/.claude-bot/reports/2026-12-09-brain-merge-124.sh`, its line to chief-inbox.

### Task 8: The 16 Dec score (Wed 16 Dec)

- [ ] **Step 1:** Write 15 fresh questions from the live vault before running any build on them; store them beside the test set, private.
- [ ] **Step 2:** Scratch copy of the experiment (78 notes behind the 14 questions plus 600 noise notes, as the findings describe), asked on 0.8.0, on main with #120 and #121, and on this branch; replies saved per shape.
- [ ] **Step 3:** Two sonnet judges, each blind to the shape and to the other, mark right, near, stale or missing on the top 5.
- [ ] **Step 4:** Post to chief-inbox: right, near, stale, missing per shape beside 7/5/2/0 and the pages' 11/1/0/2, the gate figure, and whether the pages' kill test (within 2 right) is met.
