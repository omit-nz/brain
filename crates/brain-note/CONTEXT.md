# brain-note

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-platform`.

## Process

@../../processes/writer-lock.md
@../../processes/memory-trim.md
@../../processes/transcripts.md
@../../processes/rooms.md
@../../processes/sharing.md
@../../processes/vault-identity.md

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-note`
