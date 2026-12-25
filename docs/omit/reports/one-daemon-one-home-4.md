# One daemon, one home: report, fourth round

- Branch: `fix/one-daemon-one-home`, one commit on top of `bb1404111c06e0bcf7eb8797c14edbc0a13295b3`, pushed without force.
- Head: `418abe3c3bf85e9acf54265996ee3bb4883a2b3c`
- `git diff --shortstat bb140411`: `6 files changed, 68 insertions(+), 18 deletions(-)`
- `git diff --shortstat 9b7f616c` (the merge base with main): `10 files changed, 379 insertions(+), 10 deletions(-)`
- Outside tests this round: 17 added, 4 removed in 4 files, `ARCHITECTURE.md` among them.
- No pull request was opened.

## What is missing

- **Nothing here ran on macOS.** The stand-in is under "Checks".
- **The embedding model could not be fetched.** The network here refuses huggingface.co. 29 tests need it and fail, the same number and groups as in the round before.
- The reranker the build compiles in was cut out of this repository's own v0.13.2 Linux release. Both files match the SHA-256s in `crates/brain-index/build.rs`.

## The points

None of the six was wrong.

1. **Done.** `service::a_made_up_home_is_refused_by_the_user_database` is your draft as it stood. With `user_database_home()` answering `std::env::home_dir()` in the stand-in, it is the only one of 179 tests that fails: `brain stop` exits 0 where 1 is asked. With the real lookup it passes.
2. **Done, and `brain update` stays silent with no new branch.** The check is asked in `restart_daemon` in `cli.rs`, which only `init` and `setup` use, before `restart_if_loaded` looks for the login item. `check_owner` is public for that. `restart_if_loaded`, which `brain update` calls directly, is as it was. A second `init` or `setup` in a throwaway home with no login item now says "brain's daemon did not restart:" and the true reason, and no longer names `brain start`. Where there is a login item the check runs twice, which costs a look at two folders.
3. **Done.** `left_stopped` asks `check_owner` too, after the check for an install and before a kept no. Whatever the refusal, the reply ends:

   > brain cannot turn it back on from here: do not offer to, do not start it yourself, and give no command.

   I did not use the reply that is there for a brain with no install. It lets the agent name a command if the person asks, and `brain daemon` typed in a new terminal would run the person's own brain, not this one. The new words are also true when the account's home cannot be found or the login item cannot be read, where a yes is refused as well. If the person asks for it all the same, `turn_updating_on` answers as it did.
4. **Done.** The faked `print` answer is out, and the test uses the plain stub. It compares the first word of each call.
5. **Done.** One sentence at `ARCHITECTURE.md:49`. The file is 8,771 bytes.
6. **Done.** The PR text is below.

**Found on the way, not changed:** `setup_window.rs`, about line 317, makes the same offer in Claude Desktop when the daemon did not start within 30 seconds of a setup there, without asking the check. I read this in the code and did not run it. It is said once, after a setup, not in every session. It is in "What is open".

## Tests

"Failed on bb140411" is the Linux stand-in: that commit's source under this commit's tests.

| Test | Failed on bb140411 | What it holds |
| --- | --- | --- |
| `service::a_made_up_home_is_refused_by_the_user_database` (new) | no, the code was right | The lookup is the user database's, not `HOME`. Fails when it is swapped for `HOME`. |
| `service::init_in_a_throwaway_home_starts_and_restarts_nothing` (one case more) | yes | A second init with no login item gives the true reason and does not name `brain start`. |
| `service::setup_in_a_throwaway_home_starts_and_restarts_nothing` (one case more) | yes | The same for setup. |
| `mcp::a_yes_for_a_daemon_that_is_not_this_brains_says_so_and_no_more` (more asked) | yes | For both refusals, a home that is not the account's and a login item that is another brain's: a search makes no offer, and a yes is answered as before. |
| `service::an_update_in_a_throwaway_home_with_no_login_item_says_nothing_of_the_daemon` (new) | no | It guards the silence. |
| `service::the_persons_own_home_starts_and_stops_beside_a_throwaway_homes_daemon` (cut down) | no | As before, without the faked answer. |

The `mcp::` test is a loop that stops at its first failing case, so on bb140411 only the throwaway home was seen to fail. Both cases pass now.

## Checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, run by the pre-commit hook on the commit itself. The dash and commit message hooks passed, and `scripts/hooks.test.sh` says ok.
- macOS target: `cargo check --tests` and `cargo clippy --all-targets -- -D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform` pass. A stand-in made empty C objects, and nothing was linked.
- `cargo nextest run --workspace --locked`, without root's power to read closed folders: 3906 run, 3877 passed, 29 failed, 15 skipped. The repository rules passed. The 29 are 23 in `brain::it` `gaps` and `mcp`, 5 in `sessions`, and `brain-index::it telemetry::the_embedder_asks_for_no_telemetry_as_it_loads`. I did not run them on bb140411 again; the round before lists the same groups there.
- Stand-in run of the macOS tests: in throwaway copies, never committed, the macOS conditions in `service.rs`, its tests and `mcp.rs`'s tests were switched to Unix, and `nix` was taken for Unix. All of `service::`, `setup::` and `setup_window::`, and every test in `brain::it` with "yes" or "updating" in its name: 179 run.

  | Copy | Passed | Failed |
  | --- | --- | --- |
  | This commit | 179 | 0 |
  | The source of bb140411, these tests | 176 | 3, the "yes" rows above |
  | This commit, `HOME` in place of the user database | 178 | 1, the new test |

  Under `crates`, the first copy's files differ from the commit's only in those conditions and that line.

Not run: anything on macOS or Windows, a real launchd, the `team-sync` feature, the doc tests, the desktop screen tests of CI.

## PR text

Title: `fix(daemon): only the account's own home folder changes the daemon`

### What changed and why

A brain run with another home folder no longer takes or stops your own brain's daemon on a Mac. launchd knows the daemon by one label for each account, but start, stop and update looked only at the login item in the home they were given. A brain run with a throwaway `HOME` found none there and took the label.

`brain start`, `brain stop` and a restart now go on only when the home folder brain runs with is the account's own. brain asks the user database for that folder, whatever `HOME` says, and compares both as real paths, so a home behind a link is the same home. macOS loads login items at login from that folder only. Anything else is refused before launchd is asked anything. The check for a brain run under `BRAIN_HOME` is as it was.

This takes `nix`, already in the lockfile, as a direct dependency of `brain-platform` on macOS.

### What a person sees

With the account's own home folder and their own login item: nothing new.

With another home folder:

- `brain start` and `brain stop` refuse.
- `brain init` and `brain setup`, run by the installed brain, finish and say why the daemon did not start or restart, with or without a login item in that home.
- `brain update` finishes. It says why the daemon did not restart where that home has a login item, and says nothing of the daemon where it has none, as before.

Each reason names the home folder brain runs with, says that it is not the account's own and that the daemon was left as it is, and gives `brain daemon` in a terminal for that brain. If the account's home folder cannot be found, the same commands give that as the reason and change nothing.

In chat, brain no longer offers to turn background updating on where it would be refused, for another home folder or for a login item that is another brain's. A person who asks for it there is told that it is not this brain's to turn on and was left as it is, with no path and no command.

### What has run

Format, clippy and the whole workspace on Linux, where 29 tests that need the embedding model fail for want of it. The macOS tests type-check and lint for macOS, and passed on Linux in a throwaway copy with the macOS conditions switched. With `HOME` read there in place of the user database, the test for that fails.

### What is open

- The macOS tests have not run on a Mac.
- Somebody who keeps `HOME` elsewhere for good loses `brain start` and `brain stop`, and uses `brain daemon` in a terminal. A daemon that an older release loaded there runs until they log out, or until `brain stop` is run with the account's own `HOME`.
- An update in the person's own home restarts a leftover daemon that a throwaway home of an older release loaded. `brain start` puts that right.
- The setup window in Claude Desktop still offers to turn background updating on when the daemon did not start after a setup, without asking whether it may.
- A release without this fix, run from a throwaway home, still stops the daemon.

### Vision

Serves principle 2, never in the way: trying brain in a scratch home no longer stops the person's own, and chat no longer offers what would be refused. It bends principle 3 for one person: whoever keeps `HOME` elsewhere for good must now run `brain daemon` themselves, and stop an older release's daemon as said above. Nothing new is asked of anyone else.

### Personal details

None in the title, the body, the commits or the files.
