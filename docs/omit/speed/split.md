# CI speed: build once, split the tests

Branch `speed/split`, from `ci/drafts-linux-only`, with `main` and then `speed/slow-tests` merged in on 25 December 2026. The figures here are from before `speed/slow-tests` was merged in, with four threads and the slower patterns, except two: the 8 s toolchain download under The change, from a later run with eight threads, and the second table under Minutes, from the shards as they are now. The figures with both are on the pull request, and were taken with eight threads on the shards.

`main` has since taken `speed/slow-tests` without its eight threads and without the rules that held its settings. This branch follows `main` on threads: nothing sets a count.

`main` has also taken `speed/per-os`, and is merged in here since. On a pull request macOS and Windows now run, of the team sync build, only the tests the feature adds. The merge queue and a push to main still run both passes whole on them, and Linux does in its shards in every event. Since `speed/queue-reuse` a push to main leaves out, on each system, what the queue passed on that commit (`queue-reuse.md`). No figure here includes that change except where it is named. `per-os.md` has its minutes. A push to main still installs brain.pkg, in its macOS job, and fills the caches.

## Result

- Linux, push to verdict: **18.0 min before, 8.8 min after**, both in one workflow run on an idle queue: [run 51691075775](https://github.com/omit-nz/brain/actions/runs/51691075775). One sample each.
- A draft, which runs Linux alone: from a median 17.2 min to about 9 or 10. This is most pull request runs now: 13 of the last 15 green ones.
- A merge queue run: **0 min saved**. macOS or Windows finishes last.
- A ready pull request: 0 min saved when macOS ran both passes whole and finished last. With `speed/per-os` in `ci.yml`, one ready run took 17.45 min on macOS, 14.3 on Windows and 16.4 on the unsplit Linux job: [run 51849651368](https://github.com/omit-nz/brain/actions/runs/51849651368), from before `speed/slow-tests`. macOS ran longest and finished last there too, so a shorter Linux job would not have ended that run sooner. The split has not run with `speed/per-os` on a ready pull request.
- Windows and macOS are not split and were not measured. The reasons are below.

## The change

- `linux-build` builds both test runs once, the default one and team sync's, with `cargo nextest archive`.
- `linux-shard` runs a third of each on three runners. The part is counted from the matrix itself, so a longer or shorter list still covers every test.
- Each shard runs at nextest's own thread count, one test to a processor, and the archives are built with the dev profile of `speed/slow-tests`.
- `linux-build` and the shards restore the models the test job saves on main, and save none. The build compiles the reranker in and never reads the embedding model, so only the shards stage that.
- Each shard installs the pinned toolchain before its tests, with `linux-build`'s own step, because a test may run cargo: `env!("CARGO")` is a path inside that toolchain. Without it such a test failed in all three shards of a merge queue run, [run 51936196450](https://github.com/omit-nz/brain/actions/runs/51936196450). `brain-repo-rules` refuses a shard without the step. The crate sources a test's cargo asks for are downloaded when it asks. The compile caches hold them, but each with its whole `target` folder, and the lint entry took 25 s to restore its own in that run.
- The shards call `cargo-nextest` by its own name, which `brain-repo-rules` takes for a run of an archive. That builds no crate of brain's, so a shard restores no compile cache.
- On a push to main whose commit the merge queue passed on Linux, `linux-build` makes no archive. When its compile cache is no exact hit it builds what the archives hold, with the `--no-run` half of both test runs, to fill the cache. The shards start and run no test. No job is skipped, so the waiting check below still asks for success alone. `queue-proved.sh` answers yes only when `lint (ubuntu-24.04)`, `linux-build` and every shard passed in the queue: a new shard must be added to its list, and `brain-repo-rules` fails until it is.
- `upgrade`, added in January 2027, starts the `brain` of `linux-build`'s default archive on a data folder release 0.14.1 made (`scripts/upgrade-check.sh`). It compiles nothing. On a push the queue passed it starts and runs nothing, as the shards do, and `queue-proved.sh` asks about it too.
- `linux` reports the required check `test (ubuntu-24.04)`. It always runs, and passes only when the build, every shard and `upgrade` ended in `success`.
- The `test` matrix keeps macOS and Windows as `main` has them, `speed/per-os`'s cut on a pull request included. Its Linux entry keeps lint, the screen tests, the doc tests, the fuzz build and the slips replay, under the name `lint (ubuntu-24.04)`. None of them loads ONNX Runtime, so that entry does not fetch it. Beside lint and the fuzz check it builds only what those need: the screen tests' own crate, the `brain` the replay runs, and the crates the doc tests link. On a push the queue passed it leaves out the screen tests, the doc tests and the replay. When its compile cache is then no exact hit, it still builds what they need, to fill the cache. It never builds the test binaries of the two passes: those are `linux-build`'s.
- `rerun-unacquired.sh` leaves the waiting check out when it asks whether a job really failed, by its name and its step, and only when it had a runner. Without that, a shard that never got a runner would not be rerun. `requeue-unacquired.sh` leaves it out the same way, or the merge queue's drop of such a pull request would not be put back.
- The three jobs that install `cargo-nextest` name one version, so a shard rerun days later reads the archive with the version that wrote it. `brain-repo-rules` fails when they differ, or when one names no full version.

No test is dropped. In the measured run the three shards ran the same 3,520 and 1,838 tests by name as the single job, each once.

## The models

Which job has which model:

- `test` and `linux-shard` put bge-small, the embedding model, in `LL_MODELS_DIR` with `scripts/fetch-models.sh`. A test home links to it there.
- The reranker is compiled in. `test` builds with the models it alone saves on main, `brain.pkg`'s build included.
- `linux-build`, `linux-shard`, `upgrade` and the release jobs that build or run brain (`build`, `upgrade` and `verify`) restore that copy and save none. Both jobs named `upgrade` run `scripts/fetch-models.sh` too, for the brains they start.

## Minutes

The run in this table set no thread count, so its shards ran at nextest's own, but with the slower patterns. The later minutes on the pull request were taken with eight threads on the shards. The shards as they are now, at nextest's own count with the faster patterns, are in the second table.

| Job in the run | Waited | Ran | Ended at |
|---|---:|---:|---:|
| before: both test runs in one job | 0.0 | 17.9 | 18.0 |
| build | 0.0 | 1.8 | 1.8 |
| shard 1 | 1.3 | 5.3 | 8.4 |
| shard 2 | 1.0 | 5.8 | 8.7 |
| shard 3 | 0.7 | 4.7 | 7.2 |
| waiting check | 0.0 | 0.1 | 8.8 |

The shards as they are now, on a draft, in [run 51862156052](https://github.com/omit-nz/brain/actions/runs/51862156052), in minutes and seconds. One sample, with no "before" beside it:

| Job in the run | Waited | Ran | Ended at |
|---|---:|---:|---:|
| `linux-build` | 0:02 | 3:16 | 3:19 |
| `linux-shard (1)` | 0:03 | 3:34 | 6:56 |
| `linux-shard (2)` | 0:02 | 6:03 | 9:24 |
| `linux-shard (3)` | 0:02 | 4:58 | 8:19 |
| `test (ubuntu-24.04)`, the waiting check | 0:03 | 0:04 | 9:31 |

In the first table:

- The "before" runner was slow: its two test steps took 17.3 min, where the median of 15 merge queue runs is 13.5. Against the whole Linux job's median, 15.8 to 16.7 min, expect 7 to 8 min saved, not 9.
- Runner minutes for the tests: 17.9 before, 17.7 after. The `lint` entry adds a setup and a build, about 3 min by the medians of its steps. It was not timed.
- The last 15 green merge queue runs took a median 30.1 min. macOS ended last in 11 and Windows in 4. Linux was never last.

An earlier run, [50933171407](https://github.com/omit-nz/brain/actions/runs/50933171407), was cancelled by hand while jobs waited for runners. The waiting check went red on the cancelled shards, as it must.

## Compiling in each shard instead

Two shards of three that compiled for themselves took 5.3 and 6.8 min in the cancelled run. That is about as fast, needs no artifact and no second wait for a runner, and asks for fewer jobs. The third shard and that run's "before" never started, so it is not a fair comparison. It is worth a run if the job count hurts.

## Extra jobs

- macOS: none. Windows: none. Linux: five more for each run: the build and three shards, about 2 to 6 min each, and the waiting check, about 4 s.
- In a sample of 100 runs on 22 December the account never had more than 20 jobs at once, 5 of them macOS, and had 15 or more for 67 percent of the time. At such times the shards wait, and the saving shrinks.

## Windows

Not split, and the one Windows run was not spent. A median Windows job ends before macOS. Had it been fast enough never to be last in those 15 queue runs, the median would have gone from 30.1 to 28.4 min. That is the most a Windows split can save today. Four shards would add about five jobs a run, up to 25 with a full queue of 5 entries.

It becomes the next step once macOS ends well under 20 min in the merge queue, where `speed/per-os` changes nothing. From the per test times of one slow run (30 min of tests), four shards would run about 9 min of tests each. That is a simulation, not a measurement.

## macOS

Do not split it. Five macOS jobs run at once for the whole account, so three shards for each run would make every other run wait. Take work off it instead: `speed/per-os` and `speed/slow-tests`, both in `main` now, and `speed/team-sync` aim at that. `speed/team-sync` does ask for one more macOS job.

## Risk

- **The new `ci.yml` with `speed/queue-reuse` merged in has not run on a push to `main`, and cannot before it lands.** Only its tests speak for what a push leaves out.
- **The new `ci.yml` with `speed/per-os` merged in has run on a draft only.** It passed, at 75fa115e, in [run 51868049401](https://github.com/omit-nz/brain/actions/runs/51868049401). `linux-build`, the three shards and `lint (ubuntu-24.04)` ran and passed, and so did the waiting check, `test (ubuntu-24.04)`. `linux-build` restored the model cache. A draft leaves out macOS and Windows, so neither ran, and `pkg`, `meet` and `install-windows` were skipped. The macOS and Windows names from the `test` matrix's new `name` were seen before that merge, in a ready run with eight threads on the shards, [run 51855197275](https://github.com/omit-nz/brain/actions/runs/51855197275), which passed. A wrong name would hold a pull request back, not let one through.
- On a draft, `test (ubuntu-24.04)` can be green with `lint (ubuntu-24.04)` red. A ready pull request and the queue still stop: `pkg` is required and fails with any entry of the matrix. They stop late, though. There too `test (ubuntu-24.04)` can be green with the lint entry red, and `pkg` says so only once macOS and Windows have ended. Nothing wrong can merge. The cost is time: a red lint turns a required check red only when the slowest entry of the matrix ends, and macOS or Windows was last in all of the last 15 green queue runs, a median 30.1 min in. Until then the queue holds that pull request, and the macOS and Windows minutes are spent. On a pull request the red `lint (ubuntu-24.04)` itself shows as soon as it fails, but it is not a required check. `scripts/ci-queue.test.sh` fails if `pkg` stops asking for the whole matrix. Whoever changes that must make `lint (ubuntu-24.04)` a required check first. To show it on a draft too, and sooner on the others, the Linux lint must be a job of its own that the waiting job needs. That leaves the test matrix empty on a draft, which GitHub has not been shown to accept. The whole matrix would then have to be skipped on a draft, which the queue check and the compile cache rule both refuse today, or keep a Linux entry that does nothing.
- `slow-tests.md` says CI has the "same jobs, thread counts and required checks". That is about its own branch. This one adds `linux-build`, `linux-shard` and `linux`, which always runs, and renames the Linux matrix entry. The required checks keep their names.
- `linux-build` has a compile cache of its own, which only `main` saves. Until the first push to `main` after this lands it builds from nothing, a few minutes more. That push finds no exact hit, so it builds the archives, or without them the same test binaries when the queue passed the commit, and is meant to save the cache either way. That has not been seen on `main` yet. The shards build no crate of brain's and restore only the models.
- The archives are kept for three days, because `rerun-unacquired.sh` still reruns a shard of a run a day old. Rerunning only a failed shard later than that fails; rerun all jobs.
- The archives must be unpacked at the path they were built at. A test finds `brain` and its scratch folder by that path.
- `speed/team-sync` changes the same files. It needs merging by hand.

## What needs machines

A ready pull request under 15 min needs macOS under 15 min with no wait for a runner. In the last 15 queue runs a macOS job waited a median 5.1 min and ran 24.4. In the one ready pull request run read with `speed/per-os` in `ci.yml`, [run 51849651368](https://github.com/omit-nz/brain/actions/runs/51849651368), it waited 21.1 min and ran 17.45, so that run met neither. The work can be cut without buying anything. The wait can only be made rarer, by asking for fewer macOS minutes.

## Tests

Red before the change, green after:

- `ci_splits_the_linux_tests_and_loses_none` in `brain-repo-rules`, with its planted faults, each refused.
- `a_shard_without_the_toolchain_is_refused` in `brain-repo-rules`, with its planted faults.
- `every_job_that_runs_nextest_installs_the_same_version` in `brain-repo-rules`, with its planted faults.
- `a_push_the_queue_passed_leaves_out_only_the_linux_tests` and `a_reused_linux_run_is_proved_by_every_linux_job` in `brain-repo-rules`, and the Linux cases of `scripts/queue-proved.test.sh`: what a push may leave out, and what proves it.
- `scripts/rerun-unacquired.test.sh`: a lost shard is rerun; a failed shard, an older branch's Linux tests, another job with the waiting check's step, and a waiting check that had no runner and does not say it lost one, are not.
- `scripts/requeue-unacquired.test.sh`: the same, for a pull request the merge queue dropped.

`scripts/ci-queue.test.sh` holds the waiting check's name and its `always()`, and the macOS and Windows steps of both passes, which only the condition that leaves Linux to its shards and what the queue passed to the queue may skip. `ci_splits_the_linux_tests_and_loses_none` refuses a filter on either Linux pass, `speed/per-os`'s among them. The two rules on the embedding model now cover the shards too.

## Vision

Serves principle 4: the same tests prove the work, sooner. Bends none. Nobody has anything new to do, except to rerun all jobs when a shard failed more than three days ago.
