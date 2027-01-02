# Report: who really closed it, one value per line (f2)

Everything in f2 is built, green and pushed.

- Branch: `feat/work-who-closed`, head `85460c1b78a717f891285b2e83985534185461f0`, one commit on `feat/work-refuses-names` at `7d4f0ef38a`.
- No new schema step, no change of architecture, no file deleted, no pull request opened.

## Checks

Run on Linux, as a user that is not root, with the ONNX Runtime `scripts/fetch-ort.sh` staged and the model `scripts/fetch-models.sh` staged.

| Check | Result |
| --- | --- |
| `scripts/test.sh --workspace --no-fail-fast` | 6105 run, 6105 passed, 29 skipped |
| `cargo clippy --workspace --all-targets --locked --features team-sync -- -D warnings` | passed |
| The pre-commit and commit-msg hooks | passed |

Not run: the tests of the `team-sync` build (clippy compiled them), and anything on macOS or Windows.

## Each test on the old code

The old code has no `RoomPost.at_terminal`, so the tests would not compile on it. For this run that field was added with nothing reading it, and the daemon passed `false`. Nothing else was changed.

| Test | Old code | The line that failed |
| --- | --- | --- |
| `work_open::how_a_post_was_written_decides_whose_close_it_is` | red | `work_open.rs:1117`: left `false`, right `true` |
| `work_open::a_decision_closed_by_a_post_over_mcp_reads_as_an_agents_close` | red | `work_open.rs:1074`: the decision does not read "not answered by you" |
| `work_open::an_answer_typed_at_a_terminal_is_chosen_over_an_earlier_one_of_an_agent` | red | `work_open.rs:528`: left `room:p1`, right `room:p2` |
| `work_open::work_tool_keeps_each_value_of_a_node_on_one_line` | red | `work_open.rs:1142`: the title breaks into a line `added: title` |
| `work_cmd::a_marked_caller_is_an_agent_at_a_terminal_too` | red | `work_cmd.rs:643`: with `CLAUDE_CODE_SESSION_ID="not a session"` the close is not an agent's |
| `work_cmd::a_decision_closed_after_the_unblock_reads_not_answered_by_you` | red | `work_cmd.rs:662`: the decision does not read "not answered by you" |
| `work_cmd::a_dependency_is_not_a_decision_for_a_later_decision_on_the_same_step` | red | `work_cmd.rs:687`: the dependency reads "not answered by you" |
| `room::a_post_has_the_frontmatter_of_a_message` (one line added) | red | `room.rs:118`: no `written_by: agent` |
| `room::an_ask_is_copied_to_the_room_its_addressee_reads` (one line added) | red | `room.rs:770`: the copy has no `written_by: agent` |
| `work_cmd::a_decision_whose_block_was_undone_is_not_one` | green | a guard |
| `work_cmd::show_of_a_done_node_says_nothing_of_a_past_date` | green | a guard, see below |
| `work_open::a_node_closed_by_hand_while_it_waits_names_no_post` | green | a guard, see below |

## Where the code was not as the plan says

- **`past_date` was already right.** The base has `n.state NOT IN ('done', 'dropped')` in it since `7284db091`, so `open.rs` needed no change there. The new test is a guard on the command.
- **The dependency test is no mere guard.** It fails on the old code, which took every blocker of a step for a decision once the step had waited on one.

## What was added to the plan

- `a_node_closed_by_hand_while_it_waits_names_no_post`. The new order in `closed_by` names the post's author before the kind of writer, so a node closed by hand while it waits would name an author whose post closed nothing. The `room:%` filter stops that and no ported test held it. With the filter taken out, this test fails.
- The five agent variables are taken out in `confined` in `tests/it/main.rs`, as 0.14.1 does, so every test of the binary is covered and not only the new ones.
- `brain-work/tests/it/names.rs` has a `RoomPost` of its own, which takes the new field.
- The `work_kind` line of the one-line test was dropped, as the plan allows: nothing shows it.

## Good to know

- A held post says nothing of how it was written, so it closes a node as an agent's does, even one a person typed. That is as in 0.14.1, and `docs/work.md` now says it.
- `written_by` is a line in a file. A program that writes the vault itself can put `terminal` there, and a person's command run where none of the five variables is set but by an agent with a terminal reads as the person's. That is as in 0.14.1 too.
- The line for this piece is out of `scripts/release-hold`. The other lines are as they were.
- The work shares `mcp.rs`, `work_cmd.rs`, `daemon.rs`, `open.rs`, `docs/work.md` and the two test files with the other ports, so a merge will meet there.
