# Second mend of the login keychain test guard

Done. One commit, `bf1f12aec5952dbe787ca174cbc9653a9608bcca`, is pushed to `fix/keychain-tests-ci-only` on top of `519a599d`. No pull request is open. Nothing ran on a Mac or against a Mac keychain: everything below ran on Linux.

## What changed

All in `crates/brain-platform/tests/it/secret.rs`, with one dev-dependency line (`toml.workspace = true`) and its one line in `Cargo.lock`.

1. **Release builds.** `Scratch::new` asks a pure function, `scratch_allowed(mac, debug, asked)`. On a Mac it needs a debug build and `BRAIN_TEST_SECRETS=1`. A test covers Mac or not, debug or release, and the variable absent, empty, `0`, `true` and `1`, on every system.
2. **An empty `RUNNER_ENVIRONMENT`.** In a GitHub job on a Mac it now fails as an absent one does. The case is in `the_door_opens_only_on_a_hosted_runner`, which also asserts that stderr holds the guard's own message in the failing cases, and only there. That test can fail this way only on a Mac, so the choice is also a pure function, `no_runner_named`, with a test that runs on every system. The message now reads "this GitHub job names no runner in RUNNER_ENVIRONMENT", since "has no" was wrong for an empty one.
3. **The nextest filter.** `.config/nextest.toml` is parsed. Each of the two names must be a whole term of the filter of a `[[profile.default.overrides]]` entry whose `success-output` is `final`, `immediate` or `immediate-final`. A filter that says `not test(...)` does not count.

## Checks, all passing

| Command | Result |
|---|---|
| `cargo nextest run -p brain-platform --locked` | 233 passed, 12 skipped |
| `cargo nextest run -p brain-repo-rules --locked` | 200 passed, 1 skipped |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean, and again in the pre-commit hook |
| `cargo clippy -p brain-platform --tests --locked --target aarch64-apple-darwin -- -D warnings` | clean |
| `cargo clippy -p brain-platform --tests --locked --target x86_64-pc-windows-msvc -- -D warnings` | clean |

nextest here was 0.9.155; CI pins 0.9.152.

## Each check goes red when its fix is undone

Each change was made alone, run, and put back.

| Undone | Test that failed |
|---|---|
| `scratch_allowed` no longer needs a debug build | `on_a_mac_only_a_debug_build_asked_for_files_makes_a_scratch_folder` |
| `no_runner_named` lets an empty name through | `a_github_job_on_a_mac_has_to_name_its_runner` |
| The same, with the Mac check forced to true | `the_door_opens_only_on_a_hosted_runner`, at `Some("")` |
| The guard fails with another message, Mac check forced to true | `the_door_opens_only_on_a_hosted_runner`, at `None` |
| `success-output` removed from `.config/nextest.toml` | `the_two_login_keychain_bodies_are_reached_only_through_the_door` |
| `success-output` set to `never` | the same |
| `output_is_shown` ignores `success-output` | `an_override_shows_a_skip_only_with_success_output` |

"Mac check forced to true" means `cfg!(target_os = "macos")` was replaced by `true` in a scratch edit on Linux, where there is no login keychain. With the fixes in and the check forced, the door's test passes. In a release build with the check forced and `BRAIN_TEST_SECRETS=1` set, the three ignored `*_in_files` tests stop at the guard in `Scratch::new`.

## Left to CI

- The Mac paths are linted for the Mac target, not run. CI's macOS job is their first real run.
- On Linux no permanent test fails if `Scratch::new` stops calling `scratch_allowed`, or passes it a wrong value. The forced run above showed the call works today.
