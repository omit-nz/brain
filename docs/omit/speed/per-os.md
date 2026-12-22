# What macOS and Windows must run

Status: DRAFT. The change is on `speed/per-os`, but its after time is not measured. The Linux measuring run ([50933355012](https://github.com/omit-nz/brain/actions/runs/50933355012)) was cancelled in the default pass, together with other runs in the same half minute. No macOS or Windows measuring run was started. Every "after" below is an estimate from past runs. `.github/workflows/speed-per-os.yml` stays until the measurement is taken.

## The change

On a pull request, macOS and Windows run the whole default pass, then only the tests the `team-sync` feature adds: `-E "test(#sync*)"`. Linux, the merge queue and a push to main run both passes whole. No job is skipped and no required check changes its name.

The team sync pass repeats the `brain` crate. On each system it has 5 tests the default pass does not, about 0.1 s in all, and between 1,515 (Windows) and 1,900 (macOS) that have just run there. The shipped build has the feature off.

## Minutes

Before, median of the 30 newest green first attempt pull request runs with all three systems, and 26 merge queue runs:

| | pull request | merge queue |
|---|---|---|
| macos-15 job | 23.9 | 21.6 |
| of it, team sync pass | 10.2 | 9.5 |
| windows-2025 job | 21.6 | 23.7 |
| of it, team sync pass | 8.3 | 7.9 |
| ubuntu-24.04 job | 16.5 | 15.9 |

After, estimated, with 1 minute left for the build and the 5 tests:

| Pull request | before | after |
|---|---|---|
| longest test job | 24.6 | 17.6 |
| push to verdict, runner waits included | 39.9 | 34.6 |

About 9 macOS and 7 Windows runner minutes less for each pull request run. A merge queue run does the same work as before: 0 minutes saved, apart from any shorter wait for a runner.

Example runs: [50907423035](https://github.com/omit-nz/brain/actions/runs/50907423035), [50907678973](https://github.com/omit-nz/brain/actions/runs/50907678973), [50909655818](https://github.com/omit-nz/brain/actions/runs/50909655818).

## Why no deeper cut

- Test time is in tests that start processes and write files. `brain::it` is 1,500 of 1,821 test seconds on macOS, and `brain::it` with `brain-index::it` is 2,964 of 3,215 on Windows. The crates with no platform code hold well under 3 percent.
- No platform `cfg` does not mean a test cannot differ. `brain-hours` has none, and its tests appear 12 times among failures on Windows with Linux green.
- 91 pull request runs in the history read (since 2026-11-24, last attempts and earlier ones) failed on macOS or Windows with Linux green. In 72 the default pass or a step before it failed, so that pass stays whole.

## Risk

- In 18 of those 91, only the team sync pass failed, on a test the default pass had just passed. They are intermittent faults met on a second try, not faults shown to come from the feature. At least one is real: `a_second_daemon_waits_for_the_first`, SQLite error 1546 on Windows, which has failed in the default pass too. A pull request now gets one try at such a fault, and the queue may be the first to show it.
- One more failed on a test of the feature itself, which the filter still runs.
- Once the unmerged team sync work lands, the feature changes the daemon, hooks and MCP server. A fault only in that build, only on macOS or Windows, in a test not named `sync`, would show first in the queue.

## Tests

- `scripts/ci-queue.test.sh` holds the exact line. It was red before the change, and refuses six planted faults.
- `every_team_sync_test_is_named_sync` in `brain-repo-rules` refuses a feature-only test the filter would miss. It was red on a planted module.

## Vision

Serves principle 4: the work is proven whole before it merges, and only then made faster. Bends none. A person has nothing new to do.

## Limits

- It asks for no extra macOS or Windows job.
- Under 15 minutes is not reached by this alone: the Linux job is 16.5 and Windows varies from 20 to 35 between runners.
- Waits for a macOS runner (median 10 minutes on these pull request runs) can be eased by asking for fewer minutes, not removed without buying machines.
- `speed/team-sync` works on the same step, so the two need merging by hand.
