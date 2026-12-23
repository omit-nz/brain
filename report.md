# Work graph 1a, task 4: the verbs and the applier

## Fix round 1

Code: branch `work-graph-t4-verbs`, commit f3817394, on top of cdf94b5, the merge of `work-graph-1a`
at 14fb616d. The only conflict was `crates/brain-repo-rules/tests/rules.rs`, and the `work-graph-1a`
version is taken whole. Pushed without force. No pull request opened. The sections below this one are
the first round's, with one line corrected where it says so.

### What changed

1. `a_part_of_a_blocker_does_not_hold_back_a_start` holds the `kind = 'blocks'` filter on the
   recursive half of the start query.
2. `undo_of_another_kinds_batch_is_refused` holds `WorkApplier::handles`. The planted change copies a
   real lock under the kind `other`, so without the guard the undo would go through.
3. `apply_from_an_old_version_is_stale_and_writes_nothing`, a unit test in `applier.rs`, calls `apply`
   directly for an UPDATE and a DELETE.
4. `may_wait` is gone. `move_to` alone says which states may wait, and `apply` reads
   `after["waits_on"].is_null()`.
5. The open query builds its list from `NODE_CLASSES`. The test for it was there already,
   `every_node_class_reads_its_blockers_state`.
6. Title, owner and target are trimmed. A blank title and a wait on a blank author are refused. A
   blank owner or target is stored empty, so a claim with one is refused by the table's check.
7. The real first name in `tests/it/verbs.rs` is now `noor`, in a comment too. It is still in the
   branch's history, in a6ebd00a, since nothing is force pushed.

Item 6 goes a little past its words: the room of a wait and the reason of a block are trimmed too, and
a wait on a blank room is refused as one on a blank author is.

### Red first

- The four tests of item 6 failed on the old code: 84 run, 80 passed, 4 failed
  (`what_a_verb_stores_is_trimmed`, `a_blank_title_is_refused`,
  `a_blank_owner_or_target_claims_nothing`, `a_wait_on_a_blank_room_or_author_is_refused`).
- The tests of items 1 to 3 passed on the old code, as they hold guards that were there.
- Then each guard was broken once, alone, and all of brain-work run. Every break turned a test red:

| Break | Red |
|---|---|
| no kind filter on the recursive half | `a_part_of_a_blocker_does_not_hold_back_a_start` only |
| `handles` takes any kind | `undo_of_another_kinds_batch_is_refused` only |
| UPDATE without the version | the unit test only |
| DELETE without the version | the unit test only |
| `apply` leaves the clears row | 4 tests that were there |
| `move_to` keeps the wait | 2 tests that were there |
| the open list lacks `dependency` | `every_node_class_reads_its_blockers_state` only |
| title, owner, target, room or author untrimmed (5 breaks) | `what_a_verb_stores_is_trimmed` and the blank test of that field |
| reason untrimmed | `what_a_verb_stores_is_trimmed` only |
| blank title taken | `a_blank_title_is_refused` only |
| blank room, or blank author, taken (2 breaks) | `a_wait_on_a_blank_room_or_author_is_refused` only |

### The whole workspace, on f3817394

Linux container, as an ordinary user (uid 30033) in a clean clone, with ONNX Runtime from
`scripts/fetch-ort.sh`.

```
$ cargo nextest run --workspace --locked --no-fail-fast
    Starting 3580 tests across 35 binaries (14 tests skipped)
     Summary [ 448.684s] 3580 tests run: 3580 passed, 14 skipped
exit 0
```

Clippy and fmt ran as root in the working checkout at the same commit:

```
$ cargo fmt --all --check
exit 0
$ cargo clippy --workspace --all-targets --locked -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.25s
exit 0
```

Clippy finished from cache: the commit hook had just checked the same tree with the same command.

Not run: macOS, Windows, and `cargo nextest run -p brain --features team-sync`, which CI also runs.

Code: branch `work-graph-t4-verbs`, commit a6ebd00a. No pull request opened.

Base: `work-graph-t3-tables` at 74bef419, with `work-graph-t2-door` (a93e3f43) and
`work-graph-t1-replaces-2` (e6931c43) merged in. `work-graph-t2-door-2` was not on origin at the
last fetch before the push, so it is not merged.

## Merge (first round)

- T2 and T3 conflicted in `crates/brain-repo-rules/tests/rules.rs` only, and again when the T3 review
  fixes came in. Both sides are kept.
- The merge broke nothing: the T2 rule over `work_` tables passes against the T3 code. The
  brain-repo-rules tests passed on the merged tree before the work began (cargo test, 103 passed,
  1 ignored).

## Tests

Linux container, as root.

- Red: `cargo nextest run --no-fail-fast -p brain-work -E 'test(/verbs/)'` with the applier's bodies
  not written: 47 run, 0 passed, 47 failed. The verbs were already written then, so the failures are
  the missing applier, a panic, and not each test's own assertion.
- Green, on the final commit: `cargo nextest run --no-fail-fast -p brain-work -p brain-repo-rules`:
  179 run, 179 passed, 1 skipped (the release-only `every_shipped_step_is_released`).
- All the tests the plan names for this task are there under their names.
- The code was then broken in 25 ways, one at a time. 24 turned a test red, but one of those was
  broken SQL that proves nothing. One survived: `set_follow_up_post` without its `state = 'blocked'`,
  where the table's CHECK refuses the write anyway. The test now asserts `Stale` there. The break was
  not run again after that change.
- `cargo nextest run -p brain-index -E 'test(/records/) or test(/store/)'`: 203 run, 202 passed, 1
  failed: `store::withheld_note_scrubs_confirmed_words_from_copies_v_backups_unreadable_and_legacy_archive`.
  The T2 report lists it as failing on main as root and passing as an ordinary user. That was not
  checked again here.
- The commit hook (format, clippy over the workspace with warnings denied, dashes) passed.
- Not run: the rest of brain-index, the tests of `brain` and the other crates on the merged tree,
  macOS, Windows.

## What the plan got wrong or left open

- `link` does not say which way the edge goes. Built as: the node it is called on `serves` or `blocks`
  the other.
- It does not say what a second `link` of the same kind between the same nodes does. It is refused.
- `Applier::apply` is not given the time, and a change has no place for evidence. Both are held on
  `WorkApplier`, made new for each write.
- `invert` must drop the wait from the node it gives back, or the log of an undo would say a
  `work_clears` row came back that did not.
- An undo counts as a later batch (T2's rule). So after a `link` is undone, the `add` of either node
  can no longer be undone.
- A stale caller hears `Stale` before any refusal that depends on stored rows. Two refusals depend on
  the arguments alone and come first, before the transaction: a follow-up time not in the future, and
  evidence with a bad prefix.

## For the next tasks

- Signatures: `lock` and `start` take a `Claim`, and `add` takes title, tier, due and a `Claim`.
  `block` takes `Blocker { class, by }` and `FollowUp { at_ms, room }`. They are structs because the
  separate arguments pass clippy's limit of seven.
- `set_follow_up_post` is `brain_work::set_follow_up_post`. `WorkApplier` is private to the crate.
- A new node is at version 0, the table's default.
- Corrected in fix round 1: title, owner, target, `done_check`, the room and author of a wait and a
  block's reason are trimmed on write. A blank title, and a wait on a blank room or author, are refused.
- The log leaves out `pool`, `adapter_kind`, `adapter_ref`, `extensions` and `follow_up_post`. No verb
  writes the first four. A verb that comes to write them must add them to `applier::read`, or undo will
  not restore them.
- `check` reads the whole graph on every write, as the plan says. The cycle query follows every node
  from every edge, so its cost grows faster than the graph. It was not measured.
