# Work graph round: two branches finished

Done. Both branches are pushed as fast forwards. No pull request is open.

| Branch | Was | Now |
|---|---|---|
| `feat/work-db-fold` | `f7cf038192` | `1116a3b7f79818b66ace0d9e4b0bf79d569e8667` |
| `feat/work-refuses-names` | `7b8d7c050a` | `7d4f0ef38a236ca348941b1faaa8168cd1647a1c` |

The second branch has two new commits of its own: the merge `9bed65e582438ccc961ef4746b56d20ba9492e80`, then the tests.

## Checks

Run on Linux, 4 cores, as a user that is not root, with cargo-nextest 0.9.152 and the ONNX Runtime that `scripts/fetch-ort.sh` staged.

| Branch | Tests passed | Failed | Ignored by the suite | clippy with `team-sync` |
|---|---|---|---|---|
| `feat/work-db-fold` | 6072 of 6072 | 0 | 29 | clean |
| `feat/work-refuses-names` | 6095 of 6095 | 0 | 29 | clean |

Neither full run was one unbroken `scripts/test.sh --workspace --no-fail-fast`:

- **Part 1**: a 590 second limit set on the command stopped the run after 5108 passes and no failure. A second run took every crate not finished, whole: 1361 passed. The two logs were checked against the list of tests, and each test passed at least once on the commit that was pushed.
- **Part 2**: split into three filters. `brain` (2644) and the other crates (3327) ran side by side with three threads each. Then 124 tests ran apart from them: the daemon's tests, the room test that `.config/nextest.toml` runs alone, and the two below. The same check against the list found none missed.

The two tests that failed on time on an earlier machine passed here both times:

| Test | Part 1 | Part 2 |
|---|---|---|
| `a_post_near_the_cap_is_quick_against_many_lists` | 8.5 s | 9.1 s |
| `testing_one_crate_compiles_no_c_library_again` | 33.4 s | 35.5 s |

## Red on old

Each change was made alone in a second worktree, and put back.

With `crates/brain-index/src` as it was before the Part 1 commit, 3 run, 3 failed:

| Test | Failed with |
|---|---|
| `a_cut_work_db_beside_a_graph_set_aside_is_folded` | `fold.rs:480`: `brain could not look at work.db and has changed nothing; it tries again`, caused by `File exists (os error 17)` |
| `an_unreadable_work_db_loses_nothing_kept_from_being_read` | `fold.rs:420`: `left: 0`, `right: 1` |
| `an_empty_graph_first_folded_after_the_upgrade_keeps_sharing` | `fold.rs:453`: `left: None`, `right: Some("team")` |

On the second branch:

| Undone | Test | Failed with |
|---|---|---|
| `"follow_up_room",` deleted in `on_node` | `an_undo_does_not_put_back_a_listed_follow_up_room` | `names.rs:192`: the undo returned `Ok(Outcome { .. })` where a refusal was due |
| The block action calls `room::check_room` | `work_refuses_a_listed_name_and_never_says_it` | `work_cmd.rs:897`: the refusal said `"Zorblat" is not a room name` |

## Beyond the patches

Nothing was changed. The merge conflicted in `CONTEXT.md` and `src/lib.rs` of `brain-work`, as expected, and patches B and C applied cleanly.

## To know

- The new commits are not signed. The head of `feat/work-db-fold` before this round was, and the signing key is not on this machine.
- Not run: the separate `team-sync` test build, the desktop screen tests CI runs under Xvfb and GNOME, macOS and Windows. Those are left to CI.
