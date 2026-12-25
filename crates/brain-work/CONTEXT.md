# brain-work

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`. Its tests also take `brain-platform` as a dev-dependency.

## Process

The work graph, in `brain.db` beside the notes, above `brain-index`: nodes with an owner, a date and a check that says when they are done, the edges between them, every change of state, and the answer a waiting node is closed by. The rules a node must keep are CHECKs on its table, not code. `open` reads what is open with a person, and one node with its edges and what it serves, from current rows only. It reads no clock: a caller passes the time. An adapter's own data sits in one column this crate never reads. `verbs` is the one way in, each verb one write through the door in `brain_index::records`. `clears` closes each node whose answer is posted: the daemon runs it on the tick that posts held room posts, on a thread of its own, and gives it the rooms to read. A node added with what it closes on (`adapter_kind`, `adapter_ref`) is closed only by `asks::settle`, with the answer a program just gave: `applier` refuses every other change that would leave it `done`, an undo's too, so a new verb needs no check of its own. `asks::due` says which to ask about, and `record_asked` writes when and what went wrong past the door, as no change to the node. This crate never runs a program or knows which answers. The daemon makes its tables, and `brain work` and the `work` tool are the doors to them.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-work`
