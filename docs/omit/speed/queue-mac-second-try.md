# CI: a second try for the Mac job inside the same run

Branch `ci/queue-mac-second-try`, cut from `main` at 79bdb17574. Pull request 502. The code comes from `ci/mac-second-try` at 892a8ea161, cut down to what the second try needs.

## Result

- When GitHub never gives the macOS test a runner, the same run tries it once more, before `pkg` decides. The merge queue no longer drops the pull request at the first miss.
- A job that had a runner is never tried again in the run, however it ended.
- **The second try has not been seen working on GitHub.** See the first ready run below and Not proven.

## What the first ready run showed

[Run 52486142768](https://github.com/omit-nz/brain/actions/runs/52486142768), at ba01b77916. GitHub gave `mac-first` no runner, and no second try started. GitHub says different words for the same job:

| Read by | Value for that `mac-first` |
|---|---|
| the API's job list | conclusion `cancelled`, no steps, no runner name |
| a later job, `needs.mac-first.result` | `abandoned` |

`mac-missed` and the gate listed only `failure` and `cancelled`, so `mac-missed` was skipped and the gate was red. It failed closed. The stand-ins had used the API's word for both.

Now `mac-missed` asks whenever `mac-first` ended as anything but `success` or `skipped`, and the gate takes `abandoned` beside the other two, only with a runner missed and a green second try. The scripts that read the API's job list were right already.

## How it works

| Job | Runs on | What it does |
|---|---|---|
| `mac-first` | macos-15 | The macOS test, with the `test` job's own steps. Skipped on a draft. |
| `mac-missed` | Linux | Starts only when `mac-first` ran to neither `success` nor `skipped` and nobody cancelled the run. Asks GitHub whether that job had a runner. |
| `mac-second` | macos-15 | The same steps. Starts only when `mac-missed` says there was no runner. |
| `mac` | Linux | The gate, named `test (macos-15)`. Always runs. |
| `pkg` | Linux | Needs `test` and `mac`, and both must succeed. |

If GitHub's answer cannot be read, there is no second try and the gate is red, as today.

## Cases

Each is a case in `scripts/mac-second-try.test.sh`, which asks the real script and starts the jobs by the conditions in `ci.yml`. `scripts/ci-queue.test.sh` holds those conditions word for word.

| Case | Second try | `test (macos-15)` |
|---|---|---|
| first passed | no | green |
| first never got a runner, second passed | yes | green |
| first never got a runner, second red | yes | red |
| both got no runner | yes | red, and still counted as a lost runner by both rerun scripts |
| first had a runner and failed, hung or timed out | no | red, and never rerun by `rerun-unacquired.sh` |
| run cancelled by hand, while the first waited or ran | no | red |
| run cancelled by hand during the second | started | red |
| a draft | no | missing: the gate reports as `no macOS on a draft` |

## Red on main

- `scripts/mac-second-try.test.sh`, with only the test files copied onto `main` at 79bdb17529, stops with `ci.yml has no job this can name: mac-first:`. `main` has no first try to follow with a second. It is green here.
- `scripts/ci-queue.test.sh` is red on `main`'s `ci.yml`: `test does not skip the one way it may`.
- With the new `ci.yml` and `main`'s scripts, the tests of `queue-proved`, `rerun-unacquired`, `requeue-unacquired` and `keep-macs` are all red. So each script change is needed. For one, `rerun-unacquired.sh` did not rerun a run where both tries got no runner, because it took the gate for a red test.
- The gate itself: a copy that passes without asking how the second try ended is red at `first without a runner, second red`. A copy that ignores whether the first had a runner is red too.

## Required checks

Each of the nine still reports under its name on a ready pull request and on `merge_group`. This is read from `ci.yml` and held by `ci-queue.test.sh`, not seen on GitHub.

- `test (macos-15)`: now the job `mac`. Its name changes only on a draft, and a `merge_group` event has no draft.
- `test (windows-2025)`: still the `test` matrix.
- `pkg`: same name, now waits for `mac` too.
- `test (ubuntu-24.04)`, `wasm`, `semver`, `scripts`, `repo`, `gitleaks`: names and conditions unchanged. `scripts` runs one more test.

## Time against the queue's 120 minutes

From the last 100 merge queue runs and the last 100 pull request runs of `ci`, read on 29 December 2026. In the queue, 37 Mac jobs were given up with "not acquired by Runner", and 61 got a runner.

| | Usual | Worst seen in the queue |
|---|---|---|
| wait before GitHub gives a job up | 15 min | 57 min |
| wait of a job that did get a runner | 4 min, both events | 48 min |
| green macOS test | 27 min | 39 min |

- First lost at 15 minutes, second given a Mac just before 15, slowest test: about 70 minutes. It fits.
- Both lost at 15 minutes each: red after about 32 minutes, where today it is red after 15.
- Every worst figure at once: 57 + 48 + 39, and about 2 for the Linux jobs between, is about 146 minutes. **It does not fit**, and the queue drops the pull request, as it does today. Nothing in this change bounds the wait.

## Files

Lines added and removed.

| File | Lines | Why |
|---|---|---|
| `.github/workflows/ci.yml` | +82 -13 | the four jobs, the gate, `pkg`, one cache name for the three jobs that share the steps, and the new test in the `scripts` job |
| `scripts/mac-second-try.sh` | +48 -0 | decides whether there is a second try, and what the gate says |
| `scripts/mac-second-try.test.sh` | +161 -0 | its test, with every case above; one case more than the source branch: a job stopped on its runner before a step was listed |
| `scripts/ci-names.sh` | +22 -0 | gives the script tests the job names from `ci.yml`, so none is written by hand |
| `scripts/ci-queue.test.sh` | +115 -29 | holds the new layout, with planted faults |
| `scripts/rerun-unacquired.sh` | +25 -7 | leaves the gate out as a report, takes a loss made good for no loss, and waits for a run between its two tries |
| `scripts/rerun-unacquired.test.sh` | +67 -0 | its cases |
| `scripts/requeue-unacquired.sh` | +13 -4 | the same two, for a dropped pull request |
| `scripts/requeue-unacquired.test.sh` | +38 -1 | its cases |
| `scripts/keep-macs.sh` | +14 -3 | a run between its two tries still waits for a Mac |
| `scripts/keep-macs.test.sh` | +29 -0 | its cases |
| `scripts/queue-proved.sh` | +7 -2 | asks about both tries, not the gate, so a push to main still skips what the queue passed |
| `scripts/queue-proved.test.sh` | +36 -4 | its cases |
| `crates/brain-repo-rules/tests/rules.rs` | +51 -21 | three rules that refuse the new layout otherwise: the compile cache, the saved models, and the checks that only wait |
| all, without this report | +708 -84 | the source branch is +3241 -171 |

`ARCHITECTURE.md` is not changed: no rule asks for it.

## Left out, and a real fault on main

- `keep-macs.sh` reruns a run it cancelled even when a job in it is red.
- `keep-macs.sh` reruns a run whose job hung until GitHub stopped it.
- `keep-macs.sh` takes an unreadable answer about the newest run or the open pull request for a real one, and can drop its note or rerun wrongly.
- `rerun-unacquired.sh` does the same with an unreadable answer about the newest run or the pull request.
- `rerun-unacquired.sh` stops after two reruns of a push to main, so main can stay red with no fault in the code.
- `requeue-unacquired.sh` puts a head back once only, where the ruling of 24 December 2026 allows twice in a day.
- `requeue-unacquired.sh` does not look again just before it puts a pull request back, so two calls at once can clash.
- `rules.rs` takes a comment at the end of a line for a call of nextest, and other commands for a run of an archive.
- `rules.rs` does not hold how the Linux shards take the archives, nor that the toolchain step follows the checkout.
- The money test looks for short numbers in the bytes of a database, so it can go red by chance.

The first one matters more with this change. A run now waits for a Mac longer, so a Windows or Linux job has more time to go red before `keep-macs.sh` cancels the run and later reruns it. That is on pull requests only. The queue's own runs are never touched by it, and the queue tests everything again before a merge.

Also left out, and no fault: the archives kept for 4 days in place of 3, wording in `split.md` and `queue-reuse.md`, and two rules in `rules.rs` that the script tests here already hold (both tries take the `test` job's steps, and the scripts know the names GitHub reports). `split.md` still says that macOS is in the `test` matrix.

## Run

On Linux, in a cloud container:

At ba01b77916:

- `cargo nextest run -p brain-repo-rules`: 160 passed, 1 skipped, which is ignored outside a release.
- `shellcheck` 0.9.0 with the arguments of `ci.yml`: clean. `actionlint` 1.7.12 on `ci.yml`: clean. Older versions do not know anchors.
- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets`: clean.
- All 21 `scripts/*.test.sh`: 18 passed. `fetch-ort`, `fetch-models` and `sign-macos` did not. They fail the same way on `main` in this container: it puts its own `rm` first in the path, and it has no macOS tools. This change touches none of the three.
- The six Python tests of the `scripts` job: passed.
- The filters of the changed scripts, with the real `gh` on a past run where the Mac was lost: they are accepted, and still name that job as the one lost.

Not run: `ci.yml` on GitHub, clippy with `team-sync`, `slips-replay.test.py`, the PowerShell tests, the tests of the other crates, and anything on macOS or Windows.

**Hosted runners:** at ba01b77916 the pull request ran as a draft, all green, and once ready, which is the run above.

## Not proven

- That GitHub names a started second try `mac-second (macos-15)`. The first is reported as `mac-first (macos-15)`, as expected.
- That a job given up for want of a runner does not make `cancelled()` true for the run. The first ready run cannot tell, since the result word alone skipped `mac-missed`. If it did, there would be no second try and the check would be red, as today. In [run 52018526932](https://github.com/omit-nz/brain/actions/runs/52018526932) the Windows job went on after the Mac was given up.
- A second try itself. Only a run where GitHub gives no runner shows it. A green run that meets a Mac proves nothing about this path.
- That the queue keeps the entry while the second try runs. The required check has not reported by then, so it should.

## Limits

- A run whose second try passed can still end as failed or cancelled as a whole, because `mac-first` did. The required checks are green and no script reruns it.
- `gh run rerun --failed` by hand on such a run still takes `mac-first` again, and asks for a Mac. The scripts no longer do that: see The mend after run 52494727168.
- Past 100 jobs over all its attempts, a run's two tries can be on two pages of GitHub's list. `rerun-unacquired.sh` may then count a loss the second try made good, and rerun once less.

## The mend after run 52494727168

In [run 52494727168](https://github.com/omit-nz/brain/actions/runs/52494727168), attempt 1, `mac-first` and `meet` never got a runner. `mac-second`, `test (macos-15)`, `pkg` and every other job passed. `rerun-unacquired.sh` still found `meet` lost and asked for `gh run rerun --failed`, which took `mac-first` again. GitHub ran attempt 2 that way.

**Now, once `mac-second` passed in an attempt, `rerun-unacquired.sh` never uses `--failed` on it:**

| Also lost in that attempt | What it does |
|---|---|
| `meet`, `changes` or `install-windows`: no required check needs them | nothing |
| a job a required check needs | `gh run rerun --job <id>` on that job alone. GitHub reruns it and what needs it |
| several of those | one an ask, `pkg` and the two waiting checks last, since they are rerun with what they wait for |
| any job that had a runner and failed | nothing, as before |

### The next attempt

[Run 52212048890](https://github.com/omit-nz/brain/actions/runs/52212048890), attempt 3, was a rerun of one job, `pkg`. Every other job is listed again as part of attempt 3:

- each has a new id, and the same end, runner and `completed_at` as before
- **its annotations are gone**, so nothing says any more that it lost its runner

So a second lost job would have been taken for one cancelled for no reason, and never rerun. Its attempt would not have counted toward the cap either. For a job of a later attempt that says nothing, the script now finds the first listing with the same name and `completed_at`, and asks that one. Read with the real `gh`, this finds the attempt 2 original of both lost Mac jobs in that attempt 3.

The cap holds: at most two reruns for each run, whether of one job or of all failed ones. So when three required jobs are lost beside a macOS loss made good, the third is not rerun.

### Red on the script as it was

The new tests with `rerun-unacquired.sh` from a22c775885:

```
FAIL: a macOS loss made good beside a lost meet, which no required check needs: expected none and exit 0, got 77 and 0
FAIL: a required job lost beside a macOS loss made good is rerun alone: expected job-301 and exit 0, got 77 and 0
FAIL: the lost job that was left is rerun in the next ask: expected job-402 and exit 0, got none and 0
```

The first is this run's jobs. `77` is a rerun with `--failed`, `job-301` a rerun of that job alone. Eight more cases are red there too.

Two older cases expected `--failed` in a run whose second try had passed, which is the fault itself. They now expect the one lost job to be rerun alone. No other older case changed.

Each part was also broken by itself in a copy, and a test went red each time: `meet` taken for a needed job, the order, the look back at the first listing, the cap, and `--job` put back to `--failed`.

### The other scripts

| Script | Same path? |
|---|---|
| `keep-macs.sh` | **Yes, in two places. Mended.** |
| `requeue-unacquired.sh` | No. It reruns nothing. It puts a pull request back in the queue, which makes a new run, and only after the queue dropped it for a failed check. A lost `meet` alone does not make the queue drop it. |
| `queue-proved.sh` | No. It only reads. It leaves out an attempt with no runner and counts the second try, and a job listed again in a later attempt changes neither. |

In `keep-macs.sh`:

- A run whose second try had passed, with `meet` still waiting for a Mac, was cancelled for the queue and later rerun with `--failed`. It is no longer cancelled. The price: `meet` keeps its place in line for a Mac while the queue has an entry.
- A run noted earlier can end as `cancelled` with nobody cancelling it, because its `mac-first` got no runner. It was then rerun with `--failed`, though the second try had passed. Now it is left alone and its note is dropped. What else it lost is up to `rerun-unacquired.sh`.

Both have a case in `scripts/keep-macs.test.sh`, red on the script as it was.

### Checked

On Linux, in a cloud container:

- `rerun-unacquired`, `keep-macs`, `requeue-unacquired`, `queue-proved`, `mac-second-try` and `ci-queue` tests: passed.
- `cargo test -p brain-repo-rules`: 160 passed, 1 ignored outside a release.
- `shellcheck` 0.12.0: clean on the four changed files. It warns once each in `release-key.sh` and `sign-macos.sh`, which this does not touch.
- The changed filter, with the real `gh`, on attempt 1 of the run above: it names `meet` alone, as never rerun.

Not run: the other `scripts/*.test.sh`, the other crates' tests, and anything on macOS or Windows.

Not seen on GitHub:

- A `gh run rerun --job` asked by the script.
- One on a job that is itself a copy from an earlier attempt. If GitHub refuses it, the ask goes red after five tries and the run is left as it was.
- That `pkg` reads the kept result of `test (macos-15)` when only `test (windows-2025)` is rerun.

The workflow runs `main`'s copy of both scripts, so none of this acts until it lands.

## Vision

Serves principle 4: the same test proves the work, and a runner that never came no longer counts as a fault. Bends none. A person has nothing new to do.
