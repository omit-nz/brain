# What macOS and Windows must run

Measured on 2026-12-24. On a pull request the macOS job drops from 25.0 to 15.1 minutes and the Windows job from 20.8 to 13.6. A merge queue run does the same work as before.

## The change

On a pull request, macOS and Windows run the whole default pass, then only the tests the `team-sync` feature adds: `-E "test(#sync*)"`. Linux and the merge queue run both passes whole. A push to main leaves out both in each job the merge queue's run of that commit already passed, and runs both whole in any other (`queue-reuse.md`). No job is skipped and no required check changes its name.

The team sync pass repeats the `brain` crate. On each system it has 5 tests the default pass does not, about 0.1 s in all, and between 1,500 (Windows) and 1,882 (macOS) that have just run there. The shipped build has the feature off.

## Minutes

Measured in a temporary workflow with ci.yml's steps. Each job ran the default pass, then the team sync pass cut and whole on the same runner, so before and after differ in nothing else.

| | macos-15 | windows-2025 | ubuntu-24.04 |
|---|---|---|---|
| default pass | 752 s | 627 s | 566 s |
| build of the team sync pass, in both | 36 s | 37 s | 26 s |
| team sync pass, whole (before) | 595 s, 1,887 tests | 433 s, 1,505 tests | 451 s, 1,823 tests |
| team sync pass, its own tests (after) | 1 s, 5 tests | 1 s, 5 tests | 1 s, 5 tests |
| job, before | 25.0 min | 20.8 min | whole pass kept |
| job, after | 15.1 min | 13.6 min | whole pass kept |
| saved on a pull request run | 9.9 min | 7.2 min | 0 |
| saved on a merge queue run | 0 | 0 | 0 |

Runs: [macOS and Windows](https://github.com/omit-nz/brain/actions/runs/51685145818), with main merged in, and [Linux](https://github.com/omit-nz/brain/actions/runs/50933355012), second attempt, before that merge. One sample each. The job times are the job's own less the extra pass and the step that listed test names; they leave out the package build and install macOS now does in ci.yml, and the Windows runtime check, which cost the same before and after. The Windows runner was one of the faster ones: past runs spent up to 13.1 minutes in this pass.

On all three systems the list of tests the cut leaves out is, name for name, the `brain` crate's list in the default pass.

### Across past runs

Before, median of the 30 newest green first attempt pull request runs with all three systems, and 26 merge queue runs:

| | pull request | merge queue |
|---|---|---|
| macos-15 job | 23.9 | 21.6 |
| of it, team sync pass | 10.2 | 9.5 |
| windows-2025 job | 21.6 | 23.7 |
| of it, team sync pass | 8.3 | 7.9 |
| ubuntu-24.04 job | 16.5 | 15.9 |

What the cut would have made of those same pull request runs, an estimate that leaves 1 minute for the build and the 5 tests:

| Pull request | before | after |
|---|---|---|
| longest test job | 24.6 | 17.6 |
| push to verdict, runner waits included | 39.9 | 34.6 |

A merge queue run could still gain a shorter wait for a runner, which is not measured.

Example runs: [50907423035](https://github.com/omit-nz/brain/actions/runs/50907423035), [50907678973](https://github.com/omit-nz/brain/actions/runs/50907678973), [50909655818](https://github.com/omit-nz/brain/actions/runs/50909655818).

## Why no deeper cut

- Test time is in tests that start processes and write files. `brain::it` is 1,500 of 1,821 test seconds on macOS, and `brain::it` with `brain-index::it` is 2,964 of 3,215 on Windows. The crates with no platform code hold 1 to 2 percent.
- No platform `cfg` does not mean a test cannot differ. `brain-hours` has none, and its tests appear 12 times among failures on Windows with Linux green.
- 91 pull request runs in the history read (since 2026-11-24, last attempts and earlier ones) failed on macOS or Windows with Linux green. In 72 the default pass or a step before it failed, so that pass stays whole.

## Risk

- In 18 of those 91, only the team sync pass failed, on a test the default pass had just passed. They are intermittent faults met on a second try, not faults shown to come from the feature. At least one is real: `a_second_daemon_waits_for_the_first`, SQLite error 1546 on Windows, which has failed in the default pass too. A pull request now gets one try at such a fault, and the queue may be the first to show it.
- One more failed on a test of the feature itself, which the filter still runs.
- Once the unmerged team sync work lands, the feature changes the daemon, hooks and MCP server. A fault only in that build, only on macOS or Windows, in a test outside the modules whose names start with `sync`, would show first in the queue. The rule below refuses that work's gates outside `sync` modules on purpose, in the daemon, hooks and MCP server too, so it cannot land without a new look at this filter.

## Tests

- `scripts/ci-queue.test.sh` holds the exact line. It was red before the change, and refuses the faults planted on that line and on both test steps. Each of the two carries one condition, that the queue has not already passed this job on the same commit. The faults are any other condition or none, a line that goes on with the command, or a nextest variable that picks another profile or lets a run of no tests pass.
- `every_team_sync_test_is_named_sync` in `brain-repo-rules` lets the code of `crates/brain` ask for the feature only inside a top module whose name starts with `sync`, and in the one shape that declares such a module in `src/main.rs` and `tests/it/main.rs`: `#[cfg(feature = "team-sync")]`, at most one `#[allow(dead_code)]`, then `mod sync...;`. Any other line of code that asks for it is refused with its path and line, and so are a `sync` module in `src/main.rs` with no gate and a target that requires the feature. The rule catches the plain gate only, and deliberate ways around it are not covered. One is a new target in `Cargo.toml` whose `path` is a `sync` file: its tests have no `sync` module in their names, so the filter passes them over. The merge queue runs every test, so one the rule misses still runs there.

## Vision

Principle 4: a feature is complete and proven end to end before it is sped up. This speeds up the checks, not a feature, so it serves no principle directly and bends none. Every test still runs on every system in the merge queue, so what a feature is proven by stays the same. A person has nothing new to do.

## Limits

- It asks for no extra macOS or Windows job.
- Under 15 minutes is not reached by this alone: the Linux job is 16.5, and Windows varied from 20 to 35 between runners before the cut. After it there is the one Windows sample above, 13.6.
- Waits for a macOS runner (median 10 minutes on these pull request runs) can be eased by asking for fewer minutes, not removed without buying machines.
- `speed/team-sync` works on the same step, so the two need merging by hand.
