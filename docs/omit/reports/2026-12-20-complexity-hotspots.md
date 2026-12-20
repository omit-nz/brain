# Complexity hotspots

Three files hold the hotspots: `crates/brain/src/cli.rs`, `crates/brain/src/mcp.rs` and `crates/brain/src/daemon.rs` score 51198, 33286 and 19800, each with 75 or more commits in the 26 days of history.
Baseline: 4.9% of the repository's 2624 product functions (128) are above cyclomatic complexity 15, with 8.7% above 10 and 1.4% above 25; Python scripts have the largest share (14.8% above 10), Swift the smallest (2.2%).
lizard counts every Rust `?` as a branch, 34% of all product Rust complexity, so read Rust numbers high; a changed-function check at 25 would have flagged 17 functions touched in the last week, at 10 it would have flagged 77.

Read only: this report measures the code on `origin/main` at `37430d1` (20 December 2026) and changes nothing. No lint, check, threshold or config is added.

## Baseline

One row per package, product code only, so a later run can be set beside this one. The headline number is the share of functions above cyclomatic complexity 15.

| Package | Functions | Share above 15 | Above 15 | Median CCN | 95th percentile CCN |
|---|--:|--:|--:|--:|--:|
| `crates/brain` | 909 | 6.5% | 59 | 3 | 17 |
| `crates/brain-hours` | 79 | 5.1% | 4 | 3 | 21 |
| `crates/brain-index` | 580 | 6.4% | 37 | 3 | 17 |
| `crates/brain-note` | 149 | 4.0% | 6 | 3 | 14 |
| `crates/brain-platform` | 218 | 0.5% | 1 | 2 | 7 |
| `crates/brain-reflex` | 28 | 10.7% | 3 | 3.5 | 18 |
| `crates/brain-relay` | 40 | 0.0% | 0 | 1 | 1 |
| `crates/brain-release` | 22 | 0.0% | 0 | 1 | 9 |
| `crates/brain-report` | 6 | 16.7% | 1 | 1 | 17 |
| `crates/brain-seal` | 165 | 1.2% | 2 | 1 | 7 |
| `crates/brain-serve` | 27 | 3.7% | 1 | 2 | 10 |
| `crates/brain-sync` | 94 | 0.0% | 0 | 1 | 7 |
| `crates/brain-usage` | 4 | 25.0% | 1 | 2.5 | 23 |
| `crates/brain-wire` | 64 | 0.0% | 0 | 1 | 9 |
| `mcpb` | 8 | 0.0% | 0 | 1.5 | 5 |
| `plugins/meet` | 89 | 1.1% | 1 | 2 | 8 |
| `scripts` | 142 | 8.5% | 12 | 3 | 23 |
| **Whole repository** | 2624 | 4.9% | 128 | 2 | 15 |

- Commit measured: `37430d1` on `origin/main`, the same tree as the rest of this report, checked out with `git worktree add --detach <dir> 37430d1`.
- Tool: lizard 1.26.2 on Python 3.13.18, through its Python API.
- Command: `python3 docs/omit/reports/2026-12-20-complexity-hotspots.py <dir>`, where `<dir>` is the root of that checkout. The script prints the table above and writes nothing.
- Run twice on the same checkout; the two outputs were byte for byte the same.
- The script holds the exclusion list and the test rules of the Exclusions and Tests and product sections below, plus one more: it skips `docs/`, so the script itself is never measured. At `37430d1` there is no source under `docs/`, so the rule changes nothing here.
- Package rule: a file under `crates/<name>/` or `plugins/<name>/` belongs to that crate or plugin; `mcpb/`, `pkg/`, `plugin/`, `plugin-agy/` and `scripts/` are one package each. `scripts` is not a package but holds product Python, so it has its own row and the rows add up to the whole repository.
- Not in the table: `crates/brain-repo-rules` (its code is all under `tests/`), and `pkg`, `plugin` and `plugin-agy` (no measured source: shell, JSON and Markdown only).
- Median is the plain median; the 95th percentile is the nearest rank value (the smallest CCN that 95% of the package's functions are at or below). Both are lizard's CCN, `?` included.
- The rows match the language table further down: the crates add up to the 2385 Rust functions and 115 above 15, `plugins/meet` is the 89 Swift, `scripts` the 142 Python and `mcpb` the 8 JavaScript.

## Method

- Tool: lizard 1.26.2 (`pip install lizard`), run through its Python API on Python 3.13.18. Cyclomatic complexity (CCN) and NLOC are lizard's, per function.
- Files: every git tracked file ending in `.rs`, `.swift`, `.py`, `.js`, `.mjs`, `.cjs`, `.ts` or `.tsx`. That is 399 files and 7819 functions. Untracked build output (`target/`, `.build/`) is never read.
- Churn: `git log --follow --no-merges --since=2026-09-21 -- <file>`, the count of non-merge commits touching the file in the last 90 days, renames followed. The history is shorter than 90 days: the first commit is `97d1a76` on 25 November 2026, so churn is the whole history (26 days, 1023 non-merge commits). Every measured file has churn above zero, so the "churn above zero" filter on the function list removes nothing.
- Hotspot score per file: the sum of its functions' CCN times its churn.
- Lines in the file table are the file's physical lines, test module included.

### Languages

| Language | Files | Functions | Measured |
|---|--:|--:|---|
| Rust | 355 | 7351 | yes |
| Swift | 24 | 194 | yes |
| Python | 19 | 266 | yes |
| JavaScript | 1 (`mcpb/tool/zip-check.mjs`) | 8 | yes |
| TypeScript, TSX | 0 | 0 | none in the repository |
| Shell | 30 files, 2864 lines (plus `pkg/scripts/postinstall` and two `.githooks` files) | | no: lizard has no shell reader |
| PowerShell | 4 files, 491 lines | | no: lizard has no PowerShell reader |
| SQL | 34 files, 1995 lines | | no: migrations and fixtures, no functions to measure |

The shell scripts are the larger blind spot: `scripts/install.sh`, `scripts/test.sh` and the release scripts carry real branching that this report does not see.

### Exclusions

The exclusion rule drops any path containing `fixtures/`, `testdata/`, `vendor/`, `vendored/`, `third_party/`, `dist/`, `build/`, `generated/` or `node_modules/`, any name containing `generated` or `.gen.`, and any `.d.ts`. On this tree it matched no source file: the fixture folders (`crates/brain/tests/fixtures`, `crates/brain-index/tests/fixtures`, `crates/brain-serve/tests/fixtures`) and the test vectors (`crates/brain-seal/tests/it/vectors`) hold only `.json`, `.jsonl`, `.sql` and `.md`, and there is no vendored, generated, dist or `.d.ts` source tracked. `Cargo.lock` and `plugins/meet/Package.resolved` are lockfiles, not code. `crates/brain-index/build.rs` and `plugins/meet/Package.swift` are kept as product.

### Tests and product

A function counts as a test when it is in:

- `crates/*/tests/`, `plugins/meet/Tests/`, a `*.test.py` file,
- `crates/brain-seal/fuzz/` (fuzz targets) or `crates/brain-seal/vector-tools/` (scripts that make test vectors),
- or a `#[cfg(test)] mod` inside a Rust source file. 69 files under `src/` have one; their functions are split by line range, so a file such as `crates/brain-index/src/search.rs` shows in both tables with the same churn.

That gives 2624 product functions and 5195 test functions.

## Top 30 product files by hotspot score

| # | File | Score | Sum CCN | Churn | Lines | Functions | Worst function (CCN) |
|--:|---|--:|--:|--:|--:|--:|---|
| 1 | `crates/brain/src/cli.rs` | 51198 | 483 | 106 | 2761 | 45 | `command` (95) |
| 2 | `crates/brain/src/mcp.rs` | 33286 | 374 | 89 | 2363 | 67 | `room_join` (22) |
| 3 | `crates/brain/src/daemon.rs` | 19800 | 264 | 75 | 1685 | 44 | `serve` (103) |
| 4 | `crates/brain-index/src/sessions.rs` | 18522 | 441 | 42 | 1848 | 76 | `search` (31) |
| 5 | `crates/brain-index/src/search.rs` | 12031 | 227 | 53 | 1699 | 46 | `walked` (26) |
| 6 | `crates/brain/src/connect.rs` | 8619 | 221 | 39 | 1173 | 44 | `pin` (27) |
| 7 | `crates/brain/src/room.rs` | 8235 | 183 | 45 | 1269 | 39 | `post` (23) |
| 8 | `crates/brain/src/room_watch.rs` | 7098 | 169 | 42 | 1594 | 24 | `hear` (72) |
| 9 | `crates/brain-platform/src/fs.rs` | 6902 | 203 | 34 | 1036 | 58 | `from_str` (13) |
| 10 | `crates/brain-index/src/reindex.rs` | 6750 | 250 | 27 | 1166 | 25 | `reindex` (116) |
| 11 | `crates/brain-index/src/db.rs` | 6188 | 182 | 34 | 674 | 37 | `migrate` (25) |
| 12 | `crates/brain-index/src/lib.rs` | 5082 | 121 | 42 | 655 | 24 | `written_since` (17) |
| 13 | `scripts/perf-bench.py` | 4389 | 399 | 11 | 1986 | 54 | `compare_reports` (44) |
| 14 | `crates/brain-index/src/store.rs` | 4238 | 163 | 26 | 771 | 47 | `hash_gone_paths` (18) |
| 15 | `crates/brain/src/sessions/mod.rs` | 4161 | 219 | 19 | 1091 | 38 | `command` (34) |
| 16 | `crates/brain/src/slips.rs` | 3822 | 98 | 39 | 1069 | 10 | `due` (28) |
| 17 | `crates/brain-index/src/fold.rs` | 3717 | 413 | 9 | 1378 | 54 | `fold` (75) |
| 18 | `crates/brain-hours/src/store.rs` | 3161 | 109 | 29 | 475 | 20 | `directory` (33) |
| 19 | `crates/brain/src/setup.rs` | 3088 | 193 | 16 | 741 | 20 | `run` (79) |
| 20 | `crates/brain/src/import/mod.rs` | 3087 | 147 | 21 | 867 | 32 | `classify_sources` (16) |
| 21 | `crates/brain-index/src/activity.rs` | 2192 | 137 | 16 | 596 | 28 | `slips_where` (20) |
| 22 | `crates/brain-index/src/embed.rs` | 2088 | 87 | 24 | 471 | 17 | `embed_rounds` (32) |
| 23 | `crates/brain-note/src/disclosure.rs` | 2052 | 114 | 18 | 543 | 26 | `stands_in` (20) |
| 24 | `crates/brain/src/usage.rs` | 1900 | 100 | 19 | 628 | 17 | `send_due` (27) |
| 25 | `crates/brain-index/src/upgrade.rs` | 1872 | 156 | 12 | 516 | 12 | `ready_with` (47) |
| 26 | `crates/brain-index/src/floors.rs` | 1660 | 166 | 10 | 631 | 26 | `floors_in_force` (19) |
| 27 | `crates/brain/src/hours_cmd.rs` | 1649 | 97 | 17 | 395 | 16 | `turn` (21) |
| 28 | `crates/brain-index/src/infer.rs` | 1584 | 132 | 12 | 917 | 40 | `ask` (17) |
| 29 | `crates/brain/src/hours_bridge.rs` | 1494 | 83 | 18 | 344 | 11 | `pass` (32) |
| 30 | `scripts/slips-replay.py` | 1474 | 134 | 11 | 399 | 22 | `week` (25) |

## Top 10 test files by hotspot score

| # | File | Score | Sum CCN | Churn | Lines | Functions | Worst function (CCN) |
|--:|---|--:|--:|--:|--:|--:|---|
| 1 | `crates/brain-repo-rules/tests/rules.rs` | 25542 | 473 | 54 | 2896 | 127 | `compiles_from_the_cache` (19) |
| 2 | `crates/brain/tests/it/mcp.rs` | 24288 | 276 | 88 | 3631 | 184 | `flood` (7) |
| 3 | `crates/brain-index/tests/it/store.rs` | 10080 | 280 | 36 | 4041 | 172 | `withheld_note_scrubs_confirmed_words_from_copies_v_backups_unreadable_and_legacy_archive` (11) |
| 4 | `crates/brain-repo-rules/tests/source.rs` | 8880 | 240 | 37 | 1807 | 68 | `cfg_predicates` (16) |
| 5 | `crates/brain/tests/it/daemon.rs` | 8400 | 168 | 50 | 2357 | 123 | `the_daemon_catches_up_after_a_burst_an_atomic_save_and_a_folder_rename` (5) |
| 6 | `crates/brain/tests/it/connect.rs` | 5280 | 120 | 44 | 2128 | 102 | `connect_installs_the_plugin_beside_the_mcp_server` (3) |
| 7 | `crates/brain-index/tests/it/fold.rs` | 4329 | 333 | 13 | 4231 | 161 | `a_lost_brain_db_is_folded_from_the_newest_copies_as_a_restore` (14) |
| 8 | `crates/brain/tests/it/main.rs` | 4275 | 75 | 57 | 867 | 55 | `seed_models` (6) |
| 9 | `crates/brain/tests/it/room_watch.rs` | 3616 | 113 | 32 | 1218 | 68 | `start` (5) |
| 10 | `crates/brain-index/src/search.rs` | 3551 | 67 | 53 | 1699 | 31 | `a_pool_is_hydrated_in_its_order_without_what_the_view_leaves_out` (8) |

Test code is flat: 27 of 5195 test functions (0.5%) are above CCN 10 and none above 25. The highest are the checkers in `crates/brain-repo-rules/tests/rules.rs` and `source.rs`, which parse source text and are closer to product code than to tests.

## Top 30 product functions by complexity

All 30 are in files with churn above zero. The fifth column takes out each Rust `?` and `where`, which lizard counts as branches (see the spot check); for Python it is the same as CCN.

| # | Function | File:line | CCN | CCN less `?` and `where` | NLOC | File churn |
|--:|---|---|--:|--:|--:|--:|
| 1 | `reindex` | `crates/brain-index/src/reindex.rs:154` | 116 | 65 | 406 | 27 |
| 2 | `serve` | `crates/brain/src/daemon.rs:525` | 103 | 96 | 398 | 75 |
| 3 | `command` | `crates/brain/src/cli.rs:794` | 95 | 64 | 224 | 106 |
| 4 | `run` | `crates/brain/src/setup.rs:72` | 79 | 54 | 214 | 16 |
| 5 | `fold` | `crates/brain-index/src/fold.rs:153` | 75 | 34 | 161 | 9 |
| 6 | `hear` | `crates/brain/src/room_watch.rs:438` | 72 | 68 | 379 | 42 |
| 7 | `ready_with` | `crates/brain-index/src/upgrade.rs:57` | 47 | 26 | 101 | 12 |
| 8 | `status` | `crates/brain/src/cli.rs:2094` | 45 | 35 | 261 | 106 |
| 9 | `compare_reports` | `scripts/perf-bench.py:1706` | 44 | 44 | 84 | 11 |
| 10 | `build_index` | `crates/brain-index/src/upgrade.rs:403` | 40 | 10 | 96 | 12 |
| 11 | `claim` | `crates/brain-index/src/identity.rs:64` | 39 | 39 | 163 | 1 |
| 12 | `take` | `crates/brain/src/sessions/parse.rs:213` | 39 | 39 | 113 | 6 |
| 13 | `frontmatter` | `crates/brain-note/src/guard.rs:202` | 37 | 36 | 90 | 2 |
| 14 | `bench_rooms_surface` | `scripts/perf-bench.py:940` | 37 | 37 | 174 | 11 |
| 15 | `main` | `scripts/push-wake.py:245` | 35 | 35 | 117 | 3 |
| 16 | `command` | `crates/brain/src/sessions/mod.rs:401` | 34 | 16 | 78 | 19 |
| 17 | `directory` | `crates/brain-hours/src/store.rs:231` | 33 | 9 | 66 | 29 |
| 18 | `embed_rounds` | `crates/brain-index/src/embed.rs:343` | 32 | 9 | 121 | 24 |
| 19 | `pass` | `crates/brain/src/hours_bridge.rs:174` | 32 | 11 | 72 | 18 |
| 20 | `bench_daemon_surface` | `scripts/perf-bench.py:769` | 32 | 32 | 145 | 11 |
| 21 | `search` | `crates/brain-index/src/sessions.rs:546` | 31 | 14 | 97 | 42 |
| 22 | `sync` | `crates/brain/src/import/follow.rs:85` | 31 | 16 | 167 | 12 |
| 23 | `build_store` | `crates/brain-index/src/upgrade.rs:239` | 30 | 10 | 81 | 12 |
| 24 | `rows` | `crates/brain-reflex/src/store.rs:173` | 30 | 2 | 47 | 8 |
| 25 | `import_learning_loop` | `crates/brain/src/cli.rs:2381` | 30 | 13 | 118 | 106 |
| 26 | `records` | `crates/brain-index/src/reindex.rs:709` | 29 | 3 | 44 | 27 |
| 27 | `extract_key_metrics` | `scripts/perf-bench.py:1629` | 29 | 29 | 63 | 11 |
| 28 | `add` | `crates/brain-index/src/fold.rs:709` | 28 | 11 | 71 | 9 |
| 29 | `apply` | `crates/brain/src/clients_cmd.rs:77` | 28 | 13 | 57 | 9 |
| 30 | `due` | `crates/brain/src/slips.rs:54` | 28 | 26 | 99 | 39 |

## Spot check of five of the worst

I read the five highest product functions and counted their tokens with lizard's own Rust tokenizer.

| Function | CCN | `?` | match arms (`=>`) | `if` | `&&` `\|\|` | Reading |
|---|--:|--:|--:|--:|--:|---|
| `reindex` `crates/brain-index/src/reindex.rs:154` | 116 | 51 | 14 | 21 | 21 | A 444 line pass of fallible steps. Without the `?` it is 65, still the largest pass in the index, but less than half the shown number is real branching. |
| `serve` `crates/brain/src/daemon.rs:525` | 103 | 7 | 16 | 48 | 38 | The real one. Its own branching is high, and the closures it holds (`wait_for`, the `rebuild` closure at line 578) are counted into it, as lizard folds closures into the enclosing function. 96 without `?`. |
| `command` `crates/brain/src/cli.rs:794` | 95 | 31 | 68 | 5 | 1 | A flat dispatch: one `match cli.command` with one arm per subcommand, most of them one call. Each arm after the first adds one, so the number measures the size of the command list, not tangled logic. |
| `run` `crates/brain/src/setup.rs:72` | 79 | 25 | 28 | 24 | 18 | Guided setup: each answer is merged from a flag, the saved config and a question, as `match` on `Option` with guarded arms. 54 without `?`; real branching, mostly in a repeated pattern. |
| `fold` `crates/brain-index/src/fold.rs:153` | 75 | 41 | 3 | 14 | 9 | Mostly fallible SQL and file steps. 34 without `?`, so more than half the number is error propagation. |

Two smaller cases show the `?` effect at its plainest: `rows` in `crates/brain-reflex/src/store.rs:173` scores 30 with 28 `?` (a row mapping of `r.get(i)?`), and `slips_where` in `crates/brain-index/src/activity.rs:534` scores 20 and is 1 without them.

Where lizard miscounts, checked on small samples as well as these functions:

- Rust `?`: every error propagation operator adds one. This is 3659 of the 10762 product Rust CCN (34%). It is the largest distortion in this report, and it lands on code that is linear and fallible, such as SQL row mapping and pipelines.
- Rust match arms: each arm after the first adds one; `A | B` in one arm does not. A big dispatch `match` therefore reads as complex though it is flat (`command` above).
- Rust closures: a closure's branches are counted into the enclosing `fn`, so a function that builds callbacks (`serve`, `hear` in `crates/brain/src/room_watch.rs:438`) carries their complexity.
- Rust macros: tokens inside a macro call are read as code, so `&&` and `||` inside `assert!`, `ensure!` or `format!` arguments add one; a `matches!` pattern adds nothing. Derive macros (the clap command line, serde) expand to code lizard never sees.
- Rust `where`: a `where` clause adds one. Only 3 product functions have one, so it changes nothing here.
- JSX: there is no TSX or JSX in the repository, so this does not apply.
- Python: every `for` and `if` in a comprehension adds one, and a `case _:` wildcard counts as a branch.
- Swift: `guard` and each `case` add one, but `??`, optional chaining `?.` and `try?` do not, so Swift reads low next to Rust for the same shape of code.

## Share of product functions above each threshold

| Language | Functions | Median CCN | Above 10 | Above 15 | Above 25 |
|---|--:|--:|--:|--:|--:|
| Rust | 2385 | 2 | 204 (8.6%) | 115 (4.8%) | 32 (1.3%) |
| Rust, without `?` and `where` | 2385 | | 90 (3.8%) | 36 (1.5%) | 12 (0.5%) |
| Swift | 89 | 2 | 2 (2.2%) | 1 (1.1%) | 0 (0.0%) |
| Python | 142 | 3 | 21 (14.8%) | 12 (8.5%) | 6 (4.2%) |
| JavaScript | 8 | 1.5 | 0 (0.0%) | 0 (0.0%) | 0 (0.0%) |
| All product | 2624 | | 227 (8.7%) | 128 (4.9%) | 38 (1.4%) |

For tests: Rust 23 of 4966 above 10 (0.5%), 5 above 15, none above 25; Python 4 of 124 above 10; Swift none.

## What a check on changed functions would have flagged

The later check is meant to look only at changed functions. A function counts as changed in a window when `git blame` at `HEAD` dates any line in its range inside the window. This misses a change that only deleted lines and counts a moved function as changed.

| Product functions changed | Count | Above 10 | Above 15 | Above 25 |
|---|--:|--:|--:|--:|
| Last 30 days (since 21 November) | 2624 | 227 | 128 | 38 |
| Last 14 days (since 7 December) | 1787 | 185 | 107 | 35 |
| Last 7 days (since 14 December) | 902 | 77 | 44 | 17 |
| Last 7 days, Rust without `?` and `where` | 902 | 40 | 20 | 11 |

The 30 day window is the whole history, since the first commit is 25 November, so every product function changed in it and the row equals the full counts. By language for the 30 days: Rust 204, 115 and 32; Python 21, 12 and 6; Swift 2, 1 and 0; JavaScript none. In the last 7 days no Swift or JavaScript product function changed; Rust had 70, 39 and 13 and Python 7, 5 and 4.

Read with the spot check: at 10 the check would fire on about one changed function in twelve, and many of those are Rust functions whose count is mostly `?`. At 25 it would have flagged 17 changed functions in the last week, and the top of that list (`reindex`, `serve`, `setup::run`, `hear`) is code a reader would also call complex, though `command` in `cli.rs` is a flat dispatch. A check that subtracts `?` before comparing would cut the Rust count by half or more at every threshold.
