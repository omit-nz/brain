# The Mac job runs six tests at once: report

Date: 2 Jan 2027 (UTC). Branch: `ci/mac-six-tests`, one commit, `b2047346`, on main at `940256da`. No pull request is open.

**Result: done and pushed.** The patch alone broke `scripts/ci-queue.test.sh`, so the commit has one line more than the patch.

## The line that was added

`ci-queue.test.sh` lists every step of the test job that has a condition, and refuses one it does not know. With the patch alone it failed:

```
a test step does not carry its own condition (< expected, > found):
9a10
> matrix.os == 'macos-15' => name: Six tests at once
```

The commit adds that row to the list. The check is as strict as before, and now holds the new step's condition too.

## Checks

| Check | Result |
| --- | --- |
| New test, `ci.yml` as on main | Failed, as it must (output below) |
| `cargo nextest run -p brain-repo-rules --locked` | 201 passed, 1 skipped (marked ignored) |
| `cargo fmt --all --check` | Passed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, and again in the commit hook |
| `bash scripts/ci-queue.test.sh` | Passed |
| `sh scripts/mac-second-try.test.sh` | Passed |

`sh scripts/ci-queue.test.sh`, as the task wrote it, cannot run where `sh` is dash: it stops at line 4, `set: Illegal option -o pipefail`. The script is a bash script and CI runs it with `bash`, so it was run that way.

All of this ran on Linux. The changed job itself has not run on a Mac: a push to this branch starts no CI.

## Red on old

```
FAIL [   0.006s] (1/1) brain-repo-rules::rules the_mac_tests_run_six_at_once
thread 'the_mac_tests_run_six_at_once' (23008) panicked at crates/brain-repo-rules/tests/rules.rs:1674:5:
assertion `left == right` failed
left: Err("no step gives the Mac six tests at once")
right: Ok(())
Summary [   0.007s] 1 test run: 0 passed, 1 failed, 201 skipped
error: test run failed
```

## Both Mac jobs reach the step

`ci.yml` was read with a YAML parser. `mac-first` and `mac-second` each hold the same 37 steps as `test`, by the anchor. The new step is the 15th, and the two test passes are the 20th and the 27th. Both jobs run on `macos-15` alone, so the condition is true in both. It is false for Linux and Windows.

## nextest 0.9.152 reads the variable

- Its source names it on the `--test-threads` option: `src/dispatch/core/run.rs:150`, `env = "NEXTEST_TEST_THREADS"`.
- Tried with 0.9.152 on twelve tests that each sleep one second: 12.1 seconds with the variable at 1, 2.0 seconds at 6.

## The times

Both test passes together, from nextest's own summaries:

| Run | Tests at once | Minutes | Result |
| --- | --- | --- | --- |
| 53249909208, run 1 | 6 | 22.5 | All passed |
| 53249909208, run 2 | 6 | 19.7 | All passed |
| Last five merge queue runs | 3 | 30.9 to 34.8, mean 33.2 | All passed |

The mean at six is 21.1, as the task says. The trial has no run at three, so the 32.4 in the commit message is the task's number and not from that run. It fits the merge queue's runs. The comment in `ci.yml` names only the trial run beside both numbers.

## One test to watch

`brain-names find::tests::a_post_near_the_cap_is_quick_against_many_lists` fails if it takes 30 seconds.

| Tests at once | Seconds |
| --- | --- |
| 3 (run 53233132201) | 11.4 |
| 6 | 12.0 and 20.7 |
| 9 | 34.7 in run 1, which failed |

It passed both times at six, but two runs are few, and a slow runner could push it over. If it fails in the queue, look at this first. The other 9-thread failure was `brain::it record::a_pass_with_a_bad_mark_still_indexes_and_says_so`, in the team sync pass; it passed in every run at six.
