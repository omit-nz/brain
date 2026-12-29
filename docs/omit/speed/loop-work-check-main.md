# CI speed: the loop work check and its fix, on main

Branch `speed/loop-work-check-main`, cut from main at `76ec2384`. Measured on 29 December 2026 on a four-core Linux machine, debug build.

**The check is red without the fix and green with it, on this branch. No limit was raised.** No hosted run has been made of this branch. One was made of the old branch merged with the fix, before main (run 52151826234): Ubuntu green, the check 11.2 s, 3,010 tests passed.

## Red and green

2,201 notes, 1,600 sessions. "Without" is this branch with the session reading put back on the loop.

| Turn | Without the fix | With the fix | Allowed |
|---|---|---|---|
| No pass, no look at the followed memory | 9,228 to 9,231 calls on files, 3,401 to 3,468 on the databases | 9 on files, none on the databases | 150 and 100 |
| A pass and a look | 29,340 on files | 20,120 on files | 20,317 |
| Runs | 3, all red | 5 alone and 3 among the whole tests, all green | |

The check took 10 to 16 s green. At 80,201 notes and 7,500 sessions it was run once, with the fix: green in 3 min 31 s, 9 calls in an idle turn. `docs/loop-work-check.md` has the other turns.

## What is on the branch

| Picked | What main changed about it |
|---|---|
| `ae14007172` | Its two daemon test fixes are left out, since main has its own. The words for `ARCHITECTURE.md` are in `processes/transcripts.md`. |
| `d018cf9309` | Only the line in `sessions.rs`. Main's linked folder test already waits for the watcher's own report. |
| `f2afa28cb4` | Fitted to main's launchd code, below. Its debounce test is left out, since main has a later one. |
| `45b2ee6c8a` | The words are in `processes/transcripts.md` and `crates/brain-platform/CONTEXT.md`: `ARCHITECTURE.md` has 2 bytes to spare under its limit. |
| `d5150108e3` | `strace` is installed in the Linux shards, which run the tests on main. |
| `99ad2f5033`, `27432d497d`, `bd7d033c6c` | As they were, but for one field main added to the tests' home. |

`35c725a57b`, `8c409d09f4`, the 0.14.1 version and its release note are left out. Three commits are new: the check fitted to main, the line in `CODING_STANDARDS.md`, and this report.

The commits that only add the check (`d5150108e3` to `bd7d033c6c`) do not pass it by themselves. It saw no turn on main until the commit after them.

## The login item

The daemon rewrites an earlier release's login item from background to normal priority when it starts. On main it does so only where `brain start` would be let:

- A brain run with `BRAIN_HOME` leaves another brain's item as it is, byte for byte. `another_brains_login_item_keeps_its_priority` holds it on every system, for the person's own item and for another scratch brain's. It was red with the guard taken out. `a_daemon_under_brain_home_leaves_anothers_login_item` holds it for a whole daemon, on macOS.
- A brain whose `HOME` is not the account's home folder changes nothing, as pull request 478 has it for start, stop and restart.
- The person's own brain, with no `BRAIN_HOME`, may rewrite the item whoever wrote it, as it may take it back with `brain start`.

## The check, fitted to main

- The index moved to `cache.db`. The check waited for `index-2.db`, saw no turn and was stopped at 120 s. It takes the name from `brain_index::files` now.
- `Vault::open` now looks at the folder with the same call that begins a turn of the loop. A job on the loop that waits, reads the config and opens the vault for each thing would have been cut into small turns, each under the bound. The check tells the two apart, and a test that was red without that holds it.

## What was run

| Run | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings`, without and with `--features team-sync` | clean |
| `cargo nextest run --workspace --locked`, an ordinary user | 5,244 passed, none failed, 18 skipped |
| `cargo nextest run -p brain --locked --features team-sync`, the same user | 2,519 passed, none failed, 3 skipped |
| `cargo clippy -p brain-platform --all-targets` for macOS, from Linux, at the commit that fits the login item | clean |

An earlier whole run as root had 27 failures. Four were this branch's own, against the repo's rules, and are mended. The other 23 passed as an ordinary user.

## What was not run

- Anything on macOS or Windows, a release build, the script tests, the doc tests, and a hosted run.
- The full size without the fix, and the check while other programs hold the databases' locks, on this branch.
- The tests built for macOS alone, over 80 of them. This branch's own are `giving_way_lowers_the_calling_thread_alone`, `a_daemon_takes_its_login_item_out_of_the_background`, `a_daemon_under_brain_home_leaves_anothers_login_item`, and the processor time part of `one_session_reading_runs_at_a_time_and_the_next_waits_from_its_end`. The rest are main's: 32 of the 41 in `service.rs`, and some in `mcp.rs`, `share.rs`, `update.rs`, `setup_window.rs`, `daemon.rs`, `names.rs`, `follow/clearing.rs`, `import/clear.rs` and `brain-platform`.

In a throwaway copy with the macOS conditions switched on, `service.rs`'s tests and this branch's three in `crates/brain` ran on Linux: 41 of 42 passed. The other, `a_made_up_home_is_refused_by_the_user_database`, asks macOS's own user database. That shows the logic, not launchd. Whether macOS lowers the thread's priority has not been seen on this branch.

## For a release note

After the update that brings this, the daemon stays in the background until the person logs in again or runs `brain start`.

It serves principle 2, never in the way: a save no longer waits for past sessions to be read.
