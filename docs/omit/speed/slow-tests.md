# CI speed: the slow tests

Branch `speed/slow-tests`, from `ci/drafts-linux-only`. 22 December 2026.

## Result

- Linux: the two full test runs take 10.2 min instead of 14.7 (medians of three jobs each, in one workflow run). 4.4 min saved. Measured on 22 December 2026, before the later merges from main. One sample since, on 25 December, was 8.4 against 13.0 in a run of main.
- macOS: one sample, on 25 December 2026. The two runs took 19.1 min, against 23.2 in a run of main.
- Windows: one sample, the same day, and slower: 35.4 min, against 19.1 in a run of main. An earlier Windows job tried eight threads, which was worse too, and that setting is not kept.
- A whole pull request or queue run: no saving is shown. Windows finished last in that sample, after 40 min.

## What was slow

Every command that looks for a secret (`holds_secret`) compiles the secret patterns once per run: case-insensitive, over all of Unicode. Other commands never compile them. In a debug build the `regex-syntax` crate that does it was unoptimised. In a profile of `brain memory run` it was 99% of the instructions. The tests start brain thousands of times, so `follow` alone was 390 s of test time on Linux.

The second cause is waiting. On Linux at four threads the runner was about half busy.

## The change

1. `Cargo.toml`: the dev profile builds `regex-syntax` and `regex-automata` at `opt-level = 3`. One `brain memory run` went from 0.43 s to 0.07 s on a four-core Linux machine. Release builds are not touched.
2. `ci.yml`: the two full test runs use eight threads on Linux. macOS and Windows keep one per processor. The screen tests share one desktop and keep the default.
3. `.config/nextest.toml`: the room test that must run alone asked for `num-cpus` threads, which is not alone at eight. It now asks for `num-test-threads`.

No test was changed, dropped or skipped. No assertion was changed. No shipped code was changed.

Tests: `the_tests_brain_compiles_its_patterns_fast` and `a_test_that_runs_alone_runs_alone_at_any_thread_count` in `crates/brain-repo-rules/tests/rules.rs`. Both failed before the change and pass after it. `the_room_removal_test_runs_alone`, added after review, fails when the room test's override loses its `threads-required` line or gains a `platform` limit, or when no test has the path it names. A rule that asks for fewer threads fails `a_test_that_runs_alone_runs_alone_at_any_thread_count`, whichever profile it is in, and so does one with no filter, which would run every test alone. `only_the_full_test_runs_set_the_thread_count`, added after a second review, fails when the thread count is set in `ci.yml` anywhere but on the two full test runs, by `NEXTEST_TEST_THREADS` or by an option on a `cargo nextest run` line, or is anything there but eight on Linux alone. `nextests_config_sets_no_thread_count` fails when `.config/nextest.toml` sets one. These rules catch a plain mistake. They do not look inside scripts or parse shell, so a count hidden on purpose gets past them.

## Numbers

The macOS and Windows medians below are of the two `cargo nextest run` steps only, not of the whole job. The macOS job has since gained the steps that build, check and install `brain.pkg`, which these medians do not count.

Linux, measured on 22 December 2026, before the later merges from main. Before and after in the same run, minutes for the workspace run plus the team-sync run:

| Job | Before | After |
|---|---|---|
| a | 7.8 + 6.9 = 14.7 | 5.7 + 4.6 = 10.2 |
| b | 6.5 + 5.7 = 12.2 | 6.1 + 5.4 = 11.4 |
| c | 9.2 + 8.0 = 17.2 | 5.3 + 4.4 = 9.7 |
| median | 14.7 | 10.2 |

The times are nextest's own, and each total was summed before rounding, so it can differ by 0.1 from the two figures beside it: job a after is 339.8 + 274.7 s, job b after 364.0 + 321.6 s. The 4.4 min saved is the difference of the two medians before rounding.

Runners differ a lot, as the spread shows: the slowest after job is under a minute faster than the fastest before job.

Threads on Linux with the pattern fix, both runs added, two jobs each: four threads 9.6 and 11.2 min; eight 7.8 and 7.9; twelve 7.6 and 8.8; sixteen 9.2 and 10.1. Eight is the steadiest.

Windows, one job, pattern fix and eight threads: 23.6 + 15.9 min. The medians of the last 15 green runs are 11.6 + 9.3 on pull requests and 11.0 + 7.7 in the queue, and the slowest workspace run among them took 26.0. Two `fold` tests hit the 120 s limit and one daemon test failed on SQLite's disk I/O error 1546. Slow runners happen there without this change, so one job does not prove the threads did it, but it is reason enough to leave Windows at four.

macOS: medians of the last 15 green runs are 12.1 + 10.5 min on pull requests and 11.6 + 9.9 in the queue. The first number after the change is in the next section. Before it, the first job was never given a runner. The second was cancelled by the maintainer's account 84 s after it was queued, while releases waited for macOS, and was not started again.

### The first ready run, 25 December 2026

One sample: a single run of this branch beside a single run of main. The branch's run tested head 1531c7795288 merged into main at 14dc7af3485c, and the other is main's own run of that commit, about 40 minutes earlier. Minutes are nextest's own, workspace plus team sync; the whole job is minutes and seconds.

| Job | Tests, main | Tests, branch | Whole job, main | Whole job, branch |
|---|---|---|---|---|
| `test (ubuntu-24.04)` | 7.0 + 6.0 = 13.0 | 4.5 + 3.9 = 8.4 | 16:00 | 12:11 |
| `test (macos-15)` | 12.4 + 10.8 = 23.2 | 10.5 + 8.6 = 19.1 | 26:50 | 22:56 |
| `test (windows-2025)` | 10.8 + 8.3 = 19.1 | 21.1 + 14.3 = 35.4 | 23:15 | 40:26 |

This is one sample, and one sample cannot tell the change from the runner. Five `fold` tests, which build and sync many databases, took over 30 s on Windows in the branch's run and one did in main's, and the build before the workspace tests took 95 s against 65. That looks like a slow runner, but does not prove it: the change may cost Windows time, and only more runs can say. Whether to wait for them is a decision for the merge.

Runs:

- The first ready run of this branch: https://github.com/omit-nz/brain/actions/runs/51732436403
- The run of main beside it: https://github.com/omit-nz/brain/actions/runs/51727700856
- Threads and temporary folder, before the fix: https://github.com/omit-nz/brain/actions/runs/50932851998
- Threads, with the fix: https://github.com/omit-nz/brain/actions/runs/50935851440
- Before and after on Linux, and the Windows job: https://github.com/omit-nz/brain/actions/runs/50938821343
- The cancelled macOS job: https://github.com/omit-nz/brain/actions/runs/50946800557

## Minutes saved

| | Linux test job | Whole run |
|---|---|---|
| Draft pull request, Linux alone | 4.4 | about 4.4, since the Linux test job is the longest |
| Ready pull request | 4.4 | none shown |
| Merge queue | 4.4 | none shown |

The pattern fix was expected to shorten macOS and Windows too, which start the same debug brain. In the one sample above macOS was shorter and Windows was longer, so neither is counted here.

## Slowest tests before the change

Seconds in one baseline run on main, https://github.com/omit-nz/brain/actions/runs/50926152031, workspace run:

| Module | Linux | Windows | Where the time goes |
|---|---|---|---|
| `brain::it follow` | 387 | 328 | the patterns, compiled in each command it starts that looks for a secret |
| `brain::it daemon` | 194 | 209 | quiet periods and retries, real waits |
| `brain::it mcp` | 139 | 212 | real model runs and large replies |
| `brain-index::it fold` | 76 | 244 | many databases built and synced; some 5 s lock waits |
| `brain::it sessions` | 66 | 77 | partly 5 s lock waits |
| `brain::it setup` | 55 | 75 | partly 5 s lock waits |

| Test | Linux | Windows | Where the time goes |
|---|---|---|---|
| `follow::clearing::what_it_cannot_look_at_holds_nothing` | 22.7 | not run there | the patterns, over six cases |
| `setup::setup_ticking_agents_reads_the_files_again_once_and_unticking_drops_theirs` | 20.7 | 22.2 | lock waits |
| `fold::a_stub_that_fails_leaves_the_copy_folders_where_they_were` | 20.7 | 24.0 | lock waits |
| `mcp::no_tool_can_flood_a_session` | 18.1 | 30.9 | 1,444 files and a real model |
| `fold::a_fold_cut_anywhere_leaves_each_file_original_or_stub_with_its_copy` | under 7 | 38.4 | databases and syncs |

## Tried or weighed, and left out

- A temporary folder in memory on Linux: no clear gain.
- Optimising SQLite, or dropping the regex crates' debug assertions: about a tenth or less off a run of commands.
- A test setting for the 5 s lock wait: by estimate, a few seconds of a run at eight threads, for a new seam in the code that guards the person's store.
- Shorter quiet periods in the daemon tests: they are what those tests assert.
- The eleven tests that run alone cost about 43 s in each of the two runs. The largest, 15 s, makes and removes a folder to catch a race; a shorter one would catch less.

## Risk

- Eight tests at once can upset a test that depends on timing. All ten full runs at eight threads with the fix passed on Linux. `mcp::no_tool_can_flood_a_session` took up to 38 s there, and nextest stops a test at 120 s.
- The compile cache does not notice a profile change, so each job rebuilds the regex crates and what uses them until `Cargo.lock` next changes. The two builds together took about 26 s longer on Linux, which the numbers above do not include: until then the 4.4 min is nearer 4.
- The merge gate is as it was: same jobs, same conditions, same required checks.

Extra macOS or Windows jobs this asks for: none that stay. But `scripts/changed.sh` counts a change to `ci.yml` as a change to `meet`, so this pull request's ready run and its queue run each run the `meet` job once, on `macos-26`, and so does each later push while it is ready and the push to main when it merges. It took 4.5 min in the ready run above.

## What this cannot do

Under 15 min needs macOS and Windows to come down, not Linux. If the pattern fix is not enough there, what is left without buying machines is not running the brain tests twice in one job, which is separate work. The wait for a macOS runner cannot be fixed from the tests at all: one job here waited 49 min and never got one.

## Vision

Serves principle 4, make it work, then right, then fast: the features these tests prove were complete before this work, and it speeds up only the tests. The principle does not itself say that every test must keep running; that is a fact of this change, which drops and skips none. It bends no principle, and the person has nothing new to do.
