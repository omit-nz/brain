# Tests guard: report, second round

## First part: the daemon head on its own

`db42dbffc9431651a4fb50d2a5534169f3f53f1b`, the head of `fix/one-daemon-one-home`, checked as it stands and not pushed to. **Everything I ran passes. No test fails, so none is off the list of 29 in `tests-guard-1.md`.** The 29 pass here too: this session may reach huggingface.co, so the embedding model was there.

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass.
- macOS target: clippy with `-D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform`, tests included: passes. C objects were stand-ins and nothing was linked.
- Windows target: the same for `x86_64-pc-windows-gnu` with a real C compiler: passes. CI builds `x86_64-pc-windows-msvc`, which I did not try.
- `cargo nextest run --workspace --locked --no-fail-fast`, as a user who is not root, with the ONNX Runtime and the embedding model the repository's own scripts fetch: 3911 run, 3911 passed, 15 skipped. The repository rules are among them.
- Stand-in run of the macOS tests on Linux: in a throwaway copy, never committed, the macOS conditions in `brain-platform`'s `service.rs` and in `service.rs`, `mcp.rs` and `setup_window.rs` of brain's tests were switched to Unix, and `nix` made a dependency on Unix. All of `service::`, `setup::`, `setup_window::`, `mcp::` and `throwaway::` (this head has none of the last), and every test in `brain::it` with "yes" or "updating" in its name: 318 run, 318 passed.

Not run on this head: anything on macOS or Windows, the `team-sync` feature, the script tests, the doc tests and the desktop screen tests.

## Second part: `guard-tests-throwaway-home`

- Head: `ce4fd71ac2b748f304fb96126764482d80ccac13`, pushed as a fast forward from `a1244857011657b3ce98cd1d39a351b3ac2849d0`. No pull request opened.
- Two commits: the merge of `db42dbffc9431651a4fb50d2a5534169f3f53f1b` (`a812038c`, no conflict) and the points.
- `git diff --shortstat db42dbff HEAD`: `28 files changed, 812 insertions(+), 167 deletions(-)`

**It no longer merges with main on its own.** main is at `3b1feb1ec88bdfc81ff88c5a5633b1e57e1837aa`, and its `f14c65fa` changed `assert_isolated_dir` in `scripts/perf-bench.py` and that function's test in `scripts/perf-bench.test.py`. This branch takes both out. The branch's side is right in both conflicts: drop the function, and keep `test_isolation_refuses_anything_outside_the_temporary_folder`. I did not do this, because it was not asked. The daemon head merges with main without a conflict.

### The points

1. **Done.** `user_database_home` gives `None` on Windows. The source of `directories` bears the point out: `BaseDirs` is nothing as soon as one of the profile's folders is missing. It is the daemon branch that gives `None` there; main has no such function yet. In the test, the account's home folder, the folder above it and a brain in it are now under `cfg(unix)`. The root of a disk and a folder that is not there stay for every system. The code says it in `service.rs` and in `throwaway.rs`, and so does the PR text. That the test goes green on Windows is not shown: it was only linted for Windows.
2. **Done.** `upgrade-check.sh` uses `mktemp -d "${TMPDIR:-/tmp}/brain-upgrade.XXXXXX"`. It is the only shell script that goes through `throwaway.py`; the others are Python and make their folders with `tempfile`, as `throwaway.py` does, so nothing else needed it. `upgrade-check.test.sh` has a new case with a stand-in `mktemp` that ignores `TMPDIR` as macOS's does. It fails on the old script with the refusal you describe and passes on the new one.
3. **Done.** The test now follows links in the part of the path that is there, and takes the rest by name. `.learning-loop` itself is followed too, in case it is a link. With a home that is a link and a models folder in it that is not made, the old test passes and the new one fails, naming the folder. With a models folder elsewhere both pass. It is not the guard's function: a link that leads nowhere is taken by name here and refused there.
4. **Done.** The line now begins "No test and no live check starts brain in your own home folder."
5. **Done**, (a) to (d), in the text below. Each is true of the code. I also brought "What has run" up to date.

### Checks, on `ce4fd71a`

**No test fails.**

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass. Clippy also passed in the pre-commit hook.
- macOS target and Windows target, on `brain` and `brain-platform` with their tests, in the same way as in the first part: pass.
- `cargo nextest run --workspace --locked --no-fail-fast`, as a user who is not root: 3921 run, 3921 passed, 15 skipped. The repository rules are among them.
- Every step of CI's `scripts` job, shellcheck among them, `semver.test.sh`, and `slips-replay.test.py` with the built brain: pass.
- Stand-in run of the macOS tests, with the same switch and the same choice of tests as in the first part: 326 run, 326 passed.

Not run: anything on macOS or Windows, so neither point 1 nor point 2 has been seen on the system it is for; the `team-sync` feature; the doc tests; the desktop screen tests; clippy for wasm; the PowerShell tests; `sign-macos.test.sh`; `upgrade-check.sh`, `push-wake.py` and `perf-bench.py` with real brains; and the branch merged with today's main.

### PR text

Title: `test: start every throwaway brain inside the temporary folder or not at all`

#### What changed and why

A test or a live check script could start brain in the real home, store or client config of whoever ran it, when one variable was missing or wrong. Now such a brain refuses to start.

The harness names one folder, the system's temporary folder. brain refuses unless its home folder, data, config, and Codex's and Claude Code's folders when they are named, are all strictly inside it, with links followed. The temporary folder is refused when it is the root of a disk. On macOS and Linux it is also refused when it is or holds the account's own home folder. brain does not make this one check on Windows, which does not name that folder under the made-up profile a test sets. Under nextest, a brain a test starts past the harness is refused too.

- `confined` in `crates/brain/tests/it/main.rs` does this for the tests, and `brain_platform::throwaway` checks it, in a debug build only.
- `scripts/throwaway.py` does the same for the live checks, before brain starts, because they may start a released brain. `eval-search.py`, `perf-bench.py`, `push-wake.py`, `room-wake.py`, `slips-replay.py` and `upgrade-check.sh` go through it.
- `push-wake.py` runs its Claude Code sessions in a home folder of their own, so it needs `CLAUDE_CODE_OAUTH_TOKEN` and refuses to start without it.
- `slips-replay.py` refuses a `--rooms` or `--data` folder outside the temporary folder, so it reads copies of them. It does not check where `--cases` or `--binary` is.
- `upgrade-check.sh` makes its folder in `TMPDIR` on macOS too.
- `install.test.ps1` refuses to run outside CI, because it edits the user's PATH.
- Models that a test loads in its own process go to `target/`, not to the home folder.
- `nix`, already in the lockfile, is now a dependency of `brain-platform` on every Unix, to ask the user database for the account's home folder.

This builds on `fix/one-daemon-one-home`, which must merge first. There, only a brain in the account's own home folder may change the daemon, and this guard never lets a test run in that folder.

#### What a person sees

Nothing. A release never asks any of this, and a developer's own `cargo run` is not refused.

Somebody who works on brain sees a refusal that names the variable to set. They now copy the rooms and data folders into the temporary folder for `slips-replay.py`, and set a token for `push-wake.py`.

#### What has run

On Linux: format, clippy, the repository rules, every script test and the whole workspace, all passing. Only `brain` and `brain-platform`, with their tests, were linted for macOS and Windows. The macOS tests of the daemon and of setup passed on Linux, in a throwaway copy with the macOS conditions switched.

#### What is open

- Nothing has run on a Mac or on Windows, and CI has not run on this branch.
- The guard does not look at the notes folder. A test or a live check that names a real one is not refused.
- If somebody's `HOME` is not their account's own and lies inside the temporary folder, the guard takes it for a throwaway one.
- `perf-bench.py` used to take `/tmp` as well as the system's temporary folder. On a Mac those differ, and `/tmp` is now refused there.
- A released brain started by a live check can still open a window or an app: only a debug build reads the variables that stop it.
- `push-wake.py` has not been run with real sessions since it changed.

#### Vision

Serves principle 5, local first: no test or live check writes to the store or the client config of the person who runs it. Also principle 2, never in the way: a test cannot take or stop their daemon. It bends none, and a person has nothing new to do themselves.

#### Personal details

None in the title, the body, the commits or the files.
