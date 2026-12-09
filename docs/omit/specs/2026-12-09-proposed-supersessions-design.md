# Proposed supersessions: brain finds a likely replacement, ranks the current fact first, and the person settles it

Status: spec, not built. 9 December 2026. Written against `feat/newer-wins` (#120) with `own-store-3-pr` (#121) merged in, and builds on both. One cold review, its findings folded in. Shape D of the note shape findings (9 Dec): today's notes, ranking that honours supersessions and dates, supersessions kept in brain's own store.

## Why

The note shape experiment (9 Dec; its findings are private, kept with the search test set) asked 14 real questions over 78 real notes. Today's shape gave 7 right, 5 near and 2 stale; LLM rewritten topic pages gave 11 right, 1 near and 0 stale. Both stale answers were an older note ranked above a newer one that replaced it, and 5 of the 7 misses had the right note already found. Pages won mostly because a rewrite removes the stale text from the top document. Shape D asks whether ranking alone closes that gap with no rewrite risk.

Two pieces of shape D are built and open: #120 places a newer hit on the question's subject above an older one and marks the older `older_than` (a soft mark, `crates/brain-index/src/search.rs:564-597`), and #121 records a person's `correct` and `link` as accepted rows in the store's `supersessions` table, which search honours as `overtaken_by` (`crates/brain-index/src/told.rs:329-338`, `crates/brain-index/src/search.rs:714-756`). What is missing is the middle: corrections barely exist as data (0 supersession rows, 3 notes with `corrects:`, 5 with `supersedes:` over 23,242 indexed notes, while 75 memory files say "superseded" in prose). People and agents do not declare replacements, so the store stays empty and the declared path never fires. #120's soft rule fires on reranked questions about now (`search.rs:386-389`) but cannot tell two agreeing notes from two that disagree, so it can only say "a newer note exists".

This slice has brain propose the pairs itself, from facts a program can check, and lets the person settle them with one yes or no.

## Vision

Serves 7 (a recall regression is a top bug): a stale answer shown as current is the miss this fixes, scored on 16 Dec against the experiment and gated on the whole search set. Serves 3 (no commands for the person): a proposal reaches the person as one plain question an agent asks from `due`; the yes and the no are agent tools. Keeps 5: nothing is written into a note; a proposal is a row in brain's store. Keeps 9: no model call; the proposal rule reads words and numbers the index already holds. Keeps 2: the pass runs in the daemon after an index pass, never in a hook, a save or a search.

## Done means

1. Every note brain has newly seen or seen change, by any path (a daemon pass, memory sync, a capture, a correct, `brain index`), is checked against the notes on its subject, older and newer, and each pair that passes the rule below is written to `supersessions` as `kind = 'supersedes'`, `by = 'proposal'`, `state = 'proposed'`, from the newer note to the older. A pair already in the table in any state is never written again.
2. Search treats a proposed row as a soft declaration on every question except one about the past (`recent::about_past`) or one asking for the latest (which already sorts by date), whether or not the search was reranked: the newer note is placed directly above the older, added to the hits as `mark_overtaken` adds a declared overtaker (`search.rs:740-752`) when the search did not list it, and the older is marked `older_than` with the newer path. It is never marked `overtaken_by` and never hidden. An accepted row keeps today's `overtaken_by` behaviour. A refused row stops #120 from marking that older note `older_than` the newer one.
3. `due` (MCP and CLI) lists open proposals as pairs, newest first, at most 5, each with both titles, both dates and the differing values, under a line saying brain thinks the newer replaces the older.
4. The person's yes is the existing `link <newer> supersedes <older>`, which already turns a proposed row into accepted (`told.rs:329-338`). The person's no is `link` with `refuse` set, which writes the pair as `refused` (`by = 'command'`), whether or not a proposal row exists, so it also answers #120's soft mark. It is a field on the existing tool and command, so the server instructions (already "Ask before close, link", `mcp.rs:88`) need no new words.
5. The pass never accepts a proposal on its own. (The brief allows a mechanical, tested auto accept; no rule found so far is safe enough, see Not goals.)
6. Every stale answer from the findings is a case in the private search set (done 9 Dec: case 25 relabelled to the 9 Dec ruling, the two session reports folded in as 27 and 28), and the gate blocks nothing against the last release. `brain index` runs the proposal pass after its own pass, so the gate, which seeds from the live store and runs `brain index` with no daemon (`scripts/eval-search.py:96-111`, `:185-195`), sees the slice's proposals.
7. The own-store spec is amended in the same PR: `docs/specs/2026-11-30-own-store.md:261` ("a model judges only the candidates") gives way to the no-model rule here, and its non-goal at `:313` and `:339` is marked taken up.

## Not goals

- A model call to judge contradiction. Principle 9, and the experiment's own risk: an unsupported claim looks authoritative.
- Auto accept. Two candidate rules were weighed: a memory file and its later rewrite at the same path (already one note, nothing to propose), and the same author restating a price in a newer note (a quoted older price in the newer note looks identical to a change). Neither is safe without a judge.
- Rewriting or merging notes, topic pages. Parked until D is measured (Robin, 9 Dec).
- Sessions. They are searched apart from notes (`Sessions::search`), as in #120.

## The proposal rule

A pair (newer N, older O) is proposed when all hold:

1. **Same kind of source.** Both notes or both room posts, by #120's rule that a post never moves a note (`search.rs:566-571`).
2. **Same subject.** O holds the two rarest words of N's title (its file name stem when it has no title), by `Index::subject` (`search.rs:531-559`) with its thresholds (`GROUP_NOTES = 5`, `GROUP_SHARE = 0.02`). `subject` itself accepts one held word (`search.rs:542-546`) and stays as #120 measured it; the proposal pass makes no pair when fewer than two of the title's words are held by any note.
3. **Different days.** The two `said` days differ (`recent::said`, `recent.rs:78-84`); the later is N. Undated notes are never in a pair. A note that arrives dated earlier than notes already held is checked against them too, as the older side.
4. **They disagree on a checkable value.** Each holds at least one value of one class, and the sets of that class differ: money (a currency sign or code with a number) or a percentage. Values are read from title and body by one function with fixed patterns; a pair disagrees when both state a value of one class and the newer holds a value of that class the older does not. So a newer note that quotes the old price beside the new one still disagrees, and two notes that agree, or where only one states a value, are not proposed. Dates are not a class: a note's own date is in its first body line (`crates/brain-note/src/dates.rs:41-50`), so any two notes of different days would differ on it.
5. **Not already declared.** No `corrects:` or `supersedes:` line in either note names the other, and no row for the pair exists in any state.

At most 3 proposals per checked note, the nearest in date first, so one broad note never floods the table. When either note of an open proposal changes, the pair is checked again, and a proposed row (never an accepted or refused one) whose pair no longer meets the rule is deleted.

## Where it runs

A watermark, not a pass's own result. Neither `Reindexed` (`crates/brain-index/src/reindex.rs:41-55`) nor one pass's history rows see every change: a capture's `new` row is written by `Store::saved` with `who = 'command'` (`crates/brain-index/src/told.rs:136-146`), memory sync runs its own pass (`crates/brain/src/daemon.rs:358`), and eight other callers run passes too. Every one of them writes a `store.history` row of `new` or `changed` for the notes it touched. The proposal pass reads those rows past a meta key holding the last history id it read, checks those notes, and moves the key. With no key, as on the first run after an update, it checks every note: that is the backfill.

It runs in batches of at most 200 notes. The daemon runs one batch per loop turn on its own thread, as the gap recheck does (`daemon.rs:782-793`), so a capture never waits on it; the write of a batch's rows is one short transaction. `brain index` runs batches until the key reaches the end, so the gate sees the result. The builder measures one batch on the live vault (the subject lookup is a median 6.3 ms and worst 313 ms a text, `docs/omit/plans/2026-12-08-newer-wins.md:208`) and lowers the batch size if a batch holds the store for more than a second.

No migration: `by = 'proposal'` and `state IN ('proposed', 'refused')` are already allowed (`migrations/store/0001_store.sql:88-97`).

## The gate

`scripts/eval-search.py` passes a must not note that is absent, ranked below every expected note, or marked `overtaken_by` (`eval-search.py:163-175`); `older_than` does not count. That stays: a proposal the person has not settled is not a ruling, but the order it sets does count. The 16 Dec score is judged by two blind judges on the reply an agent would read, where `older_than` and the order both count, so the score is reported twice: the gate's figure and the judged figure.

## Measured on 16 Dec

The experiment's 14 questions over a fresh scratch copy of the same 78 notes and 600 noise notes, plus 15 fresh questions written before the build is run on them, each asked on 0.8.0, on #120 plus #121, and on this slice. Two sonnet judges, each blind to the shape and to the other, mark each reply right, near, stale or missing on the top 5. Reported beside the baseline (7, 5, 2, 0) and the pages (11, 1, 0, 2). Also reported: proposals written over the whole of `~/omit-brain` (count, and a sample of 20 read by hand for wrong pairs) and the pass's time on that vault. The topic pages are killed if this slice comes within 2 right answers of them.

## Left to the builder

The value patterns and their tests (reusing `brain_note`'s number and date readers where they fit); how `due` words a proposal and recomputes its differing values within the reply budget (`mcp.rs:164`); the order of the pass's queries within the batch bound.
