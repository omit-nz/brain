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

## On 500, 472 and 488

Branch `side/503-on-500-472-488`, made ahead of time on 29 December 2026: this branch at `160adc9b` with `side/500-on-472-488` at `cecfbcc9` merged in. The merge commit is `a79389ad`. All above is of this branch on main; this part is of the merge.

**The check holds, and no limit was raised.** The merged side adds nothing to a turn of the loop. Each kind of turn made as many calls on files as before, to within one.

### The conflicts

| File | Chosen | Why |
|---|---|---|
| `daemon.rs`, the import of `std::io` | Both: `Read` and `Write` | The marks need `Write` for their one write, and the control endpoint needs `Read`. |
| `daemon.rs`, `run()` | The lock, the plugins, the login item's priority, the launch files, then the web host and the control endpoint | The merged side's order is kept whole. The login item comes after the lock, so a daemon that only waits behind another rewrites nothing. It comes before the launch files, so those are still cleared right before the host starts. |
| `tests/it/daemon.rs`, `Reaped` | 503's, with its field open to the other tests | `loop_work.rs` makes one. The merged side needs only the type. |
| `processes/transcripts.md` | 503's text, with the merged side's one clause on `writer.lock` in place of "for its whole life" | Each side changed a different sentence. 503 says where sessions are read, the merged side when the lock is held: not before setup. |

### What merged cleanly and was read

- **`run()` and `serve`.** `serve` no longer takes `daemon.lock`; `run()` does, once, right after it makes the data folder private. `say_up` is called in two places, both after it: once the store is open, and as the wait for setup begins.
- **An update.** `serve` waits for a reading of sessions as it returns, and only then does `hand_over` let go of the endpoint, the host and the lock. So no reading runs beside the next release. While a daemon waits for setup there is no reading.
- **`service.rs`.** `check_owner` is 503's two halves with the merged side's typed refusals in them. `raise_priority` still leaves alone another brain's item and a home that is not the account's. `start` writes `Standard`.
- **`process.rs`.** `give_way` and the new `detach` do not touch each other. Both calls to `give_way` are there, in the session reading and the recheck.
- **The rest of 503.** The set of said failures, the three marks and the order in `take_file` are as they were.

### The loop

| Most calls in a turn, on files and on the databases | 503 alone | The merge | Allowed |
|---|---|---|---|
| No pass, no look | 10 and none | 10 and none | 300 and 100 |
| A look | 28,092 and 87 | 28,092 and 87 | 28,600 and 200 |
| A pass | 16,142 and 541 | 16,143 and 788 | 16,677, not bound |
| A pass and a look | 44,331 and 2,266 | 44,331 and 2,267 | 44,977, not bound |
| Before the loop | 239 and 6,143 | 260 and 6,157 | not bound |

"503 alone" is one run on the same machine. The merge is the most of seven, but its turn with a pass alone was seen in one of them.

- The 21 more calls on files are made once, before the loop. The new work there is the private data folder, the launch files, the control endpoint, the look for a config and `daemon.up`.
- The web host and the control endpoint run on threads of their own. The check does not see those, as it sees no other thread.
- `sync.db` is new. No part of the daemon opens it yet. If the loop does one day, the check counts it as a database, by its name.
- The wait for setup has a loop of its own, before `serve`'s, with no mark. It reads the config every 2 s and looks for an update once a day. The check starts with a config, so it does not run that loop.
- With the sessions read back on the loop of the merge, the check is red: 12,227 calls on files and 3,400 on the databases in a turn with no pass and no look, the same as on main.

### Tests that are gone

Five tests of 503's tree are not in the merge. The merged side had taken each out or renamed it before; the merge took out none: `an_eighth_way_for_a_sync_to_fail_does_not_compile_until_it_is_placed`, `an_update_with_no_plugin_runs_nothing`, `setup_says_to_restart_a_daemon_it_did_not`, `start_refuses_without_a_config_or_index` and `update_restarts_a_loaded_daemon`.

### What was run

On the merge commit, as an ordinary user, with ONNX Runtime and the embedding model:

| Run | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings`, without and with `--features team-sync` | clean |
| `cargo nextest run --workspace --locked` | 5,438 passed, none failed, 18 skipped |
| `cargo nextest run -p brain --locked --features team-sync` | 2,713 passed, none failed, 3 skipped |
| The loop work check | 7 more runs, all green: one alone in 21 s, and three pairs side by side, one of each pair with `team-sync`, in 26 to 27 s |
| `install`, `postinstall`, `ci-queue` and `install-strace` `.test.sh`, and `web-views.test.mjs` | passed, as root |
| `cargo clippy -p brain-platform --all-targets` for macOS, from Linux | clean |

### What was not run

- Anything on macOS or Windows, a release build, the doc tests, a hosted run, and the check at full size.
- The tests built for macOS alone, `take_over.rs` and the login item's among them. The place of the login item in `run()` has no test: it does nothing on Linux.
- The other script tests, whose scripts neither side touched, and `shellcheck`, which is not on this machine.
- The new steps in `ci.yml`, the package over a running brain among them.

### The release note changes

The note above says the daemon stays in the background until the next login or `brain start`. That is no longer so for every update: `brain take-over`, which the package and `install.sh` run, writes the login item anew and loads it, where it is this brain's and loaded. It still holds for an update the daemon installs itself, and for `brain update` run from a release before `take-over`. This was read, not run.

## On main with 508

Branch `side/503-on-508`, made ahead of time on 31 December 2026: `side/503-on-500-472-488` at `6eb929ce` with main at `5bf12dbc` merged in. The merge commit is `df2deb53`. This part is of that merge.

**The check holds, and no limit was raised.** Main adds nothing to a turn of the loop. No test went red on main's new guard, so no test was moved and there is no commit for it.

### The conflicts

There were two, the two foreseen. `Cargo.lock` merged by itself and needed no edit.

| File | Chosen |
|---|---|
| `ci.yml`, the list of script tests | The lines of both sides: `install-strace.test.sh` first, then `throwaway.test.py` and `push-wake.test.py`. |
| `crates/brain-platform/Cargo.toml` | Main's comment on the keychain features and its `apple-native-keyring-store` line with `protected`. One line `libc = "0.2"`, after `objc2-foundation` in the macOS dependencies, and the other is gone. `dep:libc` is out of the `secret` feature. |

`libc` cannot be optional: `give_way` in `process.rs` calls it on macOS whether or not `secret` is on. The file is the trial's (`b8b23d4a`) but for `nix`, a macOS dependency with its comment, which main added since and git merged by itself.

### The guard

A test or a live check may run brain only inside the temporary folder. The branch's new tests start brain through `confined`, the loop work check's `strace` too, and all that run on Linux passed under it. Its two daemon tests for macOS alone use the same `Home`. That was read, not run.

### The loop

| Most calls in a turn, on files and on the databases | Before | This merge | Allowed |
|---|---|---|---|
| No pass, no look | 10 and none | 10 and none | 300 and 100 |
| A look | 28,092 and 87 | 28,092 and 87 | 28,600 and 200 |
| A pass | 16,143 and 788 | 16,143 and 795 | 16,677, not bound |
| A pass and a look | 44,331 and 2,267 | 44,331 and 2,269 | 44,977, not bound |
| Before the loop | 260 and 6,157 | 272 and 6,161 | not bound |

"Before" is the table above. "This merge" is the most of seven runs, but a turn with a pass alone was seen in one of them. The 12 more calls on files are made once, before the loop; what makes them was not looked for.

### What was run

On four cores, as an ordinary user, with ONNX Runtime and the embedding model. `fmt`, `clippy` and the script tests ran on the same files just before they were committed, the rest after.

| Run | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings`, without and with `--features team-sync` | clean |
| `cargo nextest run --workspace --locked` | 5,777 passed, none failed, 29 skipped |
| `cargo nextest run -p brain --locked --features team-sync` | 2,765 passed, none failed, 4 skipped |
| The loop work check | 7 more runs, all green: one alone in 20 s, and three pairs side by side in 27 s each, two of the pairs with `team-sync` |
| Every `scripts/*.test.sh` and `scripts/*.test.py` but `sign-macos.test.sh`, touched or not, and `web-views.test.mjs` | passed |
| `scripts/check-notices.py crates` and `scripts/crate-notices.sh check` | passed: the crate notices fit the merged `Cargo.lock` |
| `cargo clippy -p brain-platform` for macOS, from Linux: all targets, and the library alone without `secret` | clean |

By name, no test of 503's own is gone. Eight tests of the merged side are, and main had taken out or renamed each one before.

### What was not run

- Anything on macOS or Windows, a release build, the doc tests, a hosted run, and the check at full size.
- The check with the sessions put back on the loop, to see it red on this merge.
- The tests that need a keyring or a desktop, which CI runs in steps of their own, and the other tests marked to be run by hand.
- `sign-macos.test.sh`, which needs macOS, the two `.test.ps1` scripts, and `shellcheck`, which is not on this machine.

## On main with 504, and fix/windows-store-turns

The same branch, `side/503-on-508`, on 31 December 2026, from `3dd3971a`. Two merges, each with nothing in it but the merge and its resolution:

| Merge | Commit | Conflicts |
|---|---|---|
| Main at `d5e0713d` | `997df43e` | None. The tree is the one `git merge-tree` gives. |
| `fix/windows-store-turns` at `f71a8933` | `9f361be7` | One, the one foreseen: `.config/nextest.toml` |

**The check holds, and no limit was raised.** Nothing that came from main turned it red.

**The conflict.** Both sides add a block at the end of the file. Both are kept, each unchanged: the full size loop check's first, then the `windows-secret-store` group and its override. `Cargo.lock` merged by itself and needed no edit.

### The loop

| Most calls in a turn, on files and on the databases | The merge with 508 | These two merges | Allowed |
|---|---|---|---|
| No pass, no look | 10 and none | 10 and none | 300 and 100 |
| A look | 28,092 and 87 | 28,092 and 87 | 28,600 and 200 |
| A pass | 16,143 and 795 | not seen | 16,677, not bound |
| A pass and a look | 44,331 and 2,269 | 44,331 and 2,268 | 44,977, not bound |
| Before the loop | 272 and 6,161 | 272 and 6,186 | not bound |

"These two merges" is the most of seven runs whose counts were kept. None of them had a turn with a pass alone.

### What was run

On `9f361be7`, on four cores, with ONNX Runtime and the embedding model. "As an ordinary user" is said where it was so; the rest ran as root.

| Run | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean, on each of the two merges |
| `cargo nextest list --workspace --locked` | nextest 0.9.152 reads the merged config and lists the tests |
| The loop work check, as an ordinary user | 8 runs, all green: one alone in 29 s, three pairs side by side in 31 to 32 s, and one beside the tests in the next row |
| The tests of `brain-repo-rules`, `brain-chats`, `brain-platform`, `brain-whatsapp` and `brain-whatsapp-wire`, and `loop_work` and `take_over` in `brain`, as an ordinary user | 643 of 656 passed. The other 13 could not write in the checkout or start cargo as that user. Run again as root, with the rest of `brain-repo-rules` and `brain-platform`, all 412 passed. |
| Every `scripts/*.test.sh` and `scripts/*.test.py` but `sign-macos.test.sh`, and `web-views.test.mjs` | passed, three of them at a second try, below |

- `fetch-models.test.sh` and `fetch-ort.test.sh` failed as root, where this machine has a wrapper in place of `rm` that does not run on the bare `PATH` they make. Both passed as an ordinary user, who has the plain `rm`.
- `verify-mcpb.test.sh` needs `npm ci --ignore-scripts --prefix mcpb/tool` first, as CI does it. It failed without and passed with.
- `postinstall.test.sh` skips two of its cases as root. Run again as an ordinary user, it skips none and passes.

### What was not run

- The whole workspace's tests, and anything with `--features team-sync`, clippy included. The tests above are of the crates the merges touch.
- `sign-macos.test.sh` to its end. It was started and stopped at `uuidgen`, which is not on this machine. CI runs it on macOS alone.
- Anything on macOS or Windows. The override for the `windows-secret-store` group is for Windows, so here it was read and matched no test, and the tests in it that are for Windows alone were neither built nor run.
- A release build, the doc tests, a hosted run, the check at full size, the check with the sessions put back on the loop, the tests marked to be run by hand, and `shellcheck`, which is not on this machine.
