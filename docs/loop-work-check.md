# The check of the daemon's loop

Branch `speed/loop-work-check`, from v0.14.0. Measured on 27 December 2026 on a four-core Linux machine, debug build.

**The branch is red until the session listing fix lands.** v0.14.0 fails the check. v0.14.0 with the session reading moved to a thread of its own, one batch at a time, passes it.

**A reader cannot check the green numbers yet.** The fix was not pushed when this was written, so it was built again by hand from that one sentence, run, and not committed. The green columns, the made up jobs and the runs marked "with the fix" below all rest on that build. The red numbers and the tests of the judging can be run from this branch alone.

| Biggest turn with no pass and no look at the followed memory | 2,201 notes, 1,600 sessions | 80,201 notes, 7,500 sessions |
|---|---|---|
| Allowed on files | 150 | 150 |
| Allowed on brain's databases | 100 | 100 |
| v0.14.0 | 9,224 on files and 4,966 on the databases, red | 21,034 on files and 23,006 on the databases, red |
| With the fix | 8 on files, none on the databases, green | 8 on files, none on the databases, green |

## What it is

`crates/brain/tests/it/loop_work.rs`. It makes a vault and a session tree, runs `brain daemon` under `strace`, and saves a note, a session and another note while it runs. It counts every call that names a file or uses an open one: open, stat, read, write, close, `fstat`, `fcntl`. A big file is read in more calls than a small one, so a count grows with the size of the files as well as with their number. The files here are all small. `strace` runs without `-f`, so it sees the daemon's first thread and no other. That thread is `serve`'s loop. Nothing was added to the daemon.

A turn begins where `serve` reads the config and at once looks whether the notes folder is there (`daemon.rs:655`), and either waited for an event before that or looks next for a share request, which it does each second. A job that only waits, or only reads the config and looks for the folder, for each thing it does stays one turn. Quick turns with no wait between them can count as one, with what all of them do.

A turn may make 150 calls on files, and 150 more for each pass and each look at the followed memory in it, plus what grows in those two:

- a pass: 2 calls a note and 5 a folder;
- a look at the followed memory: 8 calls a project and 20 a memory.

Those four numbers are exact for what grows. The rest of each job is a fixed number of calls that the 150 covers, so a turn's count is a little over what the four numbers give:

| With the fix, on files | By the four numbers | Counted | Allowed |
|---|---|---|---|
| A look, 800 projects and 200 memories | 10,400 | 10,505 | 10,700 |
| A pass and a look, 2,201 notes | 19,867 | 20,188 | 20,317 |
| A pass and a look, 80,201 notes | 192,027 | 192,349 | 192,477 |
| A pass and two looks, 80,201 notes: quick turns taken as one | 202,427 | 202,708 | 203,027 |

All of them should only ever go down.

A look is counted when the loop opens the session folders while it holds the import lock, which is what the look itself does. The memory trimmer runs beside it and gives no allowance, so the look's allowance goes when the look leaves the loop.

A turn with no pass may also make 100 calls on brain's own databases, and 100 more for a look. A look makes 125 and any other turn makes none. The two allowances together are the 250 that files and databases shared before, so neither is wider.

Other threads use the same databases, so SQLite can be refused a lock and try again. Each try is a sleep and up to 4 calls. The check takes those calls back out, for up to 60 tries in a turn, which is as often as SQLite tries in its five seconds. Past that they count, so a job that sleeps for each thing it does is still over. The check was run twice with a second program holding every database's write lock for 0.4 s at a time, over and over. It stayed green, at 125 and 133 calls for a look where 200 are allowed, and took 66 s.

Nothing is timed. The daemon's printed lines and `strace`'s turns come by two pipes, and the lines can be far ahead. So the check never takes a line as proof that a turn was judged. After the line that says the new session was read, it saves another note and reads turns until the one that opened that note, and one more. That note was saved after the line, so every turn up to the line comes before it. The check then goes on to the next turn with a look and no pass. It gives up after 1,000 turns. nextest's own limit is the only clock.

Tests with turns and `strace` lines put in order by hand hold these rules. None starts a daemon, so none depends on load. Each rule the first version of the check lacked has a test that fails when that rule is taken out.

## Why it catches a new job

The bound is on the thread, not on a list of jobs. The PR run has 2,000 notes in 800 folders and 1,600 sessions in 800 projects, so a job that makes one call for each note, folder, session or project goes over.

It must run while the check looks. The check sees a job that:

- runs at the daemon's start, in its first turns;
- runs in every turn, after a save, or after a new session is read;
- has an interval that a `BRAIN_TEST_` variable sets and the check sets short. Today those are the session reading, the look at the followed memory, the held room posts, the slips, the bridge of the hours and the recheck of gaps.

A new job with a timer of its own whose first run comes after its interval never runs here, and the check says nothing of it. Give such a job a `BRAIN_TEST_` interval and set it in `Watched::start`.

Made up jobs were added to the daemon with the fix to try it, and each turned the check red:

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
| The day's copy of the record | `daemon.rs:782` | in the first turn's database calls, not split out | once a day | Yes |
| Opening the record at start | `daemon.rs:1012` | 134 on files, 17,562 on the databases | once a start, before the loop | Yes, until the first pass |

**The look at the followed memory is the next one like the fault.** It is on the loop, runs every minute, and grows with the session folders. The fix leaves it there. The check holds it at its cost today, and does not say that cost is fine.

Two more jobs on the loop do not grow but wait on the network: sending usage (`daemon.rs:788`) and looking for an update (`daemon.rs:799`). The check does not run either one.

## What it cannot see

- Work that is only processor time.
- Most database work. In a turn with a pass the database calls are printed and not bound. In other turns they are counted, but a page SQLite already holds makes no call.
- A job with a timer of its own that no `BRAIN_TEST_` variable sets, when its first run is not at the start.
- A job that, for each thing it does, waits with a timeout, reads the config and then looks for the notes folder. That is what a turn of the loop does, so each would be taken for a turn.
- The first 60 times in a turn that a job sleeps right after a few calls on a database. They are taken for SQLite's tries.
- The loop waiting for another thread. A job moved to a thread and joined at once would pass.
- macOS and Windows. It runs on Linux only, so code for one of those alone is not checked.
- Jobs it does not start: a share window, following a moved vault, the memory trim, hours, an update, sending usage, the first embed.
- A routine pass. One that finds nothing prints nothing, so its turn would read as over the bound. The check sets the backstop to ten minutes to keep it out. It is the same code as the passes counted.
- One call for each memory, at the PR size, in a turn that has a pass or a look: 200 memories are under what is spare there.
- One very big folder read by names alone, which takes few calls.

It needs `strace` and a machine that allows tracing. Without `strace` it fails and says to install it.

## Cost

| Run | Notes | Sessions | Projects | Biggest turn with a pass and a look, on files | Whole check |
|---|---|---|---|---|---|
| Every PR | 2,201 | 1,600 | 800 | 20,188 | 11 to 15 s |
| Ten times that | 22,001 | 16,000 | 8,000 | 198,756 | 1 min 27 s |
| Full | 80,201 | 7,500 | 800 | 192,349 | 3 min 30 s |
| Ten times the full run | 800,000 | 75,000 | 8,000 | about 1.9 million | about 30 min |

The last row is worked out from the others, not run. On v0.14.0 the session listing alone would then be about 440,000 calls a turn. The second row is from the first version of the check and was not run again.

nextest stops the full size after 20 minutes (`.config/nextest.toml`), so ten times that would be killed there. No test of that size exists. One would need a limit of its own.

On a PR, CI's Linux job runs the small size with the other tests. `ci.yml` installs `strace` there if it is missing. nextest stops a test after 120 s (`slow-timeout` in `.config/nextest.toml`).

It was run here as an ordinary user through nextest, with the fix, among the whole workspace's 2,995 tests on four cores: it passed in 14.3 s. The whole run took 4 min 39 s and nothing failed.

A hosted runner still has to show:

- that it lets an ordinary user's `strace` trace the daemon. Ubuntu limits tracing to a process's own children. `strace -D` asks for leave from the daemon's side (`PR_SET_PTRACER_ANY`), which should be enough, but this machine has no such limit, so it was not tried;
- that `strace` installs where it is missing;
- how long the check takes on its slower cores, against the same 120 s.

The full size is an ignored test:

```
cargo nextest run -p brain --test it --run-ignored only no_turn_of_the_loop_grows_at_full_size
```

It is run by hand. A nightly or pre-release job on a hosted Linux runner would suit it, and none was added.

## The fix's own tests

They do not cover this. `a_new_note_is_found_while_a_session_reading_is_held` stops the session reading at a gate the fix adds, and shows a note still gets in. That proves this one job is off the loop. It says nothing of any other job, and counts nothing.

An earlier read of the fix found its test `a_daemon_starting_over_waits_for_its_session_reading` failing. The fix's author reports that it is mended. That was not checked here.

## What was run

- The check at both sizes on v0.14.0 (red) and with the fix (green), against the made up jobs, and with the databases' locks held by another program.
- The tests of the judging, each against the check with its rule taken out.
- The whole workspace's tests with the fix, as an ordinary user: 2,995 passed, 8 are ignored tests and were not run.
- `cargo fmt`, clippy over the workspace with warnings refused, and `brain-repo-rules` (85 passed), on this branch.
- Not run: macOS and Windows, the release build, the shell script tests, a hosted CI run, and the whole workspace's tests without the fix. The full size was run from the test binary, not through nextest. The size ten times the PR's was not run again.
