# Work graph 1a, fix round 3

Branch `work-graph-1a` at `9dbeb2c`, one commit on `14fb616`. Tests only: 3 files, 69 lines
added, no production code changed. No pull request opened, no PR body edited.

## Finding 1 does not happen in this tree

The review said search marks a replaced post with the path of the addressee copy. It does not:
`search_marks_the_replaced_post_with_the_original_not_its_copy` passed on the untouched code.

- `crates/brain-index/src/reindex.rs:299` skips every post under `rooms/` that carries `copy_of`
  (`Skip::RoomCopy`, there since 2026-12-13). A copy is never indexed, so the ranking in
  `recent.rs` never meets one in search.
- The rest of the finding is right. The copy does carry the same `supersedes` and a later id.
  With that skip broken, search marks A with `rooms/lane-ana/...`, the copy, as described.
- So there was no red to fix, and `room.rs`, `recent.rs` and `docs/rooms.md` are unchanged. The
  sentence in `docs/rooms.md` that search marks "by the new post's path" is true.
- The test stays, since it goes red if the skip is lost.

Not covered: a copy a person moves out of `rooms/` by hand is no longer a room copy to brain,
and would be indexed. This is from reading the code, not a test.

## Findings 2 and 3

The code was already right, as the review said. What was missing was a test, so each was green
on the untouched code and seen red by breaking its guard.

- `a_failed_show_leaves_no_transaction_open` in `crates/brain-work/tests/it/invariants.rs`.
- `a_refused_write_says_what_stands` in `crates/brain-index/tests/it/records.rs`, with the three
  sentences asserted whole.

## Guards broken

Each break was put back. 5 of 5 turned their test red.

| Guard broken | What went red |
| --- | --- |
| room copies no longer skipped by the index | `overtaken_by` is the `rooms/lane-ana/` path, wanted `rooms/lane-bo/` |
| `RELEASE work_show` moved after `view?` | `assertion failed: conn.is_autocommit()` |
| words of the stale arm | `a has changed; version 3: now` |
| words of the missing record arm | `no record gone` |
| words of the later batch arm | `later batch: b` |

The first, second and last were broken in one build, each in a different test's code. The other
two had a run each.

## Whole workspace at `9dbeb2c`

Linux. The tests ran as uid 1000 in its own clone, with the ONNX Runtime from
`scripts/fetch-ort.sh` and the pinned model. fmt and clippy ran in the main checkout, as root.

```
cargo fmt --all --check                                          exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo nextest run --workspace --locked --no-fail-fast            exit 0
     Summary [ 421.226s] 3529 tests run: 3529 passed, 14 skipped
```

The commit went through the hooks in `.githooks`. Not run: macOS, Windows, the `team-sync`
feature.

## Pull request #434

It was a draft when this commit was pushed and is not now: `robinslange` marked it ready at
2026-12-23T05:45:38Z. This session only read the pull request.
