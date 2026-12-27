# PR #384: the two X11 patches on `cloud/384`

The X11 tests compile and pass on Linux under a real Xvfb started with `-noreset`.
CI has not run on this branch.

## Commits, on top of `prep/384` (4235818)

| Commit | What |
|---|---|
| 3000904 | The mend, as given |
| 948aea4 | The waits, as given |
| db219fa | A fix the mend needed, below |

Both patches applied with no conflict.

## The fix

The mend's `src/screen/linux/x11/tests.rs` wrote files directly. The repo rule
`file_writes_live_in_the_platform_crate` scans everything under `src`, tests included, so it failed and
would have failed CI. Now:

- The cgroup fixture is written with `brain_platform::fs::create_new`.
- `a_full_socket_queue_is_not_waited_on` moved to `tests/it/screen_x11.rs` and connects with
  `X11::connect`. It still guards the connect: made blocking again in a scratch copy, the test hangs.

## What ran, on Linux

| Check | Result |
|---|---|
| Screen tests under Xvfb `-noreset`, final code | 40 of 40 pass, 20 of them X11 |
| X11 tests alone, five more runs, before the fix | 20 of 20 each time |
| Screen tests under headless GNOME Wayland | 32 of 32 pass, with a private system bus |
| `brain-platform` and `brain-repo-rules` | 298 of 298 pass |
| Every crate but `brain` | 2303 of 2358 pass, 55 need the model |
| `brain` | 2273 of 2303 pass, 30 need the model |
| `cargo fmt`, and clippy on the workspace with and without `team-sync` | clean |

- 21 of the passes (5 and 16) are tests of unreadable files. They fail as root, which reads everything,
  and pass without that privilege.
- The 30 in `brain` fail the same way on `prep/384` without the patches.
- Clippy and the test builds used a blank stand-in for the reranker, so nothing here says the model works.

## Not run

- macOS and Windows: nothing was built or tested there.
- The 85 tests that need the embedding model or the reranker; their host is refused here.
- The tests of the `team-sync` build (it was only linted), the doc tests and the fuzz target check.
- CI. `ci.yml` has no `workflow_dispatch`, so it can't be dispatched on this branch. It runs on a pull
  request, in the merge queue or on a push to main.

## Still waits by the clock

No X11 test sleeps. `screen_linux.rs` (lines 268, 459 and 717) and `screen_wayland.rs` (line 229) still
do; neither patch touches them.
