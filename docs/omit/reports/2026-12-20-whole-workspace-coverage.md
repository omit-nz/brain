# Whole-workspace test coverage, per package (2026-12-20)

- **Whole workspace: 88.9% of executable lines covered (29,494 of 33,186), across every package a coverage tool could run.**
- **TypeScript: none in the workspace (0 lines). Rust: 89.9% (27,783 of 30,888), all 15 crates. Python scripts: 74.0% (1,670 of 2,257). JavaScript: 100% (41 of 41).**
- **Lines in packages with no tests at all: 1.2% (393 of 33,186), two Python scripts. Every Rust crate has tests. Swift, shell and PowerShell were not measured (about 1,900 more lines, below).**

Measured on `main` at `94a5e54`, on Linux x86_64, 20 December 2026. Each crate was run twice, and both runs gave the same test results.

## Before reading the numbers

- **The brief did not match the repository.** It named pnpm 11, vitest and `apps/core`. This repository has no pnpm workspace, no `package.json` outside `mcpb/tool`, no vitest, no TypeScript and no `apps/core`, and README.md has no pnpm install step. The 18 December figures (98.6% for `apps/core`, 96.9% for `brain`) could not be traced to anything in this repository, so this report does not compare against them. Today `brain` is 90.6% on the counting below, or 92.0% as `cargo llvm-cov`'s JSON summary counts it.
- **18 of 3,260 Rust tests failed, all because this machine runs as root.** Each one takes away a file permission and expects a refusal, and root ignores permissions. All 14 `brain` failures pass when the same test binary runs as an unprivileged user. The other 4 (3 in `brain-index`, 1 in `brain-note`) are the same kind of test and were not re-run that way. The error paths those tests cover count as uncovered here, so the Rust figures are slightly low.
- **Only Linux code is counted.** Code behind `cfg(target_os = "macos")` or `"windows"` is never compiled here, so it is neither covered nor counted. This lowers `brain-platform` most. CI also runs on macOS and Windows, which this report does not.

## Per package

Rust lines are the `DA` lines of `cargo llvm-cov` (0.9.4) lcov output, counting only the crate's own source files and leaving out inline `#[cfg(test)]` modules (see Exclusions). "Tests" is the nextest total, plus any skipped.

| Package | Language | Executable lines | Covered lines | % | Tests passed / failed | Note |
|---|---|---:|---:|---:|---|---|
| brain | Rust | 15,067 | 13,656 | 90.6 | 1,684 / 14 | 14 failures are root-only (all pass unprivileged). 92.7% with inline test modules counted. |
| brain-index | Rust | 8,264 | 7,666 | 92.8 | 819 / 3 (10 skipped) | 3 failures are permission tests under root. 93.6% with inline test modules. |
| brain-note | Rust | 2,031 | 1,886 | 92.9 | 196 / 1 | 1 failure is a permission test under root. |
| brain-seal | Rust | 1,074 | 923 | 85.9 | 78 / 0 | Fuzz targets (`fuzz/`) are outside the workspace and not run. |
| brain-platform | Rust | 1,025 | 659 | 64.3 | 85 / 0 (1 skipped) | Linux build only: macOS and Windows code is not compiled here. 68.1% with inline test modules. |
| brain-hours | Rust | 1,015 | 989 | 97.4 | 85 / 0 | |
| brain-sync | Rust | 699 | 493 | 70.5 | 60 / 0 | |
| brain-reflex | Rust | 486 | 445 | 91.6 | 29 / 0 | |
| brain-wire | Rust | 362 | 362 | 100.0 | 28 / 0 | |
| brain-serve | Rust | 308 | 299 | 97.1 | 33 / 0 | |
| brain-release | Rust | 279 | 273 | 97.8 | 27 / 0 | |
| brain-relay | Rust | 166 | 20 | 12.0 | 7 / 0 | Lowest-covered crate. |
| brain-report | Rust | 77 | 77 | 100.0 | 11 / 0 | |
| brain-usage | Rust | 35 | 35 | 100.0 | 7 / 0 | Its Worker shell (`src/shell.rs`, wasm32 only) is not compiled here. |
| brain-repo-rules | Rust | 0 | 0 | n/a | 93 / 0 (1 skipped) | Test-only crate: `src/lib.rs` is empty and its tests check the repository. |
| scripts (Python, tested) | Python | 1,864 | 1,670 | 89.6 | 6 test files, all exit 0 | `clearing-rollback-check` 92%, `eval-search` 93%, `miss-e2e` 96%, `perf-bench` 87%, `slips-replay` 94%, `windows-runtime` 85%. |
| scripts/push-wake.py | Python | 271 | 0 | 0.0 | no tests | Manual proof script, run by hand. |
| scripts/room-wake.py | Python | 122 | 0 | 0.0 | no tests | Manual benchmark script. |
| mcpb/tool (zip-check.mjs) | JavaScript | 41 | 41 | 100.0 | 9 / 0 (`verify-mcpb.test.sh`) | No vitest; measured with V8 coverage and c8. c8 counts every physical line. |
| **Rust total** | Rust | **30,888** | **27,783** | **89.9** | 3,242 / 18 | |
| **Whole workspace (measured)** | all | **33,186** | **29,494** | **88.9** | | |

Rust totals as the tools report them, for comparison:

| Counting | Lines | Covered | % |
|---|---:|---:|---:|
| lcov `DA` lines, inline test modules left out (headline) | 30,888 | 27,783 | 89.9 |
| lcov `DA` lines, inline test modules counted | 37,156 | 34,009 | 91.5 |
| `cargo llvm-cov` JSON summary `lines` | 39,831 | 36,244 | 91.0 |

The JSON summary counts more lines per file than the lcov export from the same run. The headline uses lcov because it gives one figure per line, which is what lets inline test modules be taken out.

## How it was run

- Rust 1.99.1 from `rust-toolchain.toml`, `cargo-llvm-cov` 0.9.4, `cargo-nextest` 0.9.154, ONNX Runtime from `scripts/fetch-ort.sh`, `CARGO_PROFILE_DEV_DEBUG=line-tables-only` as in CI.
- One crate at a time: `cargo llvm-cov nextest -p <crate> --locked --ignore-run-fail`, once with `--json` and once with `--lcov`. The default features were used, as `scripts/test.sh` uses them. No run came near the 20 minute limit; the slowest was `brain` at about 5 minutes, with the build.
- Python: `coverage run` (coverage.py 7.18.0) on each `scripts/*.test.py`, with subprocess measurement on, because most of these tests run their script as a child process. `slips-replay.test.py` used the instrumented `brain` binary, as CI uses its own build.
- JavaScript: `npm ci --ignore-scripts --prefix mcpb/tool`, then `scripts/verify-mcpb.test.sh` under `NODE_V8_COVERAGE`, reported with c8 10.1.3.
- The first attempt at seven crates (`brain`, `brain-hours`, `brain-index`, `brain-reflex`, `brain-serve`, `brain-sync`, and `brain-note`'s report) failed. The build of `ll-core` downloads a model, and the session's network refused Hugging Face's download host. That host was allowed and those crates were re-run; the figures above come from the complete runs. Nothing in the repository was changed.

## Exclusions

- **Inline `#[cfg(test)]` modules in `src/`**: 6,268 lines across `brain` (4,487), `brain-index` (1,495), `brain-platform` (123), `brain-hours` (65), `brain-reflex` (57), `brain-serve` (34) and `brain-note` (7). They are test code, and 99.6% of their lines count as covered, so they would inflate the figure. They were found by brace matching from `#[cfg(test)]` to the end of the `mod` block.
- **Test code in `tests/`**: left out by `cargo llvm-cov`'s default filter, as are dependencies and the standard library.
- **Generated code**: Rust code generated by build scripts sits in `target/` and is outside every crate's source tree. There is no other generated code in the repository.
- **Vendored code, dist, d.ts**: none in the repository. `mcpb/tool/node_modules` (installed by `npm ci`) is not counted.
- **Build scripts**: `crates/brain-index/build.rs` (about 68 lines) runs at build time, and no test measures it.
- **The Python test files** (`*.test.py`) are not counted as code under test.
- **SQL migrations** (34 `.sql` files), Markdown, JSON and TOML: not executable lines.

## Not measured

| Package | Language | Size (non-blank, non-comment lines, by `grep`, not a coverage tool) | Why |
|---|---|---:|---|
| plugins/meet `MeetCore` | Swift | 736 (tests: 765) | `Package.swift` needs macOS 26 and Swift 6.2. No Swift toolchain here; CI runs `swift test` on macOS only. |
| plugins/meet `brain-meet` | Swift | 394 | Same; its own manifest says no test can build it (microphone, audio tap, models). No tests. |
| scripts/*.sh | shell | 624 in 16 scripts | No line-coverage tool for shell is installed. 11 have a `.test.sh`; `build-pkg.sh`, `commit-msg.sh`, `install-meet.sh`, `no-dashes.sh` and `sign-mcpb.sh` have none of their own (some are run by other tests and CI). |
| scripts/*.ps1 | PowerShell | 164 | No PowerShell here. |
| pkg/scripts/postinstall | shell | 22 | Tested by `postinstall.test.sh` (macOS installer); not measured. |
| Feature-gated Rust | Rust | about 200 | `brain`'s `sync.rs`, `sync_actor.rs`, `sync_http.rs` and `sync_verify.rs` (152, the `team-sync` feature, which CI tests in a separate step) and `brain-usage`'s `src/shell.rs` (50, wasm32 only) are not compiled with default features on Linux. Files that hold only declarations (`lib.rs` module lists, traits, types) have no executable lines and are not missing. |
| macOS and Windows Rust | Rust | unknown | Not compiled on Linux, so it has no line count here. |
| Fuzz targets | Rust | 5 files | `crates/brain-seal/fuzz` is outside the workspace; CI only checks that it builds. |

If the Swift, shell and PowerShell lines above were all counted as uncovered, the whole-workspace figure would fall to about 84% (29,494 of 35,126). This is a rough bound, because those line counts come from `grep`, not from a coverage tool.
