# Money stays off, round 8

Done and pushed as a fast forward to `fix/money-stays-off`. Points 1 to 5 are done; point 6 is left, since no setting shortens that wait. Every test that was run passed.

- Head: `f3e95289c2ca21c3f3af1e7b2025c49ecdcc0f78`, one commit on `0f0955ba014c31b7d8d1f6c89a9fc15b1e86792a`
- `git diff --shortstat` against `0f0955ba`: 5 files changed, 112 insertions(+), 22 deletions(-)
- `git diff --shortstat` against origin/main, `cca2abc9c3e577543321f797cad7dcb7e1a5ae9c`: 25 files changed, 1247 insertions(+), 188 deletions(-)
- Author of the commit: Robin Lange, at the GitHub noreply address.

## Each point

1. Changed. brain can tell the two apart without reading words: a missed copy fails with `brain_index::scrub::ScrubError`, a type, and an off that could not be written does not. With money off and any other failure, the reply is the new one below. Where a copy was missed the code path and the words are as they were. The comment now names all three cases.
   - In the new case `off` no longer tries to take the notice back, and says that it stays. A second try would meet the same lock, wait five seconds more and give the same cause twice. This holds for any failure of that write, not a lock alone.
   - It also says that brain's copies were not looked at, because the off stops before them.
2. Changed. `checked` trims `date_format` before the look up, so it is used and kept trimmed. A format brain does not know is now named trimmed in its refusal.
3. Changed to a plain `INSERT`. Nothing else can make an id repeat there: the only unique index is on account and bank id, ids are compared byte for byte in both places, every id is checked against the file and the held rows, and the transaction is immediate, so no other writer comes between.
   - `OR IGNORE` also hid a missing value in a NOT NULL column. Every such value is always given, so nothing changes there.
   - The test adds a unique index on the amount, not a trigger. By SQLite's rules a trigger that raises ABORT stops the old `INSERT OR IGNORE` too, so it would not have been red.
4. Added, with no hook: the test renames the column `value` of `money_settings`, runs the off, and names it back. The write says "table money_settings has no column named value"; the read of the switch would say "no such column". So the test sees which of the two is returned. The notice is still said once at each door after. It passes on the old code too, as it should.
5. Moved into `money_lives_outside_a_synced_folder`, which runs on every system and now looks at both names. For "dropbox (work)" it now also checks the words and that money stays unasked.
6. Left. The scrub opens the store through `db::open_copy`, which waits rusqlite's own five seconds and reads no setting. `BRAIN_TEST_STATUS_WAIT_MS` is read by `status` alone, and `BRAIN_TEST_BUSY_MS` by the `money` commands alone.

## The words that changed

`brain money off`, with money off already and the store locked. Standard error, exit code 1. `<why>` is the cause as brain got it, here "database is locked":

> brain: Money is off, but this off could not be written, so brain's copies were not looked at and any notice that money waits for a new yes stays; run this again to finish: `<why>`

Before:

> brain: database is locked: Error code 5: database is locked
> Any notice that money waits for a new yes could not be taken back; run this again to finish: database is locked: Error code 5: database is locked

No other reply has new words. An import that meets a row it cannot write now fails with SQLite's own error, where it counted the row as already held.

## What failed before

The new tests with the code of `0f0955ba`. 177 tests run (78 in `brain`, 99 in `brain-money`), 174 passed, 3 failed. With the change, all 177 pass.

| Test | Point | How it failed |
|---|---|---|
| `an_off_that_could_not_be_written_again_says_money_is_off` | 1 | The reply was the one under "Before" above. |
| `a_date_format_is_trimmed` | 2 | The import was refused: " d/m/y  is not a date format: d/m/y, d/m/yy, d-m-y, y-m-d, y/m/d". |
| `a_row_that_cannot_be_written_keeps_nothing` | 3 | The import succeeded: 2 read, 1 added, 1 held, though nothing was held. |

`an_off_whose_switch_cannot_be_read_says_the_first_error` (4) and the moved look (5) passed before and pass now.

## Checks

Run on Linux, with the embedding model from `scripts/fetch-models.sh` and ONNX Runtime from `scripts/fetch-ort.sh`. The whole workspace ran as root with every capability dropped, so file modes held.

| Check | Result |
|---|---|
| `cargo fmt --all --check` | passed, in the commit hook |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | passed, and again in the commit hook |
| The same for `x86_64-pc-windows-gnu` | passed; not the MSVC target that ships |
| The same for `aarch64-apple-darwin` | passed, for the Rust code only, see below |
| Repository rules (`brain-repo-rules`) | 147 run, 147 passed, in the workspace run |
| No dashes, over the lines added against origin/main and the commit message | none found |
| Commit hooks, both | passed |
| `cargo nextest run --workspace --locked` | 4317 run, 4317 passed, 15 ignored |
| `cargo test --doc --workspace --locked` | passed; there are no doc tests |

Failing tests: none.

For macOS, Apple's headers are not on this machine. Every C file was compiled to an empty object and OpenSSL was an empty library, so no C code was checked. Nothing was linked or run for macOS or Windows.

## Not run

- The 15 ignored tests.
- Any test on macOS or Windows.
- Anything with `--features team-sync`.
- The screen tests on a desktop, the script tests, the wasm build, the fuzz check, gitleaks and the Swift and PowerShell tests.
