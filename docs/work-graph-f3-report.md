# F3: undo and cancel ask again

Done. `feat/work-undo-asks` is pushed: one commit, `2e55a5eb4e6da31abc94058202771ce7f16f6dbf`, on `7d4f0ef38a` (`feat/work-refuses-names`). No pull request is open. No schema step was needed.

## Checks

Run on Linux, 4 cores, as a user that is not root, with cargo-nextest 0.9.152 and the ONNX Runtime that `scripts/fetch-ort.sh` staged.

| Check | Result |
|---|---|
| `scripts/test.sh --workspace --no-fail-fast` | 6108 run, 6108 passed, 0 failed, 29 ignored by the suite, in one run |
| `cargo clippy --workspace --all-targets --locked --features team-sync -- -D warnings` | clean |

The base had 6095 tests. This adds 13 and makes one stricter. The commit holds the same code the full run tested.

## Red on old

The command line tests were run on the base's code before any of the fix was written. 9 failed:

| Test | Failed with |
|---|---|
| `a_block_keeps_the_room_and_vault_to_ask_again_in` (new) | `left: ("", "")`, `right: ("review", <vault id>)` |
| `an_undo_that_blocks_nodes_again_holds_a_post_for_each` | `left: 0`, `right: 1` held posts |
| `an_undo_past_the_time_to_ask_again_names_the_node` | nothing on stderr |
| `an_undo_in_another_vault_holds_no_post_and_says_why` | nothing on stderr |
| `an_undo_with_no_room_kept_names_the_node` (new) | nothing on stderr |
| `an_undo_stands_beside_a_node_that_cannot_be_read` | `left: 0`, `right: 1` held posts |
| `a_cancelled_follow_up_reads_as_not_scheduled` | `show` did not say `follow-up not scheduled` |
| `unblock_after_the_nudge_fired_succeeds` (now asks for an empty stderr) | `a follow-up post was not cancelled: <id> was already posted` |
| `a_follow_up_no_node_waits_for_is_not_posted` | `scheduled posts: 1 posted` |

Passed on the old code, as guards:

- `an_undo_of_a_link_leaves_a_cancelled_follow_up_cancelled`
- `a_follow_up_is_posted_while_the_graph_cannot_be_read`

Three more came with the fix, so none was seen red on the base:

- `an_undo_asks_again_for_each_node_it_blocks_and_no_other` and `a_cancelled_post_leaves_its_node_and_no_batch` use functions the base does not have, so they do not compile there.
- `a_cancel_before_there_is_a_graph_says_nothing_of_it` guards `unask`.

Three parts of the fix were also undone one at a time. Each failed one test, and only that one:

| Undone | Test that failed |
|---|---|
| The insert keeps the room | `expecting_a_version_of_a_removed_record_puts_it_back`, which now compares the room and vault too |
| The vault check in `hold` | `an_undo_in_another_vault_holds_no_post_and_says_why` |
| The quiet path in `unask` | `a_cancel_before_there_is_a_graph_says_nothing_of_it` |

## Where the plan was left

- **`AlreadyPosted` was not on the base.** `scheduled::cancel` gave a plain error. The type is ported from 0.14.1, with the same words.
- **`an_undo_stands_beside_a_node_that_cannot_be_read` is red on old**, not a guard: it also asks for the post to be held again.
- **The unreadable graph test breaks the graph another way.** 0.14.1 marked `work.db` as newer. The graph is now in `brain.db`, which the daemon itself needs, so the test renames the column that holds the post.
- **`graph_of` does not reword a missing graph.** 0.14.1 did. Here `Work::open_in` already has its own error, and it is left as it was.
- **`set_follow_up_post` and `drop_follow_up_post` take the connection**, as the first does on the base. In 0.14.1 they take `&Work`.
- **`unask` looks before it writes**, so cancelling a post that is no node's does not wait for another writer. It says nothing where no graph was made yet.
- **Docs.** `docs/rooms.md` and `crates/brain-work/CONTEXT.md` have a line each, besides `docs/work.md`.

## Left out

- **The daemon still logs an already posted follow-up as not cancelled.** When an answer frees a node after its follow-up was posted, `close_answered` in `daemon.rs` prints `answers: the follow-up <id> is not cancelled`. 0.14.1 passes over `AlreadyPosted` there too. The plan names only `graph_of` for that file. It is a one line change now that the type is there. Found by reading, not by a run.

## To know

- F4 must exempt its wakes from the new check in `post_one`. It goes by the author, `work_cmd::AUTHOR`.
- A follow-up that no node waits for stays in `brain room scheduled` with the reason until someone cancels it, as in 0.14.1.
- A node blocked before this has no saved room. Undoing its `unblock` prints `follow-up not scheduled` and names the node.
- The commit is not signed.
- Not run: the `team-sync` tests (only its clippy), the desktop screen tests, macOS and Windows. Those are left to CI.
