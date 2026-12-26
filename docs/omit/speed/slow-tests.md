# CI speed: the slow tests

Branch `speed/slow-tests`. Measured on 22 December 2026, before the later merges from main, and on 25 December 2026.

## What was slow

Every command that looks for a secret (`holds_secret`) compiles the secret patterns once per run: case-insensitive, over all of Unicode. In a debug build the `regex-syntax` crate that does it was unoptimised, and in a profile of `brain memory run` it was 99% of the instructions. The tests start brain thousands of times, so `follow` alone was 390 s of test time on Linux.

## The change

`Cargo.toml`: the dev profile builds `regex-syntax` and `regex-automata` at `opt-level = 3`. One `brain memory run` went from 0.43 s to 0.07 s on a four-core Linux machine.

That is all of it. The setting applies to every dev build, the tests' build among them, and release builds are not touched. No test was changed, dropped or skipped, and CI has the same jobs, thread counts and required checks. No test holds the setting: if someone removes it, the tests get slower and nothing passes that should fail.

## Numbers

Minutes are nextest's own for the two full test runs, workspace plus team sync, summed before rounding. The whole job is minutes and seconds.

### macOS and Windows, 25 December 2026

Two ready runs of this branch beside one run of main. The branch then set eight threads on Linux alone, so these jobs ran what this change does.

| Job | Run | Tests | Whole job |
|---|---|---|---|
| `test (macos-15)` | main | 12.4 + 10.8 = 23.2 | 26:50 |
| | first sample | 10.5 + 8.6 = 19.1 | 22:56 |
| | second sample | 10.6 + 9.1 = 19.8 | 23:54 |
| `test (windows-2025)` | main | 10.8 + 8.3 = 19.1 | 23:15 |
| | first sample | 21.1 + 14.3 = 35.4 | 40:26 |
| | second sample | 10.3 + 7.5 = 17.7 | 22:07 |

These are few samples, two against one run of main, and runners differ a lot. macOS was shorter both times. The first Windows sample of 35.4 was not repeated; it looks like a slow runner, but nothing proves that. The two samples show no sure saving on Windows.

### Linux, 22 December 2026

With this change at four threads, the count CI uses, two jobs took 9.6 and 11.2 min. Without it, three jobs of another workflow run took 14.7, 12.2 and 17.2. No ready run has measured this change on Linux at four threads.

### Not what this change does: Linux at eight threads

The branch once ran the two full test runs on eight threads on Linux. These figures include that setting, which is not kept:

- 22 December, with the pattern fix: 7.8 and 7.9 min, beside the 9.6 and 11.2 at four threads in the same workflow run. In another, a median of 10.2 against 14.7 before both changes.
- 25 December: 4.5 + 3.9 = 8.4 and 4.5 + 4.0 = 8.5, against 7.0 + 6.0 = 13.0 in the run of main.

## Why eight threads is not kept

Tests with tight wall clock limits would share processors. It also needed guard rules bigger than the gain, which was about 2 to 3 min of the Linux test job on the 22 December figures. Windows was tried at eight once: two `fold` tests hit the 120 s limit and one daemon test failed on a disk I/O error.

## The compile cache

The compile cache key does not hash the root `Cargo.toml` (the workspace is virtual, and the cache action hashes member manifests and the lock file), so main's run for the merge finds the unchanged key and saves nothing. After the merge main's Rust caches are therefore cleared by hand when nothing is in the merge queue, and main's last run is then run again, which saves them anew.

## Tried or weighed, and left out

- A temporary folder in memory on Linux: no clear gain.
- Optimising SQLite, or dropping the regex crates' debug assertions: about a tenth or less off a run of commands.
- A test setting for the 5 s lock wait: a small gain, for a new seam in the code that guards the person's store.
- Shorter quiet periods in the daemon tests: they are what those tests assert.

## Runs

- Second ready run, head d2c26ec8f4: https://github.com/omit-nz/brain/actions/runs/51745755829
- First ready run, head 1531c7795288: https://github.com/omit-nz/brain/actions/runs/51732436403
- Main, at 14dc7af3485c: https://github.com/omit-nz/brain/actions/runs/51727700856
- Thread counts on Linux, with the fix: https://github.com/omit-nz/brain/actions/runs/50935851440
- Before and after on Linux, and Windows at eight threads: https://github.com/omit-nz/brain/actions/runs/50938821343

## Vision

Serves principle 4, make it work, then right, then fast: the features these tests prove were complete before this work, and it applies to every dev build, not to the tests alone, while release builds are not touched. It bends no principle, and the person has nothing new to do.
