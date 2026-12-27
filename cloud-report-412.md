# PR #412: waits in the tests

Branch `cloud/412`, from `prep/412` (8bef069f).

## State

- Built and tested on Linux. Every test that can pass without the embedding model and the reranker passes.
- **One test of this PR has not passed here: `parent_gone::a_save_in_flight_when_the_parent_goes_is_finished`.** It was rewritten like the others, but it needs a model, so its new form is unproven.
- No CI run was started. `ci.yml` has no `workflow_dispatch`: it runs on a pull request, the merge queue and a push to `main`, so this branch starts none by itself.

## What changed

1. **A test that was red on any machine.** `lines_held_by_a_full_stderr_are_dropped_until_it_drains` looked for "is not traced". With `main` merged in, the line reads "was not traced", so the test waited 20 s for words that are never written. It now looks for the words that are.
2. **Fixed waits.** A debug build now says the steps it comes to in the file `BRAIN_TEST_STEPS` names, and stops at gates a test opens (the existing `wait_at_gate`). Release builds do neither.

| Was | Now |
| --- | --- |
| Sleep 1.5 s or 4 s, then the helper is taken as settled | It has looked at its parent twice and gone on |
| Save paused 1 to 60 s | Save held at a gate, let go once the server says it waits for it |
| Store held for 2.5 s, to land inside a 5 s wait | Record held at a gate, let go once the server waits for its records |
| Store held for 6 s, so the record gives up | Let go once the record is given up on |
| Late calls given 1 s, then threads counted | Counted once the server has taken every late call |
| Replies left unread for 1 s, inside rmcp's 2 s | Read at a gate before those 2 s begin |
| Five calls must take under 2.5 s | Exactly one line was waited for |
| Newer brain sleeps 4 s | It answers when the test says so |
| Watch thread given 200 ms to settle and 2 s to end | Dropped after its first look, with the next an hour off |
| Windows: 50 ms so two start times differ | Started again until they do |

`BRAIN_TEST_SAYING_PAUSE_MS`, which this PR added, is gone: a gate replaces it. `BRAIN_TEST_LAST_WAITS_MS` puts the server's own closing bounds out of reach in tests that are not about them.

**What still uses a clock.** Loops that look again every 20 to 50 ms, and one 90 s deadline that gives up on a helper that hangs. The two tests of the 30 s bound wait for the real 30 s. A machine so slow that a working helper takes 90 s would still fail.

## Checked

| Check | Result |
| --- | --- |
| `brain`, `brain-platform`, `brain-repo-rules` | 2613 run, 2566 passed, 47 failed |
| `brain` with `team-sync` | 2340 run, 2293 passed, the same 47 failed |
| The same suite before any change | 48 failed: these 47 and the test in 1 |
| This PR's tests on one core shared with six busy loops | 39 of 39 passed |
| The same tests three times over, 40 at once, without the two of the 30 s bound | All passed |
| Clippy: Linux workspace; `brain` for Windows (gnu); `brain-platform` for Windows (msvc) and macOS | Clean |

The 47 failures:

- 31 need a model, `a_save_in_flight_when_the_parent_goes_is_finished` among them. The other 30 are not this PR's tests.
- 16 expect a file to be unreadable, and the suite ran as root, which reads everything. All 16 passed when run as an ordinary user.

**Able to go red.** With each guard taken out in turn (18 changes to the code), every test aimed at that guard failed. They cover each rewritten test but `a_save_in_flight_when_the_parent_goes_is_finished`. Hangs were cut off at 45 s there, not 90 s.

## Not run

- macOS and Windows: nothing was run. The Windows-only tests changed here (`a_stand_in_ends_when_its_app_goes` and those in `process.rs`) were only compiled. The macOS build of `brain` itself was not compiled.
- Anything needing the embedding model or the reranker. The build held a placeholder for the reranker, since its host is refused too.
- Crates this work does not touch, beyond clippy.
