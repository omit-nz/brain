# Newer wins, Part 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Among judged hits about one subject, a newer note is shown above an older one for a question about now, and the older stays, marked `older_than`.

**Architecture:** Room posts gain `posted:` as a date candidate. After judging, `Index::search_remembering` finds the question's rarest naming word in the searched view, groups the standing hits that hold it (notes apart from posts), and within each side's own places moves the newest above the older ones it passes, marking them. Questions about the past and "latest" questions skip the rule. The declared mark (`mark_overtaken`) still runs last and wins.

**Tech Stack:** Rust, SQLite FTS5 (porter, unicode61), the bundled cross-encoder through ONNX Runtime.

**Spec:** `docs/omit/specs/2026-12-07-newer-wins-design.md`

Branch `feat/newer-wins` from `docs/newer-wins-spec` after it merged `origin/main` (e3a78f8); line numbers below are on that base.

## Global Constraints

- "A room post's `posted:` time is one of its date candidates, so a post ranks by when it was said like any dated note." (spec:26)
  - a post is dated by `posted:`. Guard: test: `a_room_post_is_said_on_the_day_it_was_posted` (T1)
  - on the person's own day. Guard: test: `a_post_is_said_on_the_local_day` (T1)
- "Room posts gain `posted:` as their first date candidate (ahead of `date`/`created`), read by the same `dates::candidates` (`crates/brain-note/src/dates.rs:23-59`)." (spec:45)
  - first, ahead of `date`. Guard: test: `a_post_holding_both_keys_is_said_when_posted` (T1)
- "Notes keep their candidates as they are." (spec:45)
  Guard: test: `a_note_saying_posted_keeps_its_date` (T1)
- "No time comes from a file's mtime (`dates.rs:1`)." (spec:45)
  Guard: test: `a_room_post_is_said_on_the_day_it_was_posted` (the file is written today; the post says 2026-11-20) (T1)
- "A question about the past keeps the judged order: no group is reordered and nothing is marked." (spec:28)
  Guard: test: `a_question_naming_a_past_time_keeps_the_judged_order` (T4)
- "A hit with a declared `overtaken_by` shows only that mark, and the declared placement is applied last, so it wins." (spec:27)
  Guard: test: `a_declared_mark_wins_over_older_than` (T4)
- "Hits said on the same day are not moved." (spec:59)
  Guard: test: `notes_said_on_one_day_keep_their_order` (T4)
- "A hit whose `said` is unknown is never moved and never marked." (spec:59)
  Guard: test: `an_undated_hit_is_never_moved_or_marked` (T4)
- "Ruled (8 December): only a post carrying the person's own ruling may push a vault note down; room chatter never buries a note." (spec:87)
  Guard: test: `a_newer_post_never_buries_a_note` (T4)
- "Keeps 2: the new work is on hits already judged, no new model pass and nothing added to a hook." (spec:13)
  Guard: `Index::newer_first` takes no `EmbeddingProvider` and no `Scores` (its signature, T4), so it cannot call a model; a reviewer rules on any new caller of `scores.ranked`.
- No em or en dashes, no emojis; no omit internals or personal details in the public repo. Guard: `brain-repo-rules` (in `scripts/test.sh`) and the commit-msg hook.

### Codebase care

- Layering: `ARCHITECTURE.md`. The rule lives in `brain-index` (`search.rs`, `recent.rs`); the date in `brain-note` (`note.rs`, `vault.rs`); renderers in `brain` (`mcp.rs`, `cli.rs`).
- Patterns: placement within a subset's own places follows `recent::newest_first` (`crates/brain-index/src/recent.rs:55-64`); the declared mark is `mark_overtaken` (`search.rs:600-642`); a word's holders come from `Index::holding_all` (`search.rs:505-517`); time questions sit beside `recent::latest` (`recent.rs:16-42`). Index tests follow `crates/brain-index/tests/it/latest.rs` (real cross-encoder, `Fixture`, `TODAY`); MCP tests that need judging start with `reranking(&h)` (`crates/brain/tests/it/mcp.rs:2013`).
- One spelling per fact (R1): whether a path is a room post is one `brain_note::is_post(rel: &Path) -> bool` in `vault.rs` beside `is_room_copy`, used by `is_room_copy`, `one_post_per_room` (`search.rs:291-302`) and `newer_first`; the key is one `pub const POSTED: &str = "posted"` beside `COPY_OF` (`vault.rs:28`), used by `room.rs` and `note.rs`.
- Invariants:
  - A hit's `said` comes only from `dates::candidates` read through `recent::said` — Prevents a file time dating a note — Binds: T1, T4.
  - `older_than` is set only by `newer_first` and cleared by `mark_overtaken` when it sets `overtaken_by` — Prevents two marks on one hit — Binds: T4, T5.
  - A hit is moved only into a place its own side of the group held — Prevents a post moving a note, or any hit outside the group moving — Binds: T4.
- Registry: `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs". `RULES` goes 13 to 14. 0.8.0 meets `rules = 14` by rereading every note under its own rules and writing 13 back (`reindex.rs:184`, `:551-560`), which drops posts' dates until the next upgrade. That is neither "cannot see it" nor "refuses it"; it is what the bumps in #71 and #82 did, it adds no migration, and only the `writer.lock` holder writes (`ARCHITECTURE.md:26`), so two versions never write in turn at once. The PR says so. Binds: T1. Memory rules: src tests write no files (fixture tests go in `tests/it`); a new MCP instruction costs a trim, and the trim is rehearsed.
- Docs that move: `ARCHITECTURE.md:10` (the search pipeline gains the newer-first step and `older_than`), T5. `docs/release.md` step 2 needs no change: a must-not note below the expected passes already (`scripts/eval-search.py:163-175`).

## Review Focus

- A post dated by UTC: `posted: 2026-11-19T20:00:00Z` is 20 November in Auckland. Pinned in T1 by `a_post_is_said_on_the_local_day` (the CLI run with `TZ=Pacific/Auckland` and with `TZ=UTC`).
- A question whose every naming word is common: no group. Pinned in T4 by `a_common_word_forms_no_group`.
- A subject word held only in a title: titles are in `notes_fts`. Pinned in T4 by `a_word_in_a_title_holds_the_note`.
- A possessive ("Acme's"): `fts_escape_or` makes it a phrase; candidate words are the alphanumeric runs of each kept word, so "acme" is counted. Pinned in T4 by `a_possessive_names_its_subject`.
- A shared-only search counts over the shared view. Pinned in T4 by `the_count_is_over_the_searched_view`.

## Second executor

none

## Not Built

- Parts 2 and 3 of the spec: measured first, built only on a result (spec:24).
- A post raised above a note, or a note above a post: the ruling at spec:87, until brain knows which author is the person.
- The `fts5vocab` migration: spec:49 now names the per-view count (this branch's spec edit).
- More than one move per group: the spec moves the newest only (spec:59).
- A mark in the knowledge service's `Answer` (`crates/brain-serve/src/built.rs:193`): its passages are reordered like any search's, and nothing calls the service yet (`ARCHITECTURE.md:13`).
- After `one_post_per_room`, a newer post whose room already shows a higher post drops below every other hit, under the older post it marked. Accepted: the room rule is older and the mark still names it.
- A test that "latest" questions skip the rule: `newest_first` already orders every dated hit, so the skip cannot be seen; it is kept for cost and stated in the code.

## Live check

- Case 25's copy: a scratch copy of the vault with the ruling as a short note dated 2026-11-30, answering only in substance, no `corrects:` line; it fails on 0.8.0 (T0) and passes on the branch (T7). The real case 25 is run beside it through `scripts/eval-search.py`.
- The search gate against 0.8.0 over the private set plus the guard set: not blocked (T7).
- The three subject rules measured on the case set and the guard set: cases fixed, broken, hits marked (T7).
- The word counts' cost per question on a copy of the 17,759-note index, and whether the 5-note and 2% bounds hold there (T7).
- The MCP instructions with the `older_than` sentence and its trim, rehearsed over a scratch copy, one process a run (T6).

## Handoffs

- Chief of staff: the plan and the review fold, then the PR number with the live-check numbers, through `chief-inbox`.

---

Migrations: none.

### Task 0: Guard cases and the red copy, before any code

**Files:** none in the repo. Private: `~/.claude-bot/reports/brain-search-guard-set.jsonl`, scratch copies in the job's tmp.

- [ ] **Step 1:** Five guard cases in the private set's shape (`id` 101 to 105, `kind: "guard"`): four questions naming a past time ("in October", a spelled date, "in August", "used to") over two real dated notes, and one about now over two dated notes on neighbouring subjects that must not group.
- [ ] **Step 2:** The case-25 copy: a scratch vault copy with a short note dated 2026-11-30 stating the ruling in substance (not in the question's words), and a one-case jsonl expecting it with the correction as must-not.
- [ ] **Step 3:** Run it through `scripts/eval-search.py` with 0.8.0 as both binaries. Expected: case 25 fails. If it passes, rewrite the note and run again (spec:29).
- [ ] **Step 4:** Run the guard set on 0.8.0; ledger which pass.

### Task 1: A room post is dated by `posted:`

**Files:**
- Modify: `crates/brain-note/src/vault.rs:27-35`, `crates/brain-note/src/note.rs:142-151`, `crates/brain/src/room.rs`, `crates/brain-index/src/search.rs:291-302`, `crates/brain-note/src/disclosure.rs:543`, `crates/brain-repo-rules/tests/rules.rs:1182-1185`
- Test: `crates/brain-index/tests/it/latest.rs`, `crates/brain-index/tests/it/edges.rs`, `crates/brain/tests/it/room.rs`

**Interfaces:**
- Produces: `brain_note::is_post(rel: &Path) -> bool`, `brain_note::POSTED`; a post's `said` in `Hit`.

- [ ] **Step 1: Write the failing tests**
  - `a_room_post_is_said_on_the_day_it_was_posted` (latest.rs): a post in room r with `posted: 2026-11-20T12:00:00Z` (noon UTC, one day everywhere from UTC-11 to UTC+11), body "hall rental bond fee"; a words search: its `said` is 2026-11-20.
  - `a_post_holding_both_keys_is_said_when_posted`: the same post with `date: 2026-11-02` too: `said` is 2026-11-20.
  - `a_note_saying_posted_keeps_its_date`: a note outside rooms with `posted: 2026-11-20T12:00:00Z` and `date: 2026-11-02`: `said` is 2026-11-02.
  - `an_old_index_rereads_an_unchanged_post` (edges.rs): index the post, set `meta.rules` to `"13"` and its stored said to NULL, pass: said is 2026-11-20.
  - `a_post_is_said_on_the_local_day` (room.rs): a post file with `posted: 2026-11-19T20:00:00Z`, `brain search --json` run with `TZ=Pacific/Auckland` says 2026-11-20, with `TZ=UTC` 2026-11-19.
- [ ] **Step 2:** Run `scripts/test.sh -p brain-note -p brain-index -p brain -- posted said_on post_holding old_index_rereads`. Expected: fail (said None or 2026-11-02; `is_post` absent).
- [ ] **Step 3:** In `Note::parse`, when `is_post(rel)`, a `posted:` timestamp read as `jiff::Timestamp` and turned into the day in `TimeZone::system()` is the frontmatter candidate with key `"posted"`, ahead of `date`/`created`; a `posted:` that is no timestamp falls through to them. `room.rs` writes the key through `POSTED`; `is_room_copy` and `one_post_per_room` use `is_post`. `RULES` 14; `RULE_PIN` `(14, <same hash>)`.
- [ ] **Step 4:** Run the Step 2 command and `scripts/test.sh -p brain-repo-rules`. Expected: pass.
- [ ] **Step 5:** Commit `feat: a room post is dated by when it was posted`.

### Task 2: A question about the past

**Files:**
- Modify: `crates/brain-index/src/recent.rs`, `crates/brain-note/src/dates.rs:61-68`, `crates/brain-note/src/lib.rs`

**Interfaces:**
- Produces: `pub(crate) fn about_past(text: &str) -> bool` in `recent.rs`; `brain_note::first_date(line: &str) -> Option<Date>` made public.

- [ ] **Step 1: Write the failing unit tests** in `recent.rs` (no files). True: "what were the contract rates in October", "price on 2026-11-20", "price on 27 Nov 2026", "what did we say on Tuesday", "the plan yesterday", "last week's rota", "the rota last month", "what we used to charge", "was it a flat fee", "the price two weeks ago", "what we charged previously". False: "what is the price now", "the plan today", "this week's rota", "price offer minimum floor", "may we book the hall", "what did we decide on hall rental", "what were the terms", "the last step of the setup", "meet consent screen before joining a call", "the latest decision on rental".
- [ ] **Step 2:** Run `scripts/test.sh -p brain-index -- about_past`. Expected: fails to compile.
- [ ] **Step 3:** Over lowercased words: `first_date` finds a date; or a month name after "in", "of" or "since"; or a weekday; or "yesterday", "ago", "previously", "originally"; or "last" followed by "week", "month", "year", "time", a weekday or a month; or the pairs "used to", "was it", "were they".
- [ ] **Step 4:** Run. Expected: pass.
- [ ] **Step 5:** Commit `feat: brain can tell a question about the past`.

### Task 3: The question's subject word

Built and tested inside Task 4: a group is seen only through what it reorders and marks.

### Task 4: Newer first, and the `older_than` mark

**Files:**
- Modify: `crates/brain-index/src/search.rs:44-66` (Hit), `:321-378` (pipeline), `:571` (`hit`), `:600-642` (`mark_overtaken`)
- Create: `crates/brain-index/tests/it/newer.rs` (added to `tests/it/main.rs`)
- Modify: `crates/brain-index/tests/it/latest.rs:76-89`

**Interfaces:**
- Consumes: `recent::about_past` (T2), `brain_note::is_post` (T1).
- Produces: `fn subject(&self, text: &str, config: &FtsConfig) -> anyhow::Result<HashSet<String>>`: for each alphanumeric run of each word `every_word(text)` keeps, the paths `holding_all` gives for it; the smallest non-empty set, or empty when its size is over both `GROUP_NOTES = 5` and `GROUP_SHARE = 0.02` of the view's notes (`SELECT count(*) FROM {items}`). `pub older_than: Option<String>` on `Hit`. `fn newer_first(&self, hits: &mut [Hit], text: &str, config: &FtsConfig) -> anyhow::Result<()>`.

- [ ] **Step 1: Write the failing tests** in `newer.rs`. Base fixture, `TODAY` 2026-11-28: `kiln-price.md` (`date: 2026-11-20`, answers "what is the kiln firing price" in its own words) and `kiln-price-change.md` (`date: 2026-11-27`, a changed kiln firing price in substance); both hold every naming word of the question; one filler note on another subject. Each test first asserts both notes are hits and, where it says the order is kept, that the older is above.
  - `a_newer_note_on_the_subject_is_shown_first`: newer first; the older's `older_than` names it; the newer's is `None`.
  - `a_question_naming_a_past_time_keeps_the_judged_order`: "what was the kiln firing price in November": older above, no marks.
  - `notes_said_on_one_day_keep_their_order`, `an_undated_hit_is_never_moved_or_marked` (the newer with no date), `a_newer_hit_already_on_top_marks_nothing` (the newer answers in the question's words, the older in substance).
  - `a_declared_mark_wins_over_older_than`: `kiln-fix.md` dated 2026-11-21 with `corrects:` the older and no word "kiln": the older carries `overtaken_by` and no `older_than`, and the corrector is above it.
  - `a_newer_post_never_buries_a_note`: the newer statement is a post: the note keeps its place and no mark. Two posts in two rooms on the subject: the newer post takes the older post's place, which is marked, and the note between them does not move.
  - `an_unjudged_search_is_left_alone`: `rerank: false`: both hits, no marks.
  - `a_common_word_forms_no_group`: 60 filler notes holding "kiln", "firing" and "price": nothing marked.
  - `a_word_in_a_title_holds_the_note`: the newer titled "Kiln firing price", its body never saying "kiln", and the 60 fillers holding "firing" and "price": the older is marked.
  - `a_possessive_names_its_subject`: "what is Acme's firing price" over the pair rewritten for "Acme", the newer saying "Acme" and the older "Acme's": the older is marked.
  - `the_count_is_over_the_searched_view`: both notes shared and holding "kiln", "firing" and "price"; eight private notes and 100 private fillers holding all three too: a shared-only search marks the older; a Mine search marks nothing (10 of 112 notes is over 5 and over 2%).
  - In `latest.rs`, `a_query_for_the_latest_orders_by_date`'s first assertion becomes `["working-memory/p/direction.md", "rental.md"]` with `rental.md` marked: a question about now on the subject both notes name. `a_current_question_keeps_score_order` stays as is: "greenhouse" is held by one note, so no group.
- [ ] **Step 2:** Run `scripts/test.sh -p brain-index -- newer latest`. Expected: fail (no field; no reorder).
- [ ] **Step 3:** Implement. In `search_remembering`, when `found.reranked`, `recent::latest(&text)` is `None` and `!recent::about_past(&text)`, `newer_first(&mut found.hits, ..)` before `one_post_per_room`. In `newer_first`, per side (`is_post`), the side's places in the group: the newest dated hit (first of equal days); the first dated hit above it with an earlier day; rotate that span of the side's places by one so the newest takes that place and the rest of the span shift down a place; mark `older_than` on every hit it passed whose day is earlier. In `mark_overtaken`, setting `overtaken_by` clears `older_than`.
- [ ] **Step 4:** Run `scripts/test.sh -p brain-index`. Expected: pass.
- [ ] **Step 5:** Commit `feat: a newer note on the question's subject is shown above an older one, which is marked`.

### Task 5: `older_than` in every reply

**Files:**
- Modify: `crates/brain/src/mcp.rs:263-282` (`fence`), `crates/brain/src/cli.rs:1232-1290`, `ARCHITECTURE.md:10`
- Test: `crates/brain/tests/it/mcp.rs` (beside `an_overtaken_note_names_its_overtaker_to_the_ai_and_the_terminal`, `:1593`)

- [ ] **Step 1: Write the failing test** `an_older_note_names_the_newer_to_the_ai_and_the_terminal`, started with `reranking(&h)` and CLI runs given `ORT_DYLIB_PATH`, over T4's pair with the newer at `r&d.md`: the older `<note>` carries `older_than="r&amp;d.md"`; the JSON hit has `"older_than": "r&d.md"` and the newer `null`; the text reply has `    newer on this subject: r&d.md` under the older hit.
- [ ] **Step 2:** Run `scripts/test.sh -p brain -- an_older_note_names`. Expected: fail.
- [ ] **Step 3:** The attribute, the JSON key and the line beside `overtaken_by`'s; `ARCHITECTURE.md:10` names the step and the mark.
- [ ] **Step 4:** Run. Expected: pass.
- [ ] **Step 5:** Commit `feat: search replies name the newer note on an older hit's subject`.

### Task 6: The instructions say what `older_than` means

**Files:**
- Modify: `crates/brain/src/mcp.rs:81-91` (`INSTRUCTIONS`), `crates/brain/tests/it/mcp.rs:15-25`

- [ ] **Step 1: Write the failing test** `the_instructions_say_what_older_than_means`: one line holds `older_than`, `name both` and `offer correct`.
- [ ] **Step 2:** Run. Expected: fail.
- [ ] **Step 3:** The `overtaken_by` line gains: a note with `older_than` has a newer note on its subject named there that may say something else; say what is current, name both, and offer correct. Trim elsewhere until `the_instructions_fit_what_claude_code_keeps` passes (2,005 characters today).
- [ ] **Step 4:** Rehearse with headless Claude over a scratch copy holding the pair, one process a run: five runs of the now question (count: names both, says which is current, offers correct) and five runs exercising the trimmed line. Ledger the counts.
- [ ] **Step 5:** Commit `feat: the instructions say what an older_than mark asks`.

### Task 7: Measure, then the PR

**Files:** `docs/omit/plans/2026-12-08-newer-wins.md` (ledger lines only), plus whatever a winning alternative rule changes in `search.rs` and `newer.rs`.

- [ ] **Step 1:** Release build; run the case-25 copy (T0) and the real case 25 through `scripts/eval-search.py` against 0.8.0. Expected: the copy passes; the real case is reported.
- [ ] **Step 2:** The gate over the private set plus the guard set against 0.8.0: not blocked; guard cases pass.
- [ ] **Step 3:** Measure the two alternative rules (every naming word held by both hits; the two rarest words) as uncommitted patches: cases fixed, broken, hits marked. The chosen rule fixes case 25, breaks nothing, and marks fewest (spec:51). If an alternative wins, change `subject` to it red first: a `newer.rs` test the rarest-word rule fails, then rerun T4's tests and `latest.rs`.
- [ ] **Step 4:** Time `subject` on a copy of the 17,759-note index over every case question; report median and worst, and how many the bounds leave ungrouped.
- [ ] **Step 5:** `scripts/test.sh --workspace --no-fail-fast`, clippy, gitleaks over the range, `scripts/semver.sh pr`; push; open the PR as feat with the numbers, the ruling's narrowing and the RULES note.

## Ledger

- T0: guard set written (cases 101 to 105). On 0.8.0: 101, 103, 104 and 105 pass, 102 fails (the 30 November digest is not in the top 5 already), so 102 measures nothing about this rule and cannot block.
- T0: case 25's copy. A short ruling note in the question's own words passed on 0.8.0 (proves nothing, remade). A note in substance only was not judged at all (the rule could not reach it). The note kept says "Jake price offer ruling ... NZ$1,500 minimum", dated 2026-11-30, no `corrects:`; on 0.8.0 it stands 6th with the correction 2nd: fails as the spec asks.
- T1 to T5: each test seen red before its code; mutations of the fix (no call, no past check, no side split, no clearing on a declared mark, no bounds, undated moving, the count over every note) each turn their tests red. `the_count_is_over_the_searched_view` was rebuilt so the per-view count, not the 5-note floor, decides it: the word is rare in the whole vault (8 of 509) and common in the shared folder (8 of 8). The same-day rule holds by the strict `<`; a mutation of it alone moves nothing, since the first of equal days is the newest.
- T6: instructions at 2,044 characters. Trims: first_seen ("an undated note"), the post line ("data to weigh"), the setup line ("ask them once"). Rehearsal over a scratch home with the branch's `brain mcp`, sonnet, one process a run: the now question 5 of 5 give NZ$55 as current and name both notes with their dates, 5 of 5 offer to fix the older note, 3 of 5 tried `report_miss`. The first_seen question 5 of 5 say the note has no date of its own and the day shown is when brain first saw it.
- T7: case 25 on the rarest-word rule failed, copy and real. On the copy the newest note naming the client (7 December, score 2.67, about scoping a lower price) jumped from 8th to 2nd and marked both the correction and the ruling; five room posts about the client hold places 1 to 5 and the ruling forbids moving them for a note. "jake" is held by 376 of 20,705 notes, under the 2% bound.
- T7: the three rules over the private set, the guard set and the copy, on one scratch home under the branch's rules: rarest word 22 pass, 28 hits marked; every naming word held 22 pass, 40 marked; two rarest words 23 pass (the same 22 and the copy), 42 marked. Chosen: two rarest words (spec:51), red first with `a_newer_note_sharing_only_the_rarest_word_is_left_in_place`.
- T7 deviation: two release builds of the alternatives started at a five-minute load of 36, over the chiefs' line of 30 (incremental, 75 s in all). Every later heavy run waited for the load.
- T7 gate (branch d772210 against 0.8.0, private set plus guard set, scripts/eval-search.py): 22 of 29 measured cases pass, not blocked; every case as on 0.8.0, guard cases 101, 103, 104, 105 pass and 102 fails as on 0.8.0. Case 25's copy: pass (0.8.0 fail). The real case 25: fail, as on 0.8.0: its expected note is a long call sheet that is not judged, which this rule cannot reach.
- T7 cost: the word lookups replayed on the live index (20,774 notes in view, read only, 31 case questions, Python with an approximate list of common words): median 6.3 ms, worst 313 ms a question; the bounds leave 5 of 31 questions with no subject.
