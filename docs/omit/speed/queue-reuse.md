# CI speed: what runs twice

Status: the change is on `speed/queue-reuse` and its tests pass. Measuring is not finished: one reused Linux job was timed, macOS and Windows were not. The maintainer cancelled the measuring run, with the other speed branches' runs, while pull requests waited for runners, and it was not started again.

## Verdict

- The push to main repeats the queue's run in full. Its tests are now left out when the queue passed them. This takes about 20 macOS minutes off each merge.
- It does not take a pull request run or a merge queue run under 15 minutes. Neither run changes; both only wait a little less for a macOS runner.
- The queue reusing a pull request's run is not worth it, and is not made.

## The change

main moves to the very commit the queue tested. On a push, each `test` job asks `scripts/queue-proved.sh` whether the queue's own ci run of that commit passed the job of the same name. If so it leaves out the two nextest runs, the screen tests, the doc tests, the dropped-asks proof and the Windows runtime check.

What the push run is still for: it alone saves the compile cache. Format, lint and the fuzz check still run. When the compile cache is not an exact hit, it also builds the test binaries without running them, so the cache is filled. When the models cache is missing, it runs every test, which fetches them. The other jobs (`pkg`, `meet`, `wasm` and so on) are as they were.

The gate: a pull request and the queue never ask. The step that asks runs on a push alone, no answer means every test runs, and no job gained a condition, so no required check can pass by being skipped. An answer that cannot be read counts as no.

Why a stranger cannot forge it: only GitHub's queue makes a `merge_group` run, and the proof is tied to the full commit id, the ci workflow file, this repository, the queue's branch and the job's name.

## How often the trees are identical

| Repeat | Count |
| --- | --- |
| Push to main carries a commit the queue ran | 62 of 62 pushes since the queue began on 12 December 2026 (57 of those queue runs were green in every job; the proof is judged job by job) |
| Merged tree equals the tree the pull request's last finished run tested | 14 of the last 100 merges; 60 differ; 26 had no finished run of that head |
| Merged tree equals the pull request head's own tree | 16 of the last 100 |

The tested tree was read from each run's own checkout line and merged again with git.

## Minutes

Before is the median of the last 15 green pushes to main (run ids below). After is from [the measuring run](https://github.com/omit-nz/brain/actions/runs/50934068134).

| `test` job on a push to main | Before | After | Kind |
| --- | --- | --- | --- |
| ubuntu-24.04, compile cache hit | 15.5 | 2.1 | measured, [one job](https://github.com/omit-nz/brain/actions/runs/50934068134/job/157233445989) |
| ubuntu-24.04, no compile cache | not measured | over 6.1 | cancelled in its last steps, after the 3.2 minute build passed |
| macos-15, compile cache hit | 22.0 | 1.7 | estimate |
| windows-2025, compile cache hit | 22.7 | 2.3 | estimate |

- The estimates are the same 15 runs less the time of the steps now left out. The same sum gives 1.6 for Linux, where 2.1 was measured, so expect them to be a little low.
- Before and after were not timed the same way as asked: the three "before" jobs in the measuring workflow were cancelled.
- Since the compile cache arrived, 8 of 13 sampled pushes hit it exactly. The other 5 would also build.

| Run | Before | Saved |
| --- | --- | --- |
| Pull request | 31.0 | nothing in the run; about 0.8 mean less wait for each macOS job |
| Merge queue | 32.3 | nothing in the run; about 0.5 to 0.7 mean less wait for each macOS job |

The waits are from a replay, not a measurement: 1962 macOS jobs since 13 December 2026, put through 5 macOS slots in order of arrival, with the push's test job cut to 2 minutes. 5 is the most that ever ran at once. The replay waits less than the real queue did (mean 6.3 against 12.0 for the queue's macOS test job). Pushes to main were 9 percent of macOS minutes, the queue 14 and pull requests 77.

Before runs: 50926152031 50738803525 50735554771 50679687361 50676203413 50613128456 50612881018 50602358786 50578375222 50576449376 50556846572 50456094815 50419823361 50183531432 50178818184.

## Why the queue does not reuse the pull request's run

- It would help 14 merges in 100. In the 12 of those with full timings, leaving out the test jobs brings the verdict 12.4 minutes sooner on average. Over all queue runs that is about 1.7 minutes, and nothing on the median.
- An identical tree is not proof enough. A pull request can save caches that its own later runs read, before main's: an early commit could plant a false test runner or build, and a later, innocent commit would then pass with it. The queue does not read those caches. Reuse would have to refuse every fork.
- It would put a reuse path inside the merge gate itself.

## Tests

- `scripts/queue-proved.test.sh`: the script against a stand-in `gh`, with runs that are not the queue's, another commit, a fork, a failed, skipped or cancelled job, and answers that cannot be read.
- `scripts/ci-queue.test.sh`: the workflow asks only on a push, no test step has another condition, a reused run fills the cache, and no step reads a `brain` it did not build. Twelve new planted faults are refused.
- Both were red before the change. The script was also asked about real commits: yes for main's tip, no for a commit the queue never saw.

## Risk

- A test that fails only now and then gets one run fewer per merge, so main shows it later.
- The first real push to main with this change is the first run of it on macOS and Windows. A fault there turns main's run red or leaves the cache unsaved. It cannot let a merge through.

## Runners

- Extra macOS or Windows jobs: none. macOS and Windows runs spent on measuring: none.
- Left to do: time one macOS and one Windows job, or read the first two pushes to main after this lands.
- Not possible without buying machines: more than 5 macOS jobs at once. Reuse cannot shorten a first run either; that needs the tests themselves to be split or made faster.

## Vision

Serves principle 4 (work, then right, then fast): no test is dropped, only a repeat of the same commit. Bends none. The person has nothing new to do.
