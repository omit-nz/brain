# CI speed: what runs twice

Status: Linux's test runs are now built once and split (`split.md`), and every Linux minute below is from before that split. Its tests pass, and one reused job was timed on each platform, each with an exact compile cache hit. The whole change is not proven end to end: a push that finds no exact compile cache has not run to its end on any platform, and can only be shown on main.

## Verdict

- The push to main repeats the queue's run in full. Its tests are now left out when the queue passed them. When the compile cache is an exact hit, that takes about 22 macOS minutes off each merge.
- It does not take a pull request run or a merge queue run under 15 minutes. This change alters neither run; both only wait a little less for a macOS runner.
- The queue reusing a pull request's run is not worth it, and is not made.

## The change

main moves to the very commit the queue tested. On a push, each `test` job asks `scripts/queue-proved.sh` whether the queue's own ci run of that commit passed the job of the same name, and logs the answer as `proved=true` or `proved=false`. On Linux the check of that name, `test (ubuntu-24.04)`, only waits for others, so the script asks about the jobs behind it instead: `lint (ubuntu-24.04)`, `linux-build` and each `linux-shard`. The answer is yes only when every one of them ran and passed. `test (macos-15)` only waits too, since `mac-second-try.md`, so there the script asks about `mac-first` and `mac-second`: every one that had a runner must have passed, and one must have. `linux-build` asks the same question for itself and the shards.

If it passed, the push leaves out the two nextest runs, the screen tests, the doc tests, the dropped-asks proof and the Windows runtime check. ONNX Runtime, which only the nextest runs and the Windows runtime check read, is not fetched either (the Linux entry never fetches it), and cargo-nextest is not installed when the compile cache is an exact hit too.

On Linux the two nextest runs are the shards'. On a push the queue passed, `linux-build` makes no archive and uploads none, and builds nothing when its compile cache is an exact hit. The shards still start and end in success, but fetch no toolchain and no ONNX Runtime and run no test, because the waiting check takes a skipped shard for a failure. They still restore the models, as the `test` jobs do.

What the push run is still for: it alone saves the compile caches. `linux-build` has one and the `test` job's Linux entry another. The shards build no crate of brain's and have none. Format, lint and the fuzz check still run. When a compile cache is not an exact hit, its job also builds what its tests need without running them, which is meant to fill the cache (not yet shown, see Risk). On macOS and Windows that is the test binaries of both nextest runs. On Linux `linux-build` builds those, with the same two commands, and the Linux entry builds only what its own steps need: the two crates it builds by themselves, and the crates the doc tests link. The macOS job still builds, checks and installs brain.pkg, so `pkg`, which reports how the test jobs ended, means what it did. The other jobs are as they were.

What the queue's pass stands for: `per-os.md` cut only the team sync pass of a pull request's macOS and Windows jobs, to the tests the feature adds, and left their default pass whole. That cut names the `pull_request` event alone. In the queue macOS, Windows and Linux, in its shards, run both nextest runs whole, on the same commit and so the same workflow, under the same system conditions as the push. So each test a push leaves out ran in the queue's job of the same name, or on Linux in one of the jobs the script asks about. A pull request's own run is never taken as proof. A push the queue did not prove runs both whole too.

The gate: a pull request and the queue never ask. The two steps that ask run on a push alone, and no answer means every test runs. What a push leaves out is left out by conditions on steps. The one job whose own condition matters here is `linux`, which reports `test (ubuntu-24.04)`: it has `if: always()`, so it runs however the jobs behind it ended, and fails unless all of them passed. So leaving tests out lets no required check pass by being skipped. An answer that cannot be read counts as no, and so does a list longer than the one page that is read.

Reruns: every attempt of the queue's run counts, not the last alone. A job that failed once and passed when it was rerun is not proved, so main tests that commit again. An attempt that GitHub never gave a runner tested nothing and is left out, so a rerun after a lost runner still proves the commit. On Linux that is why the waiting check itself is not asked: it fails beside a shard that lost its runner. Linux counts as one: a failure in any of its jobs has main run all of its tests again, as when they were one job. None of the 181 queue runs up to 25 December 2026 had been rerun, so this costs nothing today.

Why a stranger cannot forge it: only GitHub's queue makes a `merge_group` run, and the proof is tied to the full commit id, the ci workflow file, this repository, the queue's branch and the job's name.

## How often the trees are identical

| Repeat | Count |
| --- | --- |
| Push to main carries a commit the queue ran | 82 of 82 pushes from 12 December 2026, when the queue began, to 03:44 UTC on 25 December 2026 (for 74 of them the queue's whole run was green; the proof is judged job by job) |
| Merged tree equals the tree the pull request's last finished run tested | 14 of the last 100 merges; 60 differ; 26 had no finished run of that head |
| Merged tree equals the pull request head's own tree | 16 of the last 100 |

The tested tree was read from each run's own checkout line and merged again with git.

## Minutes

Everything in this section was measured or replayed before `per-os.md` cut a pull request's macOS and Windows jobs and `slow-tests.md` made the tests faster. Neither cut is in the figures, so the saving on a push and the share of macOS minutes may now differ. They have not been measured again.

Before is the median of the last 15 green pushes to main, up to 25 December 2026 (run ids below). After is one job each, all with an exact compile cache hit.

| `test` job on a push to main | Before | After | Saved | Measured in |
| --- | --- | --- | --- | --- |
| macos-15 | 24.5 | 2.4 | 22.1 | [job](https://github.com/omit-nz/brain/actions/runs/51697007810/job/159809051941) |
| ubuntu-24.04 | 17.6 | 2.1 | 15.5 | [job](https://github.com/omit-nz/brain/actions/runs/50934068134/job/157233445989) |
| windows-2025 | 22.1 | 2.2 | 19.9 | [job](https://github.com/omit-nz/brain/actions/runs/51697007810/job/159809052340) |

- The macOS and Windows jobs ran on 25 December, when no other macOS or Windows job was running or waiting. They asked about main's tip, which the queue had passed, right after main's own run saved its cache.
- The Linux job ran on 22 December, before main was merged in, so it is the older form of the job.
- Both Linux figures are of the one job that ran every Linux test, before the split. The five Linux jobs of a push have not been timed.
- 5 of the 15 runs before have the macOS job as it is now, with brain.pkg built in it. Their medians are 25.7 on macOS, 17.8 on Linux and 23.5 on Windows.
- Before comes from main's real runs, after from single jobs.
- Without an exact cache hit the macOS and Windows jobs also build the test binaries. Linux's are built by `linux-build`, not by the `test` job's Linux entry. The one Linux job from before the split, which still built them, was cancelled after 6.1 minutes, in its last steps, with its 3.2 minute build passed. The macOS and Windows jobs were not timed that way. By 22 December, 8 of 13 sampled pushes had hit the cache exactly; a changed `Cargo.lock` is a miss.

| Run | Before | Saved |
| --- | --- | --- |
| Pull request | 31.0 | nothing in the run; about 0.8 mean less wait for each macOS job |
| Merge queue | 32.3 | nothing in the run; about 0.5 to 0.7 mean less wait for each macOS job |

The waits are from a replay, not a measurement: 1962 macOS jobs since 13 December 2026, put through 5 macOS slots in order of arrival, with the push's test job cut to 2 minutes (2.4 was measured later). 5 is the most that ever ran at once. The replay waits less than the real queue did (mean 6.3 against 12.0 for the queue's macOS test job). Pushes to main were 9 percent of macOS minutes, the queue 14 and pull requests 77.

Before runs: 51691720019 51686278746 51491798012 51466899584 51441523814 51257160872 50967642000 50926152031 50738803525 50735554771 50679687361 50676203413 50613128456 50612881018 50602358786.

## Why the queue does not reuse the pull request's run

- It would help 14 merges in 100. In the 12 of those with full timings, leaving out the test jobs brings the verdict 12.4 minutes sooner on average. Over all queue runs that is about 1.7 minutes, and nothing on the median.
- An identical tree is not proof enough. A pull request can save caches that its own later runs read, before main's: an early commit could plant a false test runner or build, and a later, innocent commit would then pass with it. The queue does not read those caches. Reuse would have to refuse every fork.
- A pull request's macOS and Windows jobs no longer run the whole team sync pass (`per-os.md`), so their pass does not stand for all the queue runs there.
- It would put a reuse path inside the merge gate itself.

## Tests

- `scripts/queue-proved.test.sh`: the script against a stand-in `gh`, with runs that are not the queue's, another commit, a fork, a failed, skipped or cancelled job, a rerun after a failure and after a lost runner, each Linux job failed, cancelled, skipped, missing or rerun beside a waiting check that passed, a list cut short, and answers that cannot be read.
- `scripts/ci-queue.test.sh`: the workflow asks only on a push, each test command's step carries exactly its own condition, a reused run builds what the cache lacks, and no step on any system reads a `brain` it did not build. No other step can answer as the queue or as the compile cache. 49 new planted faults are refused, 4 of them on where this change meets the cut in `per-os.md`.
- `brain-repo-rules` holds the names the script asks about to the jobs and shards in `ci.yml`, and each condition in `linux-build` and the shards, with planted faults.
- Both scripts were red before the change; those 4 faults came with the merge of that cut. The script was also asked about real commits: yes for main's tip, no for a commit the queue never saw.

## Risk

- A test that fails only now and then gets one run fewer per merge, so main shows it later. With the cut in `per-os.md`, the team sync build's other tests then run on macOS and Windows once per merge, in the queue alone.
- Running a push to main again by hand, to look into a flake or a new runner image, leaves the tests out again, because the queue's pass of that commit still stands. The whole suite on that code then takes a pull request with a new commit.
- A push without an exact cache hit has not run to its end on any platform: not proved are how long the whole job takes, and that rust-cache then saves a cache the next run hits exactly. The Linux job was cancelled in its last steps, before the save. On macOS and Windows, what speaks for it is that the step's two commands are the build half of the two test commands that every queue run already runs whole there. The Linux entry's step has three other commands, and no CI run has taken it yet. The first is the build half of the screen tests' command and the second is the build the slips replay reads, both of which the queue runs once this lands. The third, `cargo test --doc --workspace --locked -- --list`, is a form the queue never runs: it runs the doc tests themselves. All that speaks for that one is a measurement on Linux outside CI, in a clean target folder, reported on the pull request.
- [A one time run](https://github.com/omit-nz/brain/actions/runs/51860937502) of the macOS and Windows step's two commands on macos-15 and windows-2025, with no compile cache found and no ONNX Runtime staged, passed on both, in 4.9 and 12.0 minutes. It shows that the test binaries build there without the runtime, and nothing about a run on main saving the cache.
- Only a run on main saves, so a cache miss on a push to main can only be shown on main.
- What makes that safe: the author of this change watches the first push to main with a changed `Cargo.lock`. They look for each `test` job and `linux-build` logging `proved=true` with no exact cache hit, ending green and saving its cache, and for a later run restoring that key exactly. If it fails, the undo is one revert of this change.
- A fault there turns main's run red or leaves the cache unsaved until a later push. It cannot let a merge through.

## Runners

- Extra macOS or Windows jobs: none. Spent on measuring: one macOS job and one Windows job.
- Left to do: the author watches the first push to main that changes `Cargo.lock` after this lands, for the time without a cache hit and for the proof listed under Risk.
- Not possible without buying machines: more than 5 macOS jobs at once. Reuse cannot shorten a first run either; that needs the tests themselves to be split or made faster.

## Vision

Serves principle 4 (work, then right, then fast): no test is dropped, only a repeat of the same commit. Bends none. The person has nothing new to do.
