# brain-sync

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`, `brain-note`, `brain-platform`, `brain-seal`, `brain-wire`.

## Process

`brain-sync`: the client of team sync, above `brain-index`, `brain-note`, `brain-platform`, `brain-seal` and `brain-wire`. `sync.db`, beside the index, holds what cannot be read again from anywhere else: each log's high-water head and applied cursor, the control entries, which folder a log is, a row for each synced file with its plaintext merge base (written false from the intent until the file is on disk), the person's yes to a wipe, who an owner let into a folder, the wipe in progress and the refusals that stop a log. It is a new file, so a release before it never opens it, and it is opened through `brain_index::db::open` with its own migrations namespace. A sync thread waits only through `Waiter` and reaches the network only through `Transport` and `Pushes`, so a test injects each. The interfaces are frozen. Of their bodies, `State`, `log`, `team`, the byte form of `Keys`, the finding of this computer's id in a team or folder and some of the test fakes are written; the rest are not. A pull keeps only what a computer the log lists has signed for, and reads a long log in batches, so its caller pulls again while `Pulled::more` says so. `brain` builds on it only with `--features team-sync`, which no release of brain builds; team sync is planned.

@../../processes/databases.md

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-sync`

CI lints the workspace and tests `brain` with `--features team-sync`.
