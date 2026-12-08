# People profiles, slice 1: the join bound, measured

8 December 2026. Task 1 of `docs/omit/plans/2026-12-08-people-profiles-1.md`, on `crates/brain-index/tests/fixtures/profiles/pairs.json` (80 invented pairs: 40 same meaning, 40 different; 12 and 8 of them a typed line against a spoken transcript, 4 and 4 in another language) with the bundled bge-small, passages embedded through `embed_batch`, cosine as the dot product of normalised vectors. Run: `ORT_DYLIB_PATH=<runtime> BRAIN_TEST_MODEL=<model dir> cargo nextest run -p brain-index --run-ignored only --no-capture measure_join_bound`.

## Result

Neither of brain's bundled models joins every typed line and transcript pair within 2 false joins of the 40 different pairs: not bge-small at any bound, and not the search reranker (below). The plan stops here for the chief (Handoffs); the ruling is under Outcome.

| bound | text-text same joined | text-voice same joined | other-language same joined | different kept apart (of 40) |
|---|---|---|---|---|
| 0.70 | 22/24 | 11/12 | 4/4 | 35 |
| 0.75 | 19/24 | 8/12 | 3/4 | 39 |
| 0.80 | 15/24 | 5/12 | 3/4 | 40 |
| 0.85 | 5/24 | 3/12 | 2/4 | 40 |
| 0.90 | 2/24 | 0/12 | 0/4 | 40 |

Between the five candidates:

| bound | text-voice same joined | false joins (of 40) |
|---|---|---|
| 0.644 (every text-voice pair) | 12/12 | 13 |
| 0.72 | 11/12 | 3 |
| 0.74 | 9/12 | 2 |

## Why no bound does both

The text-voice same pairs score, lowest first: 0.644, 0.724, 0.725, 0.742, 0.764, 0.777, 0.795, 0.807, 0.807, 0.882, 0.891, 0.899. The different pairs' highest: 0.758, 0.749, 0.733, 0.718.

The lowest same pair is a typed "I have way too much on at the moment" against a rambling transcript saying "completely snowed under". The third highest different pair is "I have far too much on this month" against "I have plenty of time free this month if you need help", at 0.733. The model scores a line and its opposite, which share their words, above a line and its paraphrase, which share almost none. A bound cannot separate those: any bound that joins the paraphrase joins the opposite.

The other high different pairs are the same shape: the same subject and words, the opposite news ("the market stall did well" against "we cancelled the market stall", 0.749; a Spanish "too much work this month" against "this month I have holidays and free time", 0.758).

## The other bundled model: the search reranker

brain bundles one other model, the cross-encoder search uses to rerank (ms-marco MiniLM, compiled into `ll-core`). It scores a pair, not a line, so each pair was scored both ways and the lower kept. Run: `measure_join_bound_reranker`, same command. It does not meet the bar either, and does worse on transcripts:

| score at or above | text-voice same joined | false joins (of 40) |
|---|---|---|
| -4.595 (every text-voice pair) | 12/12 | 6 |
| above 0.339 (at most 2 false joins) | 4/12 | 2 |

Its text-voice same pairs score, lowest first: -4.59, -3.75, -2.85, -1.93, -1.21, -1.04, -0.98, -0.42, 0.44, 1.60, 3.56, 3.73. A third of the typed same pairs (8 of 24) score below -6, where 31 of the 40 different pairs also score. The different pairs it scores highest are again a line and its opposite news: the Spanish "too much work this month" against "this month I have holidays and free time" (2.315), "the market stall did well" against "we cancelled the market stall" (0.502), "push the meeting to Thursday" against "the meeting on Thursday went well" (0.339). It was trained to say whether a passage is on a query's subject, and a line and its opposite are on one subject.

It is also the wrong shape for the pass: a score is one model call per pair, 8.5 ms a pair here, where the embedder is one call per line. Joining each line against a writer's other lines is quadratic in calls, and the spec's own rule keeps the profile module off the reranker.

## Cost

270 lines (the fixture's writers and quiet writers) in batches of 32: 2.46 seconds per thousand lines on the builder's Mac.

## What this leaves for the chief

The rule as specified (nearest line within one cosine bound) cannot meet Part 3's acceptance with this model. Choices, none taken here:

1. Ship at 0.74 or 0.72, saying in the limits that a transcript in other words joins about three times in four, and that a line and its opposite may join.
2. Change the rule before the build: for example, a bound that differs for a line and a transcript, or a second test against negation. Each is a new rule to measure on a larger fixture, and the second is close to a list of phrasings, which the design rules out.
3. Another bundled model, measured on the same fixture first.

## Outcome

The chief ruled on 9 December 2026: joins by meaning are held, typed lines and transcripts alike. On both bundled models a line and its opposite news score above a paraphrase in other words, and a line joined to its opposite is a wrong answer: a wrong join is worse than a missed one. None of the three choices above is taken.

A confirm step does not save it. brain has no seam that judges same meaning, so the reranker was tried as a second check behind bge-small: of the 52 candidate pairs bge-small puts at or above 0.644, 13 are different. The reranker, at a floor that keeps all 12 transcript pairs, lets 6 of the 13 through and loses 7 of the 39 same pairs.

Slice 1a (`docs/omit/plans/2026-12-09-people-profiles-1a.md`) ships `cluster`, the text floor and two repository rules, and sets no bound or share. The false joins stay as regression tests:

- The fixture labels nine different pairs `opposite` (a line and its contrary news, on one subject) and holds three triples of a line, a spoken paraphrase and its opposite. `the_fixture_marks_its_opposites` pins the labels.
- `refuses_opposites`, in `crates/brain-index/tests/it/profiles_measure.rs`, is the gate a join check must pass: every `text-voice` same pair joined, no `opposite` pair joined, at most 2 of the 40 different pairs joined, no triple's line or paraphrase joined to its opposite, and the same answer either way round. `the_gate_fails_what_the_bar_fails` shows it refuses a check that joins everything, nothing, everything but the opposites, by order, or a paraphrase to its line's opposite, and passes the labels themselves.
- `the_cosine_bound_fails_the_gate`, ignored and run with the model, shows bge-small fails the gate at the lowest transcript pair's cosine and at 0.70, 0.72 and 0.74, naming an opposite pair. It turns red when a model keeps every opposite apart, which is the time to measure again.
- `profiles_hold_no_join`, in `crates/brain-repo-rules/tests/rules.rs`, refuses, in `crates/brain-index/src/profiles.rs` and any child module under `src/profiles/`, a float literal, a constant other than the two floors and text or a call of `cluster`, and in any other source file a line naming `profiles` but `pub mod profiles;`.

A bge-small score is not a function of its pair alone: it moves by up to about 0.01 with what else is in its batch, since the model pads each batch to its longest text. So the figures above, from one run, are not exact for another layout. `the_cosine_bound_fails_the_gate` embeds each text alone, and there the lowest transcript pair scores 0.645 and joins 13 of the 40 different pairs, 0.70 joins 5 and 0.72 joins 4 (the pair at 0.718 above crosses), with an opposite among them at every bound. The ruling stands either way. A join check judged by the gate must embed as it will when it runs.

A join comes back only with a check that passes `refuses_opposites`, in a change that lifts `profiles_hold_no_join`.
