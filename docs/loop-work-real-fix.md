# The loop check against the real fix

**Green.** The check passes with the real fix at both sizes, and in every one of 22 runs at the PR size. The merge is clean, and the whole workspace's tests pass on the merged tree. Nothing was changed or mended.

Measured on 27 December 2026 on a four-core Linux machine, debug build, as an ordinary user, with the models and ONNX Runtime in place.

| What | Commit |
|---|---|
| The check, `speed/loop-work-check` | `27432d497d` |
| The fix, `fix/daemon-sessions-off-loop` | `ae14007172`, still its head when this was measured |
| Both start from | `b43f46bab5`, which is v0.14.0 |

`docs/loop-work-check.md`, called "the page" below, is on the check's branch and not on main yet.

## 1. The check

The most any turn made. The first number is calls on files, the second calls on brain's databases.

PR size: 2,201 notes, 1,600 sessions, 800 projects, 200 memories. 22 runs.

| Turn | Counted | Allowed | |
|---|---|---|---|
| No pass, no look at the followed memory | 8 and 0 | 150 and 100 | green |
| A look | 10,505 and 122 | 10,700 and 200 | green |
| A pass | 9,550 on files | 9,767 | green |
| A pass and a look | 20,188 on files | 20,317 | green |

Full size: 80,201 notes, 7,500 sessions, 800 projects, 200 memories. One run, through nextest, 3 min 53 s, beside the two runs without the fix below.

| Turn | Counted | Allowed | |
|---|---|---|---|
| No pass, no look | 8 and 0 | 150 and 100 | green |
| A look | 10,505 and 122 | 10,700 and 200 | green |
| A pass and a look | 192,349 on files | 192,477 | green |
| A pass and two looks: quick turns taken as one | 202,708 on files | 203,027 | green |

A turn with a pass has no bound on the databases. No turn at the full size had a pass and no look.

The same check on the same machine without the fix, once at each size:

| Size | Counted in a turn with no pass and no look | |
|---|---|---|
| PR | 9,225 and 4,964 | red |
| Full | 21,026 and 22,882 | red |

### The PR size, 22 times

| Beside it | Runs | Green | Red | Took |
|---|---|---|---|---|
| Nothing, or only the short tests of the judging | 10 | 10 | 0 | 10.2 to 10.5 s |
| The whole workspace's tests, two checks at a time | 10 | 10 | 0 | 9.9 to 16.4 s |
| As one of the workspace's own tests, in the two runs of those | 2 | 2 | 0 | 10.0 and 10.2 s |

The load average in the loaded runs was about 3 to 4 on four cores, so the machine was busy but not swamped.

The counts hardly moved. In the 20 runs whose counts were kept, a turn with no pass and no look made 8 calls on files each time, and a pass and a look 20,188. A look made 10,504 or 10,505. A pass made 9,543 or 9,544, but for one loaded run with 9,550.

### It still catches a job

One made up job was added in a scratch copy of the merged tree, and never committed: one call for each of 200 memories, every turn. The check went red with 208 calls on files where 150 are allowed, as the page says.

The same job in a copy without the fix gave a red with no count: nextest stopped the check at 120 s, three times of three. The likely reason, not proved: that loop is so busy that it never waits, and the job sat between the two lines the check knows a busy turn by, so it saw one endless turn. It fails closed, and it did not happen with the fix.

## 2. The merge and the page

The merge is clean. git merged `crates/brain/tests/it/daemon.rs`, the one file both branches touch, with no conflict. In the daemon's own code the fix changes only `crates/brain/src/daemon.rs`.

### Line numbers

The page says its lines are v0.14.0's, and they are right there, but for one that is two lines off. With the fix every one in `daemon.rs` moves. The ones in other files hold.

| What | The page | v0.14.0 | With the fix |
|---|---|---|---|
| A turn begins, the config is read | `daemon.rs:655` | 657, the `loop` is at 655 | 693, the `loop` is at 691 |
| The wait for the routine pass | `daemon.rs:338` | 338 | 373 |
| A pass | `daemon.rs:697` | 697 | 733 |
| Dropping old traces | `daemon.rs:778` | 778 | 814 |
| The day's copy | `daemon.rs:782` | 782 | 818 |
| Sending usage | `daemon.rs:788` | 788 | 824 |
| Looking for an update | `daemon.rs:799` | 799 | 835 |
| A look at the followed memory | `daemon.rs:806` | 806 | 842 |
| Listing sessions | `daemon.rs:878` | 878 | off the loop: started at 926, run at 352 |
| A batch of a first embed | `daemon.rs:889` | 889 | 937 |
| Opening the record at start | `daemon.rs:1012` | 1012 | 1065 |
| `reindex.rs:206`, `import/follow.rs:108`, `embed.rs:341`, `brain-reflex/src/lib.rs:140` | | the same | the same |

### Claims that hold

- 8 calls on files and none on the databases in a turn with no pass and no look, at both sizes.
- What each kind of turn makes on files: 10,505, 20,188, 192,349 and 202,708 are the same to the call.
- v0.14.0 is red. The page has 9,224 to 9,235 calls on files at the PR size and 21,034 at the full size.
- The four numbers for what grows, and the 150 and 100.
- 134 calls on files before the loop.
- The fix leaves the look at the followed memory on the loop, and changes no other job in the page's table.

### Claims that need new words

- "The branch is red until the session listing fix lands" is still true. "The fix is still not pushed" and "A reader cannot check the green numbers yet" are not: the fix is pushed, and this is the check of those numbers.
- A look makes 122 calls on the databases here, not 125, so 78 are spare and not 75. One loaded run had 80. The page's number is the safe side.
- Before the loop there were 856 to 859 calls on the databases, not 873.
- A pass can make 9,550 calls on files, so its spare was 217 at the least and not 223. A pass and a look at the full size has 128 spare, one less than at the PR size.
- "Can it hold a waiting note" for listing sessions is now no while the loop runs. It is still yes when the daemon starts over on another folder or restarts on a new version: `serve` then waits for the reading that is running (`daemon.rs:362`). The fix does that on purpose and a test holds it. The check does not run that case, and would not count it: waiting for another thread is on the page's list of what it cannot see.
- `a_daemon_starting_over_waits_for_its_session_reading`, which the page says failed in an earlier read, passes. It and the fix's other three tests passed 10 of 10 runs, and in both runs of the workspace.
- The workspace has 3,001 tests to run here, not 2,995.

### Claims not checked again

These still rest on the build made by hand:

- The other made up jobs. Their counts sit on top of the ones above, which are the same, so they should hold.
- The runs with the databases' locks held.
- The trimmer moved off the loop.
- Each rule of the judging taken out.
- The 22,001 note size.

## 3. The rest of the tests

`cargo nextest run --workspace --locked --no-fail-fast` on the merged tree, nothing beside it: **3,001 run, 3,001 passed, none failed**, in 4 min 52 s. 8 ignored tests were not run by it. One of them, the full size, was run by itself above.

The run used as the load gave the same: 3,001 passed.

## Not run

macOS and Windows, the release build, the `team-sync` build, doc tests, the shell script tests, clippy, and a hosted CI run. The merge was not tried against main, which has parted from v0.14.0: GitHub says v0.14.0 has 242 commits main lacks, and main 1,635 that v0.14.0 lacks.
