# Shorter waits in cargo clippy and cargo test

**Incremental dev builds are off, as on main.** This branch had turned them on and that is reverted, because their state costs disk in each worktree. So the report claims no faster clippy or test build after an edit.

The Linux build times are from 2026-12-25, on the branch before it took in main on 2026-12-26: 4 cores, Rust 1.99.1. The test times are from 2026-12-23, on another Linux machine and an earlier state of the branch. The Mac was measured on 2026-12-24; see "On the Mac".

## Result

- **Naming one crate no longer compiles OpenSSL again.** The test build of `-p brain-index` after a workspace build went from 97 s to 30 s.
- **Going back to `--workspace` compiles almost nothing.** After `-p brain` it took 15 s and now takes 0.2 s. A crate named for the first time still compiles what only it needs. Once each has been built, two things are still built on a switch. `brain-usage`, a `cdylib` no other crate links, is built on a switch between `-p brain-usage` and `--workspace`. On Windows MSVC, a switch between `-p brain` and `--workspace` also builds `brain.exe`, and with it most of the `brain` crate, since most of its code hangs under `main.rs`. The Windows part was seen on the small test workspace and is not measured on the real one.
- **`target/` is smaller.** After the same five builds it held 6.2 GB, where main's held 10.8 GB.
- **A cold build is not shown to be faster.** It took 156 s against 177 s, but from one run each, main first.

No hook, guard or lint was removed or narrowed, and no test that main has. The commit hook and CI run the same commands as before.

## What was slow, and the fix

1. **`-p <crate>` compiled OpenSSL and SQLCipher a second time.** The feature `parallel` of `cc`, which builds the C, was on only when the whole workspace was built, so for eight crates cargo saw a different OpenSSL. It is now on whichever crate is named. The feature `limits` of `rusqlite` split the same way. It changes no C: it had `rusqlite` and the crates above it compiled again, and it too is now on everywhere. So is `backup`, which main's relay tests asked for alone and which split `rusqlite` again when main was merged in.
2. **`-p brain` and `--workspace` undid each other.** `brain-relay` was a `cdylib`, and cargo gives such a crate's files no hash in their names, so the two builds overwrote each other's copy. Every switch compiled `brain-relay` and `brain` again. It is now a plain library. On Windows MSVC `brain.exe` is still built on a switch, as above. The Worker shell that needs a `cdylib` was an empty file. It is deleted, with the `worker` dependency, and goes in a crate of its own when it is written.
3. **A build typed by hand carried full debug info.** CI already kept line tables alone. That setting is now in the dev profile, so both build the same thing. Panics still name their line.
4. **SHA-2 ran unoptimised.** It was about a tenth of the suite's processor time. That one crate is now optimised, with its debug assertions and overflow checks still on.

## Before and after

`cargo test --no-run`, seconds, one run each, in this order, from an empty `target/`. No other build was running.

| | main | branch | branch without the build script setting |
|---|---|---|---|
| `--workspace`, cold | 177.3 | 156.1 | 151.8 |
| Then `-p brain-index` | 97.3 | 29.5 | 33.7 |
| Back to `--workspace` | 0.3 | 0.2 | 0.3 |
| Then `-p brain` | 42.2 | 29.9 | 34.4 |
| Back to `--workspace` | 14.9 | 0.2 | 0.3 |
| `target/` after all five, GB | 10.8 | 6.2 | 6.8 |

- Only main compiled `openssl-sys` a second time.
- The last column leaves out `[profile.dev.build-override] debug = false`. With it a cold build took 4 s longer, which one run each cannot tell from chance. It is there for macOS; see "On the Mac".
- Both sides had a placeholder for the reranker model, which the build only copies.

The whole suite, already built, went from 408 s to 387 s on 2026-12-23. That was with the shared model fetch in, which is now out, so it does not say what the optimised SHA-2 alone saves. It has not been timed since, and nor has clippy.

## Why an old result is not served

Each cache fix has a test that changes an input and looks for the new result. Each was seen to fail before its fix.

- `a_switch_of_selection_compiles_nothing_and_a_change_is_seen` builds a small workspace with this repo's own dev profile. It checks that switching compiles nothing, or on Windows only the program, then changes a source file three times, the last time back to its first text, and runs the program after each.
- `testing_one_crate_compiles_no_c_library_again` asks cargo for the graph of each crate, of `brain` with `team-sync` and of the workspace, once as `cargo build` sees it and once as `cargo test` does, and fails when a C library or `rusqlite` would be built differently.
- `no_crate_another_links_is_a_cdylib` keeps the second cause from coming back.
- `the_dev_profile_is_set_in_one_place` holds the debug info, incremental builds off, the build script setting and SHA-2, and fails if CI sets its own profile.

## On the Mac (24 Dec)

A 15 core MacBook with sccache, one heavy slot for each step, other sessions running (load 7 to 36). Seconds, medians of three for an edit. Incremental builds were off in both columns: `~/.cargo/config.toml` there sets `incremental = false`, as this repo's `Cargo.toml` now does.

| | main | branch |
|---|---|---|
| Clippy after an edit, `brain` | 7.3 | 3.9 |
| Test build after an edit, `brain` | 11.2 | 8.6 |
| Clippy after an edit, `brain-index` | 6.5 | 7.0 |
| Test build after an edit, `brain-index` | 12.7 | 16.7 |
| `-p brain-index` after a workspace build | 65.9 | 84.0 |
| `target/`, GB | 4.4 | 4.3 |

- **There is no gain after an edit to claim.** Two rows are lower and two higher, and the columns ran under different load.
- **`-p` still compiled OpenSSL again.** The feature fix was not enough on macOS: `libc` was built once more for build scripts under `--workspace`, with other debug info. `[profile.dev.build-override] debug = false` fixes it, checked once by comparing cargo's unit graph for each of the 15 crates there were then with the workspace's. The test that holds it counts a build script's runs in a small workspace, so a new split in the real graph would pass it. The times in the table are from before that line. With it, `-p brain-index` after a workspace build took 14 s in one hand run (incremental off, load not recorded, not part of the timing data) and ran no C build script; cargo still rebuilt the two `-sys` bindings. A library a build script and a program both use is now built once for each. On Linux that added no time one run could show.
- **Cold builds are not compared.** sccache was warmer for each column than the one before.

## Checks run

On the branch before it took in main on 2026-12-26, on Linux: the repo rules, the model tests of the `brain` crate, `scripts/test.test.sh`, clippy with warnings refused for the workspace, with and without `team-sync`, and for wasm32 the clippy and release build of `brain-usage`. The pull request has the counts, and says what ran again after that merge.

Not run by hand, before that merge or after it: the whole suite, the screen tests on a desktop, and anything on macOS or Windows. CI runs the first two on Linux while the pull request is a draft, and macOS and Windows once it is not. CI's Linux job, which runs the whole suite with and without `team-sync`, passed on 2026-12-26 on the head that took in main (`0be1a66c86`), [run 51911992258](https://github.com/omit-nz/brain/actions/runs/51911992258). macOS and Windows had not run then. On `faf737b69c` macOS passed, and Windows stopped at the switch test, which now expects `brain.exe`'s stand-in to be built on each switch there.

The normal dependencies of the shipped `brain` differ by two features of `rusqlite`: `limits` and `backup`. Each adds calls that brain does not make.

## What the Linux machine could not say about a 15 core Mac

- **How many seconds it saves.** The causes are in cargo and hold on both, but the Mac's times also hold many builds competing for cores, disk and memory.
- **What the slowest tenth of clippy runs was.** 577 s could be new worktrees, OpenSSL compiled again, competing builds, or one command waiting for another in the same worktree. The log's own lines would tell: `Compiling openssl-sys`, or `Blocking waiting for file lock`.
- **Linking and debug info.** macOS has another linker and keeps debug info another way.
- **SHA-2.** The gain on Apple's processors may be larger or smaller.

The features cargo resolves for macOS and Windows were checked from the Linux machine: no crate built a C library differently alone and in the workspace. The committed test rechecks only the machine it runs on. That check does not see debug info, and on macOS it differed (see "On the Mac"). Windows has had no other check.

## What to know before merging

- **Old build files stay behind.** Each existing worktree builds once more after the merge. `cargo clean` first frees what the old settings left.
- **A crate tested alone gets three features it did not ask for.** CI tests the whole workspace, where all three were already on.

## Tried and taken out: a shared model fetch

The `brain` crate's tests link a shared copy of the 33 MB embedding model into each test's home, but only when `LL_MODELS_DIR` names a folder that holds one. CI's does. At the time, on a developer's machine that named none, each test that loaded the model fetched its own.

This branch had `.cargo/config.toml` name `target/models` and had the first test fill it under a lock.

- **What it saved.** On a machine with no folder named, a 59 test sample, 19 of which load the model, went from 29.4 s to 20.9 s. Some of those tests also failed when the host answered 429 (too many requests), and that stopped. CI gained nothing, since it stages the model first.
- **What it cost.** Every start of a brain with the runtime waited on one lock and hashed 33 MB. The lock file was left in the folder CI caches and the upgrade check copies. A lock that could not be taken was passed over in silence. The `brain-index` tests used the same folder without the lock. None of it had run on Windows.
- **What is left.** The harness as it is on main. A developer gets the same saving by staging the model once and naming the folder, as CI does: `scripts/fetch-models.sh "$HOME/.cache/brain-models"`, then `export LL_MODELS_DIR="$HOME/.cache/brain-models"`. Without that, each test that loads the model fetched it, as on main at the time. Since 2027-01-01 `scripts/test.sh` stages the model itself under `target/test-models`, and no test home downloads anything.

One fault there was older and is fixed: `LL_MODELS_DIR` set to nothing was read as the folder the tests run in.

## Looked at and left alone

- **One `target/` for every worktree.** Not safe. With two copies of a small crate sharing one, the second ran the first one's program, because cargo compares file times. This is why a new worktree still compiles OpenSSL, 75 of the 105 seconds of a cold clippy on 2026-12-23.
- **Giving every dependency the same features under `-p`.** It would save up to about 30 s, once for each crate in each worktree, for a generated crate to keep in step with the lockfile. cargo's own setting for it is not stable yet.
- **Optimising SQLite.** It gave little beyond SHA-2 and makes a cold build longer.
- **The waits inside tests.** Most of the 387 s is tests that wait on daemons, some of which must run alone. Shortening them risks checking less.
