# brain-relay

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-wire`.

## Process

`brain-relay`: the relay of team sync: it checks a signed request against a log's access list and stores what it is given, which is only ciphertext it cannot read. It depends on `brain-wire` and on no cipher, and the logic is a native library over a `Sql` it is handed, so it is tested without a Worker; a Cloudflare Worker shell is planned around it, in a crate of its own: a `cdylib` that `brain` links would be compiled again on each switch between `-p` and `--workspace`. The interfaces are frozen and their bodies are not written; nothing calls it yet; team sync is planned.

## Outputs

Its public API in `src/lib.rs`, for the Worker shell planned around it.

## Check

`scripts/test.sh -p brain-relay`
