# Newer wins, Part 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Among judged hits about one subject, a newer note is shown above an older one for a question about now, and the older stays, marked `older_than`.

**Architecture:** Room posts gain `posted:` as a date candidate. After judging, `Index::search_remembering` finds the question's rarest naming word, groups the standing hits that hold it (notes apart from posts), and moves the newest of each group above the older ones it passes, marking them. Questions about the past and "latest" questions skip the rule. The declared mark (`mark_overtaken`) still runs last and wins.

**Tech Stack:** Rust, SQLite FTS5 (porter, unicode61), the bundled cross-encoder through ONNX Runtime.

**Spec:** `docs/omit/specs/2026-12-07-newer-wins-design.md`

## Global Constraints

- "A room post's `posted:` time is one of its date candidates, so a post ranks by when it was said like any dated note." (spec:26)
  Guard: test: `a_room_post_is_said_on_the_day_it_was_posted` (T1)
- "A question about the past keeps the judged order: no group is reordered and nothing is marked." (spec:28)
  Guard: test: `a_question_naming_a_past_time_keeps_the_judged_order` (T4)
- "A hit with a declared `overtaken_by` shows only that mark, and the declared placement is applied last, so it wins." (spec:27)
  Guard: test: `a_declared_mark_wins_over_older_than` (T4)
- "No time comes from a file's mtime (`dates.rs:1`)." (spec:45)
  Guard: test: `a_room_post_is_said_on_the_day_it_was_posted` (its fixture files are written today, the post says another day) (T1)
- "Hits said on the same day are not moved." (spec:59)
  Guard: test: `notes_said_on_one_day_keep_their_order` (T4)
- "A hit whose `said` is unknown is never moved and never marked." (spec:59)
  Guard: test: `an_undated_hit_is_never_moved_or_marked` (T4)
- The chief's ruling of 8 December, folded at spec:87: a post is never raised above a note and never marks one.
  Guard: test: `a_newer_post_never_buries_a_note` (T4)
- No model call is added: the rule reads hits already judged and one FTS lookup per word of the question. Guard: the rule's code takes no `EmbeddingProvider` and no `Scores` (`Index::newer_first`'s signature, T4); a reviewer rules on any new caller of `scores.ranked`.
- No em or en dashes, no emojis in code, docs or commits; no omit internals or personal details in the public repo. Guard: `brain-repo-rules` (`scripts/test.sh`) and the commit-msg hook.

### Codebase care

- Layering: `ARCHITECTURE.md`. The rule lives in `brain-index` (`search.rs` and `recent.rs`); renderers in `brain` (`mcp.rs`, `cli.rs`).
- Patterns: a hit's placement follows `mark_overtaken` (`crates/brain-index/src/search.rs:609-642`); the word lookup reuses `Index::holding_all` (`search.rs:503-515`) on one word, whose result size is the count; time questions sit beside `recent::latest` (`recent.rs:16-42`). Tests follow `crates/brain-index/tests/it/latest.rs` (real cross-encoder, `Fixture`, `TODAY`).
- Invariants:
  - A hit's `said` comes only from `dates::candidates` read through `recent::said` — Prevents a file time dating a note — Binds: T1, T4.
  - `older_than` is set only by `newer_first` and cleared by `mark_overtaken` when it sets `overtaken_by` — Prevents two marks on one hit — Binds: T4, T5.
  - An index read under an older `RULES` rereads every note (`reindex.rs:184`) — Prevents posts keeping no date after the update — Binds: T1.
- Registry: `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs": `RULES` goes 13 to 14; 0.8.0 reads `rules = 14` as not its own (`lib.rs:236`, `reindex.rs:184`) and rereads every note under its own rules, as on every earlier bump. Binds: T1. Memory rules: src tests write no files (fixture tests go in `tests/it`); a new MCP instruction line costs a trim and the trim is rehearsed.
- Docs that move: `docs/release.md` step 2 sentence on must-not notes (no change: a must-not note below the expected passes already, `scripts/eval-search.py:163-175`); README only if it names `overtaken_by` (it does not today).

## Review Focus

- A post dated by UTC: `posted: 2026-12-07T20:00:00Z` is 8 December in Auckland. The person expects the day they lived. Pinned in T1 by `a_post_is_dated_on_the_local_day` (TZ set in the test process).
- A question whose every naming word is common ("what is the price now"): no group, judged order kept. Pinned in T4 by `a_common_word_forms_no_group`.
- A subject word held by a hit only in its title: titles are in `notes_fts`, so it counts. Pinned in T4 by `a_word_in_a_title_holds_the_note`.
- A shared-only search: the count is over the shared view, so a word rare in shared notes and common in private ones still groups. Pinned in T4 by `the_count_is_over_the_searched_view`.
- A newer hit already above every older one: nothing moves and nothing is marked. Pinned in T4 by `a_newer_hit_already_on_top_marks_nothing`.

## Second executor

none

## Not Built

- Parts 2 and 3 of the spec: measured first, built only on a result (spec:24).
- A post raised above a note, or a note above a post: the 8 December ruling (spec:87) until brain knows which author is the person.
- The `fts5vocab` migration the spec names at spec:49: counting through `holding_all` gives the same count per word in the searched view (a vocab table counts the whole index, every view at once) and needs no migration. The cost is measured in T7.
- More than one move per group: the spec moves the newest only (spec:59); the others keep the judged order and carry their mark.

## Live check

- Case 25's copy: a scratch copy of the vault with the ruling as a short note dated 2026-11-30 and no `corrects:` line; it fails on 0.8.0 (T0) and passes on the branch (T7). The real case 25 is run and reported beside it.
- The search gate against 0.8.0 over the private set plus the guard set: not blocked (T7).
- The three subject rules measured on the case set and the guard set: cases fixed, cases broken, hits marked (T7).
- The per-question cost of the word counts on the 17,759-note index, and whether the 5-note and 2% bounds hold there (T7).
- The MCP instructions with the `older_than` sentence and its trim, rehearsed over a scratch copy, several runs (T6).

## Handoffs

- Chief of staff: the plan, then the PR number and the live-check numbers, through `chief-inbox`.

---

Migrations: none.

### Task 0: Guard cases and the red copy, before any code

**Files:** none in the repo. Private: `~/.claude-bot/reports/brain-search-guard-set.jsonl` (new), scratch copies under the job's tmp.

- [ ] **Step 1:** Write five guard cases in the private set's shape (`id` from 101, `question`, `expect` the older note, `must_not_present_as_current` the newer note, `kind: "guard"`): four questions naming a past time ("in November", "last week", "used to", a spelled date) over two real dated notes on one subject, and one about now over two dated notes on one subject that do not contradict each other. Find the pairs by searching the vault for subjects with two dated notes; each pair's newer note must hold the subject word.
- [ ] **Step 2:** Make the case-25 copy: copy the vault to scratch, add a short note in its fleeting folder (frontmatter `date: 2026-11-30`, one paragraph stating the ruling, no `corrects:`), and a one-case jsonl with case 25's question, `expect` the new note, `must_not_present_as_current` the correction.
- [ ] **Step 3:** Run `scripts/eval-search.py <copy case> --candidate <0.8.0 binary> --last 0.8.0 --vault <copy>` under a scratch `HOME`. Expected: case 25 fails on 0.8.0. If it passes, remake the copy (spec:29).
- [ ] **Step 4:** Run the guard set on 0.8.0; record which pass (they are the baseline the branch must keep).

### Task 1: A room post is dated by `posted:`

**Files:**
- Modify: `crates/brain-note/src/note.rs:142-151`, `crates/brain-note/src/dates.rs:23-59`, `crates/brain-note/src/disclosure.rs:543`, `crates/brain-repo-rules/tests/rules.rs:1132-1135`
- Test: `crates/brain-index/tests/it/latest.rs`, `crates/brain-index/tests/it/edges.rs`

**Interfaces:**
- Produces: a post's `said` in `Hit`, from `posted:`, as the local day.

- [ ] **Step 1: Write the failing tests**
  - `a_room_post_is_said_on_the_day_it_was_posted`: put a post in room `r` named for 20261120T010000Z with `posted: 2026-11-20T01:00:00Z`, `author: a`, body "hall rental bond fee"; search words "hall rental"; `hit(..).said == Some(date(2026, 11, 20))` (in UTC).
  - `a_post_is_dated_on_the_local_day`, a unit test in `note.rs` (no files): `posted_day("2026-11-19T20:00:00Z", &TimeZone::get("Pacific/Auckland"))` is 2026-11-20, in UTC 2026-11-19, and `posted_day("next week", ..)` is `None`.
  - `an_old_index_rereads_an_unchanged_post` in `edges.rs`: index the post, set `meta.rules` to `"13"` and the stored said to NULL, pass again, the post's said is 2026-11-20.
- [ ] **Step 2:** Run `scripts/test.sh -p brain-index -- latest edges`. Expected: the three fail (said is None).
- [ ] **Step 3:** Add `fn posted_day(text: &str, tz: &jiff::tz::TimeZone) -> Option<Date>` in `note.rs`. In `Note::parse`, read `posted` ahead of `date`/`created` as the frontmatter candidate with key `"posted"`, through `posted_day(.., &TimeZone::system())`, passed to `candidates` as its ISO day. A `posted:` that is not a timestamp falls to the next candidate. Raise `RULES` to 14 and set `RULE_PIN` to `(14, <same hash>)`.
- [ ] **Step 4:** Run the same tests and `scripts/test.sh -p brain-note -p brain-repo-rules`. Expected: pass.
- [ ] **Step 5:** Commit `feat: a room post is dated by when it was posted`.

### Task 2: A question about the past

**Files:**
- Modify: `crates/brain-index/src/recent.rs`

**Interfaces:**
- Produces: `pub(crate) fn about_past(text: &str) -> bool` in `recent.rs`.

- [ ] **Step 1: Write the failing unit tests** in `recent.rs`'s test module (no files): true for "what did we charge in November", "price on 2026-11-20", "price on 27 Nov 2026", "what did we say on Tuesday", "the plan yesterday", "last week's rota", "what we used to charge", "was it a flat fee", "the price before the change"; false for "what is the price now", "the plan today", "this week's rota", "price offer minimum floor", "may we book the hall" ("may" is a month only as a date), "the latest decision on rental".
- [ ] **Step 2:** Run `scripts/test.sh -p brain-index -- recent`. Expected: fails to compile (no `about_past`).
- [ ] **Step 3:** Implement over the lowercased words: an ISO date or spelled date (reuse `brain_note`'s readers; expose `first_date` as `pub fn first_date` in `dates.rs` and re-export it), a month name preceded by "in" or "of", a weekday, or one of `yesterday`, `last`, `ago`, `before`, `earlier`, `previously`, `used to`, `was it`, `were`, `did`.
- [ ] **Step 4:** Run the tests. Expected: pass.
- [ ] **Step 5:** Commit `feat: brain can tell a question about the past`.

### Task 3: The question's subject word

Built and tested inside Task 4: a group is seen only by what it reorders and marks, so its tests are Task 4's.

### Task 4: Newer first, and the `older_than` mark

**Files:**
- Modify: `crates/brain-index/src/search.rs:42-66` (Hit), `:331-374` (pipeline), `:609-642` (`mark_overtaken`), `:572` (`hit`)
- Create: `crates/brain-index/tests/it/newer.rs` (added to `tests/it/main.rs`)

**Interfaces:**
- Consumes: `recent::about_past` (T2), `Index::subject` (built here, T3).
- Produces: `fn subject(&self, text: &str, config: &FtsConfig) -> anyhow::Result<HashSet<String>>` on `Index`: the paths holding the question's rarest naming word, empty when that word is held by more than `GROUP_NOTES` (5) notes and more than `GROUP_SHARE` (2%) of the view's notes, or when the question names nothing. `pub older_than: Option<String>` on `Hit` (path of the newer hit); `fn newer_first(&self, hits: &mut [Hit], text: &str, config: &FtsConfig) -> anyhow::Result<()>`.

- [ ] **Step 1: Write the failing tests** in `newer.rs`, a fixture of two notes on one subject where the older answers in the question's own words and the newer only in substance (as `latest.rs`'s `rental`), dated 2026-11-20 and 2026-11-27, `TODAY` 2026-11-28:
  - `a_newer_note_on_the_subject_is_shown_first`: "what is the kiln firing price": newer first; older's `older_than == Some(newer)`; newer's `older_than == None`.
  - `a_question_naming_a_past_time_keeps_the_judged_order`: "what was the kiln firing price in November": older first, no marks.
  - `a_latest_question_is_left_to_newest_first`: "latest decision on kiln firing price": order as `newest_first` gives, no `older_than`.
  - `notes_said_on_one_day_keep_their_order`, `an_undated_hit_is_never_moved_or_marked`, `a_newer_hit_already_on_top_marks_nothing`.
  - `a_declared_mark_wins_over_older_than`: a third note with `corrects:` the older: older carries `overtaken_by` and `older_than == None`, the corrector directly above it.
  - `a_newer_post_never_buries_a_note`: the newer statement is a post: the note keeps its place and no mark; two posts in two rooms on the subject: the newer post goes first among posts and the older is marked.
  - `an_unjudged_search_is_left_alone`: `rerank: false`: no marks.
  - `a_common_word_forms_no_group`: 60 filler notes holding "price" beside the pair: "what is the kiln firing price" still groups by "kiln"; with "kiln" replaced by "price" in both notes' subject words, nothing is marked.
  - `a_word_in_a_title_holds_the_note`: the newer note titled "Kiln firing price" whose body never says "kiln": it is in the group and the older is marked.
  - `the_count_is_over_the_searched_view`: the subject word in the two shared notes of the pair and in eight private notes, with 100 private fillers: a shared-only search marks the older note; a Mine search marks nothing (10 notes is over 5 and over 2% of 112).
- [ ] **Step 2:** Run `scripts/test.sh -p brain-index -- newer`. Expected: fail (no field, no reorder).
- [ ] **Step 3:** Implement `subject`: for each token of `every_word(text)`, `self.holding_all(token, config)`; keep the smallest non-empty set; return it unless its size exceeds both bounds (view size from `SELECT count(*) FROM {items}`). In `search_remembering`, when `found.reranked`, `recent::latest(&text)` is `None` and `!recent::about_past(&text)`, call `newer_first` on `found.hits` before `one_post_per_room`. `newer_first`: the subject set; positions of hits in it, split into notes and posts (`path` under `rooms/`); per side, the newest dated hit; if any dated hit of that side with an earlier day stands above it, move it to just above the highest such hit and set `older_than` on every dated hit of that side it passed whose day is earlier. In `mark_overtaken`, setting `overtaken_by` clears `older_than`.
- [ ] **Step 4:** Run `scripts/test.sh -p brain-index`. Expected: pass, `latest.rs` and `search.rs` unchanged.
- [ ] **Step 5:** Commit `feat: a newer note on the question's subject is shown above an older one, which is marked`.

### Task 5: `older_than` in every reply

**Files:**
- Modify: `crates/brain/src/mcp.rs:258-279` (`fence`), `crates/brain/src/cli.rs:1027-1090`
- Test: `crates/brain/tests/it/mcp.rs` (beside `an_overtaken_note_names_its_overtaker_to_the_ai_and_the_terminal`, `:1572`)

- [ ] **Step 1: Write the failing test** `an_older_note_names_the_newer_to_the_ai_and_the_terminal`, over T4's pair with the newer at `r&d.md`: the older `<note>` carries `older_than="r&amp;d.md"`; the JSON hit has `"older_than": "r&d.md"` and the newer `null`; the text reply has the line `    newer on this subject: r&d.md` under the older hit.
- [ ] **Step 2:** Run `scripts/test.sh -p brain -- an_older_note_names`. Expected: fail.
- [ ] **Step 3:** Add the attribute, the JSON key and the line beside `overtaken_by`'s.
- [ ] **Step 4:** Run. Expected: pass.
- [ ] **Step 5:** Commit `feat: search replies name the newer note on an older hit's subject`.

### Task 6: The instructions say what `older_than` means

**Files:**
- Modify: `crates/brain/src/mcp.rs:78-88` (`INSTRUCTIONS`), `crates/brain/tests/it/mcp.rs:19`

- [ ] **Step 1: Write the failing test** `the_instructions_say_what_older_than_means`: the instructions hold `older_than` and `offer correct` in one line.
- [ ] **Step 2:** Run. Expected: fail.
- [ ] **Step 3:** Extend the `overtaken_by` line to say a note with `older_than` has a newer note on its subject named there that says something else: say what is current, name both, offer correct. Trim elsewhere until `the_instructions_fit_what_claude_code_keeps` passes (2,005 characters today).
- [ ] **Step 4:** Rehearse: headless Claude over a scratch copy holding T4's fixture pair, one process per run, five runs asking the now question; record how many name both notes, say which is current and offer correct; five runs of the trimmed line's own behaviour. Ledger the counts.
- [ ] **Step 5:** Commit `feat: the instructions say what an older_than mark asks`.

### Task 7: Measure, then the PR

**Files:** `docs/omit/plans/2026-12-08-newer-wins.md` (ledger lines only).

- [ ] **Step 1:** Build release; run the copy's case 25 (T0) on the branch: pass. Run the real case 25 and report.
- [ ] **Step 2:** Run the gate over the private set plus the guard set against 0.8.0: not blocked; guard cases pass.
- [ ] **Step 3:** Measure the two alternative subject rules as uncommitted patches (every naming word held by both hits; the two rarest words): cases fixed, broken, hits marked over the set. Keep the rarest-word rule unless an alternative fixes case 25, breaks nothing and marks fewer.
- [ ] **Step 4:** Time `subject` on a copy of the 17,759-note index for every case question; report the median and worst, and how many questions the bounds leave ungrouped.
- [ ] **Step 5:** `scripts/test.sh --workspace --no-fail-fast`, clippy, gitleaks over the range, `scripts/semver.sh pr`; push; open the PR as feat with the numbers and the ruling's narrowing stated.
