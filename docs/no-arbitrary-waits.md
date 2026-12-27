# No arbitrary waits in test code

A test never waits a fixed time. A test about time uses a clock it controls. A test that waits for something waits for the event itself. How fast something is belongs in a benchmark. This page says what holds the rule, what it found when it was built, and what it cannot see.

402 waits are listed: 22 stay, 380 are still to be fixed. None was fixed in this change.

## What holds it

- **The check** is `waits::no_test_waits_a_fixed_time` in `crates/brain-repo-rules/tests/source/waits.rs`, one more scan beside the source scans that were there.
- **The list** is `crates/brain-repo-rules/waits.toml`. Each entry has the file, the count, the missing event, the reason, and how many waits each function has. `[[stays]]` holds the waits with no event to wait for, `[[fix]]` the ones still to be fixed.
- **A new wait is red, and so is a fixed one that is still listed.** The count is held per function, so a wait taken out of one test pays for none in another.
- **The list only shrinks.** `waits::the_list_of_waits_only_shrinks` compares it with the commit before: `HEAD^1` in CI, and where the branch left `origin/main` on a person's computer. A function may move to another file with its waits, and an entry may move from `fix` to `stays`. A renamed function counts as new.
- **A test in a language the check cannot read is red**, so a new language needs a detector first.
- **A clock gets one real wait.** A `[[stays]]` entry with `because = "clock"` names its clock and holds one wait, and a second for the same clock is refused. There is none today. Such a test keeps the name of a test already listed, since the list may not grow.

### Which required check carries it

`test (ubuntu-24.04)`. The check is an ordinary test of `brain-repo-rules`: `linux-build` builds it, a `linux-shard` runs it, and `test (ubuntu-24.04)` passes only when all of them did. On a pull request that is ready, and in the merge queue, `test (macos-15)` and `test (windows-2025)` run it too. No ruleset changed.

It runs whatever a change touches. `ci.yml` has no path filter on `push`, `pull_request` or `merge_group`, `linux-build` and `linux-shard` have no condition, and a draft runs Linux. The one job with a filter of its own is `meet`, which the check does not use. So a change to a Swift, Python, shell, Node or PowerShell test alone runs the check as a Rust one does. `a_change_to_any_file_runs_the_wait_check` in `rules.rs` fails if a path filter, a condition or a shallower checkout is added.

A push to main that the queue has passed on the same commit skips it, as it skips the other Linux tests.

### In the commit hook

`.githooks/pre-commit` and `lefthook.yml` both run `scripts/no-waits.sh`, which runs the same test when a staged file is code in any language, a script with no extension, or the list. It takes about 2 seconds once built. The first run builds the crate, about a minute.

## What it finds

| Language | Found |
|---|---|
| Rust | `sleep` by any path or alias, `park_timeout`, `recv_timeout`, `wait_timeout`, socket, SQLite and command timeouts, tokio's timers, `yield_now` and `spin_loop`, loops that ask the clock, `try_recv`, `try_wait` or a flag, and calls that hand a fixed time to a helper that waits |
| Node | `setTimeout`, `setInterval`, `Atomics.wait`, `scheduler.wait`, `AbortSignal.timeout`, `timeout:` options, loops on `Date.now` |
| Shell | `sleep`, `timeout`, `read -t`, empty `while` and `until` loops, in scripts and in `ci.yml` |
| Swift | `Task.sleep`, `Thread.sleep`, `usleep`, `asyncAfter`, `Timer`, `timeout:`, `Task.yield`, loops on the clock |
| Python | `time.sleep` by any alias, `asyncio.sleep`, `timeout=`, `wait(5)`, `join(5)`, `threading.Timer`, `signal.alarm`, loops on the clock |
| PowerShell | `Start-Sleep`, `Thread.Sleep`, `-Timeout`, `WaitForExit(5000)`, loops on the clock |

It also reads the scripts that tests hold in strings, so a stand-in written by a Rust test that runs `sleep 60` is found.

Test code is every file under a `tests`, `Tests`, `test`, `fixtures` or `fuzz` folder, every `*.test.*` and `*_test.*`, the parts of `src/` behind `#[cfg(test)]`, `#[test]` or the `testing` feature and the modules they declare, `ci.yml`, `upgrade-check.sh`, and `push-wake.py`, a proof with a pass and a fail. `perf-bench.py` and `room-wake.py` measure how long something takes, so they are benchmarks and are not read.

A wait on a controlled clock passes: tokio's timers under `start_paused` or `time::pause`, Node's timers after `mock.timers.enable` for that timer, and `sleep` on a clock that is passed in.

## The waits found

Times are read from the source, not measured. *Spent in full* is a pause, or a limit where nothing may come; each is counted once, so one in a loop or a helper costs more. *Parked* is a helper process or stand-in that sleeps until the test ends it. *Bound* is a limit that ends when the event comes. 14 waits take their time from a variable and count as 0.

| Language | Waits | Spent in full | Parked | Bound | Poll with no pause |
|---|---|---|---|---|---|
| Rust | 366 | 218, 253.12 s | 12 | 123 | 13 |
| Python | 28 | 14, 36.44 s | 3 | 11 | 0 |
| Swift | 5 | 5, 5.18 s | 0 | 0 | 0 |
| Shell and the workflow | 2 | 2, 1 s | 0 | 0 | 0 |
| PowerShell | 1 | 0, 0 s | 0 | 1 | 0 |
| Node | 0 | 0, 0 s | 0 | 0 | 0 |
| All | 402 | 239, 295.74 s | 15 | 135 | 13 |

### Per file, slowest first

| File | Waits | Of them stay | Spent in full | Longest of those | Longest parked | Longest bound |
|---|---|---|---|---|---|---|
| `crates/brain/tests/it/daemon.rs` | 34 | 3 | 82.47 s | 14 s | 0 s | 0.3 s |
| `crates/brain/tests/it/room_watch.rs` | 90 | 0 | 71.6 s | 5 s | 0 s | 20 s |
| `crates/brain/tests/it/listen.rs` | 66 | 0 | 42.3 s | 4 s | 0 s | 20 s |
| `scripts/push-wake.py` | 10 | 10 | 36.3 s | 10 s | 20 s | 0 s |
| `crates/brain/tests/it/calls.rs` | 4 | 0 | 6.54 s | 6 s | 0 s | 0 s |
| `plugins/meet/Tests/MeetCoreTests/RecordTests.swift` | 2 | 0 | 5.02 s | 5 s | 0 s | 0 s |
| `crates/brain/tests/it/setup_window.rs` | 25 | 0 | 4.85 s | 0.5 s | 0.1 s | 0 s |
| `crates/brain-index/tests/it/sessions.rs` | 8 | 0 | 4.52 s | 3 s | 300 s | 0.2 s |
| `crates/brain/src/calls.rs` | 1 | 0 | 4 s | 4 s | 0 s | 0 s |
| `crates/brain/tests/it/memory_trim.rs` | 2 | 0 | 4 s | 2 s | 0 s | 0 s |
| `crates/brain/tests/it/clients.rs` | 5 | 0 | 3.1 s | 1 s | 0 s | 0 s |
| `crates/brain/tests/it/hours_bridge.rs` | 2 | 0 | 3 s | 2 s | 0 s | 0 s |
| `crates/brain/tests/it/gaps.rs` | 1 | 0 | 2.5 s | 2.5 s | 0 s | 0 s |
| `crates/brain/tests/it/share.rs` | 5 | 0 | 2.05 s | 1 s | 20 s | 0 s |
| `crates/brain/tests/it/update.rs` | 3 | 0 | 2 s | 2 s | 0 s | 20 s |
| `crates/brain/tests/it/follow/clearing.rs` | 1 | 0 | 2 s | 2 s | 0 s | 0 s |
| `crates/brain/tests/it/import/clear.rs` | 1 | 0 | 2 s | 2 s | 0 s | 0 s |
| `crates/brain/tests/it/sessions.rs` | 2 | 0 | 2 s | 1 s | 0 s | 0 s |
| `crates/brain/tests/it/setup.rs` | 2 | 0 | 2 s | 1 s | 0 s | 0 s |
| `crates/brain/tests/it/usage.rs` | 4 | 0 | 1.85 s | 1.5 s | 0 s | 60 s |
| `crates/brain-index/tests/it/store.rs` | 7 | 2 | 1.31 s | 0.5 s | 0 s | 0.2 s |
| `crates/brain-platform/tests/it/main.rs` | 8 | 1 | 1.12 s | 0.5 s | 60 s | 0 s |
| `crates/brain/tests/it/main.rs` | 2 | 0 | 1.02 s | 1 s | 0 s | 0 s |
| `crates/brain/tests/it/connect.rs` | 2 | 0 | 1 s | 1 s | 30 s | 0 s |
| `.github/workflows/ci.yml` | 2 | 1 | 1 s | 0.5 s | 0 s | 0 s |
| `crates/brain-reflex/tests/it/fire.rs` | 2 | 0 | 1 s | 0.5 s | 0 s | 0 s |
| `crates/brain/tests/it/offer.rs` | 1 | 0 | 1 s | 1 s | 0 s | 0 s |
| `crates/brain/tests/it/mcp.rs` | 12 | 4 | 0.72 s | 0.5 s | 60 s | 0 s |
| `crates/brain/tests/it/follow.rs` | 2 | 0 | 0.7 s | 0.7 s | 0 s | 0 s |
| `crates/brain/tests/it/scheduled.rs` | 2 | 0 | 0.55 s | 0.5 s | 0 s | 0 s |
| `crates/brain-index/src/rerank.rs` | 8 | 0 | 0.3 s | 0.2 s | 0 s | 10 s |
| `crates/brain-money/tests/it/money.rs` | 2 | 0 | 0.3 s | 0.3 s | 0 s | 30 s |
| `crates/brain-index/src/search.rs` | 3 | 0 | 0.21 s | 0.2 s | 0 s | 0 s |
| `crates/brain-index/src/matrix.rs` | 3 | 0 | 0.2 s | 0.2 s | 0 s | 10 s |
| `crates/brain-index/tests/it/people_consent.rs` | 1 | 0 | 0.2 s | 0.2 s | 0 s | 0 s |
| `crates/brain-index/tests/it/records.rs` | 2 | 0 | 0.2 s | 0.1 s | 0 s | 0 s |
| `crates/brain-platform/tests/it/screen_wayland.rs` | 1 | 1 | 0.2 s | 0.2 s | 0 s | 0 s |
| `plugins/meet/Tests/MeetCoreTests/FixTests.swift` | 3 | 0 | 0.16 s | 0.1 s | 0 s | 0 s |
| `scripts/perf-bench.test.py` | 8 | 0 | 0.14 s | 0.05 s | 60 s | 20 s |
| `crates/brain/src/asks.rs` | 1 | 0 | 0.05 s | 0.05 s | 0 s | 0 s |
| `crates/brain/src/daemon.rs` | 1 | 0 | 0.05 s | 0.05 s | 0 s | 0 s |
| `crates/brain/tests/it/hook.rs` | 2 | 0 | 0.05 s | 0.03 s | 0 s | 0 s |
| `crates/brain-index/tests/it/infer.rs` | 2 | 0 | 0.04 s | 0.04 s | 0 s | 0 s |
| `crates/brain-index/tests/it/fold.rs` | 3 | 0 | 0.03 s | 0.01 s | 0 s | 0 s |
| `crates/brain/tests/it/room.rs` | 3 | 0 | 0.02 s | 0.02 s | 0 s | 20 s |
| `crates/brain/src/push.rs` | 1 | 0 | 0.02 s | 0.02 s | 0 s | 0 s |
| `crates/brain/tests/it/record.rs` | 1 | 0 | 0.02 s | 0.02 s | 0 s | 0 s |
| `crates/brain-reflex/tests/it/carry.rs` | 2 | 0 | 0.01 s | 0.01 s | 0 s | 0 s |
| `crates/brain-index/tests/it/migrations.rs` | 1 | 0 | 0.01 s | 0.01 s | 0 s | 0 s |
| `crates/brain-platform/tests/it/screen_linux.rs` | 4 | 0 | 0 s | 0 s | 0 s | 0 s |
| `crates/brain-platform/tests/it/screen_mac/applescript.rs` | 2 | 0 | 0 s | 0 s | 60 s | 0 s |
| `scripts/slips-replay.test.py` | 2 | 0 | 0 s | 0 s | 0 s | 600 s |
| `scripts/eval-search.test.py` | 2 | 0 | 0 s | 0 s | 0 s | 120 s |
| `scripts/hide-link-spam.test.py` | 1 | 0 | 0 s | 0 s | 0 s | 120 s |
| `scripts/miss-e2e.test.py` | 2 | 0 | 0 s | 0 s | 0 s | 120 s |
| `scripts/clearing-rollback-check.test.py` | 3 | 0 | 0 s | 0 s | 0 s | 60 s |
| `scripts/install.test.ps1` | 1 | 0 | 0 s | 0 s | 0 s | 45 s |
| `crates/brain-hours/tests/it/lines.rs` | 2 | 0 | 0 s | 0 s | 0 s | 20 s |
| `crates/brain-index/tests/it/embed.rs` | 2 | 0 | 0 s | 0 s | 0 s | 20 s |
| `crates/brain-index/src/coreml.rs` | 2 | 0 | 0 s | 0 s | 0 s | 10 s |
| `crates/brain-note/tests/it/no_ai.rs` | 1 | 0 | 0 s | 0 s | 0 s | 10 s |
| `crates/brain-note/tests/it/words.rs` | 1 | 0 | 0 s | 0 s | 0 s | 10 s |
| `crates/brain-sync/tests/it/traits.rs` | 4 | 0 | 0 s | 0 s | 0 s | 10 s |
| `crates/brain/tests/it/tls.rs` | 1 | 0 | 0 s | 0 s | 0 s | 10 s |
| `crates/brain-index/tests/it/no_ai.rs` | 1 | 0 | 0 s | 0 s | 0 s | 5 s |
| `crates/brain-note/tests/it/vault.rs` | 1 | 0 | 0 s | 0 s | 0 s | 5 s |
| `crates/brain-serve/tests/it/switch.rs` | 6 | 0 | 0 s | 0 s | 0 s | 2 s |
| `crates/brain/src/room.rs` | 2 | 0 | 0 s | 0 s | 0 s | 2 s |
| `crates/brain-index/tests/it/vaults.rs` | 2 | 0 | 0 s | 0 s | 0 s | 0 s |
| `crates/brain-platform/tests/it/screen_mac.rs` | 1 | 0 | 0 s | 0 s | 0 s | 0 s |
| `crates/brain-serve/tests/it/main.rs` | 1 | 0 | 0 s | 0 s | 0 s | 0 s |
| `crates/brain/src/mcp.rs` | 2 | 0 | 0 s | 0 s | 0 s | 0 s |

### The 20 longest that are spent in full

| Time | Where | In |
|---|---|---|
| 14 s | `crates/brain/tests/it/daemon.rs:2355` | `a_pass_that_cannot_tell_the_folder_is_the_vault_is_said_by_status_once` |
| 10 s | `crates/brain/tests/it/daemon.rs:2023` | `a_folder_moved_into_the_trash_is_not_followed` |
| 10 s | `scripts/push-wake.py:345` | `main` |
| 10 s | `scripts/push-wake.py:349` | `main` |
| 8 s | `crates/brain/tests/it/daemon.rs:595` | `the_daemon_writes_no_id_into_a_note` |
| 8 s | `crates/brain/tests/it/daemon.rs:2119` | `a_folder_whose_mark_names_another_vault_is_not_followed` |
| 6 s | `crates/brain/tests/it/calls.rs:338` | `a_store_busy_past_its_wait_still_records_the_call` |
| 5 s | `crates/brain/tests/it/daemon.rs:867` | `a_watch_that_reports_one_save_to_no_one_is_opened_again_once` |
| 5 s | `crates/brain/tests/it/room_watch.rs:186` | `a_deaf_watch_hears_nothing_until_its_reread` |
| 5 s | `crates/brain/tests/it/room_watch.rs:630` | `a_room_made_while_its_folder_is_being_armed_is_heard` |
| 5 s | `plugins/meet/Tests/MeetCoreTests/RecordTests.swift:388` | `checkRefusesANonTerminalAndKeepsNoAudio` |
| 5 s | `scripts/push-wake.py:242` | `idle_turns` |
| 5 s | `scripts/push-wake.py:289` | `main` |
| 5 s | `scripts/push-wake.py:330` | `main` |
| 4 s | `crates/brain/src/calls.rs:358` | `no_try_starts_after_the_time_is_up` |
| 4 s | `crates/brain/tests/it/listen.rs:178` | `a_listener_holds_a_status_post_until_one_is_due` |
| 4 s | `crates/brain/tests/it/listen.rs:190` | `a_listener_counts_the_batch_in_minutes` |
| 4 s | `crates/brain/tests/it/listen.rs:219` | `a_lost_batched_follow_opens_no_gate` |
| 4 s | `crates/brain/tests/it/room_watch.rs:1259` | `a_gated_post_stays_unseen_and_prints_with_the_next_batch` |
| 4 s | `crates/brain/tests/it/room_watch.rs:1278` | `the_window_batches_two_posts_into_one_wake` |

### The 22 that stay

| Why | Waits | Where |
|---|---|---|
| Claude Code, another program, does not say when it is ready or idle | 10 | `scripts/push-wake.py` |
| The system does not say when its file clock has ticked, and not every system lets a creation time be set | 7 | `store.rs` in brain-index, `main.rs` in brain-platform, `mcp.rs` in brain |
| macOS does not say when it has nothing more to report of a folder | 3 | `daemon.rs` in brain |
| gnome-shell does not say when its socket is up or its window is active | 2 | `ci.yml`, `screen_wayland.rs` |

## Proof

Each wait below was planted in a real test file, in a scratch clone, and taken out again. None was committed to this branch.

| Planted | What the check said |
|---|---|
| Rust, `thread::sleep` in `brain-names/tests/it/main.rs` | red: `in planted: 1 found, 0 listed: line 7 (rust sleep)` |
| Rust, `recv_timeout` under `src/` in a `#[cfg(test)]` module | red: `line 32 (rust timed receive)` |
| Node, `setTimeout` in a new `mcpb/tool/planted.test.mjs` | red: `line 3 (node timer)` |
| Shell, `until ... sleep 0.1` in `scripts/changed.test.sh` | red: `line 82 (shell sleep)` |
| Swift, `Task.sleep` in `LevelTests.swift` | red: `line 21 (swift sleep)` |
| Python, a loop on `time.monotonic` in `scripts/miss-e2e.test.py` | red: `line 105 (python poll loop)` |
| PowerShell, `Start-Sleep` in `scripts/install.test.ps1` | red: `line 158 (powershell sleep)` |
| A shell fixture that sleeps | red: `line 2 (shell sleep)` |
| A Ruby test | red: `no detector reads this language` |
| A listed pause taken out of `brain-reflex/tests/it/carry.rs` | red: `a fixed wait still listed: ... 0 found, 1 listed` |

**The commit hook** refused a commit with a wait in each of the six languages.

**A controlled clock passes.** A Rust test that moves a day on with `FixedClock` and a `node:test` test that ticks a mocked `setTimeout` by an hour were planted. The check stayed green, and both tests ran and passed, in 0.00 s and 0.04 s. tokio's paused clock is shown on sample source only: no crate here turns on tokio's `time` feature.

**The list cannot grow.** In a clone of depth 2 with `GITHUB_ACTIONS` set, a merge that added a wait and its entry was red: `waits.toml grew: planted had 0 waits listed, now 1`. At depth 1 the check fails and asks for `fetch-depth: 2`, so it never passes by being unable to look. The scratch commits for this one case were made with the scratch clone's hooks off, because the hook refuses such a wait.

**The tests of the check fail when a detector is taken out.** Each of the 28 detectors was removed in turn, and each time `every_detector_finds_its_wait_and_no_other_does` failed. So did a test when a new wait, a fixed wait or a longer list was let through, and when the controlled clock excused everything or nothing.

The message on a new wait:

```
a new wait: crates/brain-names/tests/it/main.rs, in planted: 1 found, 0 listed: line 7 (rust sleep)

Do not wait a fixed time in a test.
  - A test about time uses a clock it controls: brain_platform::clock::FixedClock or another passed-in clock, tokio's start_paused and advance, node:test's mock.timers.
  - A test that waits for something waits for the event itself: a channel's recv, a join, a child's exit, a line it prints. The runner ends a test that hangs.
  - How fast something is belongs in a benchmark.
crates/brain-repo-rules/waits.toml lists the waits that are left. It may only shrink.
```

## What the check cannot see

- **A speed check.** An assertion that something took under a second is no pause, so it passes. About 48 lines in 25 files compare an elapsed time today, some of them the deadline of a listed poll.
- **A wait swapped for another in the same function.** The count stays the same.
- **A wait in the code under test**: a debounce, a retry, or a `BRAIN_TEST_..._MS` variable a test sets and then waits out.
- **A helper's time outside Rust.** In Python, Swift, Node and shell a helper's own wait is found, but not the calls that hand it a number. In Rust a time that only reaches a loop's deadline is not followed to its callers.
- **A wait by another name**: a macro, a dependency's own helper, a `sleep` method on a real clock kept in a variable, `PRAGMA busy_timeout`, `curl --max-time`, or `select` with a time.
- **A poll with no clock in it**, such as a loop that reads a file until it changes.
- **A test script whose name does not say so**, and the other workflows, which wait on GitHub and run no tests.
- **What is staged.** The hook reads the files in the checkout, as its lint does, so a wait staged and then removed is caught in CI and not in the hook.
- **Whether a reason is true.** The check asks that each entry has one. The events in the list were read from each test's source and not tried.

It can also be wrong the other way: it reads patterns, not types, so a method named `timeout` that waits for nothing would be red.

## What was run, and what was not

Run on Linux, and passed:

- all of `brain-repo-rules`, clippy over the whole workspace, `cargo fmt`, and shellcheck on the scripts changed here
- every `scripts/*.test.sh` but the three below
- every `scripts/*.test.py` but `slips-replay.test.py`

Failed here, and fail the same way on main without this change:

- `fetch-ort.test.sh` and `fetch-models.test.sh`: this machine's `rm` is not where their stubbed path can find it
- `sign-macos.test.sh`: it needs macOS tools, `uuidgen` first

Not run:

- CI itself. A branch with no pull request starts none, so the required checks have not yet run on this change.
- `slips-replay.test.py`, which needs a built brain
- the PowerShell and Swift tests, whose tools are not on this machine
- the other crates' tests, which this change does not touch
- the check on macOS and Windows
