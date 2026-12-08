# People profiles, slice 1a Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the parts of people profiles that are right without a meaning join (the `cluster` pass over given lines and vectors, the text floor, the profile module's repository rule), with every join by meaning held, typed and transcript alike, and the two opposite pairs kept as the gate a join must pass to come back.

**Architecture:** `crates/brain-index/src/profiles.rs` keeps `cluster`, `long_enough` and their types, and loses the constants no measurement has set. The fixture marks the two different-meaning pairs a cosine bound joined as `opposite`. A gate in the measurement tests takes any join check and fails it unless it keeps both opposites apart and joins every typed line and transcript pair; an ignored test pins that the cosine bound fails that gate, which is why joins are held.

**Tech Stack:** Rust, `ll_core` embeddings (bge-small on the builder's Mac, `HashEmbedder` in CI).

**Spec:** `docs/omit/specs/2026-12-08-people-profiles-design.md`

**Answered:** the chief of staff, 9 December 2026 09:45, after the measurement report (`docs/omit/plans/2026-12-08-people-profiles-1-measure.md`): brain has no seam that judges same meaning (its reflexes are rule functions; the search reranker fails the same gate as a confirm step, 6 of 13 different candidates through), so ship cluster, the text floor and the repository rule; hold transcript joining and typed-line joining, since a line joined to its opposite is a wrong answer and a wrong join is worse than a missed one; keep the two false joins as regression tests, so joins come back only when a check refuses both. No walk; method native.

**Base:** `feat/people-profiles` at `df62385`, on `main` at `6e2f813`. Built and green there: `cluster`, `long_enough`, `profiles_reach_no_network_or_other_model`, the fixture and both measurements.

## Global Constraints

- "A pattern is said in the person's own words or not at all." (spec:43)
  Guard: test: `a_line_and_its_opposite_never_join` (Task 2) is the gate any join must pass before a bound or check is given a production value.
- No real names, numbers or chat text in any test, fixture, commit or PR. Guard: the repository's gitleaks and fixture rules; the fixture is hand-written.
- No em or en dashes and no emojis in docs, fixtures or code comments. Guard: test: `nothing_a_person_reads_holds_a_dash_or_an_emoji`.

### Codebase care

- Layering: `ARCHITECTURE.md`; `brain-index` holds the module, `brain-repo-rules` the rule.
- Patterns: measurement tests load the model as `profiles_measure.rs` does (`embed::runtime()`, then `BgeSmallProvider::from_files` from `BRAIN_TEST_MODEL`), ignored, printing and asserting nothing but the gate.
- Invariants: no constant in `profiles.rs` holds a value no measurement chose. Prevents: a placeholder bound read as a decision. Binds: T1.
- Registry: none beyond the repository rules named above.
- Docs that move: the spec (Status, Part 3, Build order) and the slice 1 plan (Answered, Tasks 4, 5 and 8) say joins are held and name the gate. T3.

## Review Focus

- A future executor of the slice 1 plan's Task 4 sets a bound from the old Task 1 report. Pin: the slice 1 plan's Task 4 names `a_line_and_its_opposite_never_join` as the step before any bound (Task 3), and the spec's Build order says so.
- A join check that refuses both opposites by refusing everything. Pin: `a_line_and_its_opposite_never_join` also requires every `text-voice` same pair joined (Task 2), so a check that joins nothing fails it.
- The fixture's `opposite` label drifts from the pairs the report names. Pin: `the_fixture_marks_two_opposites` (Task 2) asserts exactly the two report pairs carry it.

## Second executor

none

## Not Built

- Any production join bound or same-meaning check: held by the chief's ruling of 9 December until a check passes `a_line_and_its_opposite_never_join`.
- `COMMON_SHARE`'s value: measured in the slice 1 plan's Task 5, which runs `cluster` only once a join exists.
- Everything in the slice 1 plan that reads WhatsApp (Tasks 2, 3, the pass in 4, 7): waits for pull request 77.

## Live check

none

## Handoffs

- chief of staff: the PR number once CI is green, or the self-queue refusal.

## Library contract

none

---

### Task 1: Remove the constants no measurement set

**Files:**
- Modify: `crates/brain-index/src/profiles.rs`, `crates/brain-index/tests/it/profiles.rs`

**Interfaces:**
- Produces: `profiles` exports `Line`, `Cluster`, `cluster(lines: &[(Line, Vec<f32>)], bound: f32, share: f64) -> Vec<Cluster>`, `long_enough(text: &str) -> bool`, `MIN_WORDS`, `MIN_CHARS_UNSPACED`. No `JOIN_BOUND`, no `COMMON_SHARE`.

- [ ] **Step 1:** In `tests/it/profiles.rs`, replace every `JOIN_BOUND` with a test-local `const BOUND: f32 = 0.8;`, documented as the hash embedder's bound for lines that share most words, not a production value.
- [ ] **Step 2:** Delete `JOIN_BOUND` and `COMMON_SHARE` from `profiles.rs`; the module doc says meaning joins are held and names the gate test.
- [ ] **Step 3:** Run `scripts/test.sh -p brain-index -p brain-repo-rules profiles`. Expected: 13 pass.
- [ ] **Step 4:** Commit: `refactor: profiles hold no join bound until a check refuses a line's opposite`.

### Task 2: The opposite pairs as the gate

**Files:**
- Modify: `crates/brain-index/tests/fixtures/profiles/pairs.json`, `crates/brain-index/tests/it/profiles_measure.rs`

**Interfaces:**
- Produces: `fn refuses_opposites(join: impl Fn(&str, &str) -> bool) -> Result<(), String>` in `profiles_measure.rs`: `Err` naming each `opposite` pair the check joins and each `text-voice` same pair it does not.

- [ ] **Step 1:** Add `"opposite": true` to the two pairs the report names: "the market stall did well this weekend" against "it rained all weekend so we cancelled the market stall", and "tengo demasiado trabajo este mes" against "este mes tengo vacaciones y mucho tiempo libre".
- [ ] **Step 2:** Write test `the_fixture_marks_two_opposites` (not ignored, no model): exactly those two pairs carry `opposite`, and both are `same: false`. Red: remove one label.
- [ ] **Step 3:** Write `refuses_opposites` and test `a_line_and_its_opposite_never_join` (not ignored, no model): a check that joins every pair gets `Err` naming both opposites; a check that joins nothing gets `Err` naming the 12 `text-voice` pairs; the fixture's own labels as a check (`same`) get `Ok`. Red: `refuses_opposites` that skips the opposite test returns `Ok` for the join-all check. Write the ignored test `the_cosine_bound_fails_the_gate`: with bge-small, for each of 0.644, 0.70, 0.72 and 0.74, `refuses_opposites(|a, b| cosine(a, b) >= bound)` is `Err`; it pins why joins are held, and turns red when a model change separates the opposites, which is the moment to measure again.
- [ ] **Step 4:** Run `scripts/test.sh -p brain-index the_fixture_marks a_line_and_its_opposite` (PASS) and, with `BRAIN_TEST_MODEL`, `scripts/test.sh -p brain-index --run-ignored only the_cosine_bound_fails_the_gate` (PASS).
- [ ] **Step 5:** Commit: `test: the two opposite pairs are the gate a profile join must pass`.

### Task 3: Say joins are held

**Files:**
- Modify: `docs/omit/specs/2026-12-08-people-profiles-design.md`, `docs/omit/plans/2026-12-08-people-profiles-1.md`, `docs/omit/plans/2026-12-08-people-profiles-1-measure.md`

- [ ] **Step 1:** Spec: Status and Build order say meaning joins are held (the maintainer's ruling of 9 December), slice 1a ships `cluster`, the text floor and the rule, and a join comes back only with a check that passes `a_line_and_its_opposite_never_join`. Part 3 points at the measurement report.
- [ ] **Step 2:** Slice 1 plan: Answered line cites 1a; Task 4's first step is that gate, before any bound; Task 5 and Task 8 wait on it.
- [ ] **Step 3:** Measurement report: an Outcome section, the ruling and the gate test.
- [ ] **Step 4:** Run `scripts/test.sh -p brain-repo-rules`. Expected: PASS (dash, spec Vision and docs rules).
- [ ] **Step 5:** Commit: `docs: people profiles hold meaning joins until a check refuses a line's opposite`.
