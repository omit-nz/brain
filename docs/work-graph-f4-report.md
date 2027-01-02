# F4: told when what you waited on is done or dropped

Done. `feat/work-wakes` is pushed: one commit, `fe86579422d877ab92c47cb7496af77347761d05`, on `2e55a5eb4e` (`feat/work-undo-asks`). No pull request is open. No schema step and no change of architecture was needed. No file was deleted.

## Where this report is

The task asked for this report at `docs/work-graph-f2-report.md` on `side/work-graph-f2-report`. That branch and file already hold the report of another piece (who closed a node), so nothing was written there. The task also said "build only f2", while its title and plan were F4. F4 is what was built.

## Checks

Run on Linux, 4 cores, as a user that is not root, with cargo-nextest 0.9.152 and the ONNX Runtime that `scripts/fetch-ort.sh` staged.

| Check | Result |
|---|---|
| `scripts/test.sh --workspace --no-fail-fast` | 6138 run, 6138 passed, 29 skipped, in one run on the code of the commit |
| `cargo clippy --workspace --all-targets --locked --features team-sync -- -D warnings` | clean |
| The pre-commit and commit-msg hooks | passed |

F3 reported 6108 tests on the base, so this adds 30. About 420 product lines and 830 test lines.

## Red on old

The command line tests were run on the base's code before any product code was changed. In `work_wake.rs`:

| Test | The line that failed |
|---|---|
| `a_done_blocker_tells_the_owner_once_and_names_only_ids` | no "is free" post within 20s |
| `a_blocker_closed_by_an_answer_tells_the_owner_once` | no "is free" post within 20s |
| `a_wake_owed_when_the_daemon_dies_is_posted_once_by_the_next` | `left: (0, 0)`, no wake owed |
| `a_daemon_that_dies_after_the_post_and_before_its_record_posts_no_second` | no "is free" post within 20s |
| `a_dropped_blocker_tells_the_owner_no_answer_is_coming` | no "was dropped" post within 20s |
| `an_undone_done_tells_nobody` | `left: (0, 0)`, no wake owed before the undo |
| `a_room_that_cannot_be_written_is_said_once_and_tried_again` | nothing said within 20s |
| `a_wake_is_owed_in_the_vault_it_was_blocked_in_and_waits_for_it` | `QueryReturnedNoRows`, no wake |
| `a_wake_with_no_room_is_said_once_by_its_node_and_not_tried` | nothing said within 20s |
| `a_passed_date_and_a_late_wake_of_0_14_post_nothing_and_the_row_stays` (new) | its witness post never came |
| `a_wake_0_14_posted_is_not_posted_again` (new) | its witness post never came |
| `a_wake_that_was_shown_raises_no_unanswered_slip` (new) | no "is free" post within 20s |

In `work_open.rs`, `an_answer_found_at_start_takes_back_a_nudge_already_due` is a race on the old code: it passed once, then failed about 24 times in 25 (`work_open.rs:856`, the nudge was posted).

Not seen red on the base:

- The tests in `brain-work` (`wakes.rs`, two in `names.rs`, one in `fold.rs`, and the changed `undoing_a_done_takes_back_the_wake_it_owed`) use a module the base does not have, so that test binary does not compile there.
- `a_wake_in_a_room_that_is_no_room_name_is_said_and_not_posted` was written after the fix. It is a guard.

Two parts of the fix were also taken out, as the new tests above fail on the base for want of any wake at all:

| Taken out | Tests that failed |
|---|---|
| The skip of `late` rows | `a_passed_date_and_a_late_wake_of_0_14_post_nothing_and_the_row_stays`, `a_passed_date_owes_nothing_and_a_late_row_is_left_as_it_was`, `a_wake_0_14_1_wrote_is_neither_told_nor_let_go` |
| `only_tells` in `slips.rs` | `a_wake_that_was_shown_raises_no_unanswered_slip` |

## Where the plan was left

- **`post_owed` takes the `Wake`**, not its author, room, vault, text and id one by one. The author is always `work_cmd::AUTHOR`. F5 will need to give it a `Wake`, or widen it.
- **`set_wake_posted` takes the connection**, as the two calls beside it do on this base.
- **`Why` has no `asks`.** The check that a node still waits goes by the author on this base, so `Why::Held` keeps that and `Why::Tells` skips it.
- **The sweep and the held posts are one thread now**, as planned. A held post waits for the sweep of the same look, so a slow room delays it.
- **The fold test is an addition.** It runs the real 0.14.1 fixture, which holds one posted `done` and one unposted `late` wake, through the fold and a look. Neither is told and both rows stay as they were.
- **`undoing_a_done_takes_back_the_wake_it_owed`** put a wake in by hand. `done` writes one now, so it uses that.

## Left out

- The date cases, which are F5. The line in `scripts/release-hold` now names only them.
- `close_answered` still logs a follow-up that was already posted as not cancelled. F3 left the same note.

## To know

- A wake in a room listed since the block is not posted, and the log names its node. The node is set free all the same.
- A node blocked before rooms were kept has no room to be told in. The log says so once in each run of the daemon.
- A wake found more than five minutes after it was owed ends with the "posted late" line, as held posts do.
- `feat/work-who-closed` changes `daemon.rs`, `docs/work.md`, `scripts/release-hold`, `work_open.rs` and `work_cmd.rs` too, so a merge will meet there.
- The commit is not signed.
- Not run: the `team-sync` tests (only its clippy), the desktop screen tests, macOS and Windows. Those are left to CI.
