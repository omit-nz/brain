# Long notes: the reranker reads past the head of the few notes that need it

Status: stopped, not built: the rule did not hold up on new cases (see the end). 13 December 2026. Written against `origin/main` at `6b893f4b`, with the changes of omit-nz/brain#179 and #181 in mind. Built after #181, which adds `read_part`, as one small PR ahead of #156, which then merges it in (chief of staff, 13 December).

## Why

The reranker reads title and body cut to 512 tokens (`ll-core` 0.2.3, `rerank.rs:54-60`; the text is `passage()`, `crates/brain-index/src/search.rs:144-147`). A note whose answer sits further down scores as not answering, falls under `RERANK_FLOOR` and is dropped. Guard case 102 is this: the wanted note is 3,833 tokens, first by words and first in the fused order, and the reranker puts it ninth at -6.80. Search answers with another note. The same search passes with no reranker.

## Vision

Serves 7 (a recall regression is a top bug): a note that holds the answer is dropped and another is given in its place. Serves 4: it makes the answer right before anything makes search faster. Serves 9: any cross-encoder that takes a question and a text fits.

Bends 2 (never in the way) a little: a search that reads further takes longer (below). It adds nothing to a hook or a save: only a search that asks for reranking reads further (`crates/brain/src/mcp.rs:905`, `cli.rs:1257`, `gaps.rs:47`, `crates/brain-serve/src/built.rs:190`).

## The rule

After the 30 pairs are scored, a note is read further when all three hold:

- it is one of the first 3 notes in the fused order,
- its score is under `RERANK_FLOOR`,
- its body is over 2,000 bytes, a stand-in for "over 512 tokens".

Its body, cut by `read_part` (#181), is split into windows of 1,200 bytes, one starting every 600. Each end of a window inside the body moves back to the nearest whitespace within 100 bytes, else to a character boundary; the body's own start and end stay put. The 4 windows holding the most distinct words of the question are kept, the earlier one on a tie. The words are those `every_word` keeps of the text being scored (the topic on a "latest" second pass), without its quotes, lowercased; a window holds a word when its lowercased text contains it. Each window is scored as title and window. The note's score is the best of its head and its windows.

Everything after that is unchanged: the floor, the close list, `holding_all`, newer wins and corrections all see one score per note.

`answers()` (`search.rs:157-176`) stays as it is, on the head. A save calls it to take back a logged gap the saved note answers (`usage.rs:163`, from `mcp.rs:1113` and `:1145`), before it replies, so reading further there would make saves wait. It can only err by keeping a gap: the daemon's recheck runs a real search (`gaps.rs:47`), which reads further.

At most 3 notes and 4 windows: never more than 12 extra pairs in one judged pass. A "latest" question has a second pass on its topic, so at most 24.

## What it costs

Measured 13 December with a throwaway build: 29 cases (32 searches) over a scratch copy of the vault (about 31,000 notes), MiniLM int8 on CPU, a 15 core M5 Pro at load about 8.

The added time is over all 32 judged passes, those that read nothing further included.

| | extra pairs p50 / max | extra ms p50 / p95 | test set | guard |
| --- | --- | --- | --- | --- |
| today | 0 / 0 | 0 / 0 | 18/24 | 4/5 |
| **the rule** (first 3, 4 windows) | 4 / 12 | 57 / 198 | 18/24 | 5/5 |
| same, 8 windows | 7 / 24 | 78 / 377 | 18/24 | 5/5 |
| same, every window (1,600 bytes) | 5 / 164 | 99 / 3,488 | 18/24 | 5/5 |

Today the 30 pairs take 355 to 390 ms at p50 (search options page, 13 December, 312,000 short notes), so a search that reads further can be up to about three quarters as long again. A smaller or older machine will be slower. A search with no long note under the floor in its first 3 pays nothing.

The rule was timed again later the same morning: over the 22 passes that read further, p50 137, p95 309, most 373 ms. So a pass that pays costs about 200 to 310 ms at p95 on this machine, and a "latest" question has two passes, up to about twice that. The daemon's recheck of open gaps runs the same search, beside its loop. The knowledge service (`built.rs:190`) takes the rule too; its passages are capped at 380 tokens, so windows there cost time for nothing when a passage is over 2,000 bytes. Not measured.

## Which cases move

Guard 102 goes from fail to pass. No other case of the 24 test and 5 guard cases changes its result. The 6 test cases that fail today (1, 3, 4, 5, 18, 25) still fail. 20 made-up questions about absent subjects still get a gap, 20 of 20.

Tried and rejected:

- **Only the first note, or the notes the word search ranks highest:** loses case 20. Lifting one long note over the floor clears the close list (`search.rs:382-385`), and case 20's note was in it. This is why the rule reads 3.
- **Only when nothing scored over the floor:** does not mend 102, since another note scores 0.85.
- **One window picked by the question's words, in place of the head:** does not mend 102 (earlier trial).

## How it sits with #181 and #179

#181 bounds what the embedder and reranker are given of a note to 64 KiB. Windows are cut from that bounded text, so an answer past 64 KiB is still never read, the same as today's vector. Because only 4 windows are scored, a longer note costs a string scan, not more pairs. #179 bounds embedding runs and does not touch this path.

No index change, no re-embedding, no new model.

## What this does not fix

- A passage over 512 tokens in under 2,000 bytes (Chinese, Japanese, code, tables, long ids) or beside a long question is still cut. A gate of 1,200 bytes mends 102 and loses nothing too, but lifts 16 notes over the floor instead of 9, so it is not taken without a case that needs it.
- A long note whose answer is past its head **and** that is not in the first 3 of the fused order. Its vector reads only the head, so it can get there by words or links alone.
- Past sessions (`sessions.rs:444`), which are scored on their head. A separate change if a case shows it.
- A question whose words are not in the answer's passage, on a note with more than 4 windows: the windows are chosen by words.

## How sure

Sure of the cause. Less sure of the numbers 3, 4 and 1,200: they were tried against the same cases, and only one case moves. In its favour, 2, 4 and 8 windows, 1,200 and 1,600 bytes, windows picked by words or spread evenly, and windows counted in words all mend 102 and lose nothing. Against it, across 32 searches about 9 notes were lifted over the floor, and whether each of those is a right answer was not judged. The absent-subject questions are too easy to show a false answer.

Untried (neon): starting the windows past the head, so none of the 4 is spent on text already scored.

Not measured: Chinese or Japanese text, any machine but this one, Windows, a shared-only search.

## Done means

1. Before the change, in `brain-search-test-set.jsonl` (the 24 measured cases are there, the 5 guard cases in `brain-search-guard-set.jsonl`, both under the maintainer's reports folder): two more cases whose answer sits past the head of a long note, which fail on the last release, and one near miss that passes there and still passes after. The near miss names the right note in `expect` and a long note on the subject without the answer in `must_not_present_as_current`, since the gate cannot ask for a gap.
2. A test with a long note whose answer is past 512 tokens: a reranked search returns it. It fails on the old code.
3. A test that pins the cost on `Scores::pairs_scored`: a note at or over the floor is not read further, and no more than 3 notes and 4 windows ever are.
4. A test that a note ranked fourth or lower is not read further.
5. The search gate blocks nothing against the last release, with guard 102 passing.
6. The added time is measured on the built binary, over the passes that read further, and reported beside the table above, with the close lists of the absent-subject questions compared before and after.

## Ruled

Chief of staff, 13 December: read further, with 4 windows; a right answer is worth about 200 to 310 ms on the searches that need it. One condition, since the numbers were tried on the cases they are judged on: at least 8 new cases, half with the answer deep in a long note and half where long notes do not hold the answer, frozen before the rule is run on them. Both sets are reported. If the new ones do not hold up, the work stops.

## The new cases: the rule does not hold up

16 cases, written by an agent that was not told the rule and ran no search, over a scratch copy of the vault, and frozen before any run (`2026-12-13-brain-long-note-cases.jsonl` in the maintainer's reports folder, sha256 `01a6fe0c627d82032993955f76d8e15c434bddb066c9d8e1c4a740cb7aa91305`). 8 ask for a fact more than 3,500 bytes into a long note. 8 ask for a fact no note holds, on a subject a long note covers, and pass only on a gap. That the facts are in one note only, or in none, was checked by pattern search, not by reading the vault.

| | deep answer (8) | nothing to say (8) |
| --- | --- | --- |
| today | 1 | 6 |
| the rule | 3 | 6 |
| every window, first 3 | 3 | 6 |
| every window, all 30 | 4 | 5 |

The rule mends 2 of the 7 deep cases that fail today and adds no answer where there is none. It leaves 5 failing. Reading everything the reranker is handed mends only 1 more and gives a false answer on one more, so the number of notes and windows is not what holds it back. Broken down, the 7 deep cases that fail today: 1 is never among the 30 (89th in the fused order); 3 are among them and score under the floor even on their best window; 3 would pass on a window, one of them outside the first 3. None is lost only by being outranked. Under the ruling's condition the work stops here: do not build this rule.

The first 29 cases, for comparison: guard 4/5 to 5/5, test set 18/24 unchanged.
