# Report: the slow fold test, split in two

Done. `feat/work-db-fold` moved from `93203c89ee891b18fc8b2b3fede2e826ef70969b` to
`97ddfec4a7c356c2808342c6bd06fb163b78555b`, one commit, a fast forward.

## What changed

Only `crates/brain-index/tests/it/fold.rs`. The body of the loop is now the helper
`cut_while_stubbing(point)`, with every assert kept. Two tests call it:

- `a_fold_cut_before_a_stub_leaves_each_file_original_or_stub_with_its_copy`: `stub:<name>` for each
  of the 7 `NAMES`.
- `a_fold_cut_after_a_stub_leaves_each_file_original_or_stub_with_its_copy`: `stubbed:<name>` for
  each of the 7 `NAMES`, and `stubs-done`.

Nothing else in the repository named the old test.

## Same cuts

The cut points each version gave its child processes were recorded with `strace` and compared. Both
lists hold the same 15 points, each once.

## Times

Linux, 4 cores, debug build, each test run alone with `cargo nextest run`, one run each:

| Test | Time |
| --- | --- |
| old, all 15 points | 2.944 s |
| new, before a stub, 7 points | 1.431 s |
| new, after a stub, 8 points | 1.540 s |

In the full run beside other tests the two took 1.660 s and 1.744 s.

The Windows time was not measured here. Each test does about half the work of the old one. The old
test was stopped at 120 s, so its full time on Windows is not known, and the Windows CI run is what
shows that each half ends in time.

## Checks

Run as a user that is not root, with the ONNX Runtime from `scripts/fetch-ort.sh`.

- `scripts/test.sh -p brain-index -p brain-repo-rules --no-fail-fast`: 1309 run, 1309 passed,
  0 failed, 12 skipped.
- `cargo clippy --workspace --all-targets --locked --features team-sync -- -D warnings`: clean.
- The commit went through the hooks in `.githooks`.
