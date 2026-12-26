# CI speed: a second try for a macOS test that never got a runner

Branch `ci/mac-second-try`, from `main` at c5fdd17, which holds `speed/split` (#469). No pull request is open for it.

## Result

- When GitHub never gives the macOS test a runner, the same run now tries it once more by itself. The required checks keep their names.
- A test that had a runner is never tried again, whether it went red, hung, timed out or was cancelled.
- **The new `ci.yml` has not run on GitHub.** The logic is tested against stand-ins. The first ready pull request shows most of the rest, and only a real miss shows the second try itself. See Unproven.
- By the counts that led to this (46 of 213 macOS jobs missed, and 9 of 24 missed again on the next attempt), about 22 in 100 runs lose the check today and about 8 in 100 would lose both tries. That is arithmetic, not a measurement.

## What each job does

| Job | Runs on | What it does |
|---|---|---|
| `mac-first` | macos-15 | The macOS test, brain.pkg included. Skipped on a draft. |
| `mac-missed` | Linux | Starts only when `mac-first` ended badly and the run was not cancelled. Reads that job from the Actions API and says `missed=true` when it has no runner's name and no steps. |
| `mac-second` | macos-15 | The same test. Starts only on `missed=true`, in a run that was not cancelled. |
| `mac` | Linux | The gate, and the required check `test (macos-15)`. Always runs. |
| `pkg` | Linux | As before, but it now waits for `test` and `mac` and needs both to succeed. |

- The steps are written once. `mac-first` and `mac-second` take the `test` job's steps, variables, defaults and permissions by YAML anchors. `brain-repo-rules` compares the jobs as GitHub would read them, so a copy written out by hand is held equal too.
- macOS left the `test` matrix, which keeps Linux's lint entry and Windows. In the matrix, the second try would have waited for Windows.
- The deciding logic is `scripts/mac-second-try.sh`: `missed` for `mac-missed`, `gate` for the gate.
- If GitHub's answer cannot be read, `missed` is false. There is no second try and the gate is red, as without this change.
- The compile cache is shared under `shared-key: test`. That gives the key main's macOS cache has today, so no job starts cold.

### A draft

A draft still asks for no Mac, and `test (macos-15)` still never reports there. The gate does run, for a few seconds on Linux, under the name `no macOS on a draft`. It is not skipped under the required name, because GitHub counts a skipped required check as passed.

## What the gate says

| First test | Second test | `test (macos-15)` | Held by |
|---|---|---|---|
| green | does not start | green | `first green` |
| red | does not start | red | `first red` |
| hung or timed out on its runner | does not start | red | `first hung and stopped by GitHub` |
| no runner | green | green | `first without a runner, second green` |
| no runner | red | red | `first without a runner, second red` |
| no runner | no runner | red | `both without a runner` |
| cancelled by hand as it ran | does not start | red | `first cancelled by hand as it ran` |
| cancelled by hand as it waited | does not start | red | `the run cancelled by hand while the first waited` |
| no runner | cancelled by hand | red | `the run cancelled by hand during the second` |
| any other result, or no answer | any | red | the loop over every combination |
| skipped, on a draft | does not start | missing | `a draft, where the gate has another name` |

- The names are cases in `scripts/mac-second-try.test.sh`. It asks the real script, with a stand-in for `gh`, and starts the jobs by the conditions in `ci.yml`.
- `scripts/ci-queue.test.sh` holds those conditions, the gate and `mac-missed` word for word, with planted faults. The gate's name on a draft is among them.
- A job cancelled by hand while it waits looks the same in the API as one that never got a runner. What tells them apart is that `mac-missed` and `mac-second` do not start in a cancelled run.

## The scripts around it

- `rerun-unacquired.sh` and `requeue-unacquired.sh` leave the gate out by its name and its step, as they do the Linux one. They also leave out a lost `mac-first` when `mac-second` passed in the same attempt.
- `rerun-unacquired.sh` and `keep-macs.sh` count a run as waiting for a Mac from the moment `mac-first` is lost, before `mac-second` is listed.
- `queue-proved.sh` asks about both tries, not about the gate. Every try that had a runner must have passed, and one must have.

### Put back in the queue (change 2)

`requeue-unacquired.sh` puts a head back after its first and its second drop for failed checks in 24 hours. At the third it leaves the head alone and says so: wait an hour, and tell a person.

The maintainer's ruling of 24 December 2026 allows it: "a pull request the maintainer queued, same head, dropped for no fault of its own, is put back; three drops in a day: wait an hour and tell".

- Unchanged: the same head as queued, the same login, a lost runner as the only cause, never a red test.
- "A day" is the last 24 hours, not a calendar day. Every drop of that head for failed checks counts, whatever failed.
- Safe to run twice for one drop. A pull request already in the queue is left alone, it is looked at again just before it goes back, and a refusal because another call was first is no failure.
- The script does not wait the hour itself. The watcher does.

### Main comes back (change 3)

A push run on main that only lost runners is rerun with no limit of two, until it is a day old or a newer push replaces it. Every other run keeps the limit. A job that had a runner and failed still leaves its run alone.

### Rules from the review (change 4)

- `nextest_calls` leaves out a comment at the end of a line. A # inside quotes is no comment.
- `runs_an_archive` asks for `run` as the subcommand and for the archive before any `--`.
- Held now: the `linux-tests` artifact's name, folder, `overwrite` and retention, the shard's download, `fail-fast: false` and distinct shard numbers.
- The toolchain step must come after the checkout. No `RUSTUP_` variable, and no `defaults` of the job or the workflow, may pick another toolchain.
- The archives are kept for 4 days, not 3.
- Three wording slips are fixed in `split.md`, `queue-reuse.md` and `ci.yml`.

## What was run

On Linux, in a cloud container:

- All of `brain-repo-rules`, at each of the four commits: passed. One test there is ignored outside a release, as before.
- `mac-second-try`, `queue-proved`, `keep-macs`, `rerun-unacquired`, `requeue-unacquired` and `ci-queue`, at each of the four commits: passed.
- `cargo fmt --check` and `cargo clippy --workspace --all-targets`: clean. The team sync build was not linted.
- `actionlint` on `ci.yml`: it accepts the anchors and conditions. Its one warning is about a line this branch does not touch.
- `shellcheck` on every script: clean but for two warnings in scripts this branch does not touch.
- The other tests of the `scripts` job, on the head of `speed/split` before the branch was moved onto `main`: passed, except `fetch-ort.test.sh` and `fetch-models.test.sh`. Both fail the same way on the base commit, because the container puts its own `rm` in the path. `verify-mcpb.test.sh` was not run. `hide-link-spam.test.py`, which `main` added, passed after the move.

Red on the old code:

- The new cases for `queue-proved.sh`, `keep-macs.sh`, `rerun-unacquired.sh` and `requeue-unacquired.sh`.
- `ci-queue.test.sh` and four rules, on the old workflow and scripts.
- The four new tests of change 4, on the old rules.

Not run: the tests of the other crates, since no Rust outside `brain-repo-rules` changed, and anything on macOS or Windows.

## Unproven

A first run on GitHub shows, with no miss needed:

- That GitHub reads the anchors as `actionlint` does.
- That the gate reports as `test (macos-15)` on a ready pull request and as `no macOS on a draft` on a draft. A wrong name would hold a pull request back, not let one through.
- That the macOS job finds main's compile cache.

Only a real miss can show:

- That `mac-missed` starts after a miss, reads an empty runner's name, and `mac-second` then starts and gets a Mac.
- That GitHub does not treat the run as cancelled after a miss. If it did, there would be no second try and the check would be red, as today. Past runs say it does not: in [run 52018526932](https://github.com/omit-nz/brain/actions/runs/52018526932) the macOS job was given up at 22:46 UTC, and the Windows job of that run went on and passed at 23:00.
- That the merge queue keeps the entry while the second try runs. It should, since the required check has not reported yet.

`requeue-unacquired.sh` was not run against GitHub. The two fields it newly reads, `isInMergeQueue` and `createdAt`, are in GitHub's published schema.

## Risk

- The queue waits 120 minutes for a check. Two misses' worth of waiting at the median, 20 minutes each, and a 25 minute test fit. The worst wait seen, 62 minutes, twice over, does not, and the queue would drop the entry.
- A run whose first try was lost and whose second passed still ends as cancelled as a whole, because `mac-first` did. The required checks are green and it merges, and no script reruns it. On main its mark is not green.
- When another job of such a run is rerun, GitHub reruns `mac-first` too, since it did not succeed. That asks for a Mac again.
- After a miss a run asks for a second macOS runner while others wait. `keep-macs.sh` still takes it back for the queue on a pull request.

## Extra jobs

macOS: none, except after a miss. Linux: the gate on every run, drafts included, and `mac-missed` when `mac-first` ends badly.

## Vision

Serves principle 4: the same test proves the work, and a runner that never came no longer counts as a fault. Bends none. Nobody has anything new to do.

## Pushed head

The four changes end at 03337da13df307100fd695e25d5ef9ef519c6e4e. This report is the one commit after it.
