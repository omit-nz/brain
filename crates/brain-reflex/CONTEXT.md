# brain-reflex

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`, `brain-platform`.

## Process

Its rules are its line in ARCHITECTURE.md; nothing more is written yet.

@../../processes/databases.md

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-reflex`
