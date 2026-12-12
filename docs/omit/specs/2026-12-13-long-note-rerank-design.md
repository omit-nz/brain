# Long notes: the reranker reads past the head of the few notes that need it

Status: spec, not built. 13 December 2026. Written against `origin/main` at `6b893f4b`, with the changes of omit-nz/brain#179 and #181 in mind. Built after #156, which changes `search.rs`.

## Why

The reranker reads title and body cut to 512 tokens (`ll-core` 0.2.3, `rerank.rs:54-60`; the text is `passage()`, `crates/brain-index/src/search.rs:144-147`). A note whose answer sits further down scores as not answering, falls under `RERANK_FLOOR` and is dropped. Guard case 102 is this: the wanted note is 3,833 tokens, first by words and first in the fused order, and the reranker puts it ninth at -6.80. Search answers with another note. The same search passes with no reranker.

## Vision

Serves 7 (a recall regression is a top bug): a note that holds the answer is dropped and another is given in its place. Serves 4: it makes the answer right before anything makes search faster. Serves 9: any cross-encoder that takes a question and a text fits.

Bends 2 (never in the way) a little: a search that reads further takes longer (below). It adds nothing to a hook or a save, since only a search that asks for reranking does this (`crates/brain/src/mcp.rs:905`, `cli.rs:1257`, `gaps.rs:47`, `crates/brain-serve/src/built.rs:190`).

## The rule

After the 30 pairs are scored, a note is read further when all three hold:

- it is one of the first 3 notes in the fused order,
- its score is under `RERANK_FLOOR`,
- its title and body are over 2,000 bytes, a stand-in for "over 512 tokens".

Its body, cut by `read_part` (#181), is split into windows of 1,200 bytes, one starting every 600, on a character boundary and at whitespace where there is some nearby. The 4 windows holding the most distinct words of the question are kept, the earlier one on a tie. Each is scored as title and window. The note's score is the best of its head and its windows.

Everything after that is unchanged: the floor, the close list, `holding_all`, newer wins and corrections all see one score per note.

One function judges a note this way, and `answers()` (`search.rs:157-176`, which `brain misses` uses to say whether a note now answers) calls it too. It has one note and no fused order, so there the first condition always holds.

At most 3 notes and 4 windows: never more than 12 extra pairs in one judged pass. A "latest" question has a second pass on its topic, so at most 24.

## What it costs

Measured 13 December with a throwaway build: 29 cases (32 searches) over a scratch copy of the vault (about 31,000 notes), MiniLM int8 on CPU, a 15 core M5 Pro at load about 8.

| | extra pairs p50 / max | extra ms p50 / p95 | test set | guard |
| --- | --- | --- | --- | --- |
| today | 0 / 0 | 0 / 0 | 18/24 | 4/5 |
| **the rule** (first 3, 4 windows) | 4 / 12 | 57 / 198 | 18/24 | 5/5 |
| same, 8 windows | 7 / 24 | 78 / 377 | 18/24 | 5/5 |
| same, every window (1,600 bytes) | 5 / 164 | 99 / 3,488 | 18/24 | 5/5 |

Today the 30 pairs take 355 to 390 ms at p50 (search options page, 13 December, 312,000 short notes), so a search that reads further can be half as long again. A smaller or older machine will be slower. A search with no long note under the floor in its first 3 pays nothing.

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

- A long note whose answer is past its head **and** that is not in the first 3 of the fused order. Its vector reads only the head, so it can get there by words or links alone.
- Past sessions (`sessions.rs:444`), which are scored on their head. A separate change if a case shows it.
- A question whose words are not in the answer's passage, on a note with more than 4 windows: the windows are chosen by words.

## How sure

Sure of the cause. Less sure of the numbers 3, 4 and 1,200: they were tried against the same cases, and only one case moves. In its favour, 2, 4 and 8 windows, 1,200 and 1,600 bytes, windows picked by words or spread evenly, and windows counted in words all mend 102 and lose nothing. Against it, across 32 searches about 9 notes were lifted over the floor, and whether each of those is a right answer was not judged. The absent-subject questions are too easy to show a false answer.

Not measured: Chinese or Japanese text, any machine but this one, Windows, a shared-only search.

## Done means

1. Before the change: two more cases whose answer sits past the head of a long note, and one near miss (a long note on the subject that does not hold the answer). The two fail on the last release. The near miss passes there and still passes after.
2. A test with a long note whose answer is past 512 tokens: a reranked search returns it. It fails on the old code.
3. A test that pins the cost on `Scores::pairs_scored`: a note at or over the floor is not read further, and no more than 3 notes and 4 windows ever are.
4. A test that `answers()` and search agree on the long note.
5. The search gate blocks nothing against the last release, with guard 102 passing.
6. The added time is measured on the built binary and reported beside the table above.

## Open questions

Open question: is up to about 200 ms more at p95, on the searches that read further, acceptable? Recommended: yes. It is a wrong answer today. 2 windows would cut it to about 155 ms (measured with 1,600 byte windows), with less room for an answer the question's words miss.
