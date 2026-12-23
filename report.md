# Work graph 1a, fix round 5

Branch `work-graph-1a` at `56083df`, two commits on `9cfe807`. No pull request opened, no PR body
edited, #434 left a draft.

## What changed

| Item | Commit | Change |
| --- | --- | --- |
| The id a mark names | `a83653c` | `post_lines` in `cli.rs` prints `[id <id>]` before the title of a post that a mark on the same page names, and on no other. |
| Docs | `a83653c` | `docs/rooms.md` and `docs/commands.md` say so. |
| `Change::after` | `56083df` | One doc line: none only when the change removes the record. |
| `room_join` and a watch | `56083df` | `a_post_and_its_replacement_new_together_are_marked_as_read_marks_them` now asserts the mark in both. |

```
2026-11-26T08:00:00Z  ana [unstamped]  plan one
  overtaken by <B>
    plan one
2026-11-26T08:01:00Z  ana [unstamped]  [id <B>]  plan two
    plan two
```

## What to know

- The id is on the post's first line, before any kind. A line of its own would have changed the exact
  output `replaced_twice_marks_both_older` asserts, which the brief did not name.
- A post written by hand with no `id` is still named by its path in the mark, and shows nothing on its
  own lines, since it has no id. The path holds its time and file name.
- `room_read_without_supersedes_is_unchanged` was not touched and passes.

## Red first

`the_post_a_mark_names_shows_that_id` and the updated assert in
`replaced_plan_is_shown_overtaken_in_room_read` both failed before the fix, on the missing id, while the
control passed.

The `room_join` and watch assertions cover what the code already did, so they passed at once. Each path
was then made to lose its mark, in a throwaway clone, and each assertion failed.

## Whole workspace at `56083df`

Linux. The tests ran as uid 1000 in its own clone, with the ONNX Runtime from `scripts/fetch-ort.sh`
and the pinned models. fmt and clippy ran in the main checkout, as root.

```
cargo fmt --all --check                                          exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo nextest run --workspace --locked --no-fail-fast            exit 0
     Summary [ 480.495s] 3561 tests run: 3561 passed, 14 skipped
```

A run of the room tests alone as root, before the first commit, had 2 of 111 fail:
`one_unreadable_room_is_named_and_the_rest_listed` and
`posts_stay_new_when_the_seen_set_cannot_be_written`. Both pass in the run above.

The commits went through the hooks in `.githooks`. Not run: macOS, Windows, the `team-sync` feature.

## Vision

It serves principle 2: the id shows only where a mark needs it. The person has nothing new to do.
