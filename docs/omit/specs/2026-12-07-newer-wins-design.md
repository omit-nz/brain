# Newer wins: a newer statement of the same fact is shown first, and both are kept

Status: spec, not built. 7 December 2026. Written against `origin/main` at `d90f9c4`. Borrows from mem0 (github.com/mem0ai/mem0, read at `cae3d8c`) where its code, not only its README, does something brain does not.

## Why

A person's facts change. A price is set, corrected the next day, then ruled again a day later, and each step lands in a different place: a note, a correction, a room post, a session. brain today knows one note replaces another only when the newer note says so in its frontmatter (`corrects:` or `supersedes:`, read by `recent::overtakers`, `crates/brain-index/src/recent.rs:107-176`, and shown by `mark_overtaken`, `crates/brain-index/src/search.rs:597-642`). Nothing else reads a date when ranking, apart from questions that say "latest" or "newest" (`recent::latest`, `recent.rs:11-42`, then `recent::newest_first`).

The first real miss is case 25 in the private search test set: a client's price, asked for in four words. The correction from the day before the ruling ranks 2nd and reads as current; the ruling itself sits in a long multi-topic note that ranks 8th even when asked in its own words, and the room posts that state the ruling carry no date brain ranks by (`posted:` is not one of the date candidates, `crates/brain-note/src/note.rs:142-151`).

## Vision

Serves 7 (a recall regression is a top bug): a stale answer shown as current is the miss this fixes, proven on case 25 and gated on the whole set. Serves 9 (model agnostic, added in #108): every part runs with the local cross-encoder brain already ships, or with no model at all; nothing calls a hosted model. Serves 1 (it joins what the person uses): a newer fact counts wherever it was said, a note, a room post or a session, without the person moving it into a note. Keeps 5: brain writes nothing into the person's notes; a soft mark lives in search results only, and the declared mark stays the person's call through `correct`. Keeps 2: the new work is on hits already judged, no new model pass and nothing added to a hook.

## What mem0 does, read from its code

- **It never overwrites.** The add path asks a model for new facts and only adds them: "Your sole operation is ADD" (`mem0/configs/prompts.py:472`); old facts stay beside new ones. The older ADD/UPDATE/DELETE prompt still sits in `prompts.py:176-185` but `mem0/memory/main.py` no longer calls it. brain already keeps everything; this agrees with it.
- **Its open source search does not rank by time.** `score_and_rank` sums semantic, BM25 and entity scores with no time term (`mem0/utils/scoring.py:60-139`). A regex spots relative time phrases in a query (`mem0/memory/notices.py:136-148`) only to show a notice; `timestamp` and `reference_date` raise in the open source SDK (`main.py:817-818`, `main.py:1446-1447`). The time-aware ranking its docs describe (`docs/core-concepts/memory-evaluation.mdx:31`, `:52`) is credited to its hosted platform (`:137`). So brain borrows the idea, not code: there is no code to borrow.
- **Entities without a model.** spaCy `en_core_web_sm` finds names, proper-noun runs, quoted text and noun-chunk topics (`mem0/utils/entity_extraction.py`); each entity lists the memories it appears in; at search each linked memory gets `similarity * 0.5 * 1/(1 + 0.001 (n-1)^2)` added to its score (`main.py:1816-1817`, `scoring.py:57`).
- **A published yardstick.** LongMemEval and LoCoMo run through an open harness in a separate repository (`evaluation/` is a submodule of `mem0ai/memory-benchmarks`); its docs report tokens per query but no money cost, and its published scores are the hosted platform's.

## Done means

Part 1 is the build. Parts 2 and 3 are measured first and built only on a result.

1. A room post's `posted:` time is one of its date candidates, so a post ranks by when it was said like any dated note.
2. After judging, hits about the same subject are grouped, and in each group the newer hit is placed above the older one for a question about now. The older hit stays, marked `older_than: <newer path>` in MCP, CLI and JSON results. A declared `overtaken_by` still wins over this soft mark and keeps its meaning.
3. A question about the past keeps the judged order: no group is reordered and nothing is marked.
4. On a copy of the vault where the ruling of case 25 is stated in a short note with no `corrects:` line, case 25 passes: the expected note in the top 5, and the stale correction below it.
5. The search gate (`scripts/eval-search.py`, `docs/release.md` step 2) blocks nothing against the last release, and a new set of past-tense guard cases passes (below).
6. The MCP server instructions say what `older_than` means: a newer note on the same subject says something else; say what is current, name both, and offer `correct` so the person can declare it.

## Not goals

- **A model call on every write.** mem0's add path spends one model call per add to extract facts. brain will not: it costs money on every save, it sends the person's text to a vendor by default, which a client's data may forbid, and it ties a core feature to one model, against principle 9. A person's own optional model may be considered later, never required.
- **Hosted storage.** The store stays on the person's machines (principle 5).
- **Deciding which fact is true.** The soft mark orders and says "newer"; only the person's `correct` declares one fact replaced.
- **Deleting or hiding the older fact.** It is always shown with its mark.

## Part 1: time-aware ranking

### Every source carries its own time

Room posts gain `posted:` as their first date candidate (ahead of `date`/`created`), read by the same `dates::candidates` (`crates/brain-note/src/dates.rs:23-59`). Session exchanges already carry `at`. Notes keep their candidates as they are. No time comes from a file's mtime (`dates.rs:1`).

### Same subject, without a model

Two judged hits are about the same subject when both stand (score at or above `RERANK_FLOOR`, or kept by the short-topic rule) and both hold the question's rarest word that names something: the word, of those `every_word` keeps, that the fewest notes hold, read from an `fts5vocab` table over `notes_fts`. In case 25 that is the client's name; in "meet consent screen before joining a call" it is the product's name. A question with no word held by fewer than 2% of notes forms no group.

This is one general rule, not a list of shapes. The builder measures it against two alternatives on the case set and the guard set before choosing: every topic word held by both hits, and the two rarest words. The measurement reports, for each rule, the cases it fixes, the cases it breaks and the number of hits it marks on the whole set; the chosen rule is the one that fixes case 25 and breaks nothing, with fewest marks.

### Now or then

A question is about the past when it names a time: a date (ISO or spelled out, as `dates.rs:61-96` reads them), a month or weekday, or a relative phrase ("yesterday", "last week", "in November", "before", "used to", "was it"). mem0's `_RELATIVE_TIME_RE` is prior art for the list. Anything else is about now, which is what most questions are. "Latest" questions keep `recent::newest_first`, which this generalises; the builder folds the two so one path decides order by time.

### Ordering and the mark

Within a group, hits keep their judged order unless an older hit stands above a newer one; then the newer moves to just above the highest older hit, as `mark_overtaken` places a declared overtaker (`search.rs:629-639`), and each older hit it passed gets `older_than`. A hit whose `said` is unknown is never moved and never marked. Each newer hit is raised once.

### Guard cases

Five hand-written cases, kept with the private set, where the older note is the right answer: questions naming a past time ("what did we charge in November"), and one where two dated notes about one subject do not contradict each other. Each must rank exactly as on the last release. They go in before any code, and the build is red first on case 25's copy.

## Part 2: an entity signal, measured before it is proposed

Measured on 7 December: of the 12 cases in the private set that name an expected note, one question names a person or a client in capitals (case 25), and four ask for the latest decision on a topic. The set cannot yet show an entity signal helping, so nothing is built in this spec.

When the set holds at least ten measured cases whose questions name a person or a client (report_miss adds them as sessions find misses), the builder measures one candidate: names from the people store (`person_names`, `crates/brain-index/migrations/store/0003_people.sql`) and note titles, matched in the question by their folded form (`people/name.rs`), used only to add the notes holding that name to the cross-encoder's pool. It never adds a fused vote: an equal-weight signal that knows nothing about the question outvoted good ones in an earlier measurement of this pipeline, and the cross-encoder decides order. It ships only if no case regresses.

## Part 3: an outside yardstick

brain runs LongMemEval-S (500 questions over long chat histories) as a retrieval test: each question asked as a search over the histories indexed as sessions, scored by whether the labelled evidence sessions are in the top 5 and top 10. That needs no answer model. An answer score, when wanted, takes whatever model the runner names, and the report says which (principle 9).

The run holds the embedding model fixed (brain's bundled one) and reports the write path's cost beside every score: index time, CPU time and model calls per added history, which for brain are local only. A published comparison that matches another system's score at many times its write cost is not a win, and one that changes the embedding model between systems is not a comparison.

The script lives in `scripts/`, downloads the public set at run time and keeps it out of the repository. Results are published only with the maintainer's yes (principle 8).

## Left to the builder

- The vocab table's upkeep cost on a 20,000-note index, and whether the 2% threshold holds there.
- Folding `recent::latest` into the now-or-then decision without changing any "latest" case's result.
- The exact relative-time word list, tested in both directions.
- Whether `older_than` also reaches session and room hits in their own searches.
- LongMemEval's licence and the evidence labels' format, checked before the script is written.

Open question: may a room post or a session exchange push a vault note down as the newer statement of a fact? The rule above says yes, since the older note stays shown with its mark and only the person's `correct` declares it replaced; the alternative is to let only notes overtake notes, which leaves case 25 to the capture of a short note.
