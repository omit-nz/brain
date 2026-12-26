# brain-relay

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-wire`.

## Process

`brain-relay`: the relay of team sync: it checks a signed request against a log's access list and stores what it is given, which is only ciphertext it cannot read. It depends on `brain-wire` and on no cipher, and the logic is a native library over a `Sql` it is handed, so it is tested without a Worker. A call that writes makes several writes, so its caller runs it in one transaction and rolls that back on an error; a Cloudflare Worker shell, compiled for `target_arch = "wasm32"` alone, is planned around it. Commits, reads, blobs, removals and receipts are written; `front::admit`, joining (`join.rs`) and `recovery.rs` are `todo!`, and their routes are refused. Only its tests call it; team sync is planned.

## Outputs

Its public API in `src/lib.rs`, for the Worker shell planned around it.

## Check

`scripts/test.sh -p brain-relay`
