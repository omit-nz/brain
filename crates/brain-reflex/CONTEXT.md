# brain-reflex

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`, `brain-platform`. Its tests also take `brain-note` as a dev-dependency.

## Process

Its own rules are its line in ARCHITECTURE.md; nothing more of its own is written yet. The process below is shared with other crates.

@../../processes/databases.md

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-reflex`
