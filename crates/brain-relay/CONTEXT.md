# brain-relay

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-wire`.

## Process

`brain-relay`: the relay of team sync: it checks a signed request against a log's access list and stores what it is given, which is only ciphertext it cannot read. It depends on `brain-wire` and on no cipher, and the logic is a native library over a `Sql` it is handed, so it is tested without a Worker. The caller runs every call in one transaction, a read too, and rolls that back on an error: a write is several writes, and the first call that reads an object an older relay made brings its tables up to date; a Cloudflare Worker shell, compiled for `target_arch = "wasm32"` alone, is planned around it, in a crate of its own: a `cdylib` that `brain` links would be compiled again on each switch between `-p` and `--workspace`. Commits, reads, blobs, removals and receipts are written; `front::admit`, joining (`join.rs`) and `recovery.rs` are `todo!`, and their routes are refused. Only its tests call it; team sync is planned.

## Outputs

Its public API in `src/lib.rs`, for the Worker shell planned around it.

## Check

`scripts/test.sh -p brain-relay`
