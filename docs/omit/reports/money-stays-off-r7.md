# Money stays off, round 7

Done and pushed as a fast forward to `fix/money-stays-off`. All six points were right in the code and are changed. Every test that was run passed.

- Head: `0f0955ba014c31b7d8d1f6c89a9fc15b1e86792a`, one commit on `e65b22c07d76a6d36da561022b6acbfedcf28d65`
- `git diff --shortstat` against `e65b22c0`: 3 files changed, 96 insertions(+), 48 deletions(-)
- `git diff --shortstat` against origin/main, `cca2abc9c3e577543321f797cad7dcb7e1a5ae9c`: 25 files changed, 1139 insertions(+), 170 deletions(-)
- Author of the commit: Robin Lange, at the GitHub noreply address.

## Each point

1. Changed. When the off fails, `off` reads the switch. Still on: it says so, says to run it again, then the cause, and leaves the notice alone. Not on: as before, it takes the notice back and says both failures. The switch cannot be read: it returns the first error. The comment is new.
   - The test uses `BRAIN_TEST_BUSY_MS`, which only `remove` read. `off` and `remove` now open the store through one small function, `open_to_change`, that reads it. Release builds never do.
   - The cause is the error's own words alone. With its chain, as other replies print it, SQLite says "database is locked" twice.
2. Changed, with `with_notice`. A test can answer the window (`clients::window::stub`, Unix only), so it is tested.
3. Changed, word for word as you gave it.
4. Changed. `not_synced` is the one function, and `import`, `on` in both states and `assistant on` call it. `not_synced_since` is gone. `on` and `assistant on` with no record held are both tested.
5. Changed.
6. Changed. The three older tests call `synced()`; what they check is the same.

`a_notice_that_stays_is_said_after_what_money_is` now imports records first. Its synced folder case expects the long words, which point 4 gives only where a record is held.

Two effects to know of:

- `brain money on` while on, in a synced folder, with no record held, no longer says that money is on. That follows from point 4.
- `brain money off` when money is already off and the store is locked still takes the second path: it says that the store is locked, then that any notice could not be taken back. It does not say that money is off. I left it, since your point is about money that is on.

## The words that changed

All go to standard error, and the exit code is a failure. `<why>` is the cause as brain got it.

`brain money off`, the store locked, money on:

> brain: Money is still on, because it could not be turned off; run this again: database is locked

`brain money on`, after the yes in the window, the notice stays (before, only `brain: <why>`):

> brain: money: on
> Your assistant cannot read money totals until you say yes to that too (brain money assistant on); a session already open may need a restart to see the money tool.
> Any notice that money waits for a new yes could not be taken back; run this again to finish: `<why>`

The last line of every other reply whose notice stays (`off`, `off` with a copy missed, `on` while on, `on` while on in a synced folder):

> Any notice that money waits for a new yes could not be taken back; run this again to finish: `<why>`

`brain money on` while on, and `brain money assistant on`, folder synced now (Dropbox here), no record held:

> brain: brain's data folder is inside Dropbox, which is synced off this computer: money records stay on it, so set BRAIN_HOME to a folder outside it

With records held, the long words are as they were.

## What failed before

The new tests on the code of `e65b22c0`, all in `crates/brain/tests/it/money.rs`: 47 money tests run, 44 passed, 3 failed.

| Test | Point | How it failed |
|---|---|---|
| `an_off_that_could_not_be_written_says_money_is_still_on` (new) | 1 | The reply was `brain: database is locked: Error code 5: database is locked`, then the line on the notice with the same cause again. Nothing said that money is on. |
| `a_notice_that_stays_is_said_after_what_money_is` | 2 | After the yes in the window the reply was only `brain: kept here: Error code 1811: constraint failed`. |
| `held_records_in_a_folder_synced_now_are_said_at_an_import_and_at_a_new_yes` | 4 | With no record held, `money on` gave the long words, "Money is still on, and any records you imported". |

A test stops at its first failure, so two more were shown apart on the old code, with a temporary edit that is not in the commit: `money assistant on` with no record gave the same long words (point 4), and `off` still said "The notice" (point 3).

With the change, all 47 pass.

## Checks

Run on Linux, with the embedding model from `scripts/fetch-models.sh` and ONNX Runtime from `scripts/fetch-ort.sh`. The whole workspace ran as root with every capability dropped, so file modes held.

| Check | Result |
|---|---|
| `cargo fmt --all --check` | passed, in the commit hook |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | passed, in the commit hook |
| The same for `x86_64-pc-windows-gnu` | passed; not the MSVC target that ships |
| The same for `aarch64-apple-darwin` | passed, for the Rust code only, see below |
| Repository rules (`brain-repo-rules`) | 147 run, 147 passed, 1 ignored |
| No dashes, over the lines added against origin/main and the commit message | none found |
| Commit hooks, both | passed |
| `cargo nextest run --workspace --locked` | 4313 run, 4313 passed, 15 ignored |
| `cargo test --doc --workspace --locked` | passed; there are no doc tests |

Failing tests: none.

For macOS, Apple's headers are not on this machine. Every C file was compiled to an empty object and OpenSSL was an empty library, so no C code was checked. Nothing was linked or run for macOS or Windows.

## Not run

- The 15 ignored tests.
- Any test on macOS or Windows.
- Anything with `--features team-sync`.
- A test of `off` where the switch cannot be read after the failure. None was written.
- The screen tests on a desktop, the script tests, the wasm build, the fuzz check, gitleaks and the Swift and PowerShell tests.
