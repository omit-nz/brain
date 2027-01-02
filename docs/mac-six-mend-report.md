# Six tests at once on the Mac, mended: report

Date: 2 Jan 2027 (UTC). Branch: `ci/mac-six-tests`, new commit `55d1c16b` on `b2047346`. No pull request is open.

**Result: all four changes are made and pushed, and every check asked for passed.** All of it ran on Linux. The Mac jobs themselves have not run with this commit: a push to this branch starts no CI.

## What changed

1. `.config/nextest.toml`: `a_post_near_the_cap_is_quick_against_many_lists` takes every test thread, so nothing runs beside it. Its 30 second limit is the same. `cargo nextest list` with the new filter gives that one test and no other.
2. `crates/brain/tests/it/record.rs`: the bad mark test waits for the daemon's line with `until`, then asserts the count is exactly 1.
3. `crates/brain-repo-rules/tests/rules.rs`: the rule reads the parsed YAML, for `mac-first` and `mac-second`.
4. The wording of the rule's doc comment and of the `ci.yml` comment.

## The race in the bad mark test

It is real, and it is the cause.

- `Index::reindex` finds the bad mark at its start and saves the index before it returns (`crates/brain-index/src/reindex.rs`).
- The daemon prints the line only after that call has returned (`crates/brain/src/daemon.rs`, at `r.mark_problem != mark_said`).
- So `brain search` can find the edit before the line is printed.

Shown by holding the daemon for 2 seconds just before it prints the line (not committed):

| Test | Daemon | Result |
| --- | --- | --- |
| Old | Held 2 s | Failed: left 0, right 1, as on the Mac |
| New | Held 2 s | Passed in 2.3 s |
| New | As it is | Passed in 0.3 s |

## The rule, and how each part is proven

For each Mac job and each system in its matrix, the rule asks for a step that is exactly `echo "NEXTEST_TEST_THREADS=6" >>"$GITHUB_ENV"`, whose condition is about `matrix.os` alone and holds there. That step must come before every step that runs `cargo nextest run` without `--no-run`. No such step may carry `--test-threads`, `--jobs` or `-j`, or set the variable in its `env`.

Each planted fault is checked against its exact message. Each check was then taken out of the rule in turn, and the test failed each time, on the fault named here:

| Check taken out | Fault then missed |
| --- | --- |
| The step must be there | The step removed |
| The value must be 6 | 6 changed to 3 |
| The step comes before the tests | The step moved after the first test pass |
| The condition is read | A condition that may not hold |
| A condition on anything but `matrix.os` is refused | A condition that may not hold |
| The job's own matrix is read | `mac-first` on `macos-26` |
| `mac-second` is read too | `mac-second` on `macos-26` |
| Any number flag is refused | `--test-threads` on the team sync pass |
| `--test-threads` is refused | `--test-threads` on the team sync pass |
| `-j` is refused | `-j3` on the first pass |
| The variable in `env` is refused | `NEXTEST_TEST_THREADS: 3` on the first pass |

The test stops at the first fault missed, so the fault "`mac-second` given its own steps without the step" is never the one named above. It is in the test, and expects the exact message for `mac-second`, which only the "step must be there" check gives.

What the rule does not see: a script that sets the variable inline (`NEXTEST_TEST_THREADS=3 cargo nextest run`), a later step that writes another value to `GITHUB_ENV`, and a pass run through another script. None of these is in `ci.yml` today. `--jobs` is refused but has no planted fault of its own.

## The numbers in the comment

Read from nextest's own summaries in the logs, both passes together, with no build time:

| Run | Tests at once | Minutes |
| --- | --- | --- |
| 53249909208, first job | 6 | 22.5 |
| 53249909208, second job | 6 | 19.7 |
| Six merge queue runs before it | 3 | 33.1, 33.5, 33.7, 30.9, 34.8, 28.3: mean 32.4 |

The comment says 32, as asked. Windows ended after the Mac in 5 of the last 12 merge queue runs that passed, so the Mac is not always the longest.

Run 53249909208 is marked failed as a whole. Its two jobs at six passed every test. One job at nine failed, on the two tests mended here.

## Checks

| Check | Result |
| --- | --- |
| `cargo nextest run -p brain-repo-rules --locked` | 201 passed, 1 skipped (marked ignored) |
| `cargo nextest run -p brain-names --locked` | 182 passed |
| The record test | Passed |
| `cargo fmt --all --check` | Passed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, and again in the commit hook |
| The same with `--features team-sync` | Passed |
| `bash scripts/ci-queue.test.sh` | Passed |

Not run: the full workspace tests, and the record test with `--features team-sync`, which is how it failed on the Mac.
