# Work graph 1a, fix round 6

Branch `work-graph-1a` at `3e69262`, five commits on `56083df`. No pull request opened, no PR body
edited, #434 left a draft.

**The task 4 branch must change with this.** See the list under item 2.

## The nine items

Eight were right in the code and are fixed. Item 6 is right too, but has no small fix, so it is left.

| Item | Commit | What changed |
| --- | --- | --- |
| 1 | `1f42cc9`, `3e69262` | The mark is made over the posts that are shown, in every place that shows them. |
| 2 | `063de0d` | The log keeps the version a change was made from, and the door holds the rule with it. |
| 3 | `fc7fc9e` | One owner's list uses `n.owner = ?2`. The plan is `SEARCH n USING INDEX work_nodes_open (owner=?)`; everyone's is still a scan of that index. |
| 4 | `fc7fc9e` | The four columns refuse blank text. `work_moves_batch` is the index. |
| 5 | `063de0d` | `batches` and `changes` are STRICT, and `batches.id` is NOT NULL. |
| 6 | none | Left, see below. |
| 7 | `063de0d` | Both errors carry `record_kind`, and their messages say it. |
| 8 | `063de0d` | A name of only spaces is stored and read as none. `write` refuses the shapes below. |
| 9 | `9acf7b1` | `docs/traces.md` names `replaces`. |

## Item 1

- Fixed for `watch --ignore`, `--kind` and own posts, `room_new` and `room_join` cut by the byte budget,
  and a hook's posts in `poll_follows`.
- `room_read` had it too, which the brief did not list: it leaves out the oldest, and a post written by
  hand can name a later one of its day. Fixed the same way.
- When two posts replace one and only one of them is shown, the mark names the one shown.
- `Message::overtaken_by` is gone. `room::overtaken` is asked with the posts that are shown.
- `docs/rooms.md` says a post passed over or left out marks nothing.

## Item 2

The brief's rule could not be kept by an applier alone: nothing told it the version, since `before` is
the record's words and the log had no version. So `changes` has a `version` column, the undo of a removal
gives that version as the inverse's `expect_version`, and the door refuses the undo if the record is not
then above it.

What the task 4 applier must do:

1. In `apply`, take `expect_version: Some(v)` with no `before` as a record to put back: INSERT it at
   `v + 1`. Today it would go to the UPDATE, change no row and return `Stale`, so it fails loudly. No verb
   there removes a node yet, so nothing reaches this now.
2. That INSERT must also write the blocker columns, which the present one leaves out, or a node removed
   while blocked cannot come back.
3. Give `record_kind` in each `WriteError::Stale` it makes: two in `applier.rs`, one in `verbs.rs`. The
   patterns in its tests that name every field need it too.
4. Still open from round 4: `current` takes `record_kind`.

Not covered: a plain create with the id of a removed record starts at the applier's first version. Ids
are made new for each node, so nothing does this.

## Item 6, why not

A post's time is kept to the second, in its file name and in `posted`. `scheduled_id` tells that a post
was held, but nothing kept tells which of the two was written first in that second. A rule that the held
one always wins, or always loses, would be a guess.

A true order needs a finer time written in each post, a column for it in the index, and both readers to
use it. File times do not serve: `room read` does not use them, and a sync or a restore changes them.

## Item 8

`write` refuses a `before` with no version, and a change with nothing before or after. It also refuses a
version with no `before`, which the brief did not name: its undo would remove the record.

## Red first

Each fix had a test that failed for the defect named before the fix. The two reply tests were also run
again on the old marking after their filler was corrected, and failed on the mark. Item 9 is words only;
`what_a_refused_post_would_replace_is_kept_as_its_length` already holds what it says.

The tables of `0001_work.sql` and `0007_batches.sql` were changed in place, with their fixtures, as in
round 4: neither is on `main`. A `brain.db` made by an earlier build of this branch keeps the old tables.

## Whole workspace at `3e69262`

Linux. The tests ran as uid 1000 in its own clone, with the ONNX Runtime from `scripts/fetch-ort.sh`
and the pinned models. fmt and clippy ran in the main checkout, as root.

```
cargo fmt --all --check                                          exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   exit 0
cargo nextest run --workspace --locked --no-fail-fast            exit 0
     Summary [ 460.835s] 3572 tests run: 3572 passed, 14 skipped
```

An earlier whole run, at `9acf7b1`, had 1 of 3572 fail: `file_writes_live_in_the_platform_crate`, since a
new test wrote its files with `fs::write`. `3e69262` fixes that, and the run above is of everything again.

The commits went through the hooks in `.githooks`. Not run: macOS, Windows, the `team-sync` feature, and
the task 4 branch against this one, which was only read.

## Vision

It serves principle 4: these are breaks found by review, each now held by a test. The person has nothing
new to do.
