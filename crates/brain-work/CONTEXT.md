# brain-work

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`. Its tests also take `brain-note` and `brain-platform` as dev-dependencies.

## Process

The work graph, in `brain.db` beside the notes, above `brain-index`: nodes with an owner and a check that says when they are done, what a locked one waits for in words, a date only where one was given, the edges between them, every change of state, and the answer a waiting node is closed by. The rules a node must keep are CHECKs on its table, not code. `open` reads what is open with a person, and one node with its edges and what it serves, from current rows, but for who was asked a decision, which it reads in the log of changes, since `unblock` takes the edge away. It reads no clock: a caller passes the time. An adapter's own data sits in one column this crate never reads. `verbs` is the one way in, each verb one write through the door in `brain_index::records`, on a `Work` that holds the names no write may put on a node: the caller reads the lists behind `Names`. `clears` closes each node whose answer is posted: the daemon runs it on the tick that posts held room posts, on a thread of its own, and gives it the rooms to read. Of the answers there when it looks, one typed at a terminal is taken before an agent's, and an agent's closes its node as an agent does. `LEGACY` is what the fold takes of the `work.db` of brain 0.14.1, whose steps in `migrations/` are frozen. The daemon makes its tables, and `brain work` and the `work` tool are the doors to them.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-work`
