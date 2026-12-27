# No arbitrary waits in test code

A test never waits a fixed time. A test about time uses a clock it controls. A test that waits for something waits for the event itself. How fast something is belongs in a benchmark. This page says what holds the rule, what it found when it was built, and what it cannot see.

427 waits are listed: 18 stay, 409 are still to be fixed. The list had 402 before the check was mended the first time, 400 after it, and 427 since #424 merged and brought its 27. None was fixed. Beside them, the waits of 32 open pull requests are listed by number, 200 once those of the one each stands on are left out.

## What holds it

- **The check** is `waits::no_test_waits_a_fixed_time` in `crates/brain-repo-rules/tests/source/waits.rs`, one more scan beside the source scans that were there.
- **The list** is `crates/brain-repo-rules/waits.toml`. Each entry has the file, the count, the missing event, the reason, and how many waits each function has. `[[stays]]` holds the waits with no event to wait for, `[[fix]]` the ones still to be fixed, and `[pull.<number>]` those of the pull requests that were open when the check came.
- **A new wait is red, and so is a fixed one that is still listed.** The count is held per file and function, so a wait taken out of one pays for none in another, not even in a function of the same name.
- **The list only shrinks.** `waits::the_list_of_waits_only_shrinks` compares it with the commit the change started from. A file that git says was renamed keeps its waits, also those listed under a pull request, and its entries take the new path. One renamed onto another takes none of the other's, and the other's are gone only when more than half its lines are. A file folded into one that is still there adds its own to that one's. An entry may move from `fix` to `stays`. A renamed function counts as new, and so does one moved to another file.
- **A git that cannot answer is red.** Only a base that is there and has no list is taken for one without a list.
- **A test in a language the check cannot read is red**, so a new language needs a detector first.
- **A clock gets one real wait.** A `[[stays]]` entry with `because = "clock"` names its clock and holds one wait, and a second for the same clock is refused. There is none today. Such a test keeps the name of a test already listed, since the list may not grow.

### Where a change starts, and which pull requests are in it

| Run | Compared with | Pull requests that come in |
|---|---|---|
| A pull request | `HEAD^1`, the base it is merged into | its own number, from the event |
| The merge queue | the group's `base_sha` | each one merged between there and `HEAD` |
| A push to main | the commit main was on | each one merged between there and `HEAD` |
| A person's computer | where the branch left `origin/main`, or `HEAD` without one | any, since a branch does not know its number |

The queue and the push read the numbers from the first line of each merge on top of the base, `Merge pull request #<number> from`. Only merges into main are read, never a commit inside a pull request or one that is no merge, so a branch cannot pose as another. The number in the queue's own branch name is not used: a batch carries the last one's.

### Waits that open pull requests hold

`[pull.<number>]` lets a wait in with that pull request and no other. Nothing in the pull request has to change.

- **One that stands on another** says so with `on`, and brings the other's waits too. Its own entry holds only what it adds.
- **Once one has merged**, its waits are on main and not yet in the first part. A listed wait the base already has is let through, so the next change is green whoever makes it. One more in the same place is red.
- **A merged one's waits count once.** The merges on the base name the pull requests that are there. Those, and the ones they stand on, bring nothing more to one that stands on them.
- **An entry of the first part covers its waits on the base also where a change lowers it.** What it no longer lists is not taken for a merged pull request's.
- **The next change to the list moves them** to `[[fix]]` or `[[stays]]`, each with its event and reason, and takes them out of this part. The two parts together may not grow, so a wait is never in both.
- **A merged one's entry goes only with its wait, or to the first part.** Taken out with the wait left, it is red, and the wait takes no other pull request's room. A count that is higher than the waits left may be lowered to what is left.
- **This part only shrinks.** No number, no wait and no `on` may be added.
- **It holds only what can come into main.** #440, #460 and #482 go into the 0.13 release line and are not listed. #460 is no twin of #440 for main: it stands on `work-graph-0-13`, a branch of that line.
- **A broken entry is refused**, never passed over: a number that is not above zero, an `in` that holds no files, also beside an `on`, a file with no counts.

Three of the 32 also take out waits that the first part lists: #222, #391 and #412. All three conflict with main, and take those out of the list when they settle that, as any fix does.

### Which required check carries it

`test (ubuntu-24.04)`. The check is an ordinary test of `brain-repo-rules`: `linux-build` builds it, a `linux-shard` runs it, and `test (ubuntu-24.04)` passes only when all of them did. On a pull request that is ready, and in the merge queue, `test (macos-15)` and `test (windows-2025)` run it too. No ruleset changed.

It runs whatever a change touches. `ci.yml` has no path filter on `push`, `pull_request` or `merge_group`, `linux-build` and `linux-shard` have no condition, and a draft runs Linux. The one job with a filter of its own is `meet`, which the check does not use. So a change to a Swift, Python, shell, Node or PowerShell test alone runs the check as a Rust one does. The jobs that run it check out all of history, since a batch of the queue is several merges long. `a_change_to_any_file_runs_the_wait_check` in `rules.rs` fails if a path filter, a condition or a shallower checkout is added.

A push to main that the queue has passed on the same commit skips it, as it skips the other Linux tests.

### In the commit hook

`.githooks/pre-commit` and `lefthook.yml` both run `scripts/no-waits.sh`, which runs the same tests unless every staged file is data, such as Markdown or JSON. So a test in a language the check cannot read is refused here too. It takes about 2 seconds once built. The first run builds the crate, about a minute.

## What it finds

| Language | Found |
|---|---|
| Rust | `sleep` by any path or alias, `park_timeout`, `recv_timeout`, `wait_timeout`, socket, SQLite and command timeouts, tokio's timers, `yield_now` and `spin_loop`, loops that ask the clock, `try_recv`, `try_wait` or a flag, and calls that hand a fixed time, other than none, to a helper that waits |
| Node | `setTimeout`, `setInterval`, `Atomics.wait`, `scheduler.wait`, `AbortSignal.timeout`, `timeout:` options, loops on `Date.now` |
| Shell | `sleep`, also by a path, as a condition or after `run:`, `timeout`, `read -t`, empty `while` and `until` loops that read no input, in scripts and in `ci.yml` |
| Swift | `Task.sleep`, `Thread.sleep`, `usleep`, `asyncAfter`, `Timer`, `timeout:`, `Task.yield`, loops on the clock |
| Python | `time.sleep` by any alias, `asyncio.sleep`, `timeout=`, `wait(5)`, `join(5)`, `threading.Timer`, `signal.alarm`, loops on the clock |
| PowerShell | `Start-Sleep`, `Thread.Sleep`, `-Timeout`, `WaitForExit(5000)`, loops on the clock |

It also reads the scripts that tests hold in strings, so a stand-in written by a Rust test that runs `sleep 60` is found.

Test code is every file under a `tests`, `test`, `__tests__`, `fixtures`, `fuzz` or `*Tests` folder, every `*.test.*`, `*.spec.*`, `*_test.*`, `*-e2e.*`, `test_*` and `conftest.*`, the parts of `src/` that are built only for `#[test]`, `cfg(test)` or the `testing` and `count-syncs` features and the modules they declare, `ci.yml`, `upgrade-check.sh`, and `push-wake.py`, a proof with a pass and a fail. `perf-bench.py` and `room-wake.py` measure how long something takes, so they are benchmarks and are not read.

A wait on a controlled clock passes: tokio's timers under `start_paused` or `time::pause`, Node's timers after `mock.timers.enable` for that timer, and `sleep` on a clock that is passed in.

## The waits found

Times are read from the source, not measured. These are the 427 in the first part. *Spent in full* is a pause, or a limit where nothing may come; each is counted once, so one in a loop or a helper costs more. *Parked* is a helper process or stand-in that sleeps until the test ends it. *Bound* is a limit that ends when the event comes. 17 waits take their time from a variable and count as 0.

| Language | Waits | Spent in full | Parked | Bound | Poll with no pause |
|---|---|---|---|---|---|
| Rust | 391 | 229, 258.37 s | 10 | 140 | 12 |
| Python | 28 | 15, 56.44 s | 2 | 11 | 0 |
| Swift | 5 | 4, 0.18 s | 1 | 0 | 0 |
| Shell and the workflow | 2 | 2, 1 s | 0 | 0 | 0 |
| PowerShell | 1 | 0, 0 s | 0 | 1 | 0 |
| Node | 0 | 0, 0 s | 0 | 0 | 0 |
| All | 427 | 250, 315.99 s | 13 | 152 | 12 |

### Per file, slowest first

| File | Waits | Of them stay | Spent in full | Longest of those | Longest parked | Longest bound |
|---|---|---|---|---|---|---|
| `crates/brain/tests/it/daemon.rs` | 34 | 3 | 82.47 s | 14 s | 0 s | 0.3 s |
| `crates/brain/tests/it/room_watch.rs` | 90 | 0 | 71.6 s | 5 s | 0 s | 20 s |
| `scripts/push-wake.py` | 10 | 10 | 56.3 s | 20 s | 0 s | 0 s |
| `crates/brain/tests/it/listen.rs` | 65 | 0 | 42.3 s | 4 s | 0 s | 20 s |
| `crates/brain/tests/it/calls.rs` | 4 | 0 | 6.54 s | 6 s | 0 s | 0 s |
| `crates/brain/tests/it/setup_window.rs` | 25 | 0 | 4.95 s | 0.5 s | 0 s | 0 s |
| `crates/brain-index/tests/it/sessions.rs` | 8 | 0 | 4.52 s | 3 s | 300 s | 0.2 s |
| `crates/brain/tests/it/memory_trim.rs` | 2 | 0 | 4 s | 2 s | 0 s | 0 s |
| `crates/brain/src/calls.rs` | 1 | 0 | 3.85 s | 3.85 s | 0 s | 0 s |
| `crates/brain/tests/it/remote.rs` | 24 | 0 | 3.76 s | 1.5 s | 0 s | 30 s |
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
| `crates/brain-platform/tests/it/screen_linux.rs` | 4 | 0 | 1 s | 1 s | 0 s | 0 s |
| `crates/brain/tests/it/mcp.rs` | 12 | 0 | 0.72 s | 0.5 s | 60 s | 0 s |
| `crates/brain/tests/it/follow.rs` | 1 | 0 | 0.7 s | 0.7 s | 0 s | 0 s |
| `crates/brain/tests/it/scheduled.rs` | 2 | 0 | 0.55 s | 0.5 s | 0 s | 0 s |
| `crates/brain/src/remote.rs` | 3 | 0 | 0.5 s | 0.5 s | 0 s | 5 s |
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
| `crates/brain-platform/tests/it/screen_mac/applescript.rs` | 2 | 0 | 0.05 s | 0.05 s | 60 s | 0 s |
| `crates/brain-index/tests/it/infer.rs` | 2 | 0 | 0.04 s | 0.04 s | 0 s | 0 s |
| `crates/brain-index/tests/it/fold.rs` | 3 | 0 | 0.03 s | 0.01 s | 0 s | 0 s |
| `plugins/meet/Tests/MeetCoreTests/RecordTests.swift` | 2 | 0 | 0.02 s | 0.02 s | 5 s | 0 s |
| `crates/brain/tests/it/room.rs` | 3 | 0 | 0.02 s | 0.02 s | 0 s | 20 s |
| `crates/brain/src/push.rs` | 1 | 0 | 0.02 s | 0.02 s | 0 s | 0 s |
| `crates/brain/tests/it/record.rs` | 1 | 0 | 0.02 s | 0.02 s | 0 s | 0 s |
| `crates/brain-reflex/tests/it/carry.rs` | 2 | 0 | 0.01 s | 0.01 s | 0 s | 0 s |
| `crates/brain-index/tests/it/migrations.rs` | 1 | 0 | 0.01 s | 0.01 s | 0 s | 0 s |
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
| 20 s | `scripts/push-wake.py:308` | `main` |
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
| 5 s | `scripts/push-wake.py:242` | `idle_turns` |
| 5 to 20 s, at random | `scripts/push-wake.py:289` | `main` |
| 5 s | `scripts/push-wake.py:330` | `main` |
| 4 s | `crates/brain/tests/it/listen.rs:178` | `a_listener_holds_a_status_post_until_one_is_due` |
| 4 s | `crates/brain/tests/it/listen.rs:190` | `a_listener_counts_the_batch_in_minutes` |
| 4 s | `crates/brain/tests/it/listen.rs:219` | `a_lost_batched_follow_opens_no_gate` |
| 4 s | `crates/brain/tests/it/room_watch.rs:1259` | `a_gated_post_stays_unseen_and_prints_with_the_next_batch` |
| 4 s | `crates/brain/tests/it/room_watch.rs:1278` | `the_window_batches_two_posts_into_one_wake` |
| 4 s | `crates/brain/tests/it/room_watch.rs:1296` | `red_from_holds_a_red_post_from_a_sender_it_does_not_name` |

### The 18 that stay

| Why | Waits | Where |
|---|---|---|
| Claude Code, another program, does not say when it is ready or idle. One of the ten spaces the posts of the proof at random | 10 | `scripts/push-wake.py` |
| The system does not say when its file clock has ticked, and not every system lets a creation time be set | 3 | `store.rs` in brain-index, `main.rs` in brain-platform |
| macOS does not say when it has nothing more to report of a folder | 3 | `daemon.rs` in brain |
| gnome-shell does not say when its socket is up or its window is active | 2 | `ci.yml`, `screen_wayland.rs` |

## What the check cannot see

These are known limits. None of them changes what the check finds on main today.

- **A speed check.** An assertion that something took under a second is no pause, so it passes.
- **A wait swapped for another in the same function.** The count stays the same.
- **A wait in the code under test**: a debounce, a retry, a limit the test hands to the program's own function, or a `BRAIN_TEST_..._MS` variable a test sets and then waits out. A part built with `any(test, target_os = "linux")` is the program's.
- **A helper's time outside Rust.** In Python, Swift, Node and shell a helper's own wait is found, but not the calls that hand it a number. In Rust a time that only reaches a loop's deadline is not followed to its callers, nor one handed to a call with type parameters or to a parameter taken apart by a pattern.
- **A wait by another name**: a macro, a dependency's own helper, a `sleep` method on a real clock kept in a variable, `PRAGMA busy_timeout`, `curl --max-time`, `select` with a time, `libc::usleep`, or Windows' `Sleep`.
- **A spelling main does not use.** Each was looked for on main, and none is there:
  - Rust: `::std::thread::sleep` from the root, an import over several lines, a bare `timeout` or `interval` after a `use`, a raw C string, a `where` clause with a comma before the body of a test in `src/`, a sleep named by a pair of strings.
  - Rust, a closure bound that returns a tuple: a time handed to `fn held<F: Fn() -> (u8, u8)>(f: F, d: Duration)` is not followed to its callers.
  - Rust, a match arm with `<`: `#[cfg(test)] n if n < 3 => a(),` in `src/` takes the arms after it for test code.
  - Rust, a byte slice: `[b"sleep", b"60"]`. `b"sleep 60"` is found.
  - Python: `asyncio.timeout`, `wait_for`, `join` or `settimeout` with a name for its time, `select` with a bracket in it, an import over several lines, `trio` and `anyio` by alias. `wait(None)` would be found and is no wait.
  - Node: another name for `setInterval`, `const wait = setTimeout`, code inside a template string, a pattern after `return`.
  - Shell, a `timeout` by its path: `/usr/bin/timeout 5`.
  - Shell and PowerShell: `timeout -s TERM 5`, `read -p x -t 5`, an escaped quote before a comment, PowerShell's `sleep` alias and block comments.
  - Swift, a comma in a loop's condition: `while !done, Date() < end`.
  - Swift: a call through its module, a `timeout:` that starts with a capital, a string inside a string.
- **Any other spelling the scan misses.** The list above holds the ones that were looked for.
- **A poll with no clock in it**, such as a loop that reads a file until it changes, and a clock read on one line and compared on another. A `for` over a count that also watches a deadline is one more.
- **A controlled clock that is trusted too far.** `start_paused` and `mock.timers` excuse every wait beside them in that test but `thread::` ones, also those they do not move, such as `recv_timeout` or `Atomics.wait`. A `reset` in `afterEach` turns a test that does control its clock red. No test here uses either clock yet.
- **A test script whose name does not say so**, one with no extension in a language the check cannot read, and the other workflows, which wait on GitHub and run no tests.
- **A symlink.** It is read as the file it points to, and on the base as the path it holds. The repository has none.
- **A small file renamed onto another.** Git does not tell a rename from a change when the file that was replaced is under 400 bytes, and then its count stands. The same goes for any file with half its lines left.
- **What is staged.** The hook reads the files in the checkout, as its lint does, so a wait staged and then removed is caught in CI and not in the hook.
- **Which pull request a branch is, on a person's computer.** The hook lets in the waits of any listed one. CI does not.
- **A merge whose first line was rewritten**, or a queue set to squash or rebase. The number is then unknown, so the listed waits are red in the queue and on the push. Once they are on main all the same, the check does not know that the pull request merged: its waits count again for one that stands on it, and its entry can be taken out with the wait left. Both can use up another listed pull request's room in the same place.
- **A pull request into its parent's branch.** It is compared with that branch, which names no merged pull request. The parent's waits are there and are brought in again, so one more can pass in the same place, up to what is listed there. It is red once the pull request is compared with main.
- **A merged pull request's `on`, once its entry is gone.** The one it stood on came with it, and only that entry says so. If the other's entry is still listed, its waits count again for the next one that stands on it. Take both entries out in one change.
- **A closed pull request.** Its entry lets nothing in, and stays until someone takes it out.
- **A stack whose middle pull request is closed.** The ones above it lose what it brought. Their entry is then changed by hand, with a reviewer's word.
- **Whether a reason is true.** The check asks that each entry has one. The events in the list were read from each test's source and not tried.

It can also be wrong the other way. It reads patterns, not types, so a method named `timeout` that waits for nothing would be red. A command in a comment beside `Command::new` is read too, a wait imported twice by the same other name counts twice, and a fixture in a data format the check does not know, such as `.html`, is red until its ending is added to `DATA` and to `scripts/no-waits.sh`.

What `print_the_waits` prints is for reading only. It misreads the time of `usleep`, `WaitForExit` and a Node callback with a digit in its name.

## What the first mend changed

The count went from 402 to 400 on main, and none of the list's 72 files gained a wait.

| Entry | Before | After | Why |
|---|---|---|---|
| `an_import_and_a_follow_never_write_the_ledger_at_once` in `follow.rs` | 2 | 1 | each child is asked once whether it still runs, which is no poll |
| `two_joins_sent_together_both_land` in `listen.rs` | 1 | 0 | it tells the helper to wait no time |
| `children` in `screen_mac.rs` | under `top` | 1 | the comma in the type it returns ended the function early |

In the open pull requests of that day the count went from 478 to 431. Gone are 22 calls of a limit that is the program's own, 16 calls that say which wait to look for, 7 told to wait no time, 3 shell loops that read their input to the end, and 1 child asked once. Two are new, both `/bin/sleep 60` in a stand-in in #423.

### Each point that was looked at

Decided by running the check with and without each change, over main and over all the open pull requests.

| Point | Outcome |
|---|---|
| A comma in a type ends a function's body | mended |
| `Duration::ZERO` handed to a helper, a count handed to a helper, `try_wait` in a `for` over children, `while read` with an empty body, `any(test, ...)` taken for test code | mended |
| A parameter's text used as a pattern, which stopped the check | mended, escaped |
| The slice of an indented Python loop, and a bracket never closed at the end of a file, which stopped it | mended |
| `sleep` as a condition, after `!`, after a variable, by a path, or on one `run:` line | mended |
| Waits counted by function name over all files | mended, by file and name |
| A failing `git show` read as no list before | mended |
| The queue and a push compared with the commit before `HEAD` | mended, with where they started |
| Windows' verbatim path handed to git | mended, and shown on the path alone, not on Windows |
| A git failure says nothing of why | mended |
| No test held the comparison with the base | mended, on scratch repositories |
| The hook skips languages it does not know | mended, it runs for all but data |
| `scripts/no-waits.sh` cannot be run by its name | mended |
| `.model-cache`, which CI fills, is read whole | mended, git ignores it |
| The rule stood in the wrong part of `CODING_STANDARDS.md` | mended |
| A deeper checkout is refused by the workflow's rule | mended, all of history is what it asks for |
| Wrong reasons: `screen_linux.rs`, `applescript.rs`, `switch.rs`, `traits.rs`, `update.rs`, `clients.rs`, `share.rs`, `setup_window.rs`, `RecordTests.swift`, `perf-bench.test.py`, `push-wake.py` | mended |
| Wrong times: `push-wake.py`, `RecordTests.swift`, `calls.rs`, `screen_linux.rs`, `applescript.rs`, `setup_window.rs`, and a sum that did not add up | mended |
| What counts as test code was not told in full | mended |
| The report spoke of one machine and of checks not yet run | mended, taken out |
| The four file time waits in `mcp.rs` | left then, moved to `[[fix]]` by the second mend |
| Clocks excused too far, patterns in JavaScript, template strings, C strings, nested quotes, comments, aliases, type parameters, polls without a clock, loops of other shapes, job names with a hyphen, the times it prints | left, a limit |
| A file that cannot be read is passed over, a `[fix]` that is no list reads as empty, an unknown key in an entry is let by | left, a limit. An entry not read makes its waits red |
| The workflow's rule does not see a job deleted, a checkout of another commit or a hook line commented out | left, a limit |
| A poll loop on `exists` or a flag in the tree with no listed wait | wrong: the loops of that shape do work each round or block |

## What the second mend changed

Main was merged in with #424 and #483, as `c085ccb29b6e`, and the mend is the one commit on top of it. A file cannot name the commit it is in, so that merge is the last head this page can give.

The first part went from 400 to 427 with #424's 27 waits, all under `[[fix]]`. Four waits in `mcp.rs` went from `[[stays]]` to `[[fix]]`. Two can set an older file time. The other two take their order from the time in the correction's id, so the test can write ids of its own or hand in the clock. The part by pull request went from 38 to 34, and from 263 waits to 209: #424's 27 merged, #440's 5 and #460's 3 never come into main, #482 listed none of its own, and 19 that #409 listed again are #353's, which it now stands on.

Each test was red on the code without its mend, put back one at a time.

| Test | Red on |
|---|---|
| `a_merged_pull_requests_waits_are_on_main_before_the_list_changes` | a merged pull request's waits counted on the base and again for the one that stands on it, and the same for one that came with it. Red also when only the list before is asked, and not the one now |
| `a_commit_that_is_no_merge_brings_in_no_pull_request` | `git log` without `--merges` |
| `an_entry_lowered_with_its_wait_left_borrows_no_pull_requests_room` | only the list as it is now asked for what the base holds |
| `a_renamed_file_keeps_a_pull_requests_waits` | either rename step taken out: the one for the list's part by pull request, or the one for the waits on the base. That an entry left under the old path is red held before too, and is now tested |
| `a_file_renamed_onto_another_takes_none_of_its_waits` | the replaced file's count standing in, and a rename onto it not seen. Its last case, a file that keeps its waits though its text moved to a new one, held before too |
| `a_part_the_program_is_built_with_too_is_no_test` | `any(test, ...,)` with a comma at the end |
| `the_part_by_pull_request_only_shrinks` | a number of zero or below, `07` for 7, `on = 0`, an `in` or a file in it that is no table or is empty |
| `a_git_that_cannot_say_is_not_a_base_without_a_list` | an error that does not say `git show nope` |

git is asked for the renames once a run, and no longer once an entry. No test holds that.

Left out: the message that says "0 listed" where the part by pull request allows some, and `core.quotePath`.

## What the third mend changed

The mend is the one commit on top of `2276159326cf`. A file cannot name the commit it is in, so that is the last head this page can give.

The first part is still 427. The part by pull request went from 34 to 32, and from 209 waits to 200: #379 and #454 were closed without merging. #379 held 9 and #454 none, and no other stands on either.

Each test was red on the code without its mend, put back one at a time.

| Test | Red on |
|---|---|
| `a_file_folded_into_another_leaves_that_one_its_waits` | a file's count dropped whenever git reads a rename onto it: "grew: had 0 waits listed, now 1". Red also when the two files' counts are not added up, and when the lines the renamed file brought are taken for the other's |
| `a_file_renamed_to_a_path_only_a_pull_request_adds_leaves_it_its_waits` | a count dropped for a path the base does not have |
| `the_part_by_pull_request_only_shrinks` | `on = 8` with an empty `in` taken for a good entry |
| `a_merged_pull_requests_entry_goes_only_with_its_wait` | an entry taken out with its wait left: no complaint where there must be one. Red also when a wait that another merged entry still covers is counted as left. The other cases, an entry that goes with its wait or to the first part and an open pull request that takes out its own, held before too |
| `a_part_the_program_is_built_with_too_is_no_test` | a comment after the last comma of an `any(...)` read as one more part |
| `a_merge_that_names_no_possible_number_brings_in_no_pull_request` | a number of 40 digits, which stopped the check |

The limits on a parent's branch, on squash merges and on a lost `on` were each seen on a scratch repository. No test holds them.

## What was looked at after the third mend

One test was added on top of `1547fd6b1623`, and the check itself did not change. A file cannot name the commit it is in, so that is the last head this page can give.

The report was that a stale count goes red when it is lowered to what is left: a pull request lists 2 waits and merges with 2, a later merge removes one, and a change lowers the entry to 1. `a_stale_pull_count_lowered_to_what_is_left_is_green` holds that case. **It was green on `1547fd6b1623`, not red**: `List::beside` caps what was dropped at the waits that the merged entries do not cover, and here that is none. The test is red when that cap, `clamp(0, left)`, is taken out.

Another formula was proposed for `List::beside`: `room - (had.min(room) - has).max(0)`. It was tried and not taken.

- Every count from 0 to 4 was put through both. They differ only where a change raises the first part and the base has more waits there than the first part and the merged entries list. There the proposed one always lets in fewer.
- That happens beside a pull request that was squashed, whose number the check does not know. With #7 merged, #8 squashed and one wait of each in the same place, moving #7's to `[[fix]]` is green now and red with the proposed one: "2 found, 1 listed". This was seen on a scratch repository, and no test holds it.
- The tests that were there pass with either one, also the moves to the first part and the entry taken out with its wait left, which stays red.

## What was run for the stale count

- All of `brain-repo-rules`, clippy over the whole workspace and `cargo fmt`: passed, on Linux.
- Every `scripts/*.test.sh`: 16 of 19 passed, `verify-mcpb.test.sh` after `npm ci --ignore-scripts` in `mcpb/tool`, as CI does. `fetch-ort.test.sh` and `fetch-models.test.sh` fail because their stubbed path has no `rm` in the container, and `sign-macos.test.sh` because the container has no `uuidgen`. All three fail the same way on main.

Not run: CI, macOS and Windows, a real merge queue, the check on the listed pull requests, `scripts/test.sh`, since the container has no `cargo nextest` and `cargo test` was used, shellcheck, the Swift, PowerShell, Node and Python tests, and the other crates' tests. No file they read changed but this page.

## What was run for the third mend

- All of `brain-repo-rules`, clippy over the whole workspace and `cargo fmt`: passed, on Linux.
- The check on the 32 listed pull requests, each merged into this branch as GitHub does. Four merge with no conflict, #368, #426, #472 and #478: each was green under its own number and red under another. The other 28 conflict and were not run.
- Every `scripts/*.test.sh`: 16 of 19 passed. `fetch-ort.test.sh` and `fetch-models.test.sh` fail because the container's `rm` is not where their stubbed path finds it, and `sign-macos.test.sh` because the container has no `uuidgen`. All three fail the same way on main.

Not run: CI, macOS and Windows, a real merge queue, shellcheck, the Swift, PowerShell, Node and Python tests, and the other crates' tests. No file they read changed but the list and this page.

## What was run for the second mend

- All of `brain-repo-rules`, clippy over the whole workspace and `cargo fmt`: passed, on Linux.
- The check on the 34 listed pull requests, each merged into this branch as GitHub does. Four merge with no conflict, #368, #426, #472 and #478: each was green under its own number and red under another. The other 30 conflict and were not run that way. The waits listed for #409 and #353 were compared with #409's head as it is, and match.
- Every `scripts/*.test.sh`: 16 of 19 passed. `fetch-ort.test.sh` and `fetch-models.test.sh` fail because the container's `rm` is not where their stubbed path finds it, and `sign-macos.test.sh` because the container has no `uuidgen`. All three fail the same way on main.

Not run: CI, macOS and Windows, a real merge queue, shellcheck, the Swift, PowerShell, Node and Python tests, and the other crates' tests. No file they read changed but the list and this page.

## What was run for the first mend

- All of `brain-repo-rules`, clippy over the whole workspace, `cargo fmt`, and shellcheck on the two scripts changed here: passed, on Linux.
- Each new test fails on the check as it was. The tests of where a change starts and what comes in were tried by breaking each rule in turn, and each break turned one red.
- The check on the 17 open pull requests that merge with this branch, each merged into it as GitHub does: green under its own number. The five that hold waits were red under another number. #424 and #478 in one batch were green, and so was #478 on top of a merged #424.
- 3 million files of the tree, cut and changed at random: none stopped the scan.
- Every `scripts/*.test.sh`: 16 of 19 passed. `fetch-ort.test.sh` and `fetch-models.test.sh` fail because the container's `rm` is not where their stubbed path finds it, and `sign-macos.test.sh` because it needs macOS tools. All three fail the same way on main.
- The `scripts/*.test.py` that CI runs: passed.

Not run: CI itself, the check on macOS and Windows, a real merge queue, the Swift and PowerShell tests, `slips-replay.test.py`, which needs a built brain, and the other crates' tests, which this change does not touch.
