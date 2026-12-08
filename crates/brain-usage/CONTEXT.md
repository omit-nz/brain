# brain-usage

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-report`.

## Process

Its rules are its line in ARCHITECTURE.md; nothing more is written yet.

## Outputs

omit's usage endpoint, a Cloudflare Worker, and the library under it.

## Check

`scripts/test.sh -p brain-usage`

CI's `wasm` job in `.github/workflows/ci.yml`.
