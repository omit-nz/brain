# Money stays off, round 9

Done and pushed as a fast forward to `fix/money-stays-off`. All five points held in the code and are changed; none was wrong. Every test that was run passed on the final code.

- Head: `f81bc6d62dec3ae399d862dc87d2d5e00769581a`, one commit on `f3e95289c2ca21c3f3af1e7b2025c49ecdcc0f78`
- `git diff --shortstat` against `f3e95289`: 6 files changed, 114 insertions(+), 14 deletions(-)
- `git diff --shortstat` against origin/main, `cca2abc9c3e577543321f797cad7dcb7e1a5ae9c`: 25 files changed, 1350 insertions(+), 191 deletions(-)
- Author of the commit: Robin Lange, at the GitHub noreply address.

## Each point

1. Changed. In `off` the arm for `ScrubError` stands first, and the switch is read only for any other failure. The words are the same. A test needed no new hook: a half made copy that cannot be deleted makes the off miss a copy, and a lock the test holds on a second copy keeps the off waiting until the yes is written. It passed 40 times in a row.
2. Changed. `assistant_off` now tells the cases apart as `off` does, and says nothing of a notice. A missed copy keeps its words. If what the assistant can read cannot be read either, the off's own error is said, as `off` does; no test covers that arm. It opens the store through `open_to_change`, already there, so the test can shorten the wait for a lock; release builds wait as before. The shape is not shared with `off`: that has the notice in one of its replies and after them, so sharing would not be shorter.
3. Changed. The refusal names the row's line too, as the other refusals about one row do. The cause is SQLite's own message, once, without the "Error code" text that repeated it.
4. Changed. The comment now has "without the lock none is tried, and the error is the lock's".
5. Changed. The sentence also said that a daily copy still says on, where the error says that a copy or kept store may; that is put right with it. It now reads: "The error says it is off here, that a copy or kept store could not be checked or changed and may still say on, and to run it again to finish. Such a copy, restored, does not turn it on again: it stays off until the person says yes." The same claim stands nowhere else in that spec; lines 16 and 36 already say that a switch stays off after a restore.

## The words that changed

All are on standard error with exit code 1. `<why>` is the cause as brain got it, for example "database is locked".

`brain money assistant off`, not written, while the assistant can read totals:

> brain: Your assistant can still read money totals, because that could not be turned off; run this again: `<why>`

`brain money assistant off`, not written, while the assistant could not read totals anyway:

> brain: Your assistant cannot read money totals, but this off could not be written, so brain's copies were not looked at; run this again to finish: `<why>`

Both said this before:

> brain: database is locked: Error code 5: database is locked

`brain money import`, with a row that cannot be written:

> brain: line `<n>`: this row could not be written; nothing was kept: `<why>`

Before, with the cause of the test:

> brain: UNIQUE constraint failed: money_transactions.amount: Error code 2067: constraint failed

`brain money off` that misses a copy has no new words, but now says them also where a yes came between:

> brain: it is off here, but a copy or kept store could not be checked or changed and may still say on; run this again to finish: `<why>`

Before, in that case, it began:

> brain: Money is still on, because it could not be turned off; run this again: it is off here, but a copy or kept store could not be checked or changed and may still say on; run this again to finish

## What failed before

The tests with the source of `f3e95289`: 150 run (the money tests of `brain`, and all of `brain-money`), 147 passed, 3 failed. With the change all 150 pass.

| Test | Point | How it failed |
|---|---|---|
| `an_off_that_misses_a_copy_is_told_from_the_failure_not_the_switch` (new) | 1 | The reply began "Money is still on, because it could not be turned off". |
| `an_assistant_off_that_could_not_be_written_says_what_the_assistant_can_read` (new) | 2 | The reply was "brain: database is locked: Error code 5: database is locked". It stopped at the first of its three cases, so the second was not seen red on its own; the third, a missed copy, guards words that did not change. |
| `a_row_that_cannot_be_written_keeps_nothing` (its assertion is now the exact words) | 3 | The error was SQLite's alone, as under "Before" above. |

## Checks

Run on Linux, with the embedding model from `scripts/fetch-models.sh` and ONNX Runtime from `scripts/fetch-ort.sh`. The whole workspace ran as root with every capability dropped, so file modes held.

| Check | Result |
|---|---|
| `cargo fmt --all --check` | passed, in the commit hook |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | passed, and again in the commit hook |
| The same for `x86_64-pc-windows-gnu` | passed; not the MSVC target that ships |
| The same for `aarch64-apple-darwin` | passed, for the Rust code only, see below |
| Repository rules (`brain-repo-rules`) | 147 run, 147 passed, in the workspace run |
| No dashes, over the staged lines and the lines added against origin/main | none found |
| Commit hooks, both | passed |
| `cargo nextest run --workspace --locked` | 4319 run, 4319 passed, 15 ignored |
| `cargo test --doc --workspace --locked` | passed; there are no doc tests |

Failing tests: none.

For macOS, Apple's headers are not on this machine. Every C file was compiled to an empty object and OpenSSL was an empty library, so no C code was checked. Nothing was linked or run for macOS or Windows.

## Not run

- The 15 ignored tests.
- Any test on macOS or Windows.
- Anything with `--features team-sync`.
- The screen tests on a desktop, the script tests, the wasm build, the fuzz check, gitleaks and the Swift and PowerShell tests.
