# The check of the daemon's loop

Branch `speed/loop-work-check`, from v0.14.0. Measured on 27 December 2026 on a four-core Linux machine, debug build.

**The branch is red until the session listing fix lands.** v0.14.0 fails the check, and v0.14.0 with the fix's patch passes it. The patch is not on this branch.

| Biggest turn with no pass and no look at the followed memory | 2,201 notes, 1,600 sessions | 80,201 notes, 7,500 sessions |
|---|---|---|
| Allowed | 250 | 250 |
| v0.14.0 | 14,190 calls, red | 43,910 calls, red |
| v0.14.0 with the patch | 6 calls, green | 6 calls, green |

## What it is

`crates/brain/tests/it/loop_work.rs`. It makes a vault and a session tree, runs `brain daemon` under `strace`, saves a note and a session while it runs, and counts the calls that name a file. `strace` runs without `-f`, so it sees the daemon's first thread and no other. That thread is `serve`'s loop. Nothing was added to the daemon.

A turn begins where `serve` reads the config and then looks whether the notes folder is there (`daemon.rs:655`). A turn may make 250 calls, and 250 more for each pass and each look at the followed memory in it, plus what those two are known to do:

- a pass: 2 calls a note and 5 a folder;
- a look at the followed memory: 8 calls a project and 20 a memory.

These are exact, not rounded up. They held at all three sizes run. They should only ever go down.

Nothing is timed. The test waits on what the daemon prints and on the turns `strace` shows, and gives up after 1,000 turns. nextest's own limit is the only clock.

## Why it catches a new job

The bound is on the thread, not on a list of jobs. The PR run has 2,000 notes in 800 folders and 1,600 sessions in 800 projects, so a job that makes one call for each note, folder, session or project goes over. Three made up jobs were added to the patched daemon to try it, and each turned the check red:

| Job added to the loop | Calls | Allowed |
|---|---|---|
| Lists every folder of notes, reads no note | 5,073 | 250 |
| One call for each project | 813 | 250 |
| A second walk of the notes, only in a turn that has a pass | 27,448 | 20,617 |

The failure names the calls, the folder they were in and one path. On v0.14.0 it says, shortened:

```
one turn of the daemon's loop made 14190 calls on files where 250 are allowed
  3238 x fcntl in brain's own folder, at "/data/transcripts.db-shm"
  2600 x statx in the session folders, at "/.claude/projects/-work-p#"
  1600 x statx in the session folders, at "/.claude/projects/-work-p#/s#.jsonl"
```

It names the call and the folder, not the function.

## What the loop does today that grows

None of this is fixed by the patch except the session listing. Lines are v0.14.0's. The full run has 80,201 notes in 4,245 folders, 7,500 sessions, 800 projects and 200 memories.

| Job | Where | Calls in the full run | When | Can it hold a waiting note |
|---|---|---|---|---|
| Listing sessions | `daemon.rs:878` | 43,910 | every minute | Yes. This is the fault. |
| A pass | `daemon.rs:697`, `reindex.rs:206` | 181,627 on files by the rule above, and up to 115,358 on the databases in the first turn | at start, after every save, and as the routine backstop (`daemon.rs:338`, every 1 to 10 minutes) | Yes. One saved note costs a walk of every note, and a note saved during a pass waits for that pass and then its own. |
| A look at the followed memory | `daemon.rs:806`, `import/follow.rs:108` | 10,504 on files, 125 on the databases | every minute, when memory is followed | Yes. It grows with the project folders and memories: 104,111 calls at 8,000 projects and 2,000 memories. |
| One batch of a first embed | `daemon.rs:889`, `embed.rs:341` | not in the check; by hand, up to 626 page reads a turn at 8,000 notes, almost none at 4,000 | every turn until all notes have vectors | Yes, one batch at a time. Each batch looks over all the notes again. |
| The day's copy of the record | `daemon.rs:782` | in the first turn's database calls, not split out | once a day | Yes |
| Opening the record at start | `daemon.rs:1012` | 134 on files, 17,562 on the databases | once a start, before the loop | Yes, until the first pass |

**The look at the followed memory is the next one like the fault.** It is on the loop, runs every minute, and grows with the session folders. The patch leaves it there. The check holds it at its cost today, and does not say that cost is fine.

Two more jobs on the loop do not grow but wait on the network: sending usage (`daemon.rs:788`) and looking for an update (`daemon.rs:799`). The check does not run either one.

## What it cannot see

- Work that is only processor time.
- Most database work. In a turn with a pass the database calls are printed and not bound. In other turns they are counted, but a page SQLite already holds makes no call.
- The loop waiting for another thread. A job moved to a thread and joined at once would pass.
- macOS and Windows. It runs on Linux only, so code for one of those alone is not checked.
- Jobs it does not start: a share window, following a moved vault, the memory trim, hours, an update, sending usage, the first embed.
- A routine pass. One that finds nothing prints nothing, so its turn would read as over the bound. The check sets the backstop to ten minutes to keep it out. It is the same code as the passes counted.
- One call for each memory, at the PR size: 200 memories are under the 250.
- One very big folder read by names alone, which takes few calls.

It needs `strace` and a machine that allows tracing. Without `strace` it fails and says to install it.

## Cost

| Run | Notes | Sessions | Projects | Biggest turn with a pass and a look, on files | Whole check |
|---|---|---|---|---|---|
| Every PR | 2,201 | 1,600 | 800 | 20,182 | 11 s |
| Ten times that | 22,001 | 16,000 | 8,000 | 198,756 | 1 min 27 s |
| Full | 80,201 | 7,500 | 800 | 192,348 | 3 min |
| Ten times the full run | 800,000 | 75,000 | 8,000 | about 1.9 million | about 30 min |

The last row is worked out from the others, not run. On v0.14.0 the session listing alone would then be about 440,000 calls a turn. The two middle rows ran beside other work, so their minutes are on the high side.

On a PR, CI's Linux job runs the small size with the other tests. `ci.yml` installs `strace` there if it is missing. The full size is an ignored test:

```
cargo nextest run -p brain --test it --run-ignored only no_turn_of_the_loop_grows_at_full_size
```

It is run by hand. A nightly or pre-release job on a hosted Linux runner would suit it, and none was added.

## The fix's own tests

They do not cover this. `a_new_note_is_found_while_a_session_reading_is_held` stops the session reading at a gate the patch adds, and shows a note still gets in. That proves this one job is off the loop. It says nothing of any other job, and counts nothing.

The patch's code and tests apply cleanly to v0.14.0. Its change to `ARCHITECTURE.md` was not applied, as it changes no code.

One of the patch's tests fails here, three times out of three: `a_daemon_starting_over_waits_for_its_session_reading`. It asks `brain status` for the number of notes while the index is being rebuilt for the new vault. The answer then has no such number, and the test's helper panics (`crates/brain/tests/it/daemon.rs:194` with the patch). That looks like a fault in the test, not in the fix.


## What was run

- The check at both sizes on v0.14.0 and with the patch, at ten times the PR size with the patch, and against the three made up jobs.
- `cargo fmt`, clippy over the workspace with warnings refused, and `brain-repo-rules` (85 passed).
- The whole workspace's tests on this branch: 2,968 of 2,988 passed. One failure is this check, as it should be. The other 19 are tests of files that cannot be read, which fail for the root user this ran as, and all 19 pass as another user.
- Not run: macOS and Windows, the release build, the shell script tests, and a hosted CI run. The full size was run from the test binary, not through nextest.
