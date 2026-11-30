# Order for a search of a few words

Status: not built. Waits for labelled expected notes.

## Problem

A search of three words or fewer lists every judged note holding its naming words, ordered by the cross-encoder's score. The cross-encoder judges answers to questions, so for a bare topic most scores sit under the floor and their order carries little. The note a person would want is often listed, but not first. A check by eye of the fused order (words, meaning and links, before reranking) found it no clearly better.

## What has to be true first

A labelled set: about fifteen short searches over a real vault, each with the one to three notes its owner expects near the top. The owner labels them. The set names private notes, so it stays off this repository.

## Measure

For each search, whether an expected note is in the first three, and the rank of the first expected note. Record today's order as the baseline before changing anything.

## Candidates

1. Today: cross-encoder score throughout.
2. Hits at or above the floor first by score, the rest in the fused order.
3. Hits at or above the floor first, then notes whose title holds every word, then the rest by score.

Each is a change to the sort alone. Which notes are listed does not change, a longer question is not touched, no model is added and a search gets no more than a few milliseconds slower.

A change ships only if it puts an expected note in the first three for more of the labelled searches than today's order does, and loses none that today's order gets. Otherwise the order stays.

Expanding a short search with related words is not a candidate: it changes which notes are listed, widens the set several times over, and leaves the order, which is the weak part, as it is.

## Notes: gaps that are not gaps

Proposal, apart from the ordering work. A search made to test or probe brain should not log a gap at all, since nobody is missing an answer, and a gap that has gone stale should age out, or be cleared through the chat tool when the person says it does not matter. Neither asks the person to run a command. How a probe is told from a real search, and the age at which a gap goes, are open.
