# Merge of main into fix/money-stays-off

Done and pushed as a fast forward to `fix/money-stays-off`. No test failed.

- Head: `972051f75146bac929604a32787d9b2e1212848e`
- Its parents: `1b10bdad253906193960100a1a3abf5b90b6d745` (the branch, which had not moved) and `cca2abc9c3e577543321f797cad7dcb7e1a5ae9c`
- origin/main merged: `cca2abc9c3e577543321f797cad7dcb7e1a5ae9c`. It holds `878f51627198dcf4bff7c1336d3f35907cae3f1a` (#471).
- Our change against origin/main (`git diff --shortstat`): 25 files changed, 930 insertions(+), 147 deletions(-). Its added and removed lines are the same as before the merge.
- `ARCHITECTURE.md` is 8941 bytes. The release version is unchanged.
- Author of every commit: Robin Lange, at the GitHub noreply address. The merge commit is signed with this cloud session's key, so GitHub may show it as Unverified.

## Conflicts

Only the two known ones.

1. `crates/brain/src/mcp.rs`, `watch_command`: main's `batch_minutes` argument and `--batch=<seconds>` stay. Every word (`BRAIN_HOME`, the program, the room, the reader) is quoted with `posix_word`. The old `quote` is gone.
2. `crates/brain-platform/CONTEXT.md`: main's paragraphs on secrets and on the hidden line stay, then the paragraph on `process::detach` with our sentence on `process::shell_word`.

## Merged without a conflict, checked together

Nothing needed a change, so the merge holds the two resolutions and nothing else. This was a reading and a search of the code, not a proof.

- Quoting: `watch_command` was the only place in what main added that quotes a word of a command a person is told. The commands the Zernio feed names (`brain feed zernio connect`) hold no word of the person's.
- `connect.rs` puts the hook command's path in single quotes itself. That is older code, not new from main, and it refuses a path holding a quote (`plugin::quotable`). Left as it was.
- The scrub and the notices: main's Zernio feed keeps its key in the system's secret store, its account ids in the config and its posts in notes. It adds no table to `brain.db`, no fence and no notice. Its index step goes through `writer_index`, as other writers do.

## Checks

Run on Linux as a user who is not root, with the embedding model from `scripts/fetch-models.sh` and ONNX Runtime from `scripts/fetch-ort.sh`.

| Check | Result |
|---|---|
| `cargo fmt --all --check` | passed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | passed |
| The same clippy for `x86_64-pc-windows-gnu` | passed, see below |
| The same clippy for `aarch64-apple-darwin` | passed, see below |
| Repository rules (`brain-repo-rules`) | passed |
| No dashes, over the lines our change adds against origin/main | none found |
| Commit hooks, both, on the merge commit | passed |
| `cargo nextest run --workspace --locked` | 4309 run, 4309 passed, 15 ignored |
| `cargo test --doc --workspace --locked` | passed; there are no doc tests |
| clippy with `--features team-sync` | passed |
| `brain` with `--features team-sync`, tests whose module starts with `sync` | 5 run, 5 passed |
| shellcheck and the script tests of CI's `scripts` job | passed, but for `verify-mcpb.test.sh`, not run |

Limits of the target checks:

- Windows was checked for the GNU target, not the MSVC one that ships.
- For macOS, `sqlcipher.c` was replaced by an empty file, because Apple's headers are not on this machine. The first try without that failed on `os/log.h`. The Rust code was checked; that C file was not compiled for macOS.
- Nothing was linked or run for either system.

## Tests for each crate

| Crate | Run | Passed |
|---|---|---|
| brain | 2292 | 2292 |
| brain-hours | 86 | 86 |
| brain-index | 984 | 984 |
| brain-money | 97 | 97 |
| brain-note | 197 | 197 |
| brain-platform | 122 | 122 |
| brain-reflex | 29 | 29 |
| brain-relay | 7 | 7 |
| brain-release | 27 | 27 |
| brain-repo-rules | 147 | 147 |
| brain-report | 11 | 11 |
| brain-seal | 78 | 78 |
| brain-serve | 33 | 33 |
| brain-sync | 60 | 60 |
| brain-usage | 7 | 7 |
| brain-wire | 28 | 28 |
| brain-work | 104 | 104 |
| Total | 4309 | 4309 |

Failing tests: none.

## Not run

- The 15 tests marked ignored. Most are children other tests start, or measurements. One is a repository rule: `brain-repo-rules::source every_shipped_step_is_released`.
- Any test on macOS or Windows.
- The rest of `brain`'s tests with `--features team-sync`.
- The screen tests on an X11 or GNOME desktop.
- The wasm lint and build of `brain-usage`, the `brain-seal` fuzz check, `slips-replay.test.py`, the post-quantum TLS check, gitleaks, the Swift tests, `sign-macos.test.sh`, `verify-mcpb.test.sh` and the PowerShell tests.
