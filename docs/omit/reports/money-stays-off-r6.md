# Money stays off, round 6

Done and pushed as a fast forward to `fix/money-stays-off`. All three points were right in the code. Every test passed.

- Head: `e65b22c07d76a6d36da561022b6acbfedcf28d65`, one commit on `972051f75146bac929604a32787d9b2e1212848e`
- Against `972051f7` (`git diff --shortstat`): 3 files changed, 153 insertions(+), 15 deletions(-)
- Against origin/main, `cca2abc9c3e577543321f797cad7dcb7e1a5ae9c`: 25 files changed, 1077 insertions(+), 156 deletions(-)
- Author of the commit: Robin Lange, at the GitHub noreply address.

## Each point

1. Right, and changed. `import`, and `on` while money is off, now go through a new `not_synced`: with a record held it says what `not_synced_since` says, with none it says today's words. `not_synced_since` said "Money is still on", which is false while money is off, so it now says "off" there. No function said whether any record is held in any account, so `brain-money` has a new public one, `Money::holds_records`. The totals would not do: they leave out rows of 0.00.
2. Right, and changed, by one function both use, `with_notice`. Where `off` also misses a copy, both failures are said. The exit code is still a failure.
3. Right: no test held it. `an_off_that_misses_a_copy_takes_the_notice_back` does now. The code needed no change.

Not changed, for you to decide: the third branch of `on`, after the yes in the window, also calls `answered(dirs)?`. If taking the notice back fails there, money is on and the reply says only what failed. You named the first branch only. `with_notice` would fix it in one line.

## The words that changed

All go to standard error. `<why>` is the cause as brain got it.

`brain money import` while money is on, records held, folder synced now (Dropbox here):

> brain: Money is still on, and any records you imported are in a synced folder now. First run brain money remove --all, which takes them out of brain's files there, though the sync service may keep older versions of its own. Then move brain: brain's data folder is inside Dropbox, which is synced off this computer: money records stay on it, so set BRAIN_HOME to a folder outside it

`brain money on` while money is off, the same case:

> brain: Money is off, and any records you imported are in a synced folder now. First run brain money remove --all, which takes them out of brain's files there, though the sync service may keep older versions of its own. Then move brain: brain's data folder is inside Dropbox, which is synced off this computer: money records stay on it, so set BRAIN_HOME to a folder outside it

With no record held, both still say:

> brain: brain's data folder is inside Dropbox, which is synced off this computer: money records stay on it, so set BRAIN_HOME to a folder outside it

Where the notice cannot be taken back, this line comes last, after the first words below:

> The notice that money waits for a new yes could not be taken back; run this again to finish: `<why>`

| Command | First words |
|---|---|
| `brain money off` | brain: money: off; nothing more is imported, your assistant reads no totals, and what was imported stays until you remove it |
| `brain money off`, a copy missed too | brain: it is off here, but a copy or kept store could not be checked or changed and may still say on; run this again to finish: `<why>` |
| `brain money on` while on | brain: money: on (and the line on the assistant, where it has no yes yet) |
| `brain money on` while on, folder synced now | brain: Money is still on, and any records you imported are in a synced folder now. (and the rest, as above) |

## What failed before

All three tests are in `crates/brain/tests/it/money.rs`.

| Test | Failed on | How |
|---|---|---|
| `held_records_in_a_folder_synced_now_are_said_at_an_import_and_at_a_new_yes` | `972051f7` | The import said only to set BRAIN_HOME. The test stops at its first failure, so the `on` half was shown apart: the new code with only that door put back failed there with the same words. |
| `a_notice_that_stays_is_said_after_what_money_is` | `972051f7` | `brain money off` said only `brain: kept here: Error code 1811: constraint failed`. The test stopped there, so its `on` cases were not seen red. |
| `an_off_that_misses_a_copy_takes_the_notice_back` | the new code with the body `set_switch(false)?; answered(dirs)?;` | The notice was still said, once in status and once at a session's start: (1, 1), not (0, 0). It passes on `972051f7`, as you expected. |

The first test runs on Unix only, as the other synced folder tests do. So does the synced case of the second.

`a_half_made_copy_that_stays_is_named` now shares its set up with the new tests; what it checks is the same.

## Checks

Run on Linux, with the embedding model from `scripts/fetch-models.sh` and ONNX Runtime from `scripts/fetch-ort.sh`. The tests ran as root with every capability dropped, so file modes held.

| Check | Result |
|---|---|
| `cargo fmt --all --check` | passed, in the commit hook |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | passed |
| The same for `x86_64-pc-windows-gnu` | passed; not the MSVC target that ships |
| The same for `aarch64-apple-darwin` | passed, for the Rust code only, see below |
| Repository rules (`brain-repo-rules`) | 147 run, 147 passed |
| No dashes, over the lines added against origin/main and the commit message | none found |
| Commit hooks, both | passed |
| `cargo nextest run --workspace --locked` | 4312 run, 4312 passed, 15 ignored |
| `cargo test --doc --workspace --locked` | passed; there are no doc tests |

Failing tests: none.

For macOS, Apple's headers are not on this machine. OpenSSL was an empty library, and `sqlcipher.c` and most of the C files of `aws-lc-sys` were empty objects. Their C code was not checked. Nothing was linked or run for macOS or Windows.

## Not run

- The 15 ignored tests.
- Any test on macOS or Windows.
- Anything with `--features team-sync`.
- The screen tests on a desktop, the script tests, the wasm build, the fuzz check, gitleaks and the Swift and PowerShell tests.
