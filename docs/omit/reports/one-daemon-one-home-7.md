# One daemon, one home: report, seventh round

- Branch: `fix/one-daemon-one-home`, one commit on top of `db42dbffc9431651a4fb50d2a5534169f3f53f1b`, pushed as a fast forward. The head had not moved.
- Head: `837fd019a11321e30606cbb4fa3bf1d341806d6b`
- `git diff --shortstat db42dbff`: `7 files changed, 138 insertions(+), 87 deletions(-)`. In the source of the two crates alone: 52 added, 38 removed.
- `git diff --shortstat 49ed50ff` (the merge base with main): `12 files changed, 640 insertions(+), 21 deletions(-)`
- main is now at `40b26d6efe6ffc56fe03b86ee1839ba46273811f`. The branch merges with it without a conflict (`git merge-tree`). I merged nothing and ran nothing on that merge.
- No pull request was opened.

**All nine points are done, and none was wrong. No test fails. Nothing ran on a Mac or on Windows.**

## One change of behaviour to know of

When launchd itself refuses a start, the old reply ended "do not try again", with no exception. It now says "do not try again to turn it on unless they ask for it", as the other refusal does, because one function (`not_turned_on` in `mcp.rs`) now writes both. If you want the harder words back there, that is one more branch in it.

## The points

1. **Done.** `updating_refused()` now returns what to say, or nothing where a start would not be refused. The words come from `not_turned_on`, which asks `service::is_another_brains`. `turn_updating_on` uses the same function. The log keeps the reason as before.
2. **Done.** The reply says "do not start it yourself, give no command", and what must not be tried again is "to turn it on".
3. **Done.** Whether the index opens is asked once, after any failed start.
4. **Done.** The new words are below.
5. **Done.** The window leaves the promise out where `updating_refused()` says so. Linux and Windows keep the text they had.
6. **Taken, in the same number of lines.** `said()` no longer looks for words in the text. When a window's outcome is read, a config is there and no daemon runs, it asks `updating_refused()`, which writes a line only where a start is refused. So the line can now also come with another outcome, such as "brain was set up another way", and is true there too.
7. **Done.** Both calls are gone and the doc comment says it. The Linux test that asked `check_owner` alone now asks `start` and `stop` too.
8. **Done.** The file is 8,909 bytes, so 91 are free under the limit of 9,000. The paragraph now reads:

   > `brain start`, `brain stop` and an update's restart change the daemon's launchd agent, only on macOS in Phase 1 and only when `HOME` is the account's home in the user database (debug: `BRAIN_TEST_ACCOUNT_HOME`). On Linux and Windows start and stop say so (start: `start_outside_macos_says_so`), `brain daemon` runs by hand, and an update finds no agent. Launchd tests run on macOS only, on a stub in `BRAIN_LAUNCHCTL`.
9. **Done.** The test now has three cases: the throwaway home, the login item of another brain, and a login item that cannot be read.

## The exact words

**The setup window's question, where a start would be refused:**

> brain will be set up for NAME, with its notes folder at FOLDER.

Everywhere else, as before:

> brain will be set up for NAME, with its notes folder at FOLDER, and runs in the background from then on.

**The setup reply, another brain's daemon:**

> brain is set up for NAME. Usage counts are off. The background updating on this computer is not this brain's to turn on, so it was left as it is. Say so in plain words, do not start it yourself, give no command, and do not try again to turn it on unless they ask for it.

**The setup reply, any other refusal:**

> brain is set up for NAME. Usage counts are off. brain could not turn its background updating on from here. Say so in plain words, do not start it yourself, give no command, and do not try again to turn it on unless they ask for it.

"off" is "on" where they kept the counts on.

**`turn_updating_on`, another brain's daemon:**

> The background updating on this computer is not this brain's to turn on, so it was left as it is. Say so in plain words, do not start it yourself, give no command, and do not try again to turn it on unless they ask for it.

**`turn_updating_on`, any other failed start:**

> brain could not turn its background updating on from here. Say so in plain words, do not start it yourself, give no command, and do not try again to turn it on unless they ask for it.

**After either of these two, where the index opens:**

> A search can be asked again: it answers from what brain last recorded of their notes.

What a search says when no daemon runs did not change.

## Tests

The new tests were run over the source of `db42dbff` in the Linux stand-in. Four of 334 failed, all on the words:

| Test | Failed on db42dbff | What it holds now |
| --- | --- | --- |
| `setup_window::a_brain_that_may_not_change_the_daemon_neither_waits_nor_offers` | yes | The three cases: the whole reply, the whole question, the reason in the log. |
| `mcp::a_launchctl_refusal_is_said_and_not_retried` | yes | The whole reply, with the search. |
| `mcp::a_yes_for_a_daemon_that_is_not_this_brains_says_so_and_no_more` | yes | The new end of the reply. |
| `mcp::a_refused_yes_still_brings_an_old_record_up_to_date` | yes | The new words on the search. |
| `mcp::a_refused_yes_offers_no_search_that_could_not_answer` | no | The same two brains, now also with a refusal that is not another brain's. The old reply never spoke of a search there. |
| `whose_the_daemon_is_cannot_be_asked_outside_macos` (`brain-platform`) | not run there | `start` and `stop` too. It guards point 7, which changes no behaviour. |

The first test stops at its first case, so I ran two more on the old source. With the unreadable login item alone, the old reply said "not this brain's to turn on" (point 1). With the check of the reply taken out, the old question still promised the background (point 5).

## Checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, in the pre-commit hook too. The dash and commit message hooks passed, and `scripts/hooks.test.sh` says ok.
- macOS target: clippy with `-D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform`, tests included: passes. The C objects were empty stand-ins and nothing was linked.
- Windows target: the same for `x86_64-pc-windows-gnu`, with a real C compiler: passes. CI builds `x86_64-pc-windows-msvc`, which I did not try.
- `cargo nextest run --workspace --locked --no-fail-fast`, with the embedding model and the ONNX Runtime from the repository's scripts, as root without the power to read closed folders: 3911 run, 3911 passed, 15 skipped. The repository rules are among them.
- Stand-in run of the macOS tests on Linux, in a throwaway copy that was never committed. The macOS conditions in `brain-platform`'s `service.rs` and in `service.rs`, `mcp.rs` and `setup_window.rs` of brain's tests were switched to Unix, and `nix` was taken for Unix. All of `service::`, `setup::`, `setup_window::` and `mcp::`, and every test in `brain::it` with "yes" or "updating" in its name: 334 run, 334 passed. The filter is a little wider than last round's, which ran 318.

Failing tests by name: none.

Not run: anything on macOS or Windows, a real launchd, the `team-sync` feature, the script tests other than `hooks.test.sh`, the doc tests, the desktop screen tests, and the 15 skipped tests.

## What a pull request text must not say any more

From the text in `one-daemon-one-home-5.md`:

- "The one exception is the setup window in Claude Desktop, which still offers it after a setup there when the daemon did not start." It does not offer it where it would be refused.
- "The setup window in Claude Desktop does not ask whether it may turn background updating on before it offers to." Take it out of what is open.
- "but for the setup window named above", in the Vision part.
- "A person who asks for it where it is refused is told that it is not this brain's to turn on and was left as it is". That holds only for another brain's daemon. For any other reason they are told that it could not be turned on from here.
- "where 29 tests that need the embedding model fail for want of it". They ran and passed here.

Nor may any text say that:

- a reply tells them their record is "up to date for this release".
- the setup window always says that brain runs in the background.
