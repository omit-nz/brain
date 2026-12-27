# CI speed: a second try for a macOS test that never got a runner

Branch `ci/mac-second-try`, from `main` at c5fdd17, which holds `speed/split` (#469). No pull request is open for it. `main` at b1ccc0c8c3, which holds #467, was merged in on 27 December 2026. See Main merged in.

## Result

- When GitHub never gives the macOS test a runner, the same run now tries it once more by itself. The required checks keep their names.
- Within a run, a test that had a runner is never tried again, whether it went red, hung, timed out or was cancelled. `keep-macs.sh` can rerun a test that its own cancel stopped. See Risk.
- A red test is never retried by a script, on any system. That is the maintainer's ruling, and `keep-macs.sh` now holds it as `rerun-unacquired.sh` does.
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
- Both tries have a matrix of one value, and GitHub adds it to the name of a job that starts: `mac-first (macos-15)`. A skipped job keeps the bare name, `mac-first`. The scripts know both. See Mends after a review.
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
- `rerun-unacquired.sh` and `keep-macs.sh` count a run as waiting for a Mac from the moment `mac-first` is lost, before `mac-second` is listed. Lost is what `mac-missed` calls lost: cancelled or failed, with no runner's name and no step.
- `keep-macs.sh` never reruns a run with a red job, on any system. Such a run still gives up its place in the line for a Mac.
  - Red is a job that timed out, or one that failed and had a runner's name or steps. A job that failed with neither lost its runner, and is rerun.
  - `pkg`, `test (ubuntu-24.04)` and `test (macos-15)` are left out where they only report. They run in a cancelled run too, so the cancel itself turns them red. A report is left out with or without a runner's name. `rerun-unacquired.sh` leaves them out only with one, on purpose: it looks for lost jobs, and a report with no runner is one.
- A run with a job, on any system, that had already ended cancelled on its runner when `keep-macs.sh` looked gets no new note. A runner's name or a step shows that it had one. A test that hung until GitHub stopped it looks like this. The run is cancelled as before, and nothing reruns it unless an earlier call had noted it.
- An answer from GitHub that does not say whether a run waits for a Mac leaves that run alone, with no cancel and no note, and the call fails once its retries are spent. The same goes for an answer that does not say whether a noted run has a red job, whether its pull request is open, or which run is its commit's newest: no rerun, and the note is kept. A listed run with no number for an id is no answer. Only an empty list says that no run is there.
- `rerun-unacquired.sh` checks three answers: how many Mac jobs a running run has still to go, whether the pull request is open, and which run and attempt is the branch's newest. The newest is two numbers, or the word for no run listed. At the first look for a held Mac, an answer that is none of these ends the call with a failure and no rerun. Before a rerun it is asked again, five tries at most, and then the call fails. The other answers are not checked: see Follow-up.
- `queue-proved.sh` asks about both tries, not about the gate. Every try that had a runner must have passed, and one must have.

### Put back in the queue (change 2)

`requeue-unacquired.sh` puts a head back after its first and its second drop for failed checks in 24 hours. At the third it leaves the head alone and says so: wait an hour, and tell a person.

The maintainer's ruling of 24 December 2026 allows it: "a pull request the maintainer queued, same head, dropped for no fault of its own, is put back; three drops in a day: wait an hour and tell".

- Unchanged: the same head as queued, the same login, a lost runner as the only cause, never a red test.
- "A day" is the last 24 hours, not a calendar day. Every drop of that head for failed checks counts, whatever failed.
- Safe to run twice for one drop. A pull request already in the queue is left alone, it is looked at again just before it goes back, and a refusal is no failure when the pull request is in the queue by then. Any other refusal is said, with exit 1.
- The script does not wait the hour itself. The watcher does.

### Main comes back (change 3)

A push run on main that only lost runners is rerun with no limit of two, until it is a day old, a newer push replaces it, or it has had 49 reruns. Every other run keeps the limit of two, and none passes 49. A job that had a runner and failed still leaves its run alone.

### Rules from the review (change 4)

- `nextest_calls` leaves out a comment at the end of a line. A # inside quotes is no comment.
- `runs_an_archive` asks for `run` as the subcommand and for the archive before any `--`.
- Held now: the `linux-tests` artifact's name, folder, `overwrite` and retention, the shard's download, `fail-fast: false` and distinct shard numbers.
- The toolchain step must come after the checkout. No `RUSTUP_` variable, and no `defaults` of the job or the workflow, may pick another toolchain.
- The archives are kept for 4 days, not 3.
- Three wording slips are fixed in `split.md`, `queue-reuse.md` and `ci.yml`.

## Mends after a review

The review read the branch at 954a4c6ce8. "Red on" says which code each test failed on before its mend.

1. **The names (blocker).** Five scripts looked for `mac-first` and `mac-second` alone, so the second try would never have started and a push to main would always have tested macOS again. They now match `mac-first (macos-15)` and `mac-second (macos-15)` too.
   - Seen in this repository: the job `linux-shard` is listed as `linux-shard (1)` in [run 52026460005](https://github.com/omit-nz/brain/actions/runs/52026460005), and as bare `linux-shard` in [run 51938574379](https://github.com/omit-nz/brain/actions/runs/51938574379), where it was cancelled before it started.
   - The two macOS jobs do have a `name:`, unlike `linux-shard`. No past run here has a job with both a matrix and a fixed name. That GitHub adds the value there too comes from its [community forum](https://github.com/orgs/community/discussions/144467), not from its docs. Both forms are matched, so the scripts work either way.
2. **The stand-ins.** They take the names from `ci.yml` through `scripts/ci-names.sh`. The rule `the_scripts_find_the_macos_tests_by_the_names_github_reports` works them out from `ci.yml` by itself and holds the five scripts to them.
   - Red on 954a4c6ce8: that rule, `a_reused_linux_run_is_proved_by_every_linux_job`, and the tests of `mac-second-try`, `queue-proved`, `rerun-unacquired`, `requeue-unacquired` and `keep-macs`.
3. **A red macOS test and `keep-macs.sh`.** Before it reruns a run, it reads the run's jobs. If a macOS job had a runner and failed or timed out, the run is left as it ended. If the jobs cannot be read, nothing is rerun and the note is kept.
   - Red on the old `keep-macs.sh`: five cases named `a red macOS test is never tried again`, and `a run whose jobs cannot be read is not rerun, and keeps its note`.
4. **The cap of reruns.** GitHub allows a run [50 reruns, whole or in part](https://docs.github.com/en/actions/reference/limits). The one day window does not keep under it: a runner is given up after 15 minutes, so a day has room for 96. `rerun-unacquired.sh` stops at 49 and leaves the last to a person. The docs site is closed to the container, so the cap was read through a web search that quotes that page and GitHub's changelog of 10 April 2026.
   - Red on the old `rerun-unacquired.sh`: `a push run on main with one rerun left, which is a person's`.
5. **`reruns_know_the_waiting_checks`.** It holds each line that leaves a waiting check out, whole and once, in the filter it belongs to.
   - Red on the old rule: twelve planted faults. In both scripts, for both checks, the comparison is turned round, the line is only in a comment, or it is outside the filter.

Run after the mends, on Linux in a cloud container:

- All of `brain-repo-rules`: passed, with one test ignored outside a release. Run with `cargo test`, as `cargo nextest` is not in the container.
- `cargo fmt --all --check`, and `cargo clippy --workspace --all-targets` with and without the `team-sync` feature: clean.
- `shellcheck` on every script: clean. `actionlint` on `ci.yml`: two notes, both on lines this branch does not touch.
- All 19 `scripts/*.test.sh`. 16 passed as they are. `fetch-ort` and `fetch-models` fail in the container on 954a4c6ce8 too, because it puts its own `rm` first in the path; with the system's `rm` first, both passed. `sign-macos` did not pass: it needs `ditto`, which only macOS has. CI runs it in the macOS test, and this branch does not touch it.
- The six Python tests of the `scripts` job: passed.

Not run after the mends: the tests of the other crates, `slips-replay.test.py`, the PowerShell tests, anything on macOS or Windows, and `ci.yml` itself on GitHub.

## Mends after a second review

The review read the branch at 47db7526d7. "Red on" says which code each test failed on.

1. **Jobs over more than one page.** `gh api --paginate -q` asks its filter of each page alone. With over 100 jobs over all attempts, a lost `mac-first` and the `mac-second` that made it good could be on two pages, and the first then counted as a loss. `rerun-unacquired.sh` (`may_rerun`) and `requeue-unacquired.sh` (`judge`) now read the pages with `--slurp` and give them to `jq` as one list.
   - It is two steps, not one pipe: plain `sh` gives a pipe the exit code of its last command, so a failed `gh` would be lost.
   - Red on the old `rerun-unacquired.sh`: `a macOS loss made good on the next page of jobs spends no rerun`. Red on the old `requeue-unacquired.sh`: `a macOS loss made good on the next page of jobs`.
   - Green on the old scripts, which had no pipe, and red on a copy of the new ones with one pipe: `a history whose next page cannot be read` and `a job list whose next page cannot be read`.
   - `requeue-unacquired.sh` now needs `jq` on the computer it is run on.
2. **A drop that turns a day old.** The look before the put back compares the id, the head, the group and the login. The count of drops is left out. A new drop always has a new group, so it is still seen.
   - Red on the old `requeue-unacquired.sh`: `a drop that turned a day old while this one read the jobs`.
3. **A refused put back.** The script says another call was first, with exit 0, only when GitHub says the pull request is in the queue. Otherwise it says the queue refused it, and exits 1.
   - Red on the old `requeue-unacquired.sh`: `closed just before it was put back`, `a new head just before it was put back` and `put back by another call and dropped again`.
   - The case `two calls at once` now sets `isInMergeQueue` in its stand-in, as GitHub would. Before, its history alone said so.
4. **The attempt of a job.** Every job in `requeue-unacquired.test.sh` now carries `run_attempt`. New case: `a first macOS test lost in one attempt is not made good by a second that passed in the next`.
   - **Not red on the old script.** It already compared the attempts, so only the test was missing. The case is red on a copy of the script with that comparison taken out, and the old test was green on such a copy.
5. **A comment.** `mac-second-try.test.sh` now says that `ci-queue.test.sh` holds the conditions, and no longer names the word `cancelled-second`. No test holds a comment.

Run after these mends, on Linux in a cloud container:

- All of `brain-repo-rules`: passed, with one test ignored outside a release. Run with `cargo test`.
- All 19 `scripts/*.test.sh`. 18 passed: `fetch-ort` and `fetch-models` with the system's `rm` first in the path, `verify-mcpb` after `npm ci` in `mcpb/tool`. `sign-macos` did not pass: the container has no `uuidgen` and no `ditto`. These mends do not touch it.
- The six Python tests of the `scripts` job: passed.
- `cargo fmt --all --check`: clean. `shellcheck`: clean on every script these mends touch. This version has one new warning each in `release-key.sh` and `sign-macos.sh`, which they do not touch.
- The real `gh` 2.89.0, reading only: it refuses `--slurp` beside `-q`, and the new read of a real run's jobs at five a page gave its one lost job.

Not run after these mends: `cargo clippy`, as no Rust changed, the tests of the other crates, `slips-replay.test.py`, the PowerShell tests, anything on macOS or Windows, `ci.yml` on GitHub, and `requeue-unacquired.sh` against GitHub.

## Mends after a third review

The review read the branch at 253e366b9b. "Red on" says which code each test failed on.

1. **A history that is no job list.** `may_rerun` in `rerun-unacquired.sh` already gave up when `jq` could not read the jobs of all attempts, and that holds the limit of two reruns. No test held it. The script is unchanged.
   - `a history that is no job list` is red on a copy of the script without the `|| return 2` on the `jq` step: it reran the run, with exit 0.
2. **A hung macOS test and `keep-macs.sh`.** A run with a macOS job that had a runner and had already ended cancelled before the cancel is still cancelled, but gets no note. When no run is noted, the script gives the workflow no list, so nothing is uploaded.
   - Red on the old `keep-macs.sh`: three cases named `a run whose macOS test was already stopped on its Mac is cancelled with no note`, `only a stopped macOS test that had a Mac takes the note from its run`, and `a refused cancel of such a run is tried again, still with no note`.
3. **`CI_YML` in `ci-names.sh`.** Nothing set it, so it is gone. `ci-queue.test.sh` has a variable of the same name, which it uses and keeps.
4. **What the readers of names refuse.** Each refusal has a case now, and each case is red on a copy with only its own refusal taken out.
   - `ci-names.sh`, in `mac-second-try.test.sh`: `a matrix of two keys`, `a matrix of two values` and `a name that is worked out`.
   - `reported_names`, in the rule `a_name_or_a_matrix_that_cannot_be_read_is_refused`: a matrix of two keys, a matrix with a list in its list, and a name that is worked out.

These mends left how `keep-macs.sh` treats a red Linux or Windows job as it was. It has been ruled on since: see the next section.

Run after these mends, on Linux in a cloud container:

- All of `brain-repo-rules`: passed, with one test ignored outside a release. Run with `cargo test`.
- All 19 `scripts/*.test.sh`. 18 passed: `fetch-ort` and `fetch-models` with the system's `rm` first in the path, `verify-mcpb` after `npm ci` in `mcpb/tool`. `sign-macos` did not pass: the container has no `uuidgen` and no `ditto`. These mends do not touch it.
- The six Python tests of the `scripts` job: passed.
- `cargo fmt --all --check`, and `cargo clippy --workspace --all-targets` without the `team-sync` feature: clean. `shellcheck`: clean on every script these mends touch, with the same one warning each in `release-key.sh` and `sign-macos.sh`.

Not run after these mends: `cargo clippy` with `team-sync`, the tests of the other crates, `slips-replay.test.py`, the PowerShell tests, anything on macOS or Windows, `ci.yml` and `keep-macs.yml` on GitHub.

## Mends after a fourth review

Two reviews and a ruling, on top of d215027. The reviews read the branch at 253e366b9b. "Red on" says which code each test failed on.

1. **A red test is never retried, on any system.** `keep-macs.sh` looked at macOS jobs alone, so it was the one way round the ruling. What counts as red is under The scripts around it.
   - Red on `keep-macs.sh` at 253e366b9b, and at d215027: `a red Linux shard is never tried again`, `a red Windows test is never tried again`, `a red lint is never tried again`, `a red job on ubuntu-24.04 is never tried again`, `a job that timed out with no runner's name is red`, `a job that failed after a step is red with no runner's name`, `a red test beside the three reports is never tried again` and `an older branch's red Linux tests are never tried again`.
   - Green there and still green: `a run where only the three reports are red is rerun`. It is red on a copy of the new script with any one of the three reports not left out.
   - Green there too: `an older branch's red macOS tests are never tried again` and `an older branch's red package build is never tried again`. The second is red on a copy of the new script that does not ask for `pkg`'s label. `a job that failed with no runner and no step lost its runner` holds the other side.
   - The old assertion that expects a rerun after a failed job on `ubuntu-24.04` is kept as it was. Its job has no runner's name and no steps, so by the ruling it is a lost runner. The same job with a runner is the new case `a red job on ubuntu-24.04 is never tried again`.
   - The test also asks that `ci.yml` still has the two steps the reports are known by.
2. **A skipped `mac-second` in `queue-proved.sh`.** It was left out by its bare name alone. Both reported names match now.
   - Red on the old `queue-proved.sh`: `the first macOS test passed and the second was skipped under the name of one that started`. With the bare name taken out instead, `the first macOS test passed and the second was skipped` is red.
   - The rule `the_scripts_find_the_macos_tests_by_the_names_github_reports` holds that line to `ci.yml` too, and is red on the old line.
3. **`reruns_know_the_waiting_checks`.** It holds the `$made_good` line in both scripts.
   - `reruns_find_the_waiting_checks_by_their_steps` is red with either script's line without its `success`. It plants five faults on that line in each script, and all ten are missed by a copy of the rule that does not hold it.
   - `the_scripts_find_the_macos_tests_by_the_names_github_reports` now plants on `mac-second` what it planted on `mac-first`: another system, another name, and either name alone.
4. **A second try in a later attempt.** `rerun-unacquired.sh` already compared the attempts, and no test held it. The script is unchanged.
   - `a macOS loss is not made good by a second try that passed in the next attempt` is red on a copy of the script where a second try in any attempt will do: it reran the run a third time.

No new rule asks that `waits` and `to_go` use `$names`: that was ruled out.

Run after these mends, on Linux in a cloud container:

- All of `brain-repo-rules`: passed, with one test ignored outside a release. Run with `cargo test`.
- All 19 `scripts/*.test.sh`. 16 passed. `fetch-ort`, `fetch-models` and `sign-macos` did not: the first two stop at `rm: command not found`, because the container has its own `rm` first in the path, and the third needs `uuidgen`, which the container lacks. These mends do not touch them.
- The six Python tests of the `scripts` job: passed.
- `cargo fmt --all --check`, and `cargo clippy --workspace --all-targets` without the `team-sync` feature: clean. `shellcheck` on every script: clean but for the same one warning each in `release-key.sh` and `sign-macos.sh`.

Not run after these mends: `cargo clippy` with `team-sync`, the tests of the other crates, `slips-replay.test.py`, the PowerShell tests, `actionlint`, anything on macOS or Windows, `ci.yml` and `keep-macs.yml` on GitHub.

## Mends after a fifth review

Two reviews, which read the branch at 7d5b872c96. "Red on" says which code each test failed on.

1. **A job stopped on its runner, on any system.** `keep-macs.sh` looked for one among the macOS jobs alone, and by its runner's name alone. So a run with a Linux or Windows job that had hung was noted and rerun, and so was one with a macOS job that had steps but no runner's name. It now looks at every job, for a name or a step.
   - Red on 7d5b872c96: four cases named `a run with a job already stopped on its runner is cancelled with no note` (Linux and Windows with a runner's name, Linux and macOS with steps alone).
   - Red there too: the old case `only a stopped macOS test that had a Mac takes the note from its run`. It now expects a note for run 2 alone, not for 2 and 3, because run 3 has a stopped Linux job. That is the ruling, not a looser test. Its name is now `only a job stopped on its runner, on any system, takes the note from its run`.
   - Green there and still green: `a job cancelled with no runner and no step does not take the note`.
2. **The names of the reports in `keep-macs.sh`.** `reruns_know_the_waiting_checks` now holds the three lines of its `red` filter to `ci.yml`: both checks by name and step, and `pkg` by name and system. Before, all of `rules.rs` passed with `pkg` renamed in `ci.yml` alone.
   - `reruns_find_the_waiting_checks_by_their_steps` is red with `keep-macs.sh` at 7d5b872c96, and red with the new script and `pkg` renamed in `ci.yml`.
3. **A report with no runner's name.** The three lines no longer ask for one, so a report with steps and no name is no red test.
   - `a red pkg report with steps and no runner's name is no red test`, and the same for the Linux and the macOS report. All three are red on 7d5b872c96, and each is red on a copy of the new script with the old condition put back in its own line alone.
4. **Three refusals of names.** The code is unchanged. Each case is red on a copy with only its own refusal taken out, and green on 7d5b872c96.
   - `ci-names.sh`, in `mac-second-try.test.sh`: `a job that is not there`.
   - `reported_names`, in the rule `a_name_or_a_matrix_that_cannot_be_read_is_refused`: a job that is not there, and a name that is no text.
5. **An answer that is no answer.** `keep-macs.sh` took anything but `false` for a run that waits. Now `true` and `stopped` go on, `false` is passed over as before, and anything else leaves the run alone and fails the call.
   - Red on 7d5b872c96: `a run with 0 answers about its Mac is left alone and fails, and the next is served`, and the same with 2 answers.
6. **Wording.** The header of `keep-macs.sh` said that a hung macOS test is not tried again. It gets no new note, which is less: a note from an earlier call stays. The comment in `keep-macs.yml`, `ARCHITECTURE.md` and this report are brought in line. No test holds these.

Left on purpose: a rule that `keep-macs.sh` and the other readers share one spelling of the lines that leave the reports out, and further rules for job names beyond point 2.

Run after these mends, on Linux in a cloud container:

- All of `brain-repo-rules`: passed, with one test ignored outside a release. Run with `cargo test`, as `cargo nextest` is not in the container. At b688678753, the first of the two commits, two of its tests were red: `the_architecture_router_and_each_contract_stay_small` and `what_a_contract_imports_counts_toward_its_size`, because `ARCHITECTURE.md` was 9069 bytes. The second commit makes it shorter.
- All 19 `scripts/*.test.sh`, with the system's `rm` ahead of the container's own in the path, and `verify-mcpb` after `npm ci` in `mcpb/tool`. 18 passed. `sign-macos` did not: the container has no `uuidgen`. These mends do not touch it.
- The six Python tests of the `scripts` job: passed.
- `cargo fmt --all --check`, and `cargo clippy --workspace --all-targets` without the `team-sync` feature: clean. `shellcheck` on every script: clean but for the same one warning each in `release-key.sh` and `sign-macos.sh`.

Not run after these mends: `cargo clippy` with `team-sync`, the tests of the other crates, `slips-replay.test.py`, the PowerShell tests, `actionlint`, anything on macOS or Windows, `ci.yml` and `keep-macs.yml` on GitHub.

## Main merged in

`main` at b1ccc0c8c3 was merged into 18c18e726d as daf61a6fbb, a merge commit of its own. #467 gives the `gitleaks` job a condition of its own, and clashed with this branch in three places of `scripts/ci-queue.test.sh`. Both sides are kept: the eight jobs of this branch that may carry a condition, and `gitleaks`, make nine. All other files merged by themselves. The settled hunks:

```sh
# Job-level conditions sit at four spaces; step-level ones (the title check) are deeper. Nine jobs may
# have one. linux and mac always run. mac-first, mac-missed and mac-second are no required checks: mac reports
# for them. gitleaks is below. The other three skip on a draft. meet is no required check and otherwise skips on a plain "false".
# pkg is one, so it skips on a draft alone: it reports how the test matrix and mac ended, and the macOS test is
# what builds and installs brain.pkg. meet runs when the changes job fails or gives no answer.
# gitleaks scans a pull request's or the queue's own commits, so it skips on a push to main alone, where
# gitleaks-history.yml scans them all.
```

```sh
# A job that needs another is skipped with it, so of the nine that carry a condition only pkg, meet, linux, mac
# and the two jobs of its second try may, and the shards linux asks about.
```

```sh
if [ "$(grep -cE "^    [\"']?if[\"']? *:" "$ci")" != 9 ]; then
```

## Mends after a sixth review

The review read the branch at 18c18e726d. The merge left the scripts mended here as they were. "Red on" says which code each test failed on.

1. **When a run will ask for a Mac again.** `keep-macs.sh` (`$again`) and `rerun-unacquired.sh` (`to_go`) asked only that a `mac-first` that did not pass had no runner's name. `mac-missed` also asks for no steps, and for cancelled or failed. So a `mac-first` that ran a step under no runner's name, or timed out, counted as a run that would ask again: `keep-macs.sh` could cancel it, and `rerun-unacquired.sh` held other reruns back for it. Both now ask what `mac-missed` asks.
   - Red on `keep-macs.sh` at 18c18e726d: `a run whose first macOS test gets no second try waits for no Mac`. It cancelled all four runs, not only the one that lost its runner.
   - Red on `rerun-unacquired.sh` at 18c18e726d: `a running run whose first macOS test gets no second try`, for each of its three jobs.
   - Each is red too on a copy of the new script without the test for steps, and on one without the test for the two conclusions.
2. **Two more answers that are no answer.** `keep-macs.sh` checks the count of red jobs and the count of open pull requests as it checks the queue's count: anything but one number is no answer. Then nothing is rerun, the note is kept, and the call fails once its retries are spent. The queue's count ends the call at once. These two let it go on to the next note.
   - Red on `keep-macs.sh` at 18c18e726d: `a run with 0 answers from jobs.1 is not rerun, and keeps its note`, the same with 2 answers, and both for `pulls.json`. With no telling whether a job was red, it dropped the note and never reran the run. With no telling whether a pull request was open, it reran the run.
3. **Wording.** The comment in `keep-macs.yml` and Vision here now say that a run noted by an earlier call can still be rerun with a stopped job. The comment over `reruns_know_the_waiting_checks` is wrapped again. No test holds these.

Left then, and mended since: the id of the newest run in `keep-macs.sh`, and the count of open pull requests in `rerun-unacquired.sh`. See the next section.

Run after the merge and these mends, on Linux in a cloud container:

- All of `brain-repo-rules`: passed, with one test ignored outside a release. Run with `cargo test`.
- All 20 `scripts/*.test.sh`, `gitleaks-range` from `main` among them, with the system's `rm` ahead of the container's own in the path, and `verify-mcpb` after `npm ci` in `mcpb/tool`. 19 passed. `sign-macos` did not: it needs `ditto`, which only macOS has. These mends do not touch it.
- The six Python tests of the `scripts` job: passed.
- `cargo fmt --all --check`, and `cargo clippy --workspace --all-targets` without the `team-sync` feature, by the pre-commit hook at both commits: clean. `shellcheck` 0.9.0 on every script: clean.

Not run after these mends: `cargo clippy` with `team-sync`, the tests of the other crates, some of which the merge changed, `slips-replay.test.py`, the PowerShell tests, `actionlint`, anything on macOS or Windows, `ci.yml` and `keep-macs.yml` on GitHub.

## Mends after a seventh review

The review read the branch at bc05fa4787. "Red on" says which code each test failed on.

1. **A lost `mac-first` that ended as failed.** `to_go` in `rerun-unacquired.sh` already counted it as waiting for a Mac, and no test held it.
   - `a running run that lost its Mac, ended failed and has not asked again yet` is green on bc05fa4787, and red on a copy of the new script without `or .conclusion == "failure"` in `to_go`: it reran the other run.
2. **The newest run in `keep-macs.sh`.** One run id counts, or no run at all. Anything else is no answer: the note is kept, the next note is served, and the call fails once its retries are spent.
   - Red on `keep-macs.sh` at bc05fa4787: `a run with 0 answers from newest.json is not rerun and keeps its note, and the next is served`, the same with 2 answers, and `a newest run whose id is no number is no answer, and the note is kept`. Each time it dropped the note and never reran the run.
   - `gh` prints a null as an empty line, seen with the `gh` in the container. So the filter now says `null` as a word, or a commit with no run listed would keep its note and fail each call. The stand-in prints a null as `gh` does. `a commit with no run listed has nothing to redo` is green on bc05fa4787, and red on a copy of the new script without that word.
3. **The open pull request in `rerun-unacquired.sh`.** Anything but one number goes to the next try.
   - Red on `rerun-unacquired.sh` at bc05fa4787: `0 answers about the pull request, at every try`, the same with 2 answers, and for both the count of five tries. It reran the run at the first try.
   - `0 answers about the pull request, then one`, and the same with 2, hold that a later good answer still gets the rerun. They are green on bc05fa4787.
4. **The three filters read the same.** `to_go` now asks for `completed` too, as `waits` in `keep-macs.sh` and `never` in `mac-second-try.sh` do. No test is red without it: a job with a conclusion has always ended. The rule is still written three times, on purpose.
5. **The next note after an answer that is no answer.** The loop over 0 and 2 answers has a second noted run now, and each case expects its note to be dropped. The cases for `jobs.1` and `pulls.json` from the sixth review are among them, under the longer name of point 2. Those four are green on bc05fa4787.

Run after these mends, on Linux in a cloud container:

- All of `brain-repo-rules`: passed, with one test ignored outside a release. Run with `cargo test`.
- All 20 `scripts/*.test.sh`, `verify-mcpb` after `npm ci` in `mcpb/tool`. 17 passed. `fetch-ort` and `fetch-models` did not: they stop at `rm: command not found`, because the container has its own `rm` first in the path. `sign-macos` did not: the container has no `uuidgen`. These mends do not touch the three.
- The six Python tests of the `scripts` job: passed. `shellcheck` 0.9.0 on every script: clean.

Not run after these mends: `cargo fmt` and `cargo clippy`, since no Rust changed, the tests of the other crates, `slips-replay.test.py`, the PowerShell tests, `actionlint`, anything on macOS or Windows, `ci.yml` and `keep-macs.yml` on GitHub.

## Mends after an eighth review

The review read the branch at 5621faa506. "Red on" says which code each test failed on.

1. **The newest run in `rerun-unacquired.sh`.** Two numbers count, or the word `none` for an empty list. Anything else goes to the next try. Before, it counted as a newer run: the run was passed over and the call ended with exit 0. After a rerun that landed, it also let the next run be rerun beside it.
   - Red on `rerun-unacquired.sh` at 5621faa506, each with 0 and with 2 answers: `0 answers about the newest run, at every try`, `0 answers about the newest run, then one`, the count of calls in both, and `a landed rerun ends the ask after 0 answers about the newest run`.
   - Red there too: `a newest run whose id or attempt is no number is no answer`, once for each.
   - `a run that is listed no more between tries` is green on 5621faa506, and red on a copy of the new script that does not take the word `none`.
2. **A newest run with no id in `keep-macs.sh`.** The list is looked at before the id, so an id that is null or false is no longer taken for no run.
   - Red on `keep-macs.sh` at 5621faa506: `a newest run whose id is null is not taken for no run, and the note is kept`, and the same for false. Each time it dropped the note.
   - `a commit with no run listed has nothing to redo` is still green, and red on a copy of the new script that does not take the word `none`.
3. **An answer about the pull request, then one.** The two cases also ask for two calls. They are green on 5621faa506. The count is red, with 0 and with 2 answers, on a copy of the new script without the check of that answer. The rerun alone was green there.
4. **The count of Mac jobs in `rerun-unacquired.sh`.** `holder` takes one number. Anything else fails the first look, and before a rerun it goes to the next try. Before, it counted as a held Mac, and the call ended with exit 0.
   - Red on `rerun-unacquired.sh` at 5621faa506: `0 answers about a running run's Mac jobs` and `0 answers between tries about a running run's Mac jobs, then one`, and both with 2 answers.
5. **The stand-in for `gh`.** "unread" in `rerun-unacquired.test.sh` now works for any call, and its comment says 0 or 2 answers. No test holds the comment.

Run after these mends, on Linux in a cloud container:

- All of `brain-repo-rules`: passed, with one test ignored outside a release. Run with `cargo test`.
- All 20 `scripts/*.test.sh`, `verify-mcpb` after `npm ci` in `mcpb/tool`. 17 passed. `fetch-ort` and `fetch-models` did not: they stop at `rm: command not found`, because the container has its own `rm` first in the path. `sign-macos` did not: the container has no `uuidgen`. These mends do not touch the three.
- The six Python tests of the `scripts` job: passed. `shellcheck` 0.9.0 on every script: clean.

Not run after these mends: `cargo fmt` and `cargo clippy`, since no Rust changed, the tests of the other crates, `slips-replay.test.py`, the PowerShell tests, `actionlint`, anything on macOS or Windows, `ci.yml` and `keep-macs.yml` on GitHub.

## Follow-up

- a test that holds the three never-got-a-runner filters to one another
- no answer about a list reads as an empty list in `rerun-unacquired.sh` and `keep-macs.sh`: the runs by status, the runs of the last day, a run's jobs that did not end well, and the notes

## A mend of the money test

`no_figure_in_any_log_or_note` in `crates/brain/tests/it/money.rs` went red once on macOS, on another branch that touches no money code: "8420" was found in `cache.db`, and none of the other nine words. The likely cause is four digits that turned up by chance in the bytes of a binary file, since ids and hashes are made anew each run. That is not proven: the database is gone.

The search is now in `crates/brain/tests/it/figures.rs`:

- The shop names and the figures with a point or a comma are still looked for in the bytes of every file, a database and the files beside it too.
- A bare number (125000, 8420, 9215) is looked for as a whole number in a text file, with whole ids and hashes taken out first. In a database, told by its header, every value of every table is read. Text is searched as a text file is, and an integer is found when it is one of the numbers, plus or minus.
- A failure names the file, and for a database the table and column.
- A virtual table that cannot be read, or whose rows give no value at all, fails the test.
- Beyond what was asked: a number with a fraction is found in cents or in dollars, and bytes that are valid text are searched as text, but for a search table's own pages. Those hold an id cut into its groups. That is what held at this mend: bytes that are not all text are searched since the mends after a read of the money test, and the words of a search table's index since the mends after a second read. A trace's 16 digit span id counts as an id.
- What `files_outside_the_record` leaves out is as it was. The checks of what brain prints still use the old search.

Red on: 8420 put in a table of `cache.db` as an integer. The old check passed with it there. The new one fails with `cache.db: planted.cents: 8420`. `a_number_sqlite_stores_as_a_number_is_not_in_the_bytes` keeps that.

What the real run read, on Linux:

| Database | Tables walked | Values | Tables with rows |
|---|---|---|---|
| `cache.db` | 35 | 447 | `fence_meta`, `meta`, `notes`, `notes_content`, `notes_fts`, `notes_fts_config`, `notes_fts_data`, `notes_fts_docsize`, `notes_fts_idx`, `schema_migrations`, `session_exchanges_fts_config`, `session_exchanges_fts_data`, `sqlite_schema` |
| `traces.db` | 10 | 134 | `runs`, `spans`, `sqlite_schema` |

The vault of the old test held no note, so `notes_fts` was empty. The test now saves and indexes one, and asserts that `notes_fts` gives its text. `session_exchanges_fts` has no rows in the real run: `the_search_tables_give_their_own_text` plants one in brain's own `cache.db` and finds it there.

Run after this mend, on Linux, with `cargo test`, as `cargo nextest` is not in the container: the 31 money tests and the 8 new ones, all passed; the real test 200 times over, all passed; `cargo fmt --all --check`, `cargo clippy --workspace --all-targets` without the `team-sync` feature, and all of `brain-repo-rules`: clean.

Not run after this mend: the other tests of `brain` and of the other crates, any `team-sync` build, the `scripts/*.test.sh`, and anything on macOS or Windows, where the red was seen.

## A figure chance cannot write

The mend above stopped looking for the bare numbers in the bytes of a database. Bytes hold what no value does, such as a row that was deleted, so the test lost that. It is won back with an amount too long to turn up by chance.

- `no_figure_in_any_log_or_note` now also imports a file of one row, 739182645.07, into an account of its own, and checks that brain's record holds it. The file lies outside the folders searched. No other test imports it, so no other total moved.
- `739182645`, `73918264507` and `739,182,645.07` are looked for in the bytes of every file outside brain's record, databases and the files beside them too, and in every value of every table, numbers too. The rule is by length: a bare number of nine digits or more is looked for in bytes, a shorter one is not.
- `an_odd_amount_that_stands_only_in_freed_bytes_is_found` puts each form in a table as text and deletes the row. It checks that the table is empty and that the bytes give the figure. `an_odd_amount_is_found_as_a_number` holds the typed search.

Red on: the rule of 680feed25c15e708b5bc079feb153ebb77f23629, put back under the new tests. The planted and deleted `739182645.07` gave no find. Only that test failed, at its first form. The form with commas was already looked for in bytes, so the old rule would find that one.

What it cannot see:

- **A short bare number that no value holds.** 125000, 8420 and 9215 are not looked for in the bytes of a database, nor of the `-wal`, `-shm` or `-journal` beside it. The walk reads the rows that stand now. So one in freed bytes is missed, and so is a row written and then deleted before a checkpoint, whose text stays in the log, with `secure_delete` on too. This is on purpose: a search of the bytes for four digits is the red by chance that was taken out. The odd figure covers its own row there, as text: `an_odd_amount_deleted_while_still_in_the_log_is_found`.
- **What `secure_delete` wiped.** Freed bytes in the database are left only by a connection with it off, as it is by default here. brain's own connections, and those of `traces.db`, turn it on. With it on, the same plant in brain's `cache.db` was wiped and not found; with it off it was found. So the test turns it off.
- **An amount stored as a number and then deleted**, the odd one too: its bytes are not digits. Tried in `cache.db` and in a log, no find.
- **Other ways to write an amount.** Zero padded (`0000008420`) or in a finer unit (`8420000`), in a coarser one (`1250` for 1250.00), with the last zero gone in text (`84.2`), with other marks (`125,000` for cents, `8 420`), with an exponent, or in words. A stored number with a fraction is read in cents and in dollars; a whole one only as it stands.
- **An amount that is no plain text.** Compressed, encrypted, in base64 or hex, in UTF-16, or cut over two values.
- **Figures nobody looks for.** The two of 5.50 in the same file, and any total or net made from the amounts.
- **A short bare number in a blob right beside a byte that is no text.** Chance leaves digits there in a hash kept as bytes.
- **A control byte beside a short bare number does not hide it**, so chance can still make the test red there. A given four digit number stands in 32 random bytes about 1 time in 150 million.
- **What a search table's index cuts up.** brain's search tables give the rows of another table, so the words of the index are read as well, as SQLite lists them. Plain digits stay whole there. An amount with a point or a comma is cut in groups (`1,250.00` is `1`, `250` and `00`), and so is a name of two words. Left in the index alone, neither is found. An id is cut too: one in a note's text could leave `8420` or `9215` as a word by chance and make the test red. The real run indexes one fixed sentence, with no id.
- **Names.** A figure in the name of a file, a folder, a table or a column is not looked for.
- **A row's number**, when no column holds it: the walk reads columns.
- **Digits inside what looks like an id or a hash**: a run of 16, 32, 40 or 64 hex digits that stands alone, or a whole id with hyphens.
- **Files it does not read.** `brain.db` with the files beside it, and its copies, are the record and are left out. Only the test's home and vault are searched, once, at the end, so a file elsewhere, or one gone by then, is not.

### The ids in `traces.db`

`omit-agent-trace` 0.1.0 makes them. A run id is a random version 4 id with no hyphens, 32 hex digits. A span id is the first 16 digits of another. The real run left one of each: the run id four times in the bytes, the span id twice. Each stands alone in its value.

- The rule takes out a whole run of 32 or 16 hex digits, so it takes out both.
- 3,000,000 made up pairs of these ids held 125000, 8420 or 9215 in 4,495 cases, 1 in 667. That agrees with the 1 in 600 measured before. With the rule, none did.
- Both lengths had a case already, cut from a hash, but the one of 16 digits did not hold 8420. There is now a case in the shape of each, with an amount at its start.
- The ids seen in `cache.db` have hyphens, and have had a case since the mend.

This shows the old test could go red by chance through `traces.db`. It does not explain the red on macOS, which was in `cache.db`.

Run after this change, on Linux, with `cargo test`, as `cargo nextest` is not in the container: the 31 money tests and the 10 of `figures.rs`, the 89 tests of `brain-money`, and all of `brain-repo-rules`, one of them ignored outside a release as before: passed. The real test 200 times over: all passed. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets` without the `team-sync` feature: clean.

Not run after this change: the other tests of `brain` and of the other crates, any `team-sync` build, the `scripts/*.test.sh`, and anything on macOS or Windows.

## Mends after a read of the money test

The read was of 359d91f2f2 and found nothing that blocks and nothing important. These are its minors.

1. **Bytes that are not all text.** A blob in an ordinary table is now searched when some of its bytes are no text, such as `x'ff'` and then `paid 8420`. Before, it was passed over. A short bare number right beside such a byte is still left out, since a case from the first mend asks for that: `x'ff3834323000'` is a hash by chance, not an amount.
   - Red on the old rule: `an_amount_is_found_as_text_as_a_number_and_below_zero`. A case each, in `the_same_digits_in_an_id_a_hash_or_a_longer_time_are_not_an_amount`, is red without the rule for a number beside such a byte, and without ids being taken out before it.
   - `a_name_or_a_pointed_figure_is_found_in_the_bytes_of_a_database_and_beside_it` now asks for the find in the value as well as the one in the bytes.
2. **An id glued to something.** An id with hyphens is taken out whatever stands beside it: `rec_` before it, `_rec` after it, or the `n` of a `\n` in JSON. Red on the old rule at `rec_`, and at the `\n` on a rule that allows for the underscore alone. Four digits alone are never taken out: `-8420` after a glued id, after `rec_` and after a `\n` is found.
   - Left as it was: a hash, or an id with no hyphens, still has to stand alone. One glued to a letter or an underscore could still go red by chance.
3. **The odd amount, rounded, with commas.** `739,182,645` is looked for too, in what brain prints and in the files. Red without it: `an_odd_amount_that_stands_only_in_freed_bytes_is_found`.
4. **The log.** A short bare number in the log beside a database is not looked for in bytes, on purpose. The list of what the test cannot see now says so, with the rest that is true. A case holds that the odd amount is found there.

Run after these mends, on Linux, with `cargo test`, as `cargo nextest` is not in the container: the 31 money tests and the 11 of `figures.rs`, the 89 tests of `brain-money`, and all of `brain-repo-rules`, one of them ignored outside a release as before: passed. The real test 200 times over: all passed. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets`, without the `team-sync` feature and with it: clean.

Not run after these mends: the other tests of `brain` and of the other crates, the tests of any `team-sync` build, the `scripts/*.test.sh`, and anything on macOS or Windows.

## Mends after a second read of the money test

The read was of 970bf2954b. "Red on" says what each test failed on.

1. **The index of a search table.** brain's search tables keep their text in another table, so reading one gives that table's text. A number left only in the index was seen by nobody. `walk` now lists the words of each search table's index in a temporary `fts5vocab` table and gives them under the column `(terms)`. The connection stays read only, and it takes the temporary table.
   - Red with the index not read: `an_amount_left_only_in_a_search_index_is_found`, which changes the row under the index, and `the_search_tables_give_their_own_text`, on brain's own `cache.db`.
2. **A digit before a broken byte.** `x'31ff3834323000'` gave a find: the rule took the `1` and the broken byte, and left 8420 standing free. It now takes the digits on both sides. Red on the old rule: that case, in `the_same_digits_in_an_id_a_hash_or_a_longer_time_are_not_an_amount`.
3. **Control bytes.** The rule is as it was. The list of what the test cannot see now names them, with the odds.
4. **The gap allowed at a stored fraction** is 0.0001, not 0.000001. Two numbers next to each other at 73918264507 are 0.000015 apart. Red on the old gap: `73918264507.00002`, in `an_odd_amount_is_found_as_a_number`.
5. **An empty word is no number.** Red on the old rule: `a_word_with_nothing_in_it_is_no_number`.
6. **Whole ids are taken out only when a short number is looked for.** Measured on the real run's files, 40 times each way in turn, in a debug build: the search took 20 ms before and 8 ms after, at the median. No test holds it, as the finds are the same.
7. **Wording and data.** The planted row in `session_exchanges` has integers where the table does. The comments and the list say what is true of chance digits, of the search tables, and of names.

The real run's index held six words, all from its one note, and no figure.

Run after these mends, on Linux, with `cargo test`, as `cargo nextest` is not in the container: the 31 money tests and the 13 of `figures.rs`, the tests of `brain-money`, and all of `brain-repo-rules`, one of them ignored outside a release as before: passed. The real test 201 times over, in three runs side by side: all passed. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets`, without the `team-sync` feature and with it: clean.

Not run after these mends: the other tests of `brain` and of the other crates, the tests of any `team-sync` build, the `scripts/*.test.sh`, and anything on macOS or Windows.

## What was run before the review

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
- That GitHub lists the two tries under the names above. A run that skips `mac-second` shows the bare name too.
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

- A test that hung until GitHub stopped it ends as cancelled, not failed, on any system. `keep-macs.sh` tells it from one its own cancel stopped by when it ended, and can still rerun it in two rare cases:
  - The test ends in the moment between the look at the run and the cancel.
  - The run already has a note from an earlier call, because that cancel was refused or a person reran the run since. A note is not taken back.
- A run that `keep-macs.sh` cancelled stays cancelled, its other jobs with it, when it has a red job, or had a job stopped on its runner and no earlier note. That job may have been stopped by a person, not hung: the two look the same. A person reads the job, and a push or a rerun by hand starts it again.
- A red job is looked for in the run's latest attempt, in the first 100 jobs. A run has far fewer.

## Extra jobs

macOS: none, except after a miss. Linux: the gate on every run, drafts included, and `mac-missed` when `mac-first` ends badly.

## Vision

Serves principle 4: the same test proves the work, and a runner that never came no longer counts as a fault. Bends none. One thing is new for a person: a run that gave up its place for a Mac is not rerun for them when it has a red job, or had a job stopped on its runner before and no earlier note. A run noted by an earlier call can still be rerun with a stopped job.

## Pushed head

The pushed head of `ci/mac-second-try` is the one commit straight after 970bf2954b59f25649b7bbcb8899ec75f8cd216c. It holds the mends after a second read of the money test and this report: a commit cannot hold its own id. 970bf2954b59f25649b7bbcb8899ec75f8cd216c holds the mends after a read of the money test. 359d91f2f2f225cc65fa4bcc9538bfe619510941 holds the figure chance cannot write. 680feed25c15e708b5bc079feb153ebb77f23629 holds the mend of the money test. 6a8c55314f4acd64e2436db8ba60918a8cbab952 holds the mends after the eighth review. 5621faa5068ffc53d3ad23a38bdd257cd2435afe holds the mends after the seventh review. bc05fa47876a72c1d0fb6fb0c0f5f95299776935 holds the mends after the sixth review, straight after the merge daf61a6fbbd575529c2f4156f71bc0ac4b80110f. The mends after the fifth review are b688678753c52197b2042d2474b3a27bf3a86890 and 18c18e726d541c7bced6fb68d6cec3456d94cdeb, which shortens `ARCHITECTURE.md` and corrects this report. Before them, 7d5b872c96bf0d5458d362aa00a831d10544e170 holds the mends after the fourth review. The mends after the third review end at 9015acab5d3ef3bab40255757304c5fdcb0d5fe6, with their report at d2150277. The mends after the second review end at 7f393d94f0cd3c7b19a469b1ccbf095d5ee37dbd. The mends after the first review end at 7f0e30318b4594227b38ad335eaec5f1599e3eac, and the four changes before it at 03337da13df307100fd695e25d5ef9ef519c6e4e.
