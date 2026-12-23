# Work graph 1a, fix round 4

Branch `work-graph-1a` at `9cfe807`, on `9dbeb2c`: a merge of `origin/main` at `c87bf0d`, which had
moved, then five commits. No pull request opened, no PR body edited, #434 left a draft.

**The task 4 branch must change with this.** `Applier::current` is now
`current(&self, tx, record_kind: &str, record: &str)`. `WorkApplier` in
`crates/brain-work/src/applier.rs` implements it and will not build until it takes the argument.

## The twelve items

All twelve were right in the code. None was left.

| Item | What changed |
| --- | --- |
| 1 | `RoomPostArgs::replaces` is kept as its length, like the other references. |
| 2 | `current` is given `record_kind` at both call sites. |
| 3 | The seven constraints are in `0001_work.sql`, one test each. |
| 4 | `work_nodes_open`, a partial index on `owner` for nodes not done or dropped. |
| 5 | `batches_undoes` is unique where not null, `undoes <> id`, and a comment on `request`. |
| 6 | `undo` refuses an empty batch, an inverse of another kind or record, and a record gone or there against what the change left. |
| 7 | `Bridge("")` undoes nothing. A named bridge still undoes its own. |
| 8 | `replaced()` reads from the newest post, and matches the id in any case but no other spelling. |
| 9 | `room new` marks as `room read` does. `docs/rooms.md`, `docs/commands.md` and the two help texts say so. |
| 10 | Of two replacements the later posted wins, in `room read`, `room new` and search. |
| 11 | The table name is read in any case; `select` and `returning` only as whole words. |
| 12 | `follow_up_due` is `<=`. |

## What to know about some of them

- **3.** `blocker_ref <> id` holds for every class, so a reason that is only the node's own id is
  refused too. On the task 4 branch that refusal reads as the general one about blocker classes.
- **4.** `open_for` asks for one owner or all in one query, so SQLite scans the partial index and
  does not seek in it by owner. It reads no closed node either way. With a plain `owner = ?` it would
  seek; the query was left as it is, since the task 4 branch edits the same lines.
- **6.** The check that the inverse has the change's own kind covers a kind the applier does not
  handle, since the change's kind is checked before it.
- **8.** Two posts in a room with one id, such as a sync tool's conflict copy, are still accepted and
  then not marked while both are on the page. That was so before.
- **9.** The mark is made where the page is, so `room_join` and a watch carry it too.
- **10.** A post's time is read from its file name, to the second, before its id. The held post's id
  stays the one its author was given. Limit: a held post made in the same second as another
  replacement can still lose, since nothing kept says which came first.
- `posted_at` moved from `room.rs` to `brain-note`, so search can use it.
- The upgrade test's losing step set titles to blank, which the tables now refuse. It sets another
  title.

## Task 4 verbs against the new constraints

Read, then run. `verbs.rs` and `applier.rs` at `f381739` write a move only when the state changes, with
the class of the side left; they refuse a blank title and write no pool and no extensions.

That branch was merged with this one in a throwaway tree, not pushed. One conflict, in `open_for` in
`open.rs`: this branch moved the query into `open_sql()`, and it should call `select_node()` there. With
that and the new argument, `brain-work` ran 93 tests, 93 passed.

## Red first

Each test was run before its fix and failed for the defect named: 21 of 21 red. Item 2's was a build
error, since the trait had to change (`E0050`, `E0061`).

A red test stops at its first failure, so five guards were also broken one at a time after the fixes:
the kind in the inverse check, the "there, which batch removed" half of the presence check, the kind given
to `current` in `write`, the case of `work_nodes`, and the whole words. 5 of 5 turned a test red.

## Whole workspace at `9cfe807`

Linux. The tests ran as uid 1000 in its own clone, with the ONNX Runtime from `scripts/fetch-ort.sh`
and the pinned models. fmt and clippy ran in the main checkout, as root.

```
cargo fmt --all --check                                          exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo nextest run --workspace --locked --no-fail-fast            exit 0
     Summary [ 415.584s] 3560 tests run: 3560 passed, 14 skipped
```

An earlier run was stopped part way: each search test was downloading the embedding model and the host
answered 429, so some failed. One copy was staged, its hashes checked against the pins, and the whole
suite was run again from the start. The run above is that one.

The commits went through the hooks in `.githooks`. Not run: macOS, Windows, the `team-sync` feature.
