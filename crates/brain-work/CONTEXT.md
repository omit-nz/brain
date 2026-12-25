# brain-work

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`. Its tests also take `brain-platform` as a dev-dependency.

## Process

The work graph, in `brain.db` beside the notes, above `brain-index`: nodes with an owner, a date and a check that says when they are done, the edges between them, every change of state, and the answer a waiting node is closed by. The rules a node must keep are CHECKs on its table, not code. `open` reads what is open with a person, and one node with its edges and what it serves, from current rows only. It reads no clock: a caller passes the time. An adapter's own data sits in one column this crate never reads. Nothing writes or calls it yet, and no daemon makes its tables.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-work`
