# The scrub branch, with main and the six follow-up fixes

Branch `cloud/417`: the scrub branch, `main` at `3fa88b4` merged in, then the six scrub fixes from `screen-t5c-scrub-followup`.

## Conflicts

- `ARCHITECTURE.md`: `main`'s version stands, with one line for `brain-screen`. What the branch's longer line said is now in `crates/brain-screen/CONTEXT.md`, because `main` requires a `CONTEXT.md` and a `CLAUDE.md` in every crate.
- `crates/brain-repo-rules/tests/source.rs`: the layer list keeps both sides. `brain-screen` comes after `brain-hours`, before `brain-money` and `brain-work`.

## Fixes

The follow-up branch also holds the screen store and its deletes. Those are not here: only its last six commits touch the scrub, and only they were taken. The scrub's source and test files are byte for byte those of the follow-up branch.

For each fix, its tests were run on the source just before it, then with it. The counts are of the `brain-screen` test binary.

| Fix | Commit | From | Before | After |
| --- | --- | --- | --- | --- |
| Close the second read's leaks | `c569c0a` | `6c22f00` | 19 failed | 84 passed |
| Keep a name glued to an address by a colon | `d4e1c69` | `dd145ce` | 6 failed | 89 passed |
| Read brackets, raw paths and glued names | `5bdb4cd` | `30a7786` | 5 failed | 92 passed |
| Scan a title blanked both ways | `ab5090a` | `e830775` | 2 failed | 93 passed |
| Address heads spend no code window words | `a1db842` | `57d6977` | 1 failed | 93 passed |
| Hide a title whole when text is glued to an address | `156f40e` | `da326b5` | 9 failed | 96 passed |

- The last fix adds `glued_address`, which does not exist before it. For its run before the fix, the test lines that call it were left out, so the 9 failures are of `scrub_title` alone.
- Some of the failures are older tests in `scrub.rs` whose expected text the fix changes, mostly to `[SECRET]`. Every fix also has a failing test in `scrub_followup.rs`.
- The last fix removes code the fourth and fifth added. Their tests stay and pass.
- What the last fix costs: a title such as `URL:https://a.example/x` or `view-source:https://a.example/x` is now hidden whole.

## Run on Linux

- `brain-screen` and `brain-repo-rules`: 255 passed, 1 skipped (`every_shipped_step_is_released`, which the release workflow runs on its tag).
- `cargo fmt --all --check`, and clippy over the workspace with warnings as errors, for the shipped build and for `team-sync`: clean. The reranker model could not be fetched, so clippy ran with placeholder files named by `LL_RERANKER_MODEL_PATH` and `LL_RERANKER_TOKENIZER_PATH`. No test result here comes from a build with them.
- The commit hooks ran on every commit.

## Not run

- macOS and Windows: nothing.
- Anything that needs the model: the tests of `brain-index` and of every crate above it, `brain` included. The only changes to those crates are `main`'s own.
- The desktop screen tests under X11 and GNOME.
- CI. `ci.yml` has no `workflow_dispatch`, so it cannot be dispatched on this branch as it stands: it runs on a pull request, the merge queue or a push to `main`.
