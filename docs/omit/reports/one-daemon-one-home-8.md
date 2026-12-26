# One daemon, one home: report, eighth round

- Branch: `review/one-daemon-one-home`, new, one commit on top of `f4a817872534e86ad8d5551da209813d675fde07`. Nothing was pushed to `fix/one-daemon-one-home`, which still stood at that sha when I pushed.
- Head: `32c5fc7e34e6c8793697c34d3f0fc27e8c1d130c`
- `git diff --shortstat f4a81787`: `5 files changed, 202 insertions(+), 82 deletions(-)`. In the source of the two crates alone: 34 added, 24 removed.
- `git diff --shortstat 49ed50ff` (the merge base with main): `12 files changed, 761 insertions(+), 22 deletions(-)`
- main is at `dce01cf2487ade44495d481343641e23a4efc603`. The branch merges with it without a conflict (`git merge-tree`), and `ARCHITECTURE.md` is then 8,976 bytes. I merged nothing and ran nothing on that merge.
- No pull request was opened and no comment posted.

**All three points are done. One detail of point 1 is wrong, see there. No test fails. Nothing ran on a Mac or on Windows.**

## One change of behaviour to decide on

In chat, a home folder that does not match now gets "brain could not turn its background updating on from here." It got "not this brain's to turn on, so it was left as it is" before. The old words are untrue for a home reached through a link, where the daemon may well be this brain's. "Not this brain's" is now said only for a login item that is another brain's. If you want the old words back for a home that does not match, wrap that one error in `check_owner` in `AnotherBrains` again and turn the tests' words back; they are then untrue for a link.

## The points

1. **Done, as you lean.** `check_owner` compares `HOME` with the account's home folder as paths, as written, and resolves nothing. A link and a relative `HOME` are refused before launchd is asked and before a file is written. A trailing slash is still the same path, and so is a `/./` inside it.

   **One detail is wrong.** A relative `HOME` alone did not reach the login item. brain's record does not open under a relative data folder, so `brain start` stopped there with "unable to open database". It did reach it in two cases, both seen on the old code:
   - with an absolute `BRAIN_HOME`: the item held `./Library/Logs/brain/daemon.log`, and the program's path was good;
   - with another writer at work, when the start skips the record: the item held a relative log and a relative program, `./.local/share/brain/bin/brain-current/brain` on Linux.

   In the plain case the person still gets the database's words from `brain start`, not the refusal. `brain stop` gives the refusal.

   **"Cannot be found"** is now only for no answer from the user database: no entry, or an empty one. An account's home folder that does not exist is compared as any other. So where `HOME` names the same missing folder, `check_owner` now passes and `brain start` would try to make it. That needs `BRAIN_HOME` elsewhere, since the config must load first. No test covers it.

   **The harness.** One place had the two spelt differently: `setup_window::a_home_behind_a_link_still_hears_the_outcome` gave `HOME` as a link and the account as the real folder. Both are the link now. The other tests that set `HOME` alone name another folder and do not reach the daemon.

   **No macOS setup found** where the shell and the user database spell the same home differently by default. As far as I know Terminal, `ssh`, `cron` and launchd all take `HOME` from the user database. `sudo` can keep the person's `HOME` for root, which is another account's home and was refused before too. This is from knowledge; I had no Mac to look at.

2. **Done.** `left_stopped` asks for the refusal first. Outside macOS `updating_refused()` answers nothing, so nothing changes there. Where brain is refused and not installed, the reply no longer says to call `turn_updating_on`, because that call stops at the missing install and updates nothing. This is one small branch: an installed brain keeps the sentence, since the call does update its record.

   `turn_updating_on` needed no change. For a brain that is refused and not installed it says that updating could not be turned on from here, names no install, and offers a search only where the index opens. The test holds that for a current record and for an old one. The account's own home with no install still gets "install brain from brain.pkg".

3. **Done, in a few lines.** `updating_refused` keeps the last line it wrote and writes only one that differs. The setup window's line still comes once, and its test now counts it. If a search in the same server wrote the same reason before, the window adds no second line.

**`BRAIN_HOME` as a relative path:** the login item would hold nothing. brain refuses it at once: `BRAIN_HOME must be an absolute path, got bh`. I ran it. An absolute one through a link goes into the item as written: the program's path and `BRAIN_HOME` itself.

`ARCHITECTURE.md` is unchanged. Its last paragraph is still true.

## The exact words

**`brain start`, `brain stop`, and after init, setup and update, where `HOME` does not match.** New:

> HOME is X, and this account's home folder is Y; brain compares the two as written, and macOS starts login items from the account's home folder only, so the daemon was left as it is; run `brain daemon` in a terminal for this brain

Before:

> brain runs with the home folder X, which is not this account's own, and macOS starts login items from the account's own home folder only, so the daemon was left as it is; run `brain daemon` in a terminal for this brain

The server's log carries the new words too, after `brain: updating cannot be turned on from here: `.

**`turn_updating_on`, where `HOME` does not match.** New for this case, the words themselves are not new:

> brain could not turn its background updating on from here. Say so in plain words, do not start it yourself, give no command, and do not try again to turn it on unless they ask for it.

followed, where the index opens, by: "A search can be asked again: it answers from what brain last recorded of their notes."

**The setup window's reply, where `HOME` does not match:**

> brain is set up for NAME. Usage counts are off. brain could not turn its background updating on from here. Say so in plain words, do not start it yourself, give no command, and do not try again to turn it on unless they ask for it.

**A reply that finds no daemon, refused and not installed.** It ends:

> brain cannot turn it back on from here: do not offer to, do not start it yourself, and give no command.

Before, it ended: "Do not start it yourself, and give no command unless the person asks how to turn it back on; then they can install brain from brain.pkg."

Unchanged: the words for another brain's login item, for a home folder that cannot be found, and the reply of an installed brain that is refused.

Words that tests looked for and that are gone: "is not this account's own". They now look for "HOME is X, and this account's home folder is Y;".

## Tests

The new tests ran over the source of `f4a81787` in the Linux stand-in. 13 of 336 failed there; all 336 pass on the new source.

| Test | How it failed on f4a81787 |
| --- | --- |
| `service::a_home_spelled_another_way_is_refused` (was `a_home_reached_through_a_link_is_the_same_home`) | `HOME=.` started the daemon, exit 0. In a run with the link first, the link did the same. |
| `mcp::a_throwaway_home_with_no_install_is_told_of_none` (new) | The reply told them to install brain from brain.pkg. |
| `mcp::why_updating_cannot_be_turned_on_is_logged_once_for_each_reason` (new) | Two lines in the log where one was due. |
| `mcp::a_yes_for_a_daemon_that_is_not_this_brains_says_so_and_no_more` | The words. |
| `mcp::a_refused_yes_still_brings_an_old_record_up_to_date` | The words. |
| `mcp::a_refused_yes_offers_no_search_that_could_not_answer` | The words. |
| `setup_window::a_brain_that_may_not_change_the_daemon_neither_waits_nor_offers` | The words. |
| `service::start_in_a_throwaway_home_starts_nothing` | The words. |
| `service::stop_in_a_throwaway_home_stops_nothing` | The words. |
| `service::init_in_a_throwaway_home_starts_and_restarts_nothing` | The words. |
| `service::setup_in_a_throwaway_home_starts_and_restarts_nothing` | The words. |
| `service::an_update_in_a_throwaway_home_restarts_nothing` | The words. |
| `service::a_made_up_home_is_refused_by_the_user_database` | The words. |

`a_home_spelled_another_way_is_refused` tries `.`, a link as `HOME`, and a link as the account's home, each with start and stop. It checks that launchctl was not called and that no login item and no log folder were made. It holds the writer lock, so that `HOME=.` gets past the record as described above. At its end a trailing slash still starts.

`service::an_account_whose_home_is_not_found_changes_nothing` lost its second case, an account whose folder does not exist: that is now an ordinary mismatch. `mcp::a_stopped_reply_makes_no_offer_a_yes_could_not_keep` is unchanged and holds the account's own home with no install.

## Checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, in the pre-commit hook on the commit itself. The dash and commit message hooks passed, and `scripts/hooks.test.sh` says ok.
- macOS target: clippy with `-D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform`, tests included: passes. The C objects were empty stand-ins and nothing was linked.
- Windows target: the same for `x86_64-pc-windows-gnu`, with a real C compiler: passes. CI builds `x86_64-pc-windows-msvc`, which I did not try.
- `cargo nextest run --workspace --locked --no-fail-fast`, with the embedding model and the ONNX Runtime from the repository's scripts, as root without the power to read closed folders: 3911 run, 3911 passed, 15 skipped. The repository rules are among them.
- Stand-in run of the macOS tests on Linux, in throwaway copies that were never committed. The macOS conditions in `brain-platform`'s `service.rs` and in `service.rs`, `mcp.rs`, `setup_window.rs` and `record.rs` of brain's tests were switched to Unix, and `nix` was taken for Unix. All of `service::`, `setup::`, `setup_window::` and `mcp::`, and every test in `brain::it` with "yes" or "updating" in its name: 336 run, 336 passed.

Failing tests by name: none.

Not run: anything on macOS or Windows, a real launchd, `the_accounts_home_is_the_user_databases`, the `team-sync` feature, the script tests other than `hooks.test.sh`, the doc tests, the desktop screen tests, and the 15 skipped tests.

## The pull request's text

Sentences that are no longer true, or true only in part, read from the live text of 478, with what to put in their place:

1. Under "What changed and why": "`brain start`, `brain stop` and a restart now go on only when the home folder brain runs with is the account's own. brain asks the user database for that folder, whatever `HOME` says, and compares both as real paths, so a home behind a link is the same home."

   > `brain start`, `brain stop` and a restart now go on only when `HOME` is the account's home folder. brain asks the user database for that folder, whatever `HOME` says, and compares the two as written. The login item is written from `HOME`, so a relative `HOME` or a link to the account's home is refused too: at the next login its paths could lead nowhere.

2. "With the account's own home folder and their own login item, start, stop and updates work as before."

   > With `HOME` as the user database has it, as Terminal sets it, and their own login item, start, stop and updates work as before.

3. "With another home folder, and brain installed under it:"

   > With another home folder, or the account's own reached through a link or a relative path, and brain installed under it:

4. "Each reason names the home folder brain runs with, says that it is not the account's own and that the daemon was left as it is, and gives `brain daemon` in a terminal for that brain."

   > Each reason names `HOME` and the account's home folder, says that brain compares the two as written and that the daemon was left as it is, and gives `brain daemon` in a terminal for that brain.

5. "A person who asks for it where it is refused is told that it is not this brain's to turn on and was left as it is, or, for any other reason, that it could not be turned on from here, with no path and no command."

   > A person who asks for it where it is refused is told that it could not be turned on from here, or, where the login item is another brain's, that it is not this brain's to turn on and was left as it is, with no path and no command.

6. "Asking still brings an old record of their notes up to date, as before."

   > Where brain is installed, asking still brings an old record of their notes up to date, as before. Where it is not, the reply no longer tells them to install brain.pkg, which would be refused there too.

7. "The reason is in the MCP server's log." Still true. More exact:

   > The reason is in the MCP server's log, once until it changes.

8. Under "What is open": "Somebody who keeps `HOME` elsewhere for good loses `brain start` and `brain stop`, and uses `brain daemon` in a terminal."

   > Somebody who keeps `HOME` elsewhere for good, or spells the account's home another way, loses `brain start` and `brain stop`, and uses `brain daemon` in a terminal.

9. Under "Vision": "It bends principle 3 for one person: whoever keeps `HOME` elsewhere for good must now run `brain daemon` themselves, and stop an older release's daemon as said above."

   > It bends principle 3 for one person: whoever keeps `HOME` elsewhere for good, or spells the account's home another way, must now run `brain daemon` themselves, and stop an older release's daemon as said above.

"Format, clippy and the whole workspace on Linux: 3,911 tests, all passed" is still true for this commit. The two new tests are macOS only and are not in that count.
