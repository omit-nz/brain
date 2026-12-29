# CI: a second try for the Mac job inside the same run

Branch `ci/queue-mac-second-try`, cut from `main` at 79bdb17574. Pull request 502. The code comes from `ci/mac-second-try` at 892a8ea161, cut down to what the second try needs.

## Result

- When GitHub never gives the macOS test a runner, the same run tries it once more, before `pkg` decides. The merge queue no longer drops the pull request at the first miss.
- A job that had a runner is never tried again in the run, however it ended.
- The second try has worked on GitHub, on a pull request: see The run where it worked. It has not been seen in the merge queue.
- The price: once the second try passed, no script reruns anything else that attempt lost. A Linux or Windows job that got no runner in it is rerun by hand.

## What the first ready run showed

[Run 52486142768](https://github.com/omit-nz/brain/actions/runs/52486142768), at ba01b77916. GitHub gave `mac-first` no runner, and no second try started. GitHub says different words for the same job:

| Read by | Value for that `mac-first` |
|---|---|
| the API's job list | conclusion `cancelled`, no steps, no runner name |
| a later job, `needs.mac-first.result` | `abandoned` |

`mac-missed` and the gate listed only `failure` and `cancelled`, so `mac-missed` was skipped and the gate was red. It failed closed. The stand-ins had used the API's word for both.

Now `mac-missed` asks whenever `mac-first` ended as anything but `success` or `skipped`, and the gate takes `abandoned` beside the other two, only with a runner missed and a green second try. The scripts that read the API's job list were right already.

## The run where it worked

[Run 52494727168](https://github.com/omit-nz/brain/actions/runs/52494727168), attempt 1, at a22c775885:

| Job | How it ended |
|---|---|
| `mac-first (macos-15)` | never got a runner, given up after 15 minutes |
| `mac-missed` | started 2 seconds later, said there was no runner |
| `mac-second (macos-15)` | got a Mac at once, passed in 15 minutes |
| `test (macos-15)`, `pkg` | green |
| `meet` | never got a runner. No required check needs it |
| every other job | green |

The gate's log reads `FIRST: abandoned`, `MISSED: true`, `SECOND: success`. So a later job does see the lost first try as `abandoned`, and a job given up this way does not make `cancelled()` true.

The run as a whole ended as failed, and `rerun-unacquired.sh` asked for `--failed` because of `meet`. Attempt 2 took `mac-first` again and the green `test (macos-15)` was lost: a newer push cancelled the attempt while `mac-first` waited, and the gate and `pkg` ended red. See The mend after that run.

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

Each of the nine still reports under its name on a ready pull request and on `merge_group`. This is read from `ci.yml` and held by `ci-queue.test.sh`. On a ready pull request all nine were seen in run 52494727168. On `merge_group` they have not been seen.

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
| `scripts/mac-second-try.test.sh` | +166 -0 | its test, with every case above; one case more than the source branch: a job stopped on its runner before a step was listed |
| `scripts/ci-names.sh` | +22 -0 | gives the script tests the job names from `ci.yml`, so none is written by hand |
| `scripts/ci-queue.test.sh` | +115 -29 | holds the new layout, with planted faults |
| `scripts/rerun-unacquired.sh` | +29 -8 | leaves the gate out as a report, leaves an attempt alone once its second try passed, and waits for a run between its two tries |
| `scripts/rerun-unacquired.test.sh` | +103 -0 | its cases |
| `scripts/requeue-unacquired.sh` | +13 -4 | the same two, for a dropped pull request |
| `scripts/requeue-unacquired.test.sh` | +38 -1 | its cases |
| `scripts/keep-macs.sh` | +25 -5 | a run between its two tries still waits for a Mac, and one whose second try passed is neither cancelled nor rerun |
| `scripts/keep-macs.test.sh` | +77 -6 | its cases |
| `scripts/queue-proved.sh` | +7 -2 | asks about both tries, not the gate, so a push to main still skips what the queue passed |
| `scripts/queue-proved.test.sh` | +36 -4 | its cases |
| `crates/brain-repo-rules/tests/rules.rs` | +204 -21 | three rules that refuse the new layout otherwise: the compile cache, the saved models, and the checks that only wait. One new: the copies of the Mac names and of the lost first try agree |
| all, without this report | +965 -93 | the source branch is +3241 -171 |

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

Not run at that head: clippy with `team-sync`, `slips-replay.test.py`, the PowerShell tests, the tests of the other crates, and anything on macOS or Windows.

**Hosted runners:** at ba01b77916 the pull request ran as a draft, all green, and once ready, which is the first ready run above. At a22c775885 it ran the same two ways: the draft green, and the ready one is the run where it worked.

## Not proven

- That the queue keeps the entry while the second try runs. The required check has not reported by then, so it should. The run where it worked was a pull request's.

## Limits

- A run whose second try passed still ends as failed or cancelled as a whole, because `mac-first` did. The required checks are green and no script reruns it.
- A Linux or Windows job that got no runner in such an attempt is rerun by hand. `gh run rerun --failed` takes `mac-first` again, throws the green check away and asks for a Mac. `gh run rerun --job <id>` asks for that job and what needs it. That has not been tried on such a run.
- Past 100 jobs over all its attempts, a run's two tries can be on two pages of GitHub's list. `rerun-unacquired.sh` may then count a loss the second try made good, and rerun once less.

## The mend after that run

### What the scripts do now

Once `mac-second` passed in an attempt:

- `rerun-unacquired.sh` leaves the run alone, whatever else that attempt lost. How it counts its two reruns has not changed.
- `keep-macs.sh` does not rerun a run it noted earlier, and drops the note. It asks this of the run's latest attempt, not of the one that was noted.
- `keep-macs.sh` does not cancel the run for the queue, though `meet` may still wait for a Mac.

`requeue-unacquired.sh` reruns nothing and `queue-proved.sh` only reads, so neither can take `mac-first` again.

### Whether keep-macs.sh still has to look before it cancels

It does, so the line stays. With `mac-second` green and only `meet` waiting for a Mac, a required job can still be queued or running: `test (windows-2025)` and the Linux jobs wait for no Mac job, and no Mac job waits for them. `test (macos-15)` and `pkg` come after `mac-second` by their `needs`. A cancel stops a Windows or Linux test that has not ended, `pkg` goes red with it, and nothing would bring them back, since the run is then left alone.

The old comment said that the cancel throws the pass away. That was wrong: a cancel keeps what has ended. A later `--failed` is what throws it away. The comment now says so. The price of the line: `meet` keeps its place in line for a Mac while the queue has an entry.

### The copies

Each script asks GitHub by itself, so each holds its own copy of the two Mac jobs' names and, in three of them, of the rule that `mac-first` never got a runner. `the_copies_of_the_mac_names_and_of_the_lost_first_try_agree` in `rules.rs` reads them out and fails when two differ, or when a script it does not know holds one.

| Script | Names | Rule |
|---|---|---|
| `rerun-unacquired.sh`, `keep-macs.sh` | both | yes |
| `mac-second-try.sh` | `mac-first` | yes |
| `requeue-unacquired.sh` | both | no |
| `queue-proved.sh` | both | no: it asks of any job whether it had a runner, in stricter words |

### Seen red

`rerun-unacquired.sh` without the new line:

```
FAIL: a macOS loss made good beside another lost job: expected none and exit 0, got 77 and 0
FAIL: that check when the second macOS test passed: expected none and exit 0, got 77 and 0
FAIL: a macOS loss made good beside a lost meet: expected none and exit 0, got 77 and 0
FAIL: a macOS loss made good beside a lost required job: expected none and exit 0, got 77 and 0
```

The third has the jobs of run 52494727168. The first two are older cases that expected a rerun.

`keep-macs.sh` reading the noted attempt, then without its look before the cancel:

```
FAIL a noted run whose second macOS test passed in a later attempt is not rerun: want 0|||100| got 0||1|100|
FAIL a run whose second macOS test passed is not cancelled for a meet that waits: want 0|||| got 0|1|||[1]
```

The copies, with `(.steps // []) == []` taken out of `keep-macs.sh`, then with its second name changed to `macos-26`: `the copies of the rule differ` and `the copies of the names differ`, each with the file that differs.

### Checked

On Linux, in a cloud container:

- `rerun-unacquired`, `keep-macs`, `requeue-unacquired`, `queue-proved`, `mac-second-try` and `ci-queue` tests: passed.
- `cargo test -p brain-repo-rules`: 161 passed, 1 ignored outside a release. `cargo clippy` on that crate: clean.
- `shellcheck` 0.12.0: clean on the changed files. It warns once each in `release-key.sh` and `sign-macos.sh`, which this does not touch.
- The changed filter of `rerun-unacquired.sh`, with the real `gh`, on attempt 1 of the run above: it names no lost job, where the old one named `meet`. On run 52486142768 it still names the lost `mac-first`.

Not run: the other `scripts/*.test.sh`, the other crates' tests, clippy on the whole workspace, and anything on macOS or Windows.

The workflows run `main`'s copy of both scripts, so none of this acts until it lands.

## Vision

Serves principle 4: the same test proves the work, and a runner that never came no longer counts as a fault. Bends none. A person has nothing new to do.
