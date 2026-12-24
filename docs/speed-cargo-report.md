# Shorter waits in cargo clippy and cargo test

Measured on 2026-12-23 on one Linux machine: 4 cores, 15 GB of memory, Rust 1.99.1, cargo-nextest 0.9.154. The Mac was measured the next day; see "On the Mac".

## Result

- **An edit then clippy, or then a test build, takes a third to a quarter of the time it did.**
- **Naming one crate no longer compiles OpenSSL again.** `-p brain-index` after a workspace build went from 98 s to 34 s, and going back to `--workspace` from 15 s to 1 s.
- **A test run fetches the embedding model once**, not once for each test that loads it.
- **A cold build is no faster.** It measured 3% slower, from one run each.

No hook, guard, lint or test was removed or narrowed. The commit hook and CI run the same commands as before.

## What was slow, and the fix

1. **Each edit compiled whole crates from the start.** `incremental = false` was set in the dev profile to save disk and to let sccache cache workspace crates. It is now `true`.
2. **`-p <crate>` compiled OpenSSL and SQLCipher a second time.** Two features, `parallel` of `cc` and `limits` of `rusqlite`, were on only when the whole workspace was built. For eight crates cargo therefore saw a different OpenSSL. Both are now on whichever crate is named.
3. **`-p brain` and `--workspace` undid each other.** `brain-relay` was a `cdylib`, and cargo gives such a crate's files no hash in their names, so the two builds overwrote each other's copy. Every switch compiled `brain-relay` and `brain` again. It is now a plain library. The Worker shell that needs a `cdylib` is an empty file today, and goes in a crate of its own when it is written.
4. **Tests fetched a 33 MB model again and again.** The harness links a shared copy into each test's home, but nothing ever put one there. In a 59 test sample, 19 fetched it on every run, and some failed when the host answered 429 (too many requests). The first test now fetches it, and the others wait and link it. `.cargo/config.toml` names `target/models` unless the shell or CI names a folder.
5. **A build typed by hand carried full debug info.** CI already kept line tables alone. That setting is now in the dev profile, so both build the same thing. Panics still name their line.
6. **SHA-2 ran unoptimised.** It was about a tenth of the suite's processor time. That one crate is now optimised, with its debug assertions and overflow checks still on.

## Before and after

Seconds. An edit is a comment added to the crate's `lib.rs`; the edit rows are the median of three runs. The other rows are one run each, except the model sample.

| | Before | After |
|---|---|---|
| **Cold** | | |
| Clippy, empty `target/` | 104.6 | 111.7 |
| Then the test build | 150.1 | 151.5 |
| **Clippy after an edit** | | |
| `brain` | 7.5 | 2.8 |
| `brain-index` | 9.9 | 3.8 |
| `brain-platform` | 11.4 | 4.0 |
| **Workspace test build after an edit** | | |
| `brain` | 18.5 | 4.7 |
| `brain-index` | 30.5 | 8.2 |
| **First test build of one crate after a workspace build** | | |
| `-p brain-index` | 97.8 | 34.3 |
| `-p brain` | 40.1 | 36.1 |
| `-p brain-note` | 15.5 | 14.3 |
| Back to `--workspace` | 15.0 | 0.9 |
| **Running tests, already built** | | |
| 59 tests, 19 of which load the model (2 runs before, 3 after) | 29.4 | 20.9 |
| Whole suite | 408 | 387 |
| **Size of `target/`** | | |
| After clippy and the test build | 7.2 GB | 6.4 GB |

With nothing changed, clippy took 0.3 s before and 0.4 s after.

## Why an old result is not served

Each cache fix has a test that changes an input and looks for the new result. Each was seen to fail before its fix.

- `a_switch_of_selection_compiles_nothing_and_a_change_is_seen` builds a small workspace with this repo's own dev profile. It checks that switching compiles nothing, then changes a source file three times, the last time back to its first text, and runs the program after each.
- `testing_one_crate_compiles_no_c_library_again` asks cargo for the graph of each crate and of the workspace, and fails when a C library would be built differently.
- `no_crate_another_links_is_a_cdylib` keeps the third cause from coming back.
- `the_shared_models_folder_is_fetched_once_and_a_changed_copy_again` damages the shared model, then asks for another version, and expects the right one each time. The real fetch checks the file's SHA-256 on every use.
- `the_dev_profile_is_set_in_one_place` holds the profile, and fails if CI sets its own.

## On the Mac (24 Dec)

A 15 core MacBook with sccache, one heavy slot for each step, other sessions running (load 7 to 36). Seconds, medians of three for an edit.

`~/.cargo/config.toml` there sets `incremental = false`, and that beats this repo's `Cargo.toml`. So the third column is the branch as it behaves on that Mac, and the fourth adds `CARGO_PROFILE_DEV_INCREMENTAL=true` and the same for the test profile.

| | main | branch | branch, incremental |
|---|---|---|---|
| Clippy after an edit, `brain` | 7.3 | 3.9 | 1.4 |
| Test build after an edit, `brain` | 11.2 | 8.6 | 3.0 |
| Clippy after an edit, `brain-index` | 6.5 | 7.0 | 1.9 |
| Test build after an edit, `brain-index` | 12.7 | 16.7 | 5.7 |
| `-p brain-index` after a workspace build | 65.9 | 84.0 | 34.4 |
| `target/`, GB | 4.4 | 4.3 | 6.7 |

- **The gain after an edit needs incremental builds.** Without them there is no gain to claim: the columns ran under different load.
- **`-p` still compiled OpenSSL again.** The feature fix was not enough on macOS: `libc` was built once more for build scripts under `--workspace`, with other debug info. `[profile.dev.build-override] debug = false` fixes it, checked once by comparing cargo's unit graph for each of the 15 crates with the workspace's. The test that holds it counts a build script's runs in a small workspace, so a new split in the real graph would pass it. The times in the table are from before that line. With it, `-p brain-index` after a workspace build took 14 s in one hand run (incremental off, load not recorded, not part of the timing data) and ran no C build script; cargo still rebuilt the two `-sys` bindings. A library a build script and a program both use is now built once for each. What that adds to a cold build was not measured.
- **Cold builds are not compared.** sccache was warmer for each column than the one before.

## Checks run

The list below ran on the Linux machine, before the build script change. The Mac section above records only timings and a graph comparison, not a run of this list. With that change in, the repo rules and model tests (107 and 9) passed.

- The whole suite: 3,474 passed. `brain` with `team-sync`: 1,836 passed.
- Clippy with warnings refused: the workspace, the workspace with `team-sync`, and `brain-usage` for wasm32.
- The doc tests, the fuzz crate's check and the script tests nearest the change.
- The container runs as root, which ignores file permissions, so 19 permission tests fail there with or without this work. They pass, and are counted above, with that privilege dropped.
- Not run: the release build of the Worker, the screen tests on a desktop, and anything on Windows.

The normal dependencies of the shipped `brain` differ by one feature: `limits` of `rusqlite`, which adds calls that brain does not make.

## What the Linux machine could not say about a 15 core Mac

- **How many seconds it saves.** The causes are in cargo and hold on both, but the Mac's times also hold many builds competing for cores, disk and memory.
- **What the slowest tenth of clippy runs was.** 577 s could be new worktrees, OpenSSL compiled again, competing builds, or one command waiting for another in the same worktree. The log's own lines would tell: `Compiling openssl-sys`, or `Blocking waiting for file lock`.
- **Linking and debug info.** macOS has another linker and keeps debug info another way.
- **SHA-2.** The gain on Apple's processors may be larger or smaller.

The features cargo resolves for macOS and Windows were checked from the Linux machine: no crate built a C library differently alone and in the workspace. The committed test rechecks only the machine it runs on. That check does not see debug info, and on macOS it differed (see "On the Mac"). Windows has had no other check.

## What to know before merging

- **Incremental builds reverse a recorded choice.** They are a commit of their own (`perf: dev builds are incremental`), so they can be dropped alone, along with most of the gain after an edit. sccache does not cache crates built this way. If the Mac relies on sccache for workspace crates, compare the two there first.
- **Incremental state grows.** After all the edits and `-p` builds above, `target/` was 11.2 GB, 4 GB of it incremental state. The same kind of use left 11.6 GB before.
- **Old build files stay behind.** Each existing worktree builds once more after the merge. `cargo clean` first frees what the old settings left.
- **A crate tested alone gets two features it did not ask for.** CI tests the whole workspace, where both were already on.

## Looked at and left alone

- **One `target/` for every worktree.** Not safe. With two copies of a small crate sharing one, the second ran the first one's program, because cargo compares file times. This is why a new worktree still compiles OpenSSL, 75 of the 105 cold seconds here.
- **Giving every dependency the same features under `-p`.** It would save up to about 30 s, once for each crate in each worktree, for a generated crate to keep in step with the lockfile. cargo's own setting for it is not stable yet.
- **Optimising SQLite.** It gave little beyond SHA-2 and makes a cold build longer.
- **The waits inside tests.** Most of the 387 s is tests that wait on daemons, some of which must run alone. Shortening them risks checking less.
