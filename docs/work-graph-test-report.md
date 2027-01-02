# Work graph: one more test on feat/work-db-fold

Done. `feat/work-db-fold` is pushed as a fast forward of one commit. No pull request is open.

| Branch | Was | Now |
|---|---|---|
| `feat/work-db-fold` | `1116a3b7f79818b66ace0d9e4b0bf79d569e8667` | `93203c89ee891b18fc8b2b3fede2e826ef70969b` |

## Checks

Run on Linux, 4 cores, as a user that is not root, with cargo-nextest 0.9.152 and the ONNX Runtime that `scripts/fetch-ort.sh` staged. Both ran on the patched files just before the commit, which holds the same files.

| Check | Result |
|---|---|
| `scripts/test.sh -p brain-work -p brain-repo-rules --no-fail-fast` | 335 run, 335 passed, 0 failed (`brain-work` 135, `brain-repo-rules` 200) |
| `cargo clippy --workspace --all-targets --locked --features team-sync -- -D warnings` | clean |

One test is ignored by the suite itself: `every_shipped_step_is_released` in `brain-repo-rules`. The rest of the workspace's tests were not run.

## Red on old

In `crates/brain-index/src/fold.rs` the line was cut down to `heard |= l.file != files::WORK;`. All of `brain-work` then ran: 135 run, 134 passed, 1 failed.

```
FAIL brain-work::it fold::a_work_db_made_after_the_upgrade_turns_sharing_off
panicked at crates/brain-work/tests/it/fold.rs:475:5:
assertion `left == right` failed
  left: Some("team")
 right: None
```

The line was put back before the push, and the test passed again.
