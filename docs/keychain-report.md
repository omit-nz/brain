# Keychain tests report

The patch is on `fix/keychain-tests-ci-only` as one commit, `abd02ec8`, on top of `940256da` from main. All checks passed on Linux. No Mac ran the tests, so neither the skip line nor the two keychain tests have been seen running on one. No pull request was opened.

## Red on the old code

Only `every_login_keychain_test_asks_first` was added to main's `secret.rs`, with the two old test bodies kept. Run with `cargo nextest run -p brain-platform --locked -E 'test(=secret::every_login_keychain_test_asks_first)'`, exit code 100:

```text
FAIL [   0.004s] (1/1) brain-platform::it secret::every_login_keychain_test_asks_first
thread 'secret::every_login_keychain_test_asks_first' (1002) panicked at crates/brain-platform/tests/it/secret.rs:74:9:
the_mac_keychain_keeps_and_forgets_a_feed_key reaches the login keychain of whoever runs it
Summary [   0.005s] 1 test run: 0 passed, 1 failed, 238 skipped
```

## Green with the patch

`cargo nextest run -p brain-platform --locked`, exit code 0, on Linux with nextest 0.9.152, the version CI uses:

```text
PASS [   0.004s] (209/229) brain-platform::it secret::every_login_keychain_test_asks_first
PASS [   0.003s] (210/229) brain-platform::it secret::only_a_hosted_runner_reaches_the_login_keychain
Summary [  33.289s] 229 tests run: 229 passed (1 slow), 11 skipped
```

- `cargo fmt --all --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed.
- `cargo nextest run -p brain-repo-rules --locked` (not asked for): 200 passed, 1 skipped.

## Step 4: `RUNNER_ENVIRONMENT`

Confirmed from GitHub's docs. It is a default variable, and its description reads:

> The environment of the runner executing the job. Possible values are: `github-hosted` for GitHub-hosted runners provided by GitHub, and `self-hosted` for self-hosted runners configured by the repository owner.

Sources: the [variables reference](https://docs.github.com/en/actions/reference/workflows-and-actions/variables), and the [text it includes](https://github.com/github/docs/blob/main/data/reusables/actions/runner-environment-description.md) in the `github/docs` repository. The value was not printed from a live runner.

## Step 5: the macOS and Windows code

Read for errors: none found. The targets could be added, so the code was type checked too, not linked or run:

- `cargo check -p brain-platform --tests --locked --target aarch64-apple-darwin`: passed.
- `cargo clippy -p brain-platform --tests --locked --target aarch64-apple-darwin -- -D warnings`: passed.
- `cargo check -p brain-platform --tests --locked --target x86_64-pc-windows-msvc`: passed.

On Windows `keys_a_released_brain_kept_are_found` still runs everywhere, as before: the skip is for a Mac alone.
