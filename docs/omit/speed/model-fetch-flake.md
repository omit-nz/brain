# Model fetch flake

`gaps::a_one_word_search_with_the_runtime_lists_the_note_holding_it` failed on test (windows-2025) because the brain it started downloaded bge-small from huggingface.co and the connection was reset.

## Cause

Two things together.

1. The models cache never held bge-small. `actions/cache` restores `.model-cache` under the fixed key `ll-core-models-0.2.3-bge-small` and does not save again after a hit. The saved entry is about 16 MB on all three systems (run 51255954166 on main: "Cache Size: ~15 MB", then "Cache hit occurred on the primary key, not saving cache"). The two bge-small files alone are 24.5 MB compressed, so the entry cannot hold them; its size fits the reranker, which the build puts in the same folder. No test writes to that folder (see 2), so a run that started without bge-small saved without it.
2. `LL_MODELS_DIR` does not reach the subprocess. The test harness removes it and `runtime::prepare` sets it to the home's own `data/models`. The harness links the shared files into the home instead (`seed_models`), but only the files the shared folder has. When it had none, the brain in each test home downloaded its own copy, through ll-core's one `curl` call with no retry.

`LL_MODEL_CACHE_DIR` is read only by the build scripts, for the reranker. It has no effect on bge-small.

So every run on every system could start with no bge-small, and any reset during those downloads could fail a test.

## Change

- `scripts/fetch-models.sh` stages the two bge-small files at ll-core's pinned revision, with `curl --retry 8 --retry-all-errors`, and checks their SHA-256. A file already there with the right bytes is kept.
- The test job in `.github/workflows/ci.yml` runs it on `LL_MODELS_DIR` after the cache is restored and before anything is built or tested. It runs whatever the cache held.
- The cache key ends in a hash of `scripts/fetch-models.sh` and `crates/brain-index/build.rs`, so new pins save a new entry. macOS and Linux share one entry, which holds the same files on both; Windows has its own.
- `crates/brain-repo-rules/tests/rules.rs`: `the_test_job_stages_the_model_before_the_tests` fails if that step is missing, skippable, or after the tests.
- `crates/brain/tests/it/main.rs`: `the_staged_model_is_the_one_ll_core_reads` fails if the script's revision is not ll-core's.
- `ARCHITECTURE.md` says where the model comes from.
- `build`, `upgrade` and `verify` in `release.yml` restore the test job's copy and save none. `brain.pkg` in `ci.yml` is built inside the test job, so it has that copy. `upgrade` also stages bge-small, and `scripts/upgrade-check.sh` puts it in the home both brains start on. `a_job_that_builds_or_runs_brain_takes_the_saved_models` holds this.

No test was skipped or dropped and no assertion changed. The shipped code is untouched.

## Ran, on Linux

- With the network cut (a dead HTTPS proxy) and an empty `LL_MODELS_DIR`, the test above fails. With the staged folder and the same dead proxy it passes, as do the other tests in `gaps`, `mcp`, `sessions` and `daemon` that start brain with the runtime, and the harness's own `seed_models` tests.
- All of `brain-repo-rules --test rules` passes. The new rule fails against main's `ci.yml`.
- `scripts/fetch-models.sh`: a fresh fetch, a second run that keeps the files, and a run that replaces a corrupt one. shellcheck passes.
- `curl` with the same retry flags got through two connection resets from a local server. That was curl alone, not the script.
- `cargo fmt --check` and workspace clippy, through the pre-commit hook.

## Not verified

- `release.yml` has not run with these changes: it runs only on a tag.
- The CI job itself, on Windows, macOS or Linux: this branch has no pull request, so CI has not run on it.
- The log of the reported failure was not found; the cause is read from the code and from the cache lines of other runs.
- The whole workspace suite was not run, as asked.
- If huggingface.co is down past every retry on a run with no saved cache, the Models step fails the job before any test starts.

## Vision

Serves principle 4 (proven end to end): a red test should mean a defect in brain. It bends none, and the person has nothing to do.
