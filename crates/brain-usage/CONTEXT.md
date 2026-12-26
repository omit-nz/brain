# brain-usage

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-report`.

## Process

Its rules are its line in ARCHITECTURE.md, and this:

The `shell` module's `target_arch` cfg names a build target, not an operating system, so it is not platform code and the rule that keeps platform cfg in `brain-platform` does not bar it. CI's `wasm` job is the only lint and build that sees the shell.

## Outputs

omit's usage endpoint, a Cloudflare Worker, and the library under it.

## Check

`scripts/test.sh -p brain-usage`

CI's `wasm` job in `.github/workflows/ci.yml`.
