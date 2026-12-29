# The check of the daemon's loop

**On main, 29 December 2026.** Branch `speed/loop-work-check-main` has the check and the session listing fix on main. The check is red there with the sessions read back on the loop and green with the fix. A four-core Linux machine, debug build, 3,001 notes in 2,015 folders, 1,600 sessions, 1,000 projects and 1,000 memories; 81,001 notes and 7,500 sessions at full size:

| Biggest turn, on files and on the databases | Sessions on the loop | With the fix | Allowed | With the fix, full size |
|---|---|---|---|---|
| No pass and no look at the followed memory | 12,227 and 3,400, red | 10 and none | 300 and 100 | 10 and none |
| A look | not reached | 28,092 and 87 | 28,600 and 200 | 28,092 and 87 |
| A pass | not reached | 16,143 | 16,677 | none seen |
| A pass and a look | 56,551, red | 44,331 | 44,977 | 215,481, of 216,127 allowed |
| Took | 12 s | 20 s | | 4 min |

"Not reached" is a turn the check failed before it judged. The full size was not run with the sessions on the loop here.

**The daemon marks its turns.** Until this version the check worked out where a turn begins from the order of the loop's system calls. Main broke that twice, and the check then saw no turn and hung. Now a debug build with `BRAIN_TEST_LOOKS` set writes a line as each thing begins, and a release build has none of it:

| Mark | Where in `daemon.rs` |
|---|---|
| `looked: turn` | the top of `serve`'s loop, and nowhere else |
| `looked: pass` | in `pass`, right before the notes are read |
| `looked: memory` | in `follow_memory`, right before the look itself |

- `told` writes each mark in one call, and each fits in the 16 bytes `strace` shows. One in pieces is no mark: put back to `eprintln!`, no turn was seen and the check said so after 45 s.
- `strace` sees the loop's thread alone, so a mark made on another thread gives no allowance. With the look moved to a thread and one call for each of 1,000 projects left in its place, the check was red: 1,027 calls where 300 are allowed.
- A job that, for each of 400 things, waited, read the config and opened the vault was one turn, and red: 3,610 calls where 300 are allowed.

**The room was doubled.** `SLACK`, the fixed calls a turn may make, went from 150 to 300, since one kind of turn had only 197 to spare. The fault made over 9,000 calls. Every number of things in the check is now over 900, the most that `SLACK` gives any turn, and the build fails if one is not. So a job that makes one call for each note, folder, session, project or memory is over the bound in every kind of turn, which was not so for memories before.

| Turn | Spare on files | Spare on the databases |
|---|---|---|
| No pass and no look | 290 | 100 |
| A look | 508 | 113 |
| A pass | 534 | not bound |
| A pass and a look | 646 | not bound |

**When it is red.** The message names the calls and the two ways out:

- If the calls grow with the notes or the sessions, move the job off the loop.
- If they do not, raise the fixed room: `SLACK` for files or `PAGES` for databases, in `crates/brain/tests/it/loop_work.rs`. Keep three times `SLACK` under the size of the check, or raise the size with it.

**It never waits without bound.** It fails when no turn ends in 30 s and 5 ms more for each note, 45 s here, and says how many turns it saw. It also gives up after 60 turns without what it waits for. A whole run takes 14.

SQLite still makes no more than 4 calls a try for a lock on main. That was seen in one trace of a small vault with both databases' write locks held by another program.

**Hosted runs.** One was made of the old branch merged with the fix, at `62b6f41407` (run 52151826234). Its Ubuntu job was green: the check passed in 11.2 s, among 3,010 tests that all passed. None has been made of this branch on main.

**The rest of this report is the old branch's**, `speed/loop-work-check` from v0.14.0, measured on 27 December 2026 on a four-core Linux machine, debug build. "This branch", "this commit", the line numbers, the 150 calls and the sizes below are its own. What it says of how the check works is brought up to date. What was tried there and not again on main: most of the made up jobs, most of the rules taken out in turn, the check run while the databases' locks were held, and ten times a PR's size.

**The old branch is red, since v0.14.0 has no session listing fix.** The same code merged with the fix, `fix/daemon-sessions-off-loop` at `ae1400717266`, passes.

**Which numbers rest on which build.** The fix was not pushed when this report was first written, so it was built by hand from one sentence about it. Since then the check has been run against the real one: the table just below and the first table under "Can it flake" are from that. The made up jobs, the runs with the databases' locks held and the size ten times a PR's still rest on the build by hand. The two gave the same counts, to within 2 calls on files, for every kind of turn both had.

| Biggest turn with no pass and no look at the followed memory | 2,201 notes, 1,600 sessions | 80,201 notes, 7,500 sessions |
|---|---|---|
| Allowed on files | 150 | 150 |
| Allowed on brain's databases | 100 | 100 |
| v0.14.0 | 9,224 on files and 4,966 on the databases, red | 21,034 on files and 23,006 on the databases, red |
| With the fix | 8 on files, none on the databases, green | 7 on files, none on the databases, green |

## What it is

`crates/brain/tests/it/loop_work.rs`. It makes a vault and a session tree, runs `brain daemon` under `strace`, and saves a note, a session and another note while it runs. It counts every call that names a file or uses an open one: open, stat, read, write, close, `fstat`, `fcntl`. A big file is read in more calls than a small one, so a count grows with the size of the files as well as with their number. The files here are all small. `strace` runs without `-f`, so it sees the daemon's first thread and no other. That thread is `serve`'s loop.

A turn begins at the daemon's own mark, as said above, so a job on the loop is one turn whatever it does for each thing.

A turn may make 300 calls on files (150 on the old branch), and 300 more for each pass and each look at the followed memory in it, plus what grows in those two:

- a pass: 2 calls a note and 5 a folder;
- a look at the followed memory: 8 calls a project and 20 a memory.

Those four numbers are exact for what grows. The rest of each job is a fixed number of calls that the 300 covers, so a turn's count is a little over what the four numbers give:

| On the old branch, on files | By the four numbers | Counted | Allowed then |
|---|---|---|---|
| A look, 800 projects and 200 memories | 10,400 | 10,505 | 10,700 |
| A pass and a look, 2,201 notes | 19,867 | 20,188 | 20,317 |
| A pass and a look, 80,201 notes | 192,027 | 192,349 | 192,477 |
| A pass and two looks, 80,201 notes: quick turns taken as one | 202,427 | 202,708 | 203,027 |

All of them should only ever go down.

A change that adds more calls than a turn has to spare turns the check red, whether or not they grow.

A look is counted by its mark, which is made on the thread that looks. The memory trimmer's turn gives no allowance, so the look's allowance goes when the look leaves the loop.

The check also waits for the trimmer's turn, to know that a look was due. `strace` has no `-f` here, so it sees that turn only while the trimmer runs on the loop's own thread, the daemon's first. The look itself can be on any thread. A change that moves the trimmer off the loop too leaves the check waiting for a turn it cannot see. It fails closed: with the check made blind to the trimmer, it gave up after 60 turns, in 56 s. Whoever makes that change has to give the check another sign that a look was due.

A turn with no pass may also make 100 calls on brain's own databases, and 100 more for a look. A look makes 125 and any other turn makes none. The calls of a try for a lock that was refused are not counted.

Another program can hold a database's lock, so SQLite can be refused it and try again. Each try is up to 4 calls, one of them refused with `EAGAIN`, and then a sleep. The check takes those calls back out only when one of the calls since the last sleep was refused, no more than 4 for each try, and for up to 60 tries in a turn, which is as often as SQLite tries in its five seconds. A job that sleeps after calls that were not refused has them all counted. One that made 232 calls on a database in an idle turn, 4 for each of 58 short sleeps, turned the check red.

A lock held by another thread of the daemon is not refused by the system: SQLite knows of it and sleeps. In a small program made to try it, 19 such tries made no call between the sleeps. A try that did make calls there would be counted, against the 75 spare in a look.

The check was run with the fix while each database's write lock was taken over and over. It stayed green both times:

| Who held the locks | Held, then free | Most for a look, of 200 | Took |
|---|---|---|---|
| Another program | 0.4 s, 0.05 s | 125 | 97 s |
| Threads of the daemon | 0.1 s, 0.1 s | 89 | 70 s |

With threads of the daemon holding them for 0.4 s and leaving 5 ms between, beside four other runs of the check, the daemon hardly moved and nextest stopped the check at 120 s. That is a red with no fault in the loop.

No turn is judged by time. The daemon's printed lines and `strace`'s turns come by two pipes, and the lines can be far ahead. `strace` has a pipe of its own, and what the daemon prints on its standard output goes nowhere, so neither can break up the other. The check never takes a line as proof that a turn was judged. After the line that says the new session was read, it saves another note and reads turns until the one that opened that note, and one more. That note was saved after the line, so every turn up to the line comes before it. The note counts as read only when that very file, at the top of the notes, was opened and the open succeeded. The check then goes on to the next turn with a look and no pass. It gives up after 60 turns.

A turn over its bound with no pass and no look fails the check at once. One with either is kept, because a later turn with neither names the job better. It is printed when it is kept, and it is what the check fails with however it ends: at its end, with no wait for more turns, at 60 turns, when no turn comes in time, or when the daemon ends. If nextest stops the check, the printed one is still in the output.

Tests with turns and `strace` lines put in order by hand hold these rules. None starts a daemon, so none depends on load. These rules were taken out one at a time on the old branch, and each turned the tests named red. The rules of how the order of calls was read are gone, with their tests:

| Taken out | Red |
|---|---|
| `d.past(SAVED[1])`, the wait for the note saved after the line | the four tests that expect a turn over its bound, `the_turn_that_read_a_session_is_judged_when_its_line_came_first` among them |
| The one more turn, `skip(1)` | `a_look_right_after_a_saves_pass_does_not_end_the_check` |
| The databases' half of `is_over` | `a_turn_over_on_database_pages_alone_is_judged` |
| That a try is taken out only when it was refused | `a_lock_sqlite_tries_again_for_is_not_counted` |
| That a sleep, or a call on a file, ends what was refused | the same, for each of the two |
| `strace`'s own pipe | `nothing_the_daemon_prints_is_in_the_trace` |
| The real paths of the three folders | `folders_behind_a_link_are_known_by_their_real_paths` |
| That the check ends with the turn it kept, with no wait for more (put back as it was) | `a_pass_over_its_bound_is_said_with_no_turn_after_it` hung then, and now fails after 30 s |
| That it says that turn when the daemon ends | `a_pass_over_its_bound_is_said_when_the_daemon_ends` |
| That it says that turn when it has seen too many turns | `a_pass_over_its_bound_is_said_when_the_check_gives_up` |
| That a database is in brain's own folder, and named below it | `a_database_is_one_of_brains_own`, for each of the two |
| Either wait set past the longest run | `no_routine_pass_comes_while_the_check_can_run` |
| That the note's open succeeded, that the name is the whole one, and that it is in the notes | `a_saved_note_is_read_only_when_that_file_opened`, for each of the three |
| That no more than 4 calls are taken out for a try | `a_lock_sqlite_tries_again_for_is_not_counted` |

That a kept turn is printed at once has no test. It was seen in the output of the red runs.

## Why it catches a new job

The bound is on the thread, not on a list of jobs. The PR run has 2,000 notes in 1,000 folders, 1,600 sessions, 1,000 projects and 1,000 memories, so a job that makes one call for each of any of these goes over.

It must run while the check looks. The check sees a job that:

- runs in the loop's first turns. What the daemon does before its loop is counted and printed, and not bound: 134 calls on files and 873 on the databases at the PR size;
- runs in every turn, after a save, or after a new session is read;
- has an interval that a `BRAIN_TEST_` variable sets and the check sets short. Today those are the session reading, the look at the followed memory, the held room posts, the slips, the bridge of the hours and the recheck of gaps.

A new job with a timer of its own whose first run comes after its interval never runs here, and the check says nothing of it. Give such a job a `BRAIN_TEST_` interval and set it in `daemon` in `loop_work.rs`.

Made up jobs were added to the old branch's daemon with the fix to try it, and each turned the check red:

| Job added to the loop | Calls on files | Allowed |
|---|---|---|
| Lists every folder of notes, reads no note | 5,072 | 150 |
| One call for each project | 812 | 150 |
| One call for each of 200 memories | 208 | 150 |
| A timed wait and one call for each project | 813 | 150 |
| Reads the config, looks for the notes folder and makes one call, for each project | 6,412 | 150 |
| The look taken off the loop, the trimmer left, and one call for each project in its turn | 831 | 150 |
| One listing of every project, only in the first turn after a new session is read | 13,545 | 9,767, in a turn with a pass |
| A second walk of the notes, only in a turn that has a pass | 27,454 | 20,317 |
| One call for each of 200 memories, only in a turn that has a look | 20,388 | 20,317, in a turn with a pass and a look |

One that did not: one call for each of 200 memories, only in a turn with a pass and no look. It made 9,744 calls where 9,767 were allowed, and the check stayed green. The check has 1,000 memories now, more than a pass has to spare.

The failure names the calls, the folder they were in and one path. On v0.14.0 it says, shortened:

```
one turn of the daemon's loop made 9224 calls on files where 150 are allowed, and 4966 on brain's databases where 100 are allowed
  3238 x fcntl in brain's own folder, at "/data/transcripts.db-shm"
  2600 x statx in the session folders, at "/.claude/projects/-work-p#"
  1600 x statx in the session folders, at "/.claude/projects/-work-p#/s#.jsonl"
```

It names the call and the folder, not the function.

## What the loop does today that grows

None of this is changed by the fix except the session listing. Lines are v0.14.0's. The full run has 80,201 notes in 4,245 folders, 7,500 sessions, 800 projects and 200 memories.

| Job | Where | Calls in the full run | When | Can it hold a waiting note |
|---|---|---|---|---|
| Listing sessions | `daemon.rs:878` | 44,040, databases included | every minute | Yes. This is the fault. |
| A pass | `daemon.rs:697`, `reindex.rs:206` | 181,627 on files by the rule above, and up to 115,358 on the databases in the first turn | at start, after every save, and as the routine backstop (`daemon.rs:338`, every 1 to 10 minutes) | Yes. One saved note costs a walk of every note, and a note saved during a pass waits for that pass and then its own. |
| A look at the followed memory | `daemon.rs:806`, `import/follow.rs:108` | 10,505 on files, 125 on the databases | every minute, when memory is followed | Yes. It grows with the project folders and memories: 104,111 calls at 8,000 projects and 2,000 memories. |
| One batch of a first embed | `daemon.rs:889`, `embed.rs:341` | not in the check; by hand, up to 626 page reads a turn at 8,000 notes, almost none at 4,000 | every turn until all notes have vectors | Yes, one batch at a time. Each batch looks over all the notes again. |
| Dropping old traces | `daemon.rs:778`, `brain-reflex/src/lib.rs:140` | not in the check, whose daemon has no traces | at start and every hour, after a pass | Yes. It grows with the traces kept, 30 days of them, and with the verdicts. |
| The day's copy of the record | `daemon.rs:782` | in the first turn's database calls, not split out | once a day | Yes |
| Opening the record at start | `daemon.rs:1012` | 134 on files, 17,562 on the databases | once a start, before the loop | Yes, until the first pass |

**The look at the followed memory is the next one like the fault.** It is on the loop, runs every minute, and grows with the session folders. The fix leaves it there. The check holds it at its cost today, and does not say that cost is fine.

Two more jobs on the loop do not grow but wait on the network: sending usage (`daemon.rs:788`) and looking for an update (`daemon.rs:799`). The check does not run either one.

## What it cannot see

- Work that is only processor time.
- Most database work. In a turn with a pass the database calls are printed and not bound. In other turns they are counted, but a page SQLite already holds makes no call.
- A job with a timer of its own that no `BRAIN_TEST_` variable sets, when its first run is not at the start.
- The first 60 times in a turn that a job is refused a lock on a database and then sleeps. They are taken for SQLite's tries, up to 4 calls each.
- The loop waiting for another thread. A job moved to a thread and joined at once would pass.
- macOS and Windows. It runs on Linux only, so code for one of those alone is not checked.
- Jobs it does not start: a share window, following a moved vault, the memory trim, hours, an update, sending usage, the first embed.
- A routine pass. Its turn has a pass's room, and a job in it could hide there. The check sets both waits that bring one, `BRAIN_TEST_BACKSTOP_MS` and `BRAIN_TEST_RETRIES_EVERY_MS`, to two hours to keep it out. The longest run may take 20 minutes. It is the same code as the passes counted.
- A job that makes fewer calls than are spare in its turn, in the table at the top.
- One very big folder read by names alone, which takes few calls.

It needs `strace` and a machine that allows tracing. Without `strace` it fails and says to install it.

## Cost

| Run | Notes | Sessions | Projects | Biggest turn with a pass and a look, on files | Whole check |
|---|---|---|---|---|---|
| Every PR, then | 2,201 | 1,600 | 800 | 20,188 | 11 to 15 s |
| Ten times that | 22,001 | 16,000 | 8,000 | 198,756 | 1 min 27 s |
| Full | 80,201 | 7,500 | 800 | 192,349 | 3 min 30 s |
| Ten times the full run | 800,000 | 75,000 | 8,000 | about 1.9 million | about 30 min |

The last row is worked out from the others, not run. On v0.14.0 the session listing alone would then be about 440,000 calls a turn. The second row is from the first version of the check and was not run again.

nextest stops the full size after 20 minutes (`.config/nextest.toml`), so ten times that would be killed there. No test of that size exists. One would need a limit of its own.

On a PR, one of CI's Linux shards runs the small size with the other tests. `ci.yml` installs `strace` in the shards if it is missing. nextest stops a test after 120 s (`slow-timeout` in `.config/nextest.toml`).

It was run twice among the whole workspace's tests on four cores, through nextest:

| Run | Code of the check | Fix | User | The check | Whole run |
|---|---|---|---|---|---|
| An earlier commit's | `99ad2f50` | built by hand | an ordinary user | passed in 14.3 s | 2,995 tests, none failed, 4 min 39 s |
| This commit's | this commit | `ae1400717266` | root, without ONNX Runtime, two more checks beside it | passed in 9.5 s | 3,010 tests, 57 failed, 4 min 57 s |

None of the 57 is a test of the check or of the fix. 41 of them say that ONNX Runtime is missing. The other 16 are, by their names and messages, about a file or folder brain may not read or write, which root may. They were not run again as an ordinary user.

The hosted run of the old branch with the fix showed what this machine could not: an ordinary user's `strace` may trace the daemon on GitHub's Ubuntu, which limits tracing to a process's own children, and the check took 11.2 s there of its 120. `strace` was already on that runner, so the step that installs it has not been seen to work.

The full size is an ignored test:

```
cargo nextest run -p brain --test it --run-ignored only no_turn_of_the_loop_grows_at_full_size
```

It is run by hand. A nightly or pre-release job on a hosted Linux runner would suit it, and none was added.

## Can it flake

It has not been shown that it cannot. This is what was seen on this machine, at the PR size, on the code of this commit. "With the fix" is the merge with `ae1400717266`:

| Build | Runs | Green | Red |
|---|---|---|---|
| With the fix, nothing beside it | 5 | 5 | 0 |
| With the fix, beside the workspace's tests, two checks at a time | 24 | 24 | 0 |
| With the fix, as one of the workspace's tests | 1 | 1 | 0 |
| With the fix, the temporary folder behind a link | 1 | 1 | 0 |
| This branch alone, one at a time, beside the full size | 8 | 0 | 8 |

The full size was run once with the fix, through nextest, and was green in 3 min 15 s. The biggest turn with a pass and a look made 192,349 calls on files.

The counts hardly moved with the load. On files, a look made 10,504 or 10,505 calls, a pass 9,543 or 9,544, and a pass and a look 20,188 each time. A look made 125 on the databases each time. The green runs took 9 to 19 s. The red ones all failed on the session listing, in a turn with no pass, with 9,224 or 9,225 calls on files and 4,966 on the databases.

With the temporary folder behind a link, the commit before this one saw no turn at all. It was run once so, with the fix, and stopped after 45 s.

The commit before this one had 28 green runs with the fix built by hand, and 7 red without it.

What could still turn it red with no fault: a slower computer that reaches nextest's 120 s or takes 45 s over one turn, locks held so long that the daemon stalls, or a turn that does some small new thing more often than it has spare. The spare is in the table at the top. A hosted runner has run it once, green.

## The fix's own tests

They do not cover this. `a_new_note_is_found_while_a_session_reading_is_held` stops the session reading at a gate the fix adds, and shows a note still gets in. That proves this one job is off the loop. It says nothing of any other job, and counts nothing.

An earlier read of the fix found its test `a_daemon_starting_over_waits_for_its_session_reading` failing. The fix's author reports that it is mended. It passed in this commit's whole run, and so did `a_new_note_is_found_while_a_session_reading_is_held`.

## What was run

For this commit:

- The check at the PR size: 31 runs with the real fix, all green, and 8 on this branch alone, all red.
- The full size once with the real fix, through nextest, green.
- The tests of the judging, 18 of them, green on this branch and on the merge. Each rule this commit adds or tests was taken out in turn, as in the table above.
- `cargo fmt`, clippy over the workspace with warnings refused, and `brain-repo-rules` (85 passed), on this branch.
- The whole workspace's tests with the fix, as a load beside the check: see "Cost" for what failed and why.

For the commits before, and not run again: the full size without the fix, red; the made up jobs; the trimmer moved off the loop; the runs with the databases' locks held; ten times the PR size; and the whole workspace's tests as an ordinary user.

Not run at all: macOS and Windows, the release build, the `team-sync` build, the shell script tests, and the whole workspace's tests without the fix. The hosted run came after this list, and ran macOS and Windows too, where the check itself is not built.
