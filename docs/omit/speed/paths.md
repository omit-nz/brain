# CI speed: path filters

Status: built and tested, **not timed**. The one timing run was cancelled by the maintainer while its jobs were still queued, and none has been started since. The after figures below are projections from the log of an earlier green run. By the brief's own rule the change is not done until they are measured.

## The change

A pull request runs the tests its change can reach. `scripts/changed.sh <base> test` turns the changed paths into a nextest filterset, a new `scope` job runs it, and the `test` job passes it to both `cargo nextest run` steps. The merge queue and a push to main never ask, and run every test as before.

- A crate brings itself and every crate that builds on it (`rdeps`). `plugin/`, `plugin-agy/` and `mcpb/manifest.json` count as `brain`.
- Three sets always run, because they read files outside their crate: all of `brain-repo-rules`, one source scan in `brain-index`, and the check of the docs' commands in `brain`. That is 104 tests on Linux.
- Format, lint, doc tests, the screen tests and the build itself always run, so the three `test` checks still run and report on each system.

`scope` is a job of its own, not an answer of `changes` as the brief asked. Over 15 green queue runs `changes` took a median 46 s, and up to 444 s, from being queued to its answer. The queue's tests would have waited that long to be told to run everything. `scope` runs on pull requests alone, where `changes` took about 10 s.

## What it would have helped

The script was run over the last 100 merged pull requests, each against its merge's first parent:

| Tests run on the pull request | Pull requests |
|---|---|
| The always-run set alone (docs, scripts) | 8 |
| `brain` and the always-run set | 23 |
| Nearly everything: a crate under `brain` changed | 33 |
| Everything: a manifest, the lock file, a workflow or a path not placed | 36 |

By filter: docs alone 3, docs with scripts 5 more, the Swift plugin alone 0, the worker alone 0. One crate alone, docs aside, was 34: `brain` 22, `brain-index` 10, `brain-hours` 1, `brain-platform` 1. Only the `brain` ones save anything worth having.

## Minutes

Before, median of the test job in the last 15 green runs of each kind, setup included: macOS 23.9, Linux 16.9, Windows 23.1.

After, **projected** from the per-test times in queue run https://github.com/omit-nz/brain/actions/runs/50919162942, whose Windows job was slower than the median:

| Test job, minutes | That run, all tests | Docs or scripts alone | `brain` alone |
|---|---|---|---|
| macos-15 | 23.0 | about 3 | about 21 |
| ubuntu-24.04 | 15.4 | about 3.5 | about 14.5 |
| windows-2025 | 34.3 | about 4.5 | about 28 |

- A pull request run: about 20 minutes less on macOS for 8 in 100, 1 to 2 less for 23 in 100, and next to nothing for the other 69. The mean is about 2 minutes. **The median does not move.**
- A merge queue run: 0 saved, by design, and nothing added.
- Why so little: `brain`'s own tests are 84% of the workspace test time on macOS, 85% on Linux and 64% on Windows, and nearly every crate sits under `brain`. Path filters cannot reach the 15 minute goal. Making `brain`'s tests faster, or running them once rather than twice, is where the time is.

The cancelled run, `speed-paths`: https://github.com/omit-nz/brain/actions/runs/50934936706. Its workflow is in commit 074529a; restoring that file and pushing times eight Linux jobs, before and after. macOS and Windows runs used: none.

## Risk

- A wrong filter turns a pull request green and the failure shows in the queue instead. It cannot reach main that way, since the queue runs every test.
- It fails closed: an unknown path, a removed crate, an empty diff, a base git cannot find, or a `scope` job that fails or says nothing all run every test. A moved file counts at both ends.
- `test` now needs `scope`, with `!cancelled()` so that it runs whatever becomes of it. `scripts/ci-queue.test.sh` pins that and refuses planted ways to lose it.
- A new repo rule lists every file a crate's tests read outside the crate and fails on a new one. It reads paths written in string literals; a path built another way would be missed until the queue.

## What it asks for

One Linux job of a few seconds on each pull request. No extra macOS or Windows jobs.

## What needs bought machines

Nothing in this change. The wait for a macOS runner, up to 47.8 minutes in the 15 queue runs read, is not something a path filter can shorten in the queue while every test runs there.

## Vision

Serves principle 4: every test still runs before main. Bends none, and the person has nothing new to do.
