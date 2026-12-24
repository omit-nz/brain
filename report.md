# Work graph 1b: the health function

Code: branch `work-graph-1b-health`, head `c72f4b5d63bb8918a77096f786c1dd6d28fb2538`, four commits on
`work-graph-1a` at 7c7ec839. Pushed without force. No pull request.

Changed: `crates/brain-work/src/health.rs` (new), a module line in `src/lib.rs`,
`tests/it/health.rs` (new), a module line in `tests/it/main.rs`.

## What is there

- `health(nodes, edges, moves, now_ms) -> Health`, pure, over structs that mirror the columns it reads.
  `Health.promises` holds each open node with a `due`: id, title, status, and the cause as lines, the root
  first and then "waiting on tooling" where it applies. `Health.over_forecast` holds each open node worked on
  past its forecast. The constants are at the top of the module.
- `flips(before, after) -> Vec<Flip>`: the promises that turned At risk, grouped by cause, with one line to
  post for each cause. Nothing posts, reads the database or runs on a timer.

## Tests and checks

Run as an ordinary user, on Linux:

| Command | Result |
|---|---|
| `cargo nextest run --locked -p brain-work -p brain-repo-rules` | 187 run, 187 passed, 1 skipped (`every_shipped_step_is_released`, ignored in the source) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo fmt --all --check` | clean |

The pre-commit hook ran on each code commit. The rest of the workspace's tests were not run, nor macOS nor
Windows.

The build scripts of `ll-core` and `brain-index` fetch a reranking model, and this machine's network refuses
its host. They were given zero-filled placeholders through `LL_RERANKER_MODEL_PATH` and
`LL_RERANKER_TOKENIZER_PATH`. No test in the two crates loads the model. CI has not been seen on this branch.

Red before green, 42 tests in `health`, counts from the run before the code and the run after:

| Step | Red | Green |
|---|---|---|
| owner's dates and the status rule | 18 of 18 failed | 18 passed |
| forecasts, Watch, over forecast | 13 of 14 new failed | 32 passed |
| drift guard | 4 of 6 new failed | 38 passed |
| flips | 3 of 4 new failed | 42 passed |

The four that passed at once hold that something is not said: `work_in_no_pool_is_never_forecast`,
`work_over_its_forecast_before_the_last_week_is_no_drift`, `work_finished_with_no_forecast_is_not_counted` and
`only_at_risk_is_posted`.

Then 26 single changes were made to the constants and rules, one at a time. 22 turned a test red. Of the four
that did not, three were code that did nothing and is gone, and the fourth (samples sorted by when they
finished) now has a test that was seen to fail without the sort.

## Owed

- The backtest on anonymised durations. It needs real data, and none was made up. Until it exists the
  thresholds are priors, and "zero missed, no more than 20 percent false red" is not shown.
- A read of the rows into `health`'s structs, `work health`, the root cause in `show`, `ruling_links` and
  stale rules, and the two posts.
- Pool load (Calm, Full, Squeezed). It is under "Health, computed", but it needs `work_pools.cap`, which the
  signature `health(nodes, edges, moves, now)` does not carry.
- The three blocker classes that name a node are listed in `health.rs` too, since `applier.rs`, which has
  `NODE_CLASSES`, is on another branch.

## What the spec gets wrong or leaves open

Followed as written, for a ruling:

1. **Recalibrating can hide a real At risk.** The first status that holds wins and "never red" is absolute, so
   a promise past its `due`, or blocked on a dropped node, reads Recalibrating while its pool drifts, and no
   flip is reported.
2. **The drift guard has no least count.** A P80 is exceeded one time in five in a steady pool. If completions
   are independent, a pool that finished one node in the week drifts by chance 20 percent of the time, two 36,
   three 10, four 18, five 6. With point 1, a quiet pool often masks At risk.
3. **No verb makes a pool.** Until one does, every node has no pool, so every promise is judged by its owner's
   date and no forecast or drift is ever reached.
4. **A queued promise with a `due` and no `target_date` reads Needs date**, since the promise is in its own set.
   It asks for a second date from someone who gave the hard one.
5. **`tooling_access` adds no "waiting on tooling" line.** The spec names `tooling_ci` alone. The 1a plan says
   1b adds the line for `tooling_access`.

Open in the spec, and what the code does:

6. A promise is "a node with `due` set that other nodes serve or block" in one place and "a node with a due
   date" in others. Any open node with a `due` is one, as the migration's comment says.
7. A node with no pool has no forecast, however many such nodes are finished.
8. "The forecast in force" is the one told by what had finished before that node did. A completion with no
   forecast then is counted neither as over nor in the total.
9. A promise is Recalibrating when any open node of its set is in a drifting pool.
10. Under 10 samples is counted per pool and tier, so a new tier in a pool with a long record is uncalibrated.
11. The root of a late finish is the node that adds most to the longest path. A dropped blocker, then a date
    gone by, is named before it.
12. A promise not in the earlier reading that is At risk in the later one counts as flipped. A caller that
    starts with an empty reading would post them all.
13. "By the owner's date" is said in the cause of a flag. An On track promise has no cause, so it is not said
    there.

Names: the columns are as the spec has them. The code's database check asks an owner, target and date of
`locked`, `active` and `blocked` only, where the spec's asks them of `done` too. Health is not affected.
