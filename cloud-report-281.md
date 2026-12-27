# PR #281: main merged in, built and tested on Linux

Branch `cloud/281`: `worktree-screen-t2a-login` at 725af06 with `main` at 3fa88b4 merged in.

**Builds, lints and passes on Linux wherever no model is needed. Not yet fully green: 85 tests need the models, which could not be fetched, and CI has not run on this branch.** The try on a real Linux desktop stays open.

## What changed beside the merge

- `crates/brain/src/daemon.rs`: both sides' imports kept.
- `crates/brain-repo-rules/tests/rules.rs`: both sides' variables kept in `confined_isolates_external_binaries`.
- `ARCHITECTURE.md` came out of the merge at 9,202 bytes, over main's limit of 9,000. The detail of the login items moved to `crates/brain-platform/CONTEXT.md`, and a summary stays. No statement was dropped.

No product code changed beyond the merge itself.

## Run on Linux (x86_64)

- `cargo fmt --check`, and clippy with `-D warnings`, with and without `team-sync`: clean.
- Default build, whole workspace: 4,740 run, 4,631 passed, 109 failed. Of the 109:
  - 22 pass once file permissions apply. The run was as root, which ignores them; the rerun dropped that power. They include `a_start_over_an_item_that_cannot_be_read_leaves_it`, from this PR.
  - 85 fail on plain `main` too, in the same place and way of running. See "Not run".
  - 2 are the size check on `ARCHITECTURE.md`, which pass since the fix above, as do all 160 `brain-repo-rules` tests.
- `team-sync` build of `brain`: 2,371 run, 2,341 passed, 30 failed, all 30 among the 85.
- Screen tests: 19 of 19 under Xvfb, 19 of 19 under headless GNOME. GNOME needs a system bus: without one, two fail, on `main` as well.
- Doc tests, the slips replay, the fuzz targets' check, the TLS check and shellcheck: pass.
- The `scripts` job's tests: 22 of the 24 run pass, `push-wake.test.py` among them. `fetch-models.test.sh` and `fetch-ort.test.sh` fail because `rm` is wrapped on this machine; both are the same as on `main`.

## Not run

- **The 85 tests that need a model** (search, reranking, past sessions, gaps). The model host is refused here, so the build used placeholder files, not committed, for the reranker compiled in. These tests still have to pass in CI.
- **CI.** A dispatch of `ci.yml` on this branch was refused: "Workflow does not have 'workflow_dispatch' trigger". It runs on pull requests, the merge queue and pushes to main only. The workflow was left as it is.
- **macOS and Windows**: nothing was built or tested on either.
- The `wasm` job, `verify-mcpb.test.sh`, `semver.sh` on the pull request's title, and the gitleaks scan.

## Open

- A try on a real Linux desktop with a systemd user session: `brain start`, kill the daemon and see it come back, `brain stop`. Every systemd test uses a stub.
