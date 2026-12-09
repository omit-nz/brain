# Newer wins: a newer statement of the same fact is shown first, and both are kept

Status: spec, not built. 7 December 2026. Written against `origin/main` at `d90f9c4`. One cold review, its findings folded in. Borrows from mem0 (github.com/mem0ai/mem0, read at `cae3d8c`) where its code, not only its README, does something brain does not.

## Why

A person's facts change. A price is set, corrected the next day, then ruled again a day later, and each step lands in a different place: a note, a correction, a room post, a session. brain today knows one note replaces another only when the newer note says so in its frontmatter (`corrects:` or `supersedes:`, read by `recent::overtakers`, `crates/brain-index/src/recent.rs:107-176`, and shown by `mark_overtaken`, `crates/brain-index/src/search.rs:597-642`). Nothing else reads a date when ranking, apart from questions that say "latest" or "newest" (`recent::latest`, `recent.rs:11-42`, then `recent::newest_first`).

The first real miss is case 25 in the private search test set: a client's price, asked for in four words. The correction from the day before the ruling ranks 2nd and reads as current; the ruling itself sits in a long multi-topic note that ranks 8th even when asked in its own words, and the room posts that state the ruling carry no date brain ranks by (`posted:` is not one of the date candidates, `crates/brain-note/src/note.rs:142-151`).

## Vision

Serves 7 (a recall regression is a top bug): a stale answer shown as current is the miss this fixes, proven on case 25 and gated on the whole set. Serves 9 (model agnostic, added in #108): every part runs with the local cross-encoder brain already ships, or with no model at all; nothing calls a hosted model. Serves 1 (it joins what the person uses): a newer fact counts where it was said, a note or a room post, without the person moving it into a note. Sessions are searched apart from notes (`Sessions::search`, `crates/brain-index/src/sessions.rs:311`, appended after the notes in `crates/brain/src/mcp.rs:428-466`), so a session cannot be the newer statement here. Keeps 5: brain writes nothing into the person's notes; a soft mark lives in search results only, and the declared mark stays the person's call through `correct`. Keeps 2: the new work is on hits already judged, no new model pass and nothing added to a hook. Takes up a non-goal of the own-store spec (`docs/specs/2026-11-30-own-store.md:339`, "finding undeclared out-of-date pairs", listed for later at `:313`); that spec moves rooms out of the vault at 0.9.0, and room posts keep their place in this rule wherever they move.

## What mem0 does, read from its code

- **It never overwrites.** The add path asks a model for new facts and only adds them: "Your sole operation is ADD" (`mem0/configs/prompts.py:472`); old facts stay beside new ones. The older ADD/UPDATE/DELETE prompt still sits in `prompts.py:176-185` but `mem0/memory/main.py` no longer calls it. brain already keeps everything; this agrees with it.
- **Its open source search does not rank by time.** `score_and_rank` sums semantic, BM25 and entity scores with no time term (`mem0/utils/scoring.py:60-139`). A regex spots relative time phrases in a query (`mem0/memory/notices.py:136-148`) only to show a notice; `timestamp` and `reference_date` raise in the open source SDK (`main.py:817-818`, `main.py:1446-1447`). The time-aware ranking its docs describe (`docs/core-concepts/memory-evaluation.mdx:31`, `:52`) is credited to its hosted platform (`:137`). So brain borrows the idea, not code: there is no code to borrow.
- **Entities without a model.** spaCy `en_core_web_sm` finds names, proper-noun runs, quoted text and noun-chunk topics (`mem0/utils/entity_extraction.py`); each entity lists the memories it appears in; at search each linked memory gets `similarity * 0.5 * 1/(1 + 0.001 (n-1)^2)` added to its score (`main.py:1816-1817`, `scoring.py:57`).
- **A published yardstick.** LongMemEval and LoCoMo run through an open harness in a separate repository (`evaluation/` is a submodule of `mem0ai/memory-benchmarks`); its docs report tokens per query but no money cost, and its published scores are the hosted platform's.

## Done means

Part 1 is the build. Parts 2 and 3 are measured first and built only on a result.

1. A room post's `posted:` time is one of its date candidates, so a post ranks by when it was said like any dated note.
2. After judging, the hits about the question's subject form one group, and in it a newer hit is placed above an older one for a question about now. The older hit stays, marked `older_than: <newer path>` in MCP, CLI and JSON results. A hit with a declared `overtaken_by` shows only that mark, and the declared placement is applied last, so it wins.
3. A question about the past keeps the judged order: no group is reordered and nothing is marked.
4. On a copy of the vault where the ruling of case 25 is stated in a short note with no `corrects:` line, case 25 passes: the expected note in the top 5, and the stale correction below it. The builder first shows this copy fails on the last release; a copy that already passes there proves nothing and is remade. The real case 25 is run and reported beside it, pass or fail.
5. The search gate (`scripts/eval-search.py`, `docs/release.md` step 2) blocks nothing against the last release, and a new set of past-tense guard cases passes (below).
6. An index built before this change reads its room posts again, so existing posts gain their dates: `brain_note::RULES` goes up by one, with a test that an old index rereads an unchanged post.
7. The MCP server instructions say what `older_than` means: a newer note on the same subject is named there and may say something else; say what is current, name both, and offer `correct` so the person can declare it. The instructions sit near their 2,048-character limit (`the_instructions_fit_what_claude_code_keeps`, `crates/brain/tests/it/mcp.rs:313-320`), so the sentence costs a trim elsewhere, and the trim is rehearsed before release.

## Not goals

- **A model call on every write.** mem0's add path spends one model call per add to extract facts. brain will not: it costs money on every save, it sends the person's text to a vendor by default, which a client's data may forbid, and it ties a core feature to one model, against principle 9. A person's own optional model may be considered later, never required.
- **Hosted storage.** The store stays on the person's machines (principle 5).
- **Deciding which fact is true.** The soft mark orders and says "newer"; only the person's `correct` declares one fact replaced.
- **Deleting or hiding the older fact.** It is always shown with its mark.

## Part 1: time-aware ranking

### Every source carries its own time

Room posts gain `posted:` as their first date candidate (ahead of `date`/`created`), read by the same `dates::candidates` (`crates/brain-note/src/dates.rs:23-59`). Session exchanges already carry `at`. Notes keep their candidates as they are. No time comes from a file's mtime (`dates.rs:1`).

### Same subject, without a model

Judged hits are about the question's subject when they stand (score at or above `RERANK_FLOOR`, or kept by the short-topic rule) and hold the question's rarest word that names something: of the question's words that `fts_escape_or` keeps, porter-stemmed as the index stems them, the one the fewest notes in the scope's view hold, counted by matching each word against the scope's own view of `notes_fts`, as `holding_all` does (no migration; a vocab table would count every view at once). A word only one note holds forms a group of one, which moves nothing: two notes on one subject share a word no third holds, or they are not grouped. In case 25 that is the client's name; in "meet consent screen before joining a call" it is the product's name. A word held by more than 5 notes and more than 2% of the view forms no group, so a common word never groups, and a small vault or a test fixture still can.

This is one general rule, not a list of shapes. The builder measures it against two alternatives on the case set and the guard set before choosing: every topic word held by both hits, and the two rarest words. The measurement reports, for each rule, the cases it fixes, the cases it breaks and the number of hits it marks on the whole set; the chosen rule is the one that fixes case 25 and breaks nothing, with fewest marks. Measured on 8 December (plan ledger): the two rarest words, the only rule of the three that fixes case 25's copy.

### Now or then

A question is about the past when it names a time: a date (ISO or spelled out, read with `dates.rs`'s own month names, `dates.rs:61-96`), a weekday, or a relative phrase ("yesterday", "last week", "in November", "before", "used to", "was it"). mem0's `_RELATIVE_TIME_RE` is prior art for the list, less its words about now ("today", "this week"). Anything else is about now, which is what most questions are. A "latest" question keeps `recent::newest_first` exactly as today, and the new rule does not run on it: that rule already orders by time.

### Ordering and the mark

Within the group, hits keep their judged order unless an older hit stands above a newer one; then the newest moves to just above the highest older hit, as `mark_overtaken` places a declared overtaker (`search.rs:629-639`), and each older hit it passed gets `older_than` naming it. Hits said on the same day are not moved. A hit whose `said` is unknown is never moved and never marked.

The rule runs after the judging and after `newest_first`, and before `one_post_per_room` and `mark_overtaken` (`search.rs:365-374`), so the room rule still puts a room's second post below other hits and a declared mark is placed last. It changes every caller of `Index::search`, including the knowledge service (`crates/brain-serve/src/built.rs:193`).

### Guard cases

Five hand-written cases, kept with the private set, where the older note is the right answer: questions naming a past time ("what did we charge in November"), and one where two dated notes on neighbouring subjects do not contradict each other and must not be grouped. The rule cannot tell two notes on one subject that agree from two that disagree, so it reorders both alike; that is why the mark says only that a newer note exists, never that it replaces the older. Each names the older note in `expect` and the newer note in `must_not_present_as_current`, so the gate's own rules fail it when the newer note is raised above the older one (`scripts/eval-search.py:163-182`). They go in before any code, and the build is red first on case 25's copy.

## Part 2: an entity signal, measured before it is proposed

Measured on 7 December: of the 12 cases in the private set that name an expected note, one question names a person or a client in capitals (case 25), and four ask for the latest decision on a topic. The set cannot yet show an entity signal helping, so nothing is built in this spec.

When the set holds at least ten measured cases whose questions name a person or a client (report_miss adds them as sessions find misses), the builder measures one candidate: names from the people store (`person_names`, `crates/brain-index/migrations/store/0003_people.sql`) and note titles, matched in the question by their folded form (`people/name.rs`), used only to add the notes holding that name to the cross-encoder's pool. It never adds a fused vote: an equal-weight signal that knows nothing about the question outvoted good ones in an earlier measurement of this pipeline, and the cross-encoder decides order. It ships only if no case regresses.

## Part 3: an outside yardstick

brain runs LongMemEval-S (500 questions over long chat histories) as a retrieval test: each question asked as a search over a scratch vault holding each history session as a dated note (the sessions store keeps at most 365 days and reads only agent transcripts, `sessions.rs:25`), scored by whether the labelled evidence sessions are in the top 5 and top 10. That needs no answer model. An answer score, when wanted, takes whatever model the runner names, and the report says which (principle 9).

The run holds the embedding model fixed (brain's bundled one) and reports the write path's cost beside every score: index time, CPU time and model calls per added history, which for brain are local only. A published comparison that matches another system's score at many times its write cost is not a win, and one that changes the embedding model between systems is not a comparison.

The script lives in `scripts/`, downloads the public set at run time and keeps it out of the repository. Results are published only with the maintainer's yes (principle 8).

## Left to the builder

- The vocab lookup's cost per question on a 20,000-note index, and whether the 5-note and 2% bounds hold there.
- The exact relative-time word list, tested in both directions.
- LongMemEval's licence and the evidence labels' format, checked before the script is written.

Ruled (8 December): only a post carrying the person's own ruling may push a vault note down; room chatter never buries a note. A post's `author` is free text any session sets, and brain holds no record of which author is the person, so no post can yet show it carries their ruling. Part 1 therefore groups notes with notes and posts with posts: a post is never raised above a note and never marks one, and a note is never raised above a post by this rule. Telling the person's own post apart is its own slice, once brain knows who its person is. Case 25 rests on the capture of a short note, as Done means 4 already tests.
