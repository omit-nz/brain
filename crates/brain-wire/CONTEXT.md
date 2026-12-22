# brain-wire

## Inputs

No other brain crate.

## Process

`brain-wire`: what a computer and the team sync relay both check and neither decrypts: the entries of a signed log, signed requests, tickets, request and reply bodies and the one byte encoding of each. No cipher, clock or randomness, so the relay builds it for wasm. `brain-sync` and `brain-relay` build on it, as does `brain` with `--features team-sync`; no release of brain builds that feature, and team sync is planned.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-wire`
