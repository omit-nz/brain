# Tests guard: report, second round

## First part: the daemon head on its own

`db42dbffc9431651a4fb50d2a5534169f3f53f1b`, the head of `fix/one-daemon-one-home`, checked as it stands and not pushed to. **Everything I ran passes. No test fails, so none is off the list of 29 in `tests-guard-1.md`.** The 29 pass here too: this session may reach huggingface.co, so the embedding model was there.

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass.
- macOS target: clippy with `-D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform`, tests included: passes. C objects were stand-ins and nothing was linked.
- Windows target: the same for `x86_64-pc-windows-gnu` with a real C compiler: passes. CI builds `x86_64-pc-windows-msvc`, which I did not try.
- `cargo nextest run --workspace --locked --no-fail-fast`, as a user who is not root, with the ONNX Runtime and the embedding model the repository's own scripts fetch: 3911 run, 3911 passed, 15 skipped. The repository rules are among them.
- Stand-in run of the macOS tests on Linux: in a throwaway copy, never committed, the macOS conditions in `brain-platform`'s `service.rs` and in `service.rs`, `mcp.rs` and `setup_window.rs` of brain's tests were switched to Unix, and `nix` made a dependency on Unix. All of `service::`, `setup::`, `setup_window::`, `mcp::` and `throwaway::` (this head has none of the last), and every test in `brain::it` with "yes" or "updating" in its name: 318 run, 318 passed.

Not run on this head: anything on macOS or Windows, the `team-sync` feature, the script tests, the doc tests and the desktop screen tests.

The rest follows in this file.
