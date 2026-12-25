# One daemon, one home: report, fifth round

- Branch: `fix/one-daemon-one-home`, one commit on top of `418abe3c3bf85e9acf54265996ee3bb4883a2b3c`, pushed without force.
- Head: `7a632f4b88157ba932e9d3befeeb8db6898da069`
- `git diff --shortstat 418abe3c`: `3 files changed, 51 insertions(+), 11 deletions(-)`
- `git diff --shortstat 9b7f616c` (the merge base with main): `10 files changed, 419 insertions(+), 10 deletions(-)`
- Outside tests this round: 10 added, 6 removed, all in `crates/brain/src/mcp.rs`.
- No pull request was opened.

## What is missing

- **Nothing here ran on macOS.** The stand-in is under "Checks".
- **The embedding model could not be fetched.** The network here refuses huggingface.co. 29 tests need it and fail, the same number and groups as in the round before.
- The reranker the build compiles in was cut out of this repository's own v0.13.2 Linux release, as before. Both files match the SHA-256s in `crates/brain-index/build.rs`.

## The points

None of the four was wrong.

1. **Done.** `cli::start` calls `writer_index` before it asks `launchctl()` for anything, so it is as you say. The reply now ends:

   > brain cannot turn it back on from here: do not offer to, do not start it yourself, and give no command. If they ask for it back, call turn_updating_on with agreed true.

   The words are tested for both refusals. A new test starts from an old record in a throwaway home: the search says the record needs updating, the yes is refused and launchd is asked nothing, and the next search answers from the notes. The yes itself is still answered with "not this brain's to turn on", which says nothing of the updated record.
2. **Done.** The server's log gets `brain: updating cannot be turned on from here:` and the full reason, through `terminal` as `turn_updating_on` does. It is one line for each reply that finds no daemon, not one for each session. The test finds the reason and the home folder in the log and neither in the reply.
3. **Done, renamed and kept.** It is now `service::the_persons_own_brain_starts_and_stops_in_the_accounts_own_home`, and its comment says: "The ordinary case, with no `BRAIN_HOME`: launchd is asked these five things and no more." No single other test holds that: `start_writes_the_agent_and_bootstraps_it` and `stop_boots_out_and_disables` compare the calls but run under `BRAIN_HOME`, and `a_home_reached_through_a_link_is_the_same_home` runs without it but does not look at the calls.
4. **Done**, in the PR text below. I read each of the three in the code and they are right. For (a) I also put the exception in the Vision part, which had the same claim.

**Found on the way, not changed:** `cli.rs`, about line 2569, says of an index built by another version "run `brain index`, or `brain start`". In a home where `brain start` is refused, `brain index` is the one that works.

## Tests

"Failed on 418abe3c" is the Linux stand-in: that commit's `mcp.rs` under this commit's tests.

| Test | Failed on 418abe3c | What it holds |
| --- | --- | --- |
| `mcp::a_refused_yes_still_brings_an_old_record_up_to_date` (new) | yes, on the words of the reply | The reply leads to the yes, and the refused yes updates the record. |
| `mcp::a_yes_for_a_daemon_that_is_not_this_brains_says_so_and_no_more` (more asked) | yes, on the words of the reply | The words for both refusals, no offer, the reason in the log and not in the reply. |
| `service::the_persons_own_brain_starts_and_stops_in_the_accounts_own_home` (renamed) | no | As before. |

Both stop at the words first. So I also ran the two on 418abe3c with only the new words put in: the second then fails for want of the reason in the log, in its first case, the throwaway home. The first passes there, since the refused yes updated the record before this round too; what was missing was the way to it.

## Checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, run by the pre-commit hook on the commit itself. The dash and commit message hooks passed, and `scripts/hooks.test.sh` says ok.
- macOS target: `cargo check --tests` and `cargo clippy --all-targets -- -D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform` pass. A stand-in made empty C objects, and nothing was linked.
- `cargo nextest run --workspace --locked`, without root's power to read closed folders: 3906 run, 3877 passed, 29 failed, 15 skipped. The repository rules passed. The 29 are 23 in `brain::it` `gaps` and `mcp`, 5 in `sessions`, and `brain-index::it telemetry::the_embedder_asks_for_no_telemetry_as_it_loads`. I did not run them on 418abe3c; the round before lists the same groups there.
- Stand-in run of the macOS tests: in throwaway copies, never committed, the macOS conditions in `brain-platform`'s `service.rs` and in `service.rs` and `mcp.rs` of brain's tests were switched to Unix, and `nix` was taken for Unix. Chosen: all of `service::`, `setup::` and `setup_window::`, and every test in `brain::it` with "yes" or "updating" in its name.

  | Copy | Run | Passed | Failed |
  | --- | --- | --- | --- |
  | This commit | 179 | 179 | 0 |
  | `mcp.rs` of 418abe3c, these tests | 179 | 177 | 2, the "yes" rows above |
  | The same with only the new words | the 2 | 1 | 1, for the log |

  Before the switch, the copy's files were the same as the commit's.

Not run: anything on macOS or Windows, a real launchd, the `team-sync` feature, the doc tests, the desktop screen tests of CI, and the run with `HOME` in place of the user database, whose code did not change.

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
- `brain update` finishes. When it installed a newer release and that home has a login item, it says why the daemon did not restart. With no newer release, or no login item there, it says nothing of the daemon, as before.

Each reason names the home folder brain runs with, says that it is not the account's own and that the daemon was left as it is, and gives `brain daemon` in a terminal for that brain. If the account's home folder cannot be found, the same commands give that as the reason and change nothing.

In chat, brain no longer offers to turn background updating on where it would be refused, for another home folder or for a login item that is another brain's. The one exception is the setup window in Claude Desktop, which still offers it after a setup there when the daemon did not start. A person who asks for it where it is refused is told that it is not this brain's to turn on and was left as it is, with no path and no command. Asking still brings an old record of their notes up to date, as before. The reason is in the MCP server's log.

### What has run

Format, clippy and the whole workspace on Linux, where 29 tests that need the embedding model fail for want of it. The macOS tests type-check and lint for macOS, and passed on Linux in a throwaway copy with the macOS conditions switched. With `HOME` read there in place of the user database, the test for that fails.

### What is open

- The macOS tests have not run on a Mac.
- Somebody who keeps `HOME` elsewhere for good loses `brain start` and `brain stop`, and uses `brain daemon` in a terminal. A daemon that an older release loaded there runs until they log out, or until `brain stop` is run with the account's own `HOME`.
- An update in the person's own home restarts a leftover daemon that a throwaway home of an older release loaded. `brain start` puts that right.
- The setup window in Claude Desktop does not ask whether it may turn background updating on before it offers to.
- `brain share` still names `brain start` when brain is not running, also in a home where `brain start` is refused.
- A release without this fix, run from a throwaway home, still stops the daemon.

### Vision

Serves principle 2, never in the way: trying brain in a scratch home no longer stops the person's own, and chat no longer offers what would be refused, but for the setup window named above. It bends principle 3 for one person: whoever keeps `HOME` elsewhere for good must now run `brain daemon` themselves, and stop an older release's daemon as said above. Nothing new is asked of anyone else.

### Personal details

None in the title, the body, the commits or the files.
