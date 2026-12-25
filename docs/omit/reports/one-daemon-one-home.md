# One daemon, one home: report

- Branch: `fix/one-daemon-one-home`, one commit, from `origin/main` at `9b7f616c39f0dc44f60db91d2161f5bf535d29d1`.
- Head: `9694cda4b1b88f25b42b8b9bc595c4a273bad93f`
- `git diff --shortstat origin/main`: `3 files changed, 333 insertions(+), 14 deletions(-)`. Outside tests it is `crates/brain-platform/src/service.rs` alone: 47 added, 8 removed.
- No pull request was opened.

## What stopped me or is missing

- **The macOS tests have not run on macOS.** This machine is Linux. What stands in for that is under "The macOS tests" below. CI on a Mac is still needed.
- **The embedding model could not be fetched.** The network here refuses huggingface.co. 29 tests need it and fail here, and the same 29 fail on a clean `origin/main` here (below).
- The reranker the build compiles in comes from huggingface.co too. I took its two files out of this repository's own v0.13.2 Linux release, where they are compiled in. Both match the SHA-256s pinned in `crates/brain-index/build.rs`.
- I have not seen a real `launchctl print` answer. The reading follows the lines given in the task.

## What was built

`Launchctl::check_owner` is the one function that `start`, `stop` and `restart_if_loaded` go through. It holds both checks:

1. The check of this home's own login item file, as it was (now `check_login_item`, called only from `check_owner`).
2. New: `launchctl print gui/<uid>/nz.omit.brain`, read by the pure function `loaded_from`. If the loaded file is not this home's login item, compared as real paths, and it still exists, it refuses, and nothing is written or changed.

It goes on as before when the label is not loaded, when the answer has no `path =` line, and when the loaded file is gone.

Two choices the task did not settle:

- A loaded file that brain is not allowed to look at counts as still there, so it is refused.
- `restart_if_loaded` still returns early, asking launchd nothing, when this home has no login item.

The words:

> the loaded daemon came from FILE, the login item of another home folder, so it is left as it is; run `brain daemon` in a terminal for this one. Only if that file is a leftover and this brain is the one you want at every login, move that file to the Trash and run `brain start`

The last sentence is true to the code: `a_loaded_item_whose_file_is_gone_is_replaced` is refused, takes the file away, and starts.

Docs: none changed. I found no sentence in `crates/brain-platform/CONTEXT.md` or `docs/commands.md` that is now untrue.

## Tests

### On every system

`the_loaded_agents_file_is_read_from_what_launchctl_prints` (`crates/brain-platform/tests/it/main.rs`): a full answer with all three path lines, one with a space in the path, one with the log lines first, one with no `path =` line, an empty one. Passes on Linux. On the old code it does not compile, since the function is new.

### The macOS tests

They are compiled for macOS only, so they did not run as they are. Two things were done instead:

- `cargo check --tests` and `cargo clippy --all-targets -- -D warnings` for `aarch64-apple-darwin` pass on `brain` and `brain-platform`. `brain` needs a C compiler for macOS, which is not here, so a stand-in made the C objects. Rust was checked in full; nothing was linked.
- In two throwaway copies, never committed, I switched the macOS conditions in `service.rs`, its tests and `mcp.rs`'s tests to Unix and ran them on Linux against the stub: one copy with the new source, one with `origin/main`'s `service.rs`. New source: 65 of 65 selected tests passed, all of `service::` among them. Old source: 9 failed, listed here.

"Failed on old" is that Linux stand-in, not a Mac. Each loop stops at its first failing case, so on the old code only the first case of each was seen failing.

| Test in `crates/brain/tests/it/service.rs` | Failed on old | Why it fails on origin/main |
| --- | --- | --- |
| `start_leaves_a_daemon_another_home_loaded` (new) | yes | No login item here, or one of its own, passes the old check, so `start` runs enable, bootout and bootstrap and exits 0. |
| `stop_leaves_a_daemon_another_home_loaded` (new) | yes | Same check, so `stop` runs bootout and disable and exits 0. |
| `init_from_an_installed_brain_leaves_a_daemon_another_home_loaded` (new) | yes | A first `init` from an install calls `start`: enable, bootout, bootstrap. This is the fault as seen for real. |
| `an_update_leaves_a_daemon_another_home_loaded` (new) | yes | The login item is this home's own, and `print` only told whether the label was loaded, so it runs kickstart and says "restarted the daemon". |
| `a_loaded_item_whose_file_is_gone_is_replaced` (new) | yes | Fails at its first half, where the start must be refused while the file is there. The second half, a start once the file is gone, worked before too. |
| `start_loads_the_agent_when_none_is_loaded` (new) | yes | Only for the added `print` in the list of calls. The start itself worked before. |
| `a_login_item_spelled_another_way_is_still_its_own` (new) | no | It guards the new check: the old code compared nothing here. With the new comparison changed to plain text, it fails. |
| `start_writes_the_agent_and_bootstraps_it` (changed) | yes | List of calls now begins with `print`. |
| `stop_boots_out_and_disables` (changed) | yes | List of calls now begins with `print`. |
| `the_plist_is_not_written_through_a_link` (changed) | yes | Was "no calls", is now "nothing but `print`". |

- The start, stop and init tests each run four ways: with and without `BRAIN_HOME`, with and without a login item of this home's own. The update test runs with and without `BRAIN_HOME`.
- `update_restarts_a_loaded_daemon` keeps its list: `restart_if_loaded` still makes one `print`.
- The stub's `print` now answers with the path of the last `bootstrap`, or one a test gives. Every test names the stub in `BRAIN_LAUNCHCTL`.

## Checks

Run as a user who is not root, with ONNX Runtime from `scripts/fetch-ort.sh`:

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, run by the pre-commit hook on the commit itself. The dash and commit message hooks passed too, and `scripts/hooks.test.sh` says ok.
- `cargo nextest run --workspace --locked`: 3907 run, 3878 passed, 29 failed, 15 skipped. The repository rules are among those that passed.
- The 29: 23 in `brain::it` `gaps` and `mcp`, 5 in `brain::it` `sessions`, and `brain-index::it telemetry::the_embedder_asks_for_no_telemetry_as_it_loads`. Every one reports the refused download of the embedding model (curl exit 22). Run on a clean `origin/main` here, the same 29 fail.

Not run: anything on macOS or Windows, the `team-sync` feature, the doc tests, the desktop screen tests of CI, a real launchd.

## Other places that touch the label or the login item

None found that can do the same from another home outside this function.

- `brain start`, `brain stop`, `brain init`, `brain setup`, `brain update`, the setup window (it runs `brain setup`) and the MCP tool `turn_updating_on` all go through `check_owner`, so all are fixed here. `turn_updating_on` tells the person only that it could not turn updating on; the words with the file go to the server's log, as with its other failures.
- The daemon's own update runs the new binary in its own place and does not call launchctl.
- `scripts/push-wake.py`, `scripts/room-wake.py`, `scripts/slips-replay.py`, `scripts/slips-replay.test.py` and `scripts/perf-bench.py` run `brain init` in a scratch home, each with `BRAIN_LAUNCHCTL` on a stand-in. The first two only read the person's login item, to see that it did not change.
- `scripts/upgrade-check.sh` sets no `BRAIN_LAUNCHCTL`, but runs only `index`, `search` and `status`, which do not touch launchd.
- `scripts/install.sh`, `scripts/build-pkg.sh` and `pkg/scripts/postinstall` never run launchctl.

## PR text

Title: `fix(daemon): leave a daemon another home loaded alone`

### What changed and why

A brain run from another home folder no longer stops your own brain's daemon on a Mac. launchd knows the daemon by one label for each person, but start, stop and update looked only at the login item in the home they were given. A brain run with a throwaway home found none there and took the label.

brain now asks launchd which file the loaded daemon came from before it starts, stops or restarts it. If that is another home's login item and the file still exists, brain changes nothing. If the file is gone, if nothing is loaded, or if launchd's answer names no file, it goes on as before. All three go through one function, with the check that was already there.

What a person sees: `brain start` and `brain stop` refuse, and `brain init`, `brain setup` and `brain update` finish and say the daemon did not start or restart. Each names the file, says it was left as it is, and says to run `brain daemon` in a terminal. It also says how to get your own brain back if the other one is a leftover: move that file to the Trash and run `brain start`.

What has run: format, clippy and the whole workspace on Linux, where 29 tests that need the embedding model fail for want of it, on main too. The macOS tests type-check and lint for macOS, and passed on Linux in a throwaway copy with the macOS conditions switched.

What is open:

- The macOS tests have not run on a Mac, and the reading has not met a real `launchctl print` answer.
- When no daemon is loaded, because the person stopped theirs, a brain in a throwaway home can still start and take the label, as before. Their own brain is then refused, with the words above, until that file is gone.
- In a home with no login item, a second `brain init` still says the daemon is not running and offers `brain start`, which then refuses if another home's daemon is loaded.
- A release without this fix, run from a throwaway home, still stops the daemon.

### Vision

Serves principle 2, never in the way: trying brain in a scratch home no longer stops the person's own. It bends principle 3 a little, since the way back from a refusal is a command. Nothing new is asked of anyone who is not refused.

### Personal details

None in the title, the body, the commits or the files.
