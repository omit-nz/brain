# CI speed: path filters

Measured on 2026-12-26. A pull request that touches only docs, scripts, the Swift plugin or the worker runs its three test jobs in about 4 minutes each instead of 15 to 23. That is 11 of the last 100 merged pull requests. For most others little changes, so **the median push to verdict does not move**, and a merge queue run is as long as before.

## The change

A pull request runs the tests its change can reach. `scripts/changed.sh <base> test` turns the changed paths into a nextest filterset, a new `scope` job runs it, and the `test` job passes it to both `cargo nextest run` steps. The merge queue and a push to main never ask, and run every test as before.

- A crate brings itself and every crate that builds on it (`rdeps`). `plugin/`, `plugin-agy/` and `mcpb/manifest.json` count as `brain`.
- Three sets always run, because they read files outside their crate: all of `brain-repo-rules`, one source scan in `brain-index`, and the check of the docs' commands in `brain`.
- Format, lint, doc tests, the screen tests, the build and the brain.pkg install always run, so the three `test` checks still run and report on each system.
- It adds to the cut in `per-os.md`: on macOS and Windows the team sync pass runs the sync tests the change can reach, and the docs' commands check, so that the pass is never empty.

`scope` is a job of its own, not an answer of `changes` as the brief asked. Over 15 green queue runs `changes` took a median 46 s, and up to 444 s, from being queued to its answer, and the queue's tests would have waited for it only to run everything. `scope` runs on pull requests alone, where `changes` took a median 10 s.

## Minutes

Measured in a temporary workflow with ci.yml's steps, cut as a pull request cuts them, main merged in. Job minutes, setup included, waits for a runner left out.

| Test job | Everything (before) | Docs | Swift plugin | Worker | `brain` alone |
|---|---|---|---|---|---|
| ubuntu-24.04 | 14.1, 16.5 | 3.7, 3.5 | 3.0 | 3.2 | 16.0, 12.8 |
| windows-2025 | 23.1 | 4.3 | not run | not run | 17.7 |
| macos-15 | 15.2 | 3.6 | not run | not run | not run |

Runs: [Linux, 8 jobs](https://github.com/omit-nz/brain/actions/runs/51884521119), [one macOS and one Windows](https://github.com/omit-nz/brain/actions/runs/51886301437).

- The macOS "before" was not run again, to spare the runner: it is the median of the 3 recent green pull request runs that already have the per system cut.
- Windows ran docs, then the default pass whole and for `brain` alone, on one runner. The docs figure is that job less the two extra passes; the other two put each pass in place of the docs one. The passes took 1,169 s and 845 s of tests, one sample each, the second on a warmed machine. This runner was slow: the same 3 recent runs had a median Windows job of 14.3 minutes.
- On Linux the two samples of `brain` alone differ by more than any saving, so none is claimed.

What it saves:

| | Longest test job of a pull request run |
|---|---|
| docs, scripts, Swift plugin or worker alone | 11 to 19 minutes |
| `brain` alone | 5 minutes when Windows is the longest, else about 0 |
| anything else | about 0 |

Over the last 100 merges that is a mean of about 1 to 3 minutes a pull request, worked out from the counts below. A merge queue run saves 0, by design, and waits for nothing new. macOS gives back about 130 runner minutes per 100 pull requests.

## What it would have helped

The script was run over the last 100 merged pull requests, each against its merge's first parent:

| Tests run on the pull request | Pull requests |
|---|---|
| The always-run set alone | 11 |
| `brain` and the always-run set | 21 |
| Nearly everything: another crate under `brain` changed | 33 |
| Everything: a manifest, the lock file, a workflow or a path not placed | 35 |

Of the 11, 5 touched docs alone and 6 scripts too. None touched the Swift plugin alone or the worker alone.

`brain`'s own tests are most of the test time (84% on macOS and 64% on Windows in the run read), and nearly every crate sits under `brain`. Path filters alone cannot bring the median under 15 minutes.

## Risk

- A wrong filter turns a pull request green and the failure shows in the queue instead. It cannot reach main that way, since the queue runs every test.
- It fails closed: an unknown path, a removed crate, an empty diff, a base git cannot find, or a `scope` job that fails or says nothing all run every test. A moved file counts at both ends.
- `test` now needs `scope`, with `!cancelled()` so that it runs whatever becomes of it.
- **A gate rule changed.** `scripts/ci-queue.test.sh` held the default pass to every test on every system, pull requests included. It now holds it to the one exact narrowed form, whose narrowing only a pull request can ask for, and refuses six new planted ways to widen that.
- A new repo rule lists every file a crate's tests read outside the crate and fails on a new one. It caught one when main was merged in. It reads paths written in string literals; a path built another way would be missed until the queue.

## What it asks for

One Linux job of a few seconds on each pull request. No extra macOS or Windows jobs. The timing used one of each.

## What needs bought machines

Nothing in this change. The wait for a macOS runner in the queue is not something a path filter can shorten while every test runs there.

## Vision

Serves principle 4: every test still runs before main. Bends none, and the person has nothing new to do.
