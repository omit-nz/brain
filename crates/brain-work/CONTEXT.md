# brain-work

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`. Its tests also take `brain-note` and `brain-platform` as dev-dependencies.

## Process

The work graph, in `brain.db` beside the notes, above `brain-index`: nodes with an owner and a check that says when they are done, what a locked one waits for in words, a date only where one was given, the edges between them, every change of state, and the answer a waiting node is closed by. The rules a node must keep are CHECKs on its table, not code. `open` reads what is open with a person, and one node with its edges and what it serves, from current rows only. It reads no clock: a caller passes the time. An adapter's own data sits in one column this crate never reads. `verbs` is the one way in, each verb one write through the door in `brain_index::records`, on a `Work` that holds the names no write may put on a node: the caller reads the lists behind `Names`, and says with `in_vault` which vault the rooms it names are in. A `block` and an `undo` give back a post to hold for each node they leave blocked (`Outcome::followups`), which the caller holds and records. `clears` closes each node whose answer is posted: the daemon runs it on the tick that posts held room posts, on a thread of its own, before it posts them, and gives it the rooms to read. `wakes` is what a blocked node's owner is owed when its blocker is done or dropped: a `done` writes its wake in its own batch, `look` writes down the drops, and the daemon posts each `next` and records it with `set_wake_posted`. A `late` wake of 0.14.1 is neither posted nor deleted. `LEGACY` is what the fold takes of the `work.db` of brain 0.14.1, whose steps in `migrations/` are frozen. The daemon makes its tables, and `brain work` and the `work` tool are the doors to them.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-work`
