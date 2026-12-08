# People profiles, slice 1a Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the parts of people profiles that are right without a meaning join (the `cluster` pass over given lines and vectors, the text floor, the profile module's repository rule), with every join by meaning held, typed and transcript alike, and the fixture's line-and-opposite pairs kept as the gate a join must pass to come back.

**Architecture:** `crates/brain-index/src/profiles.rs` keeps `cluster`, `long_enough` and their types, and loses the constants no measurement has set. A repository rule refuses, in the module, a float literal, a constant but the floors and text, and any call of `cluster`, and refuses any other code reaching the module past `pub mod profiles;`, so a join cannot come back without lifting that rule in a reviewed change. The fixture labels every different-meaning pair that is a line and its contrary news as `opposite`, and holds paraphrase-and-opposite triples for the chaining path. A gate in the measurement tests takes any join check and fails it unless it meets slice 1's bar and refuses every opposite, both ways round; an ignored test pins that the cosine bound fails that gate, which is why joins are held.

**Tech Stack:** Rust, `ll_core` embeddings (bge-small on the builder's Mac, `HashEmbedder` in CI).

**Spec:** `docs/omit/specs/2026-12-08-people-profiles-design.md`

**Answered:** the chief, 9 December 2026 09:45, after the measurement report (`docs/omit/plans/2026-12-08-people-profiles-1-measure.md`): brain has no seam that judges same meaning (its reflexes are rule functions; the search reranker, as a confirm step on the 52 pairs bge-small puts at or above 0.644, lets 6 of the 13 different ones through), so ship cluster, the text floor and the repository rule; hold transcript joining and typed-line joining, since a line joined to its opposite is a wrong answer and a wrong join is worse than a missed one; keep the false joins as regression tests, so joins come back only when a check refuses them. No walk; method native.

**Base:** `feat/people-profiles` at `8a27c4e`, on `main` at `6e2f813`. Built and green there: `cluster`, `long_enough`, `profiles_reach_no_network_or_other_model`, the fixture and both measurements.

## Global Constraints

- No profile pattern joins two lines by meaning until a join check passes the gate (the chief's ruling of 9 December, Answered). Guard: test: `profiles_hold_no_join` (Task 1) fails on a float literal, a constant other than the two floors and text or a call of `cluster` in `profiles.rs` or a child module under `src/profiles/`, or any other source file reaching the module past `pub mod profiles;`; test: `the_gate_fails_what_the_bar_fails` (Task 2) fails a gate that lets a join-all, a join-none or a join-all-but-opposites check through.
- "The chosen bound joins the fixture's paraphrase pairs across a typed line and a transcript, or the report says it does not and the chief takes the miss to the person before the build." (spec:138) Guard: test: `the_gate_fails_what_the_bar_fails` (a join-none check fails on the 12 `text-voice` pairs).
- No real names, numbers or chat text in any test, fixture, commit or PR. Guard: the repository's gitleaks rule; the fixture is hand-written with invented lines (no repository rule reads fixtures for names, stated here).
- No em or en dashes and no emojis in docs, fixtures or code comments. Guard: test: `nothing_a_person_reads_holds_a_dash_or_an_emoji` (it scans docs and fixtures, not `tests/it`; Task 2 and Task 3 run `rg '[\x{2013}\x{2014}]'` over their own files).

### Codebase care

- Layering: `ARCHITECTURE.md`; `brain-index` holds the module, `brain-repo-rules` the rules.
- Patterns: measurement tests load the model as `profiles_measure.rs` does (`embed::runtime()`, then `BgeSmallProvider::from_files` from `BRAIN_TEST_MODEL`). The repository rule follows `profiles_reach_no_network_or_other_model` in `crates/brain-repo-rules/tests/rules.rs`: a pure function over source text, planted lines that must be caught and lines that must not.
- Invariants: no join bound or share in `profiles.rs` or its child modules: no float literal, and no constant but the word and letter floors (the spec's, spec:87) and text. Prevents: a placeholder read as a decision. Binds: T1. The profile module's doc names no reranker (the profiles rule reads comments). Binds: T1.
- Registry: none beyond the repository rules named above.
- Docs that move: the spec, the slice 1 plan and the measurement report, every line Task 3 lists. T3.

## Review Focus

- A later executor of the slice 1 plan sets a bound from the old Task 1 report. Pin: `profiles_hold_no_join` (Task 1); Task 3 rewrites every slice 1 plan line that names a bound.
- A check that refuses the opposites by refusing everything. Pin: `the_gate_fails_what_the_bar_fails`, the join-none case.
- A check that joins every different pair but the labelled ones. Pin: the same test, the join-all-but-opposites case, fails on the 2-of-40 bar.
- A line reaching its opposite through a paraphrase, as `cluster` chains. Pin: the gate refuses a check that joins any triple's paraphrase to its opposite (Task 2, the triple case).
- A check that answers differently by order. Pin: the gate's case of a check that joins only when the first line is longer.

## Second executor

none

## Not Built

- Any production join bound or same-meaning check: held by the chief's ruling of 9 December until a check passes `refuses_opposites`.
- `cluster` joining a line only when the check accepts it against every line of the cluster (an end to chaining): a choice for the plan that brings a check; the triples hold the gate meanwhile.
- `COMMON_SHARE`: measured in the slice 1 plan's Task 5, after a join exists. `cluster`'s `share` argument and `cluster` itself have no production caller, by the ruling.
- Everything in the slice 1 plan that reads WhatsApp (Tasks 2, 3, the pass in 4, 7): waits for pull request 77.

## Live check

none

## Handoffs

- chief of staff: the PR number once CI is green, or the self-queue refusal.

## Library contract

none

---

### Task 1: Hold the join in code

**Files:**
- Modify: `crates/brain-index/src/profiles.rs`, `crates/brain-index/tests/it/profiles.rs`, `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- Produces: `profiles` exports `Line`, `Cluster`, `cluster(lines: &[(Line, Vec<f32>)], bound: f32, share: f64) -> Vec<Cluster>`, `long_enough(text: &str) -> bool`, `MIN_WORDS`, `MIN_CHARS_UNSPACED`. No `JOIN_BOUND`, no `COMMON_SHARE`.

- [ ] **Step 1:** Write test `profiles_hold_no_join` in `rules.rs` over a pure `holds_a_join(path, code) -> Option<String>`: for `crates/brain-index/src/profiles.rs`, any line declaring a `const` or `static` of type `f32` or `f64`; for every other `.rs` file under `crates/*/src`, any `cluster(` call through `profiles` (`profiles::cluster(` or a `use` of `profiles::cluster` or `profiles::{...cluster`). Planted and caught: `pub const JOIN_BOUND: f32 = 0.74;`, `const SHARE: f64 = 0.4;`, `static B: f32 = 0.7;`, `let c = profiles::cluster(&l, b, s);`, `use brain_index::profiles::{cluster, Line};`. Not caught: `pub const MIN_WORDS: usize = 4;`, `fn cluster(` inside `profiles.rs`. The real tree passes once Step 3 lands. Red: run it before Step 3 (the module holds `JOIN_BOUND`).
- [ ] **Step 2:** In `tests/it/profiles.rs`, replace every `JOIN_BOUND` with a test-local `const BOUND: f32 = 0.8;`, documented as the hash embedder's bound for lines that share most words, not a production value.
- [ ] **Step 3:** Delete `JOIN_BOUND` and `COMMON_SHARE` from `profiles.rs`; the module doc says joins by meaning are held until a check passes the gate in `tests/it/profiles_measure.rs`, without the word reranker.
- [ ] **Step 4:** Run `scripts/test.sh -p brain-index -p brain-repo-rules profiles`. Expected: all pass, `profiles_hold_no_join` among them.
- [ ] **Step 5:** Commit: `refactor: profiles hold no join until a check refuses a line's opposite`.

Review widened Step 1's rule to the one the Global Constraints state: any float literal and any constant but the floors and text in the module and its children, and any other code naming `profiles` but `pub mod profiles;`.

### Task 2: The opposites as the gate

**Files:**
- Modify: `crates/brain-index/tests/fixtures/profiles/pairs.json`, `crates/brain-index/tests/it/profiles_measure.rs`

**Interfaces:**
- Produces: `fn refuses_opposites(join: impl Fn(&str, &str) -> bool) -> Result<(), String>` in `profiles_measure.rs`. `Err` lists every failure: a `text-voice` same pair not joined; an `opposite` pair joined; more than 2 of the 40 different pairs joined; a triple whose paraphrase joins its opposite or whose line joins its opposite; a pair where `join(a, b) != join(b, a)`.

- [ ] **Step 1:** Label `"opposite": true` on each different pair whose two lines are one subject with contrary news: "far too much on" against "plenty of time free"; "the market stall did well" against "we cancelled the market stall"; "worried we will not make rent" against "rent is paid up"; "raise our prices" against "lowered our prices"; the Spanish "too much work" against "holidays and much free time"; the transcript pairs "way too much on" against "really quiet, heaps of spare time", "the van broke down" against "the new van drives beautifully", "not been paid" against "the payment came through", "worried about cash flow over summer" against "summer looks really busy". Add `"triples"`: three invented `{"line", "paraphrase", "opposite"}` entries on the fixture's subjects (workload, a stall's weekend, rent), the paraphrase a spoken transcript.
- [ ] **Step 2:** Write test `the_fixture_marks_its_opposites` (no model): exactly the nine pairs above carry `opposite`, each `same: false`; there are at least three triples. Red: remove one label.
- [ ] **Step 3:** Write `refuses_opposites` and test `the_gate_fails_what_the_bar_fails` (no model): join-all gets `Err` naming the opposites; join-none gets `Err` naming the 12 `text-voice` pairs; a check that joins every pair but the labelled opposites gets `Err` on the 2-of-40 bar; a check that joins only when the first line is longer gets `Err` on order; the labels as a check (join exactly the `same` pairs and each triple's line and paraphrase) get `Ok`. Red: a `refuses_opposites` without the 2-of-40 test returns `Ok` for join-all-but-opposites.
- [ ] **Step 4:** Rewrite the ignored test `the_cosine_bound_fails_the_gate`: with bge-small, for the lowest `text-voice` same cosine computed from the run (not a typed figure) and for 0.70, 0.72 and 0.74, `refuses_opposites(cosine >= bound)` is `Err` and its message names an opposite pair. It pins why joins are held, and turns red when a model change keeps every opposite apart, the moment to measure again. Update the file's top doc: measurements print, and the gate asserts.
- [ ] **Step 5:** Run `scripts/test.sh -p brain-index the_fixture_marks the_gate_fails` (PASS) and, with `BRAIN_TEST_MODEL`, `scripts/test.sh -p brain-index --run-ignored only the_cosine_bound_fails_the_gate` (PASS). Run `rg '[\x{2013}\x{2014}]' crates/brain-index/tests/it/profiles_measure.rs` (no match).
- [ ] **Step 6:** Commit: `test: a line's opposites are the gate a profile join must pass`.

### Task 3: Say joins are held

**Files:**
- Modify: `docs/omit/specs/2026-12-08-people-profiles-design.md`, `docs/omit/plans/2026-12-08-people-profiles-1.md`, `docs/omit/plans/2026-12-08-people-profiles-1-measure.md`

- [ ] **Step 1:** Spec. Status (spec:3) and Build order (spec:176-178): joins by meaning are held by the chief's ruling of 9 December; slice 1a ships `cluster`, the text floor and the rules; a join comes back only with a check that passes `refuses_opposites`, and `profiles_hold_no_join` is lifted in that change. Mark as held: Done means 2 to 4 and the pattern halves of 5 and 7 (spec:31-36), Ruling 3 steps 2 and 4 (spec:88, 90), Part 3's acceptance (spec:138, which now points at the report's outcome) and Tests that prove it (spec:146).
- [ ] **Step 2:** Slice 1 plan. Answered line cites 1a. Rewrite every line that sets or uses a bound or share without the gate: Task 1's Produces (:90), Task 4's Consumes and Produces (:140, :141, :143), Task 4 Step 3 (:145), Task 5 (:152, :156), the Live check (:63), the Handoffs (:68) and Task 7's uses of patterns. Task 4's first step becomes the gate on the check it brings, and lifting `profiles_hold_no_join`.
- [ ] **Step 3:** Measurement report: an Outcome section with the ruling, the gate and its test names, and the confirm-step figure (52 candidates at 0.644, 13 different, 6 through the reranker; 7 of 39 same lost).
- [ ] **Step 4:** Run `scripts/test.sh -p brain-repo-rules` (PASS: dash, spec Vision and docs rules) and `rg '[\x{2013}\x{2014}]' docs/omit/specs/2026-12-08-people-profiles-design.md docs/omit/plans/2026-12-08-people-profiles-1*.md` (no match).
- [ ] **Step 5:** Commit: `docs: people profiles hold meaning joins until a check refuses a line's opposite`.
