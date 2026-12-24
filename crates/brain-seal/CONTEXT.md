# brain-seal

## Inputs

No other brain crate.

## Process

`brain-seal`: all the cryptography of team sync, in one crate that depends on no other part of brain: files, the sealed part of a log entry's payload and the links back to an earlier key sealed under an epoch key (XChaCha20-Poly1305, each with a commitment to the key), Padmé padding with a 4096 byte floor, a device seed and the keys derived from it, a key wrapped to a computer's X-Wing key (HPKE), and identity signatures that hold only if both Ed25519 and ML-DSA-65 verify. No I/O, clock or database; `DESIGN.md` writes down every byte and its vectors, and its fuzz targets are in `fuzz/`. It has not been independently audited. `brain-sync` builds on it, as does `brain` with `--features team-sync`; no release of brain builds that feature, and team sync is planned.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-seal`

CI builds the fuzz targets with `cargo check --manifest-path crates/brain-seal/fuzz/Cargo.toml`.
