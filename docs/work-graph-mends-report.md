# Work graph mends: two branches

Done. Both branches are pushed, one commit each, fast forward. No pull request is open.

| Branch | Was | Now |
|---|---|---|
| `feat/work-who-closed` | `85460c1b78a717f891285b2e83985534185461f0` | `6a83aac46009a41bcef9dd76b23ebb9dcbc3b705` |
| `feat/work-undo-asks` | `2e55a5eb4e6da31abc94058202771ce7f16f6dbf` | `b233848b72dfe2d0647063cea831206cb2ae97f7` |

## Checks

Run on Linux, 4 cores, as a user that is not root, with cargo-nextest 0.9.152, the ONNX Runtime that `scripts/fetch-ort.sh` staged and the model that `scripts/fetch-models.sh` staged.

| Check | `feat/work-who-closed` | `feat/work-undo-asks` |
|---|---|---|
| `scripts/test.sh --workspace --no-fail-fast -j 2` | 6106 run, 6106 passed, 0 failed, 29 skipped | 6111 run, 6111 passed, 0 failed, 29 skipped |
| `cargo clippy --workspace --all-targets --locked --features team-sync -- -D warnings` | clean | clean |

- Each suite passed in one run. The two ran side by side, so each had two test threads (`-j 2`).
- The suites ran on the changes just before they were committed. Nothing was edited in between.
- The tests were not run with `--features team-sync`, nor on macOS or Windows.

## Red lines

Each guard or fix was taken out alone. The test named failed, and the code was put back.

| Test | Taken out | Failed with |
|---|---|---|
| `a_decision_asked_of_a_node_written_again_while_it_waited_is_said_once` | `GROUP BY asked ORDER BY min(seq)` in `crates/brain-work/src/open.rs` | `work_cmd.rs:675`: `left: 2`, `right: 1`. The line `<decision>: closed by an agent, not answered by you` was there twice |
| `an_answer_after_the_nudge_fired_logs_no_failure` | the pass over `AlreadyPosted` in `crates/brain/src/daemon.rs` | `work_open.rs:837`: `left: 1`, `right: 0`. `answers: the follow-up <id> is not cancelled: <id> was already posted` |
| `an_undo_asks_again_where_no_vault_was_kept` | `followup.vault.is_empty() \|\|` in `crates/brain/src/work_cmd.rs` | `work_cmd.rs:782`: `left: "follow-up not scheduled: it was blocked in another vault. To be asked about <node>, unblock it and block it again\n"`, `right: ""` |
| `a_cancel_before_the_old_graph_is_taken_up_says_so` | `&& !data.join(files::WORK).exists()` in `crates/brain/src/work_cmd.rs` | `work_cmd.rs:847`: stderr was empty, with no `still says` |

In the three runs on `feat/work-undo-asks`, the other two new tests passed each time.

## Notes

- **The cancel before the old graph is taken up** behaves as the brief said, so the test is not forced. Its `work.db` is an empty file: the guard looks only at whether the file is there.
- **The answer after the reminder** closes a decision, and the step blocked on it had the reminder. The close releases the step, which is what made the daemon try to cancel a post already made.
- **`nudged` in `work_open.rs`** now calls a new helper, `nudged_on`, that takes the class and what it is blocked by. The tests that use it are unchanged.
- **`docs/work.md`** also says what follows from the rule: an agent's answer that is there alone closes the node, and one typed at a terminal after that changes nothing.
