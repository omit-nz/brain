# Work graph 1a, fix round 7

Branch `work-graph-1a` at `7c7ec83`, four commits on `3e69262`. No pull request opened, no PR body
edited, #434 left a draft.

## The seven items

Six are fixed as asked. Item 1 is fixed but for one part, which was left on purpose.

| Item | Commit | What changed |
| --- | --- | --- |
| 1 | `c61ef70` | An undo that leaves a removed record gone is refused. So is an inverse that does not turn its change round, with the exception below. |
| 2 | `7c7ec83` | A hook marks over all it says of a room at once, whatever the page. |
| 3 | `c61ef70` | `told()` reads `changes.version`. |
| 4 | `7c7ec83` | A reply and a hook fence all the posts first, then one fewer at a time until they fit. |
| 5 | `c550633` | `follow_up_post` is empty or says something. |
| 6 | `6592dab` | Both scans read `\r` as a space, as they do `\n` and `\t`. |
| 7 | `7c7ec83` | A post with no id that a mark names shows `[path <path>]` before its title. `docs/rooms.md` says so. |

## Item 1, the part left

The door does not refuse an inverse whose `after` holds other words than the change's `before`. The task
4 applier needs that: its `invert` clears `waits_on` when an answer ended the wait, so the undo does not
arm it again, and `undo_of_an_event_close_does_not_restore_the_clears_row` pins it. An equal `after` would
refuse the undo of every node an answer closed.

What the door now refuses is a `before` that is not the change's `after`, and an `after` that is there
when the change had no `before`, or the other way round. By reading, task 4's `invert` meets both, so it
needs no change for this round. The doc on `Applier::invert` says the rule.

## To know

- Item 2 is for one room as one reader follows it. A `room watch` still marks page by page, since it writes
  each page out before it reads the next.
- Item 4 is slower only when a page does not fit: it fences at most 50 posts a page, once for each post
  left out. Its time was not measured.
- Item 5 changed `0001_work.sql` in place with its fixture, as in the earlier rounds. A `brain.db` made by
  an earlier build of this branch keeps the old table.

## Red first

Each item had a test that failed for the defect named before its fix, items 1, 4 and 6 two each. For item
4 the tests use a page whose first two posts are longer than all three, since the mark goes from a long
path to a short id.

## Whole workspace at `7c7ec83`

Linux. The tests ran as uid 1000 in its own clone, with the ONNX Runtime from `scripts/fetch-ort.sh`
and the pinned models. fmt and clippy ran in the main checkout, as root.

```
cargo fmt --all --check                                          exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo nextest run --workspace --locked --no-fail-fast            exit 0
     Summary [ 450.741s] 3578 tests run: 3578 passed, 14 skipped
```

The commits went through the hooks in `.githooks`. Not run: macOS, Windows, the `team-sync` feature, and
the task 4 branch against this one, which was only read.

## Vision

It serves principle 4: these are breaks found by review, each now held by a test. The person has nothing
new to do.
