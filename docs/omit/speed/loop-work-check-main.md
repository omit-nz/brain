# CI speed: the loop work check and its fix, on main

Branch `speed/loop-work-check-main`, cut from main at `76ec2384`. Measured on 29 December 2026 on a four-core Linux machine, debug build.

**The check is red with the sessions read back on the loop and green without, on this branch.** The daemon now marks its own turns, so the check no longer guesses them from the order of system calls. One limit was raised, the fixed room of a turn, from 150 calls to 300; the fault makes over 12,000 at this size. No hosted run has been made of this commit by its author. One was made of the old branch merged with the fix, before main (run 52151826234): Ubuntu green, the check 11.2 s, 3,010 tests passed.

## Red and green

3,001 notes, 1,600 sessions, 1,000 projects, 1,000 memories. "On the loop" is this branch with the session reading put back there.

| Turn | On the loop | With the fix | Allowed |
|---|---|---|---|
| No pass, no look at the followed memory | 12,227 calls on files, 3,400 on the databases | 10 on files, none on the databases | 300 and 100 |
| A look | not reached | 28,092 on files, 87 on the databases | 28,600 and 200 |
| A pass | not reached | 16,143 on files | 16,677 |
| A pass and a look | 56,551 on files | 44,331 on files | 44,977 |
| Runs | 1, red in 12 s | 10 alone and 10 beside other tests, all green | |

The check took about 20 s green. At 81,001 notes and 7,500 sessions it was run once, with the fix: green in 4 min, 10 calls in an idle turn. `docs/loop-work-check.md` has the other turns and what else was tried.

## The mend round

| Asked | Done |
|---|---|
| The daemon marks its turns | `told` marks each turn, pass and look, in one write each, in a debug build with `BRAIN_TEST_LOOKS` set. The order parser and its tests are gone. All four conditions are met: see `docs/loop-work-check.md`. |
| More room for fixed calls | `SLACK` is 300. The failure message names the file, the constants, the document and both ways out. The numbers of folders, projects and memories went up, so that a job with one call for each thing still never fits. That took the check from 12 to 20 s. |
| No wait without bound | With no turn in 45 s, or 60 turns without what it waits for, it fails and says so. |
| Four fixed waits in `sessions.rs` | None is left: see below. |
| What was already said, after a panic | The loop and the reading share the set, so nothing in it is lost. The panic has its own line, `sessions: the reading stopped part-way`, said once like the others. |
| The lock order | Confirmed, and said at `take_file`. See below. |
| `give_way` | Tested. Each of the two threads says that it gave way and whether the system took it. Taking either call out turns `the_reading_of_sessions_and_the_recheck_give_way` red, on Linux too. Whether macOS took it is asked of macOS there, and has not been run. |
| `strace` in CI | `scripts/install-strace.sh` tries five times. `scripts/install-strace.test.sh` holds it, and is red on the old line. |

**The waits.** Three were replaced by an event, and one by a time that is measured:

- One reading at a time: 31 looks for requests, which are never less than 100 ms apart, so the wait of 3 s has gone by. The same test now also counts the loop's turns, so a loop that spins is seen on every system, not on macOS alone.
- A daemon that starts over: the two waits are gone. It says when it stands waiting for the reading, and the reading's own line must come before the first turn over the new folder.
- A reading that stops part-way: the next one is held at a gate, and must come 3 s or more after the one that stopped was let go. The test slept 2 s of a 5 s wait before.

Two of these still take 3 s, because the daemon's own wait between readings runs on the system's clock. `serve` has no controlled one for its waits.

**The lock order.** The reading takes `brain.db`'s write and then `cache.db`'s. This was read, not run: in a pass over the notes every transaction writes only one of the two, the look for the vault takes `brain.db`'s alone, and the embedding writes only `cache.db`. The reading's other steps take `brain.db`'s first or one at a time; the scrub commits `cache.db` before it writes `brain.db`. So nothing asks for `brain.db`'s write while it holds `cache.db`'s.

**What a save can still wait for.** It no longer waits for past sessions to be listed or read. It can still wait for a database's write lock that the reading holds:

- While a file's words are stored, both databases are held. That is short.
- The worst is the scrub, once after each update: it holds `cache.db` while it looks for keys in every exchange held, and that grows with them. How long it takes was not measured.
- A pass that waits more than 5 s for a lock fails, says so and is tried again 6 s later.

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

This is what the first round did. The marks have since replaced both.

- The index moved to `cache.db`. The check waited for `index-2.db`, saw no turn and was stopped at 120 s. It takes the name from `brain_index::files` now.
- `Vault::open` now looks at the folder with the same call that begins a turn of the loop. A job on the loop that waits, reads the config and opens the vault for each thing would have been cut into small turns, each under the bound. The check tells the two apart, and a test that was red without that holds it.

## What was run

On this commit, as an ordinary user, with ONNX Runtime:

| Run | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings`, without and with `--features team-sync` | clean |
| `cargo nextest run --workspace --locked` | 5,247 passed, none failed, 18 skipped |
| `cargo nextest run -p brain --locked --features team-sync` | 2,522 passed, none failed, 3 skipped |
| `cargo clippy -p brain-platform --all-targets` for macOS, from Linux | clean |
| `scripts/install-strace.test.sh`, and `shellcheck` on both new scripts | passed |
| The changed tests, 27 with the check, 8 times over before the last of them was added | all green |

Each new or changed test was red with its behaviour broken: the reading put back on the loop, a mark in pieces, no wait for the reading at a start over, two readings at once, a loop that spins, the next reading counted from the last one's start, a stopped reading tried again at once, the set lost, the line taken out, and each `give_way` call taken out.

## What was not run

- Anything on macOS or Windows, a release build, the other script tests, the doc tests, and a hosted run.
- The full size without the fix, and the check while other programs hold the databases' locks, on this branch.
- The new CI step on a hosted runner, with apt itself failing.
- The tests built for macOS alone, over 80 of them. This branch's own are `giving_way_lowers_the_calling_thread_alone`, `a_daemon_takes_its_login_item_out_of_the_background`, `a_daemon_under_brain_home_leaves_anothers_login_item`, and the processor time part of `one_session_reading_runs_at_a_time_and_the_next_waits_from_its_end`. The rest are main's: 32 of the 41 in `service.rs`, and some in `mcp.rs`, `share.rs`, `update.rs`, `setup_window.rs`, `daemon.rs`, `names.rs`, `follow/clearing.rs`, `import/clear.rs` and `brain-platform`.

In a throwaway copy with the macOS conditions switched on, `service.rs`'s tests and this branch's three in `crates/brain` ran on Linux: 41 of 42 passed. The other, `a_made_up_home_is_refused_by_the_user_database`, asks macOS's own user database. That shows the logic, not launchd. Whether macOS lowers the thread's priority has not been seen on this branch.

## For a release note

After the update that brings this, the daemon stays in the background until the person logs in again or runs `brain start`.

It serves principle 2, never in the way: a save no longer waits for past sessions to be read. It can still wait a moment for a database they are being written to, longest once after an update.
