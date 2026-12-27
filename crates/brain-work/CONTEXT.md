# brain-work

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`. Its tests also take `brain-platform` as a dev-dependency.

## Process

The work graph, in `brain.db` beside the notes, above `brain-index`: nodes with an owner and a check that says when they are done, what a locked one waits for in words, a date only where one was given, the edges between them, every change of state, and the answer a waiting node is closed by. The rules a node must keep are CHECKs on its table, not code. `open` reads what is open with a person, and one node with its edges and what it serves, from current rows only. It reads no clock: a caller passes the time. An adapter's own data sits in one column this crate never reads. `verbs` is the one way in, each verb one write through the door in `brain_index::records`. `clears` closes each node whose answer is posted: the daemon runs it on the tick that posts held room posts, on a thread of its own, and gives it the rooms to read. `wakes` holds what a blocked node's owner is owed about its blocker: the write that frees a node owes its wake in the same transaction, `look` writes down one for a blocker dropped and one for a date of it that passed, and an undo of that write, or a node that has moved on, takes one still owed away. The daemon alone posts them, after the sweep on the same tick, and then marks each with `set_wake_posted`. The daemon makes its tables, and `brain work` and the `work` tool are the doors to them.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-work`
