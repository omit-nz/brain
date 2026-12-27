# Report: #251, the runner cap rule

Branch `cloud/251`, from `prep/251` at `4e4915b`. Only `crates/brain-repo-rules/tests/rules.rs` changes.

## Commits

- `a19e1b9`: the mend, as given.
- `67c236d`: one addition. The mend drops every `KEY:`, which also hid `${KEY:=6}`, and that does set
  the variable. It is refused again. A comment that only says `KEY:` has a case of its own.

## New cases, red on the old rule

| Case | Old rule |
| --- | --- |
| a script that names a workflow by its path | red: counted as a build |
| a comment that only says `KEY:` | red: counted as a cap |
| planted workflow text with `KEY: 8` | red: counted as a cap |
| a direct `cargo-nextest` call | red: not seen as a test run |
| a flag on a direct `cargo-nextest` call | red: not refused (see below) |
| `ci.yml` passes before anything is planted | red: refused |

The old rule refuses `ci.yml` itself, which hides the flag case. To see it red, the old rule was given
`actions/cache/restore` and `scripts/ci-queue.test.sh` was left out.

`${KEY:=6}` is red on `a19e1b9`, not on the old rule, which refused it.

## Run, on Linux

- `brain-repo-rules`: 162 passed, 1 ignored. Format, clippy on this crate and the dash check pass.
- A local trial merge with main at `3fa88b4`: no conflict, 164 passed, 1 ignored. Not pushed;
  `prep/251` is behind main.
- Script tests: `ci-queue`, `changed`, `keep-macs`, `queue-proved`, `rerun-unacquired`,
  `requeue-unacquired`, `test` and `hooks` pass.
- `brain-names`, `brain-relay`, `brain-release`, `brain-report`, `brain-seal`, `brain-usage` and
  `brain-wire` pass.
- `brain-note` and `brain-platform`: three tests failed under `cargo test` as root, and each passes
  alone as an ordinary user. One needs a folder root cannot read; two read a variable that another
  test in the same process sets, and nextest gives each test its own process.
  - `vault::an_unreadable_folder_is_skipped_and_the_walk_goes_on`
  - `dialog::outside_macos_a_window_is_unsupported`
  - `dialog::with_no_stand_in_there_is_something_to_ask_only_where_windows_open`

`cargo test` was used throughout, as nextest was not installed.

## Not run

- macOS and Windows.
- `brain-index` and all that builds on it (`brain`, `brain-hours`, `brain-money`, `brain-reflex`,
  `brain-serve`, `brain-sync`, `brain-work`): the build fetches a model from a host refused here.
- Clippy over the workspace, for the same reason.
- The other script tests, and the `team-sync` build.
- CI. `ci.yml` has no `workflow_dispatch`, so a run cannot be dispatched, and a push to this branch
  starts none. It needs a pull request or the merge queue.
