# CI speed: the second test run

## The change

The `test` job ran the workspace tests, then the whole `brain` package again with `--features team-sync`, one after the other. Now:

- `test` has a `build` dimension, `default` and `team-sync`, so each build has its own runner.
- A new `verdict` job reports the three required checks `test (macos-15)`, `test (ubuntu-24.04)` and `test (windows-2025)`. It needs `test`, runs `always()` and passes only when `needs.test.result` is `success`. A draft leaves out its macOS and Windows entries, as `test` does.
- Both builds restore one rust cache under the same key as before, and only the default build saves it. On main the default build also compiles the team sync build, so the saved cache holds both.
- `scripts/rerun-unacquired.sh` looks past a verdict that failed because a job it waits for lost its runner.

No test is removed. Two steps that ran after the team sync build now see a different binary: the Windows runtime check now checks the default `brain.exe` (the one that ships), and `slips-replay.test.py` runs against both builds instead of the team sync one alone.

## Which tests can behave differently with the feature on

- Source gates today: four private `mod` lines in `crates/brain/src/main.rs` (`sync`, `sync_actor`, `sync_http`, `sync_verify`), all `allow(dead_code)`. Their 5 unit tests exist only with the feature. Nothing in `lib.rs` or `tests/` is gated on it.
- Transitive: the feature adds `brain-seal`, `brain-sync`, `brain-wire`, `socket2` and `tungstenite`, and through `brain-sync` turns on `brain-platform/secret`. It also changes features of shared crates (`sha2`, `getrandom`, `subtle`, `zbus`, `security-framework`, `windows-sys`). The plain `--workspace` run already builds `brain-platform` with `secret`.
- So today only those 5 tests are new, and the rest of the second run repeats the first with a few extra crates linked. That is not a safe base for narrowing: the open team sync pull request (#409) adds gates in the CLI, daemon, hooks, MCP and integration tests, including `cfg(not(feature = "team-sync"))` tests. Every test therefore stays in both builds, and one combined build would stop testing the shipped one.

## Measured, ubuntu-24.04

Run https://github.com/omit-nz/brain/actions/runs/50930012470, all four jobs green, one sample each, job start to end:

| Shape | Job minutes |
| --- | ---: |
| Both builds one after the other (today) | 17.0 |
| Default build on its own runner | 11.1 |
| Team sync build on its own runner | 8.9 |
| Both builds at once on one runner | 15.5 |

- On separate runners the longer job is 11.1 min against 17.0: 5.9 min saved on ubuntu.
- The jobs in this run were cut down: no screen tests, doc tests, fuzz check or slips replay. Those steps took about 40 s in a current run and are in both the before and after shapes.
- The same default tests took 457 s and 519 s on two runners, so read each figure as about 1 min either way.
- CPU time over 4 vCPUs was about 50% for either run alone and 74% for both at once. Running both at once saved 1.5 min, and it loads the runner beside the watcher tests that `.config/nextest.toml` runs alone. Rejected.

A second run, https://github.com/omit-nz/brain/actions/runs/50935291802, set today's job beside the new ones as written. It was cancelled after about 4 min to free job slots, so it has no timings. It does show:

- Both verdict jobs ran on the cancelled run and failed with `test "cancelled" = success`: a cancelled build does not pass the check.
- A partial `exclude` on a two dimension matrix left out both builds of the excluded system.
- Both new builds restored the existing cache: `v0-rust-test-Linux-x64-e3b6ce87-8886c9fb`, full match.

## Estimates, not measured: macOS, Windows and the verdict

From the baseline median test step minutes, split by the one run whose two test commands are known, plus about 2 min of setup and lint in each job.

| System | Today | Default job | Team sync job | Longer job saves |
| --- | ---: | ---: | ---: | ---: |
| macos-15 (estimate) | 24.7 | 13.8 | 12.9 | 10.9 |
| windows-2025 (estimate) | 22.8 | 14.5 | 10.3 | 8.3 |

The slowest test job goes from about 24.7 to about 14.5 min. When a second runner is free that is about **10 min saved** on a pull request run (31.0 to about 21) and on a merge queue run (32.3 to about 22). Both are estimates. This change alone does not reach 15.

## Unmeasured

- The new `ci.yml` has never run to the end on GitHub: the three required check names, and a failing (not cancelled) build turning them red, are not yet seen live.
- macOS and Windows times, pull request and merge queue verdict times, and the wait for the extra runner.
- The main only cache step: it adds time to runs on main, which give no verdict.

`gh run rerun 50935291802 -R omit-nz/brain`, once job slots are free, runs ubuntu jobs only and needs no push. It should end red, because its probe fails one build on purpose: expect `speed after verdict` green and `probe-verdict` red with `test "failure" = success`.

## Extra jobs it asks for

- For each ready pull request run, merge queue entry and push to main: one more macOS job, one more Windows job, one more ubuntu test job, and three ubuntu verdict jobs of a few seconds.
- For a draft: one more ubuntu test job and one verdict.
- Runner minutes rise by the second job's setup, estimated at 2 min per system. The tests themselves are moved, not added.

## Risks

- **The macOS queue.** The saving needs a second macOS runner. If that job waits longer than about 10 min, the verdict comes later than today. A full merge queue builds 5 entries, so up to 5 more macOS jobs at once.
- **The three test checks are no longer one per system.** A failure on one system turns all three red, and none reports until all six builds end. `gh run rerun --failed` reruns the failed build and the verdicts.
- **This change's own pull request** gets no automatic rerun of a lost runner: `rerun-unacquired` runs main's copy of the script, which reads a failed verdict as a real failure.
- **Team sync landing** (#409) puts its new tests in the team sync job, which may then be the longer one. It does not touch `ci.yml`.

## What needs more than this

Under 15 min is not reached by splitting these two runs: what remains is the workspace test run itself and the queue. One lead that needs no machines, not tried: the tests used about half of the ubuntu runner's CPU, so more nextest threads might shorten both runs. It touches timing tests.

## Tests

Red first, then green, on the Mac:

- `brain-repo-rules`: `ci_tests_the_shipped_build_and_the_team_sync_build` (new) and `ci_compiles_from_a_cache_only_main_writes` (extended) both failed before the workflow changed. After: 70 and 31 passed, 1 ignored.
- `scripts/ci-queue.test.sh` holds the whole verdict job line for line. Before: "the verdict job does not fail closed on the test job". After: ok.
- `scripts/rerun-unacquired.test.sh`: before, "a verdict that failed for a lost job: expected a rerun, got leave". After: ok.
- `scripts/changed.test.sh`, `scripts/no-dashes.sh` and shellcheck on the changed scripts pass. The full workspace suite was not run here: no product code changed.

Each guard was deleted or inverted and a test went red:

| Guard | Red test |
| --- | --- |
| Verdict block compare, `ci-queue.test.sh` | planted `needs: wasm` passes |
| One required test name, `ci-queue.test.sh` | planted second `test (ubuntu-24.04)` job passes |
| No `continue-on-error`, `ci-queue.test.sh` | planted one on `test` passes |
| `always()` removed from `ci.yml` | `ci-queue.test.sh` verdict check |
| Builds list, step condition, step command, `rules.rs` | `ci_tests_the_shipped_build_and_the_team_sync_build` |
| Default only save, in `rules.rs` and in `ci.yml` | `ci_compiles_from_a_cache_only_main_writes` |
| Verdict skipped by the rerun script | "a verdict that failed for a lost job" |
| Verdict that lost its own runner is kept | "a verdict that lost its own runner" |

## State of the branch

`speed/team-sync` starts from `ci/drafts-linux-only` (#411), so it lands after that. The remote head `c1ff18f79` holds the change and still has the temporary workflow. The local commit that removes it and adds this report is not pushed. No pull request is open.
