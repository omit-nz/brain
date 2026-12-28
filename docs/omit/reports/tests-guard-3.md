# Tests guard: report, third round

**main is merged, everything I ran passes, and the pull request can be opened.** Nothing has run on a Mac or on Windows.

- Head: `2132533045464b911640b59ee9b3b7a6fe91ada7`, one merge commit, pushed as a fast forward from `ce4fd71ac2b748f304fb96126764482d80ccac13`. No pull request opened.
- main merged: `3d1969493f57ffd1bbc8a8cb72189e3275fd2263`. It holds `cddf0bd7087ce1b1d606e50c430cdfa92a765179` (#478). It was still the head of main when I pushed.
- `git diff --shortstat origin/main HEAD`: `28 files changed, 812 insertions(+), 164 deletions(-)`

## 1. The conflicts

The five you named, and no other.

- `crates/brain-platform/CONTEXT.md`: the paragraph on `throwaway::check` and main's two on secrets and on the hidden line are all there.
- `crates/brain-platform/Cargo.toml`: main's `keychain` store with its comment, and main's `termios` for `rustix`. `nix` is there once, under every Unix as this branch needs it, so main's macOS line for it is gone. The words above it were the same on both sides.
- `crates/brain/src/main.rs`: the guard first, then main's newer comment on what is taken before a model loads.
- `scripts/perf-bench.py`: `assert_isolated_dir` is out.
- `scripts/perf-bench.test.py`: this branch's `test_isolation_refuses_anything_outside_the_temporary_folder` stays, and main's test of the dropped function is out.

Where both held the daemon fix, main's words stand. In `service.rs` the branch now differs from main only in `user_database_home`.

## 2. What merged without a conflict

**Nothing was wrong together, so the merge commit is the only change.**

**Starts of brain that main gained.** All of them already go through the harness; none had to be brought in.

- New test files in `crates/brain/tests/it`: `money.rs`, `names.rs`, `no_ai_door.rs` and `remote.rs`. They start brain by `Home::command`, `Home::brain`, `Home::run` or `Mcp`, which all end in `confined`.
- Test files main changed there: `clients`, `due`, `gaps`, `hook`, `listen`, `mcp`, `meetings`, `provider_import`, `room_guard`, `room_watch`, `service`, `setup_window`, `tutorial`, `vault`, `work_cmd`, `work_open`. The same way. In `room_watch`, a shell starts brain and is given `confined`'s variables one by one, the guard's among them.
- No test clears the whole environment, which would hide the guard's variable and nextest's both.
- `brain-money`, `brain-names` and `brain-relay`, whose tests are new, start no brain.
- Live checks: `eval-search.py` and `miss-e2e.py` now need `--vault`. Both start brain through `eval-search.py`'s `home`, which uses `throwaway.py`. main's new scripts (`fetch-gitleaks.sh`, `gitleaks.sh`, `hide-link-spam.py`, `queue-proved.sh`) start no brain.
- Workflow steps: the Linux tests now run from an archive in three shards, and `slips-replay.test.py` runs on a brain built for it. I ran an archive the way a shard does, for the guard's tests, `names::` and the test that keeps models out of the home folder: 37 run, 37 passed. So `.cargo/config.toml` still reaches a shard.

Two workflow steps start brain with no harness. Both are older than this branch and I left them: the CI step that installs `brain.pkg` in the runner's own home on purpose, and `release-verify` in `release.yml`.

**Folders outside the temporary folder.** None that a brain is started in. `names.rs` starts one with `BRAIN_HOME=relative`, which the guard leaves for brain to refuse, and the test passes. The folder in `target/` that `brain-platform`'s tests use holds no brain.

**main's newer repository rules.** All pass against this branch's files. `ARCHITECTURE.md` is 8585 bytes, the same file as main's.

## 3. The guard can fail

In a scratch copy I made `brain_platform::throwaway::check` answer yes to everything. Of the 8 tests in `throwaway::`, 6 went red:

- `a_test_brain_outside_the_temporary_folder_is_refused`
- `a_store_the_xdg_folders_put_outside_is_refused`
- `a_test_hook_outside_the_temporary_folder_is_refused`
- `a_brain_a_test_starts_without_the_harness_is_refused`
- `a_folder_that_holds_the_accounts_home_is_no_temporary_folder`
- `a_path_that_leads_out_of_the_temporary_folder_is_refused`

The other two do not test a refusal: `a_throwaway_run_passes` and `a_confined_brain_is_told_the_temporary_folder`. With the check put back, all 8 passed.

## Checks

**No test fails.** All ran on the merged tree, as a user who is not root, with the embedding model and the ONNX Runtime from the repository's scripts.

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, and again in the pre-commit hook on the merge. The commit-msg hook passed too.
- `cargo nextest run --workspace --locked --no-fail-fast`: 4832 run, 4832 passed, 15 skipped. The repository rules are among them.
- macOS target: clippy with `-D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform`, tests included: passes. C objects were stand-ins and nothing was linked.
- Windows target: the same for `x86_64-pc-windows-gnu` with a real C compiler: passes. CI builds `x86_64-pc-windows-msvc`, which I did not try.
- Stand-in run of the macOS tests on Linux, in a throwaway copy: the macOS conditions in `brain-platform`'s `service.rs` and in `service.rs`, `mcp.rs` and `setup_window.rs` of brain's tests switched to Unix. All of `service::`, `setup::`, `setup_window::`, `mcp::` and `throwaway::`, and every test in `brain::it` with "yes" or "updating" in its name: 354 run, 354 passed.
- Every step of CI's `scripts` job, shellcheck among them, with `semver.test.sh`, and `slips-replay.test.py` with the built brain: pass.
- `no-dashes.sh`, and a search of the whole diff against main for either dash: none.
- With `team-sync`: clippy on the workspace, then the tests named `sync` and the guard's own: 13 run, 13 passed.
- Doc tests (there are none to run), clippy for `brain-usage` on wasm, gitleaks over the branch's commits, and `semver.sh pr` with the title below: pass.

Not run:

- anything on macOS or Windows
- the full suite with `team-sync`
- the desktop screen tests under Xvfb and GNOME
- `install.test.ps1`, the new CI step before it, and the other PowerShell test
- `sign-macos.test.sh`
- `upgrade-check.sh`, `push-wake.py`, `room-wake.py`, `perf-bench.py` and `eval-search.py` with real brains

## PR text

Title: `test: start every throwaway brain inside the temporary folder or not at all`

### What changed and why

A test or a live check script could start brain in the real home, store or client config of whoever ran it, when one variable was missing or wrong. Now such a brain refuses to start.

The harness names one folder, the system's temporary folder. brain refuses unless its home folder, data, config, and Codex's and Claude Code's folders when they are named, are all strictly inside it, with links followed. The temporary folder is refused when it is the root of a disk. On macOS and Linux it is also refused when it is or holds the account's own home folder. brain does not make this one check on Windows, which does not name that folder under the made-up profile a test sets. Under nextest, a brain a test starts past the harness is refused too.

- `confined` in `crates/brain/tests/it/main.rs` does this for the tests, and `brain_platform::throwaway` checks it, in a debug build only.
- `scripts/throwaway.py` does the same for the live checks, before brain starts, because they may start a released brain. `eval-search.py` (and `miss-e2e.py` through it), `perf-bench.py`, `push-wake.py`, `room-wake.py`, `slips-replay.py` and `upgrade-check.sh` go through it. It takes the place of `assert_isolated_dir` in `perf-bench.py`.
- `push-wake.py` runs its Claude Code sessions in a home folder of their own, so it needs `CLAUDE_CODE_OAUTH_TOKEN` and refuses to start without it.
- `slips-replay.py` refuses a `--rooms` or `--data` folder outside the temporary folder, so it reads copies of them. It does not check where `--cases` or `--binary` is.
- `upgrade-check.sh` makes its folder in `TMPDIR` on macOS too.
- `install.test.ps1` refuses to run outside CI, because it edits the user's PATH.
- Models that a test loads in its own process go to `target/`, not to the home folder.
- `nix`, which `brain-platform` had on macOS alone, is now its dependency on every Unix, to ask the user database for the account's home folder. The lockfile does not change.

This builds on #478, where only a brain in the account's own home folder may change the daemon. This guard never lets a test run in that folder.

### What a person sees

Nothing. A release never asks any of this, and a developer's own `cargo run` is not refused.

Somebody who works on brain sees a refusal that names the variable to set. They now copy the rooms and data folders into the temporary folder for `slips-replay.py`, and set a token for `push-wake.py`.

### What has run

On Linux: format, clippy, the repository rules, every script test and the whole workspace (4832 tests), all passing. With the check taken out of `brain_platform::throwaway`, 6 of the guard's 8 tests fail. Only `brain` and `brain-platform`, with their tests, were linted for macOS and Windows. The macOS tests of the daemon and of setup passed on Linux, in a throwaway copy with the macOS conditions switched.

### What is open

- Nothing had run on a Mac or on Windows when this was opened.
- The guard does not look at the notes folder. A test or a live check that names a real one is not refused.
- If somebody's `HOME` is not their account's own and lies inside the temporary folder, the guard takes it for a throwaway one.
- `perf-bench.py` used to take `/tmp` as well as the system's temporary folder. On a Mac those differ, and `/tmp` is now refused there.
- A released brain started by a live check can still open a window or an app: only a debug build reads the variables that stop it.
- `push-wake.py` has not been run with real sessions since it changed.

### Vision

Vision: serves principle 5, local first: no test or live check writes to the store or the client config of the person who runs it. Also principle 2, never in the way: a test cannot take or stop their daemon. It bends none, and a person has nothing new to do themselves.

### Personal details

None in the title, the body, the commits or the files.
