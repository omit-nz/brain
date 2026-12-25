# Shorter waits in cargo clippy and cargo test

**Incremental dev builds are off, as on main.** This branch had turned them on and that is reverted, because their state costs disk in each worktree. The gains after an edit needed them, so they are taken out of this report: it claims no faster clippy or test build after an edit. The "After" column for Linux was measured before the revert, with incremental builds on, and has not been measured again.

Measured on 2026-12-23 on one Linux machine: 4 cores, 15 GB of memory, Rust 1.99.1, cargo-nextest 0.9.154. The Mac was measured the next day; see "On the Mac".

## Result

- **Naming one crate no longer compiles OpenSSL again.** `-p brain-index` after a workspace build went from 98 s to 34 s, and going back to `--workspace` from 15 s to 1 s. The cause and the fix do not depend on incremental builds; the seconds were measured with them on.
- **The `brain` crate's tests fetch the embedding model once** and share it, not once for each test that loads it. The `brain-index` tests are not covered: they load it by ll-core's own fetch, without the lock, so one that starts on an empty `target/models` can fetch it again.
- **A cold build is no faster.** It measured 3% slower, from one run each, with incremental builds on.

No hook, guard, lint or test was removed or narrowed. The commit hook and CI run the same commands as before.

## What was slow, and the fix

1. **`-p <crate>` compiled OpenSSL and SQLCipher a second time.** Two features, `parallel` of `cc` and `limits` of `rusqlite`, were on only when the whole workspace was built. For eight crates cargo therefore saw a different OpenSSL. Both are now on whichever crate is named.
2. **`-p brain` and `--workspace` undid each other.** `brain-relay` was a `cdylib`, and cargo gives such a crate's files no hash in their names, so the two builds overwrote each other's copy. Every switch compiled `brain-relay` and `brain` again. It is now a plain library. The Worker shell that needs a `cdylib` is an empty file today, and goes in a crate of its own when it is written.
3. **Tests fetched a 33 MB model again and again.** The harness links a shared copy into each test's home, but on a developer's machine nothing ever put one there. In a 59 test sample, 19 fetched it on every run, and some failed when the host answered 429 (too many requests). The first `brain` test now fetches it, and the others wait and link it. `.cargo/config.toml` names `target/models` unless the shell or CI names a folder. CI names its own and, since the merge of main, fills it with `scripts/fetch-models.sh` before the tests.
4. **A build typed by hand carried full debug info.** CI already kept line tables alone. That setting is now in the dev profile, so both build the same thing. Panics still name their line.
5. **SHA-2 ran unoptimised.** It was about a tenth of the suite's processor time. That one crate is now optimised, with its debug assertions and overflow checks still on.

## Before and after

Seconds, one run each, except the model sample. "After" is the branch with incremental builds on, so it is not the branch as it is now. The rows for running tests time tests already built, so no compile is in them.

| | Before | After |
|---|---|---|
| **Cold** | | |
| Clippy, empty `target/` | 104.6 | 111.7 |
| Then the test build | 150.1 | 151.5 |
| **First test build of one crate after a workspace build** | | |
| `-p brain-index` | 97.8 | 34.3 |
| `-p brain` | 40.1 | 36.1 |
| `-p brain-note` | 15.5 | 14.3 |
| Back to `--workspace` | 15.0 | 0.9 |
| **Running tests, already built** | | |
| 59 tests, 19 of which load the model (2 runs before, 3 after) | 29.4 | 20.9 |
| Whole suite | 408 | 387 |

With nothing changed, clippy took 0.3 s before and 0.4 s after. The size of `target/` as the branch is now was not measured.

## Why an old result is not served

Each cache fix has a test that changes an input and looks for the new result. Each was seen to fail before its fix.

- `a_switch_of_selection_compiles_nothing_and_a_change_is_seen` builds a small workspace with this repo's own dev profile. It checks that switching compiles nothing, then changes a source file three times, the last time back to its first text, and runs the program after each.
- `testing_one_crate_compiles_no_c_library_again` asks cargo for the graph of each crate and of the workspace, and fails when a C library would be built differently.
- `no_crate_another_links_is_a_cdylib` keeps the second cause from coming back.
- `the_shared_models_folder_is_fetched_once_and_a_changed_copy_again` damages the shared model, then asks for another version, and expects the right one each time. Its fetch is a stand-in written in the test, so it proves the lock and the linking, not ll-core's check of the file.
- `seeding_a_home_has_ll_core_fetch_a_damaged_shared_model_again` runs the real fetch on a model of plausible size with the wrong bytes, and expects ll-core to refuse it and start a download. The download is blocked, so no test here sees the real file arrive.
- `the_dev_profile_is_set_in_one_place` holds the debug info, incremental builds off, the build script setting and SHA-2, and fails if CI sets its own profile.

## On the Mac (24 Dec)

A 15 core MacBook with sccache, one heavy slot for each step, other sessions running (load 7 to 36). Seconds, medians of three for an edit. Incremental builds were off in both columns: `~/.cargo/config.toml` there sets `incremental = false`, and that beats this repo's `Cargo.toml`.

| | main | branch |
|---|---|---|
| Clippy after an edit, `brain` | 7.3 | 3.9 |
| Test build after an edit, `brain` | 11.2 | 8.6 |
| Clippy after an edit, `brain-index` | 6.5 | 7.0 |
| Test build after an edit, `brain-index` | 12.7 | 16.7 |
| `-p brain-index` after a workspace build | 65.9 | 84.0 |
| `target/`, GB | 4.4 | 4.3 |

- **There is no gain after an edit to claim.** Two rows are lower and two higher, and the columns ran under different load.
- **`-p` still compiled OpenSSL again.** The feature fix was not enough on macOS: `libc` was built once more for build scripts under `--workspace`, with other debug info. `[profile.dev.build-override] debug = false` fixes it, checked once by comparing cargo's unit graph for each of the 15 crates with the workspace's. The test that holds it counts a build script's runs in a small workspace, so a new split in the real graph would pass it. The times in the table are from before that line. With it, `-p brain-index` after a workspace build took 14 s in one hand run (incremental off, load not recorded, not part of the timing data) and ran no C build script; cargo still rebuilt the two `-sys` bindings. A library a build script and a program both use is now built once for each. What that adds to a cold build was not measured.
- **Cold builds are not compared.** sccache was warmer for each column than the one before.

## Checks run

All of this ran before incremental builds were turned off again and before the last merge of main. The list below ran on the Linux machine, before the build script change. The Mac section above records only timings and a graph comparison, not a run of this list. With that change in, the repo rules and model tests (107 and 9) passed.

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

- **Old build files stay behind.** Each existing worktree builds once more after the merge. `cargo clean` first frees what the old settings left.
- **A crate tested alone gets two features it did not ask for.** CI tests the whole workspace, where both were already on.

## Looked at and left alone

- **One `target/` for every worktree.** Not safe. With two copies of a small crate sharing one, the second ran the first one's program, because cargo compares file times. This is why a new worktree still compiles OpenSSL, 75 of the 105 cold seconds here.
- **Giving every dependency the same features under `-p`.** It would save up to about 30 s, once for each crate in each worktree, for a generated crate to keep in step with the lockfile. cargo's own setting for it is not stable yet.
- **Optimising SQLite.** It gave little beyond SHA-2 and makes a cold build longer.
- **The waits inside tests.** Most of the 387 s is tests that wait on daemons, some of which must run alone. Shortening them risks checking less.
