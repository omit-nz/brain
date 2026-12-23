# Work graph 1a, task 4: the verbs and the applier

Code: branch `work-graph-t4-verbs`, commit a6ebd00a. No pull request opened.

Base: `work-graph-t3-tables` at 74bef419, with `work-graph-t2-door` (a93e3f43) and
`work-graph-t1-replaces-2` (e6931c43) merged in. `work-graph-t2-door-2` was not on origin at the
last fetch before the push, so it is not merged.

## Merge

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
- `done_check` is trimmed on write. Owner, target, title, room and author are stored as given, so a
  blank title, or a wait on a blank author, is not refused here.
- The log leaves out `pool`, `adapter_kind`, `adapter_ref`, `extensions` and `follow_up_post`. No verb
  writes the first four. A verb that comes to write them must add them to `applier::read`, or undo will
  not restore them.
- `check` reads the whole graph on every write, as the plan says. The cycle query follows every node
  from every edge, so its cost grows faster than the graph. It was not measured.
