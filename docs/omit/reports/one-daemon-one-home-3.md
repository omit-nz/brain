# One daemon, one home: report, third round

- Branch: `fix/one-daemon-one-home`, one commit on top of `cb906f7e8eca0c518023d1a8e3ca980d771cc6b8`, pushed without force.
- Head: `bb1404111c06e0bcf7eb8797c14edbc0a13295b3`
- `git diff --shortstat cb906f7e`: `9 files changed, 238 insertions(+), 374 deletions(-)`
- `git diff --shortstat 9b7f616c` (the merge base with main): `9 files changed, 326 insertions(+), 7 deletions(-)`. Before this round it was `5 files changed, 475 insertions(+), 20 deletions(-)`.
- Outside tests, against the merge base: 79 added, 7 removed in 5 files. Before: 91 added, 14 removed in 2.
- No pull request was opened.

## Who could this hurt

I found no install made by the package or by our scripts that would now be refused, so I pushed. The one person who loses something is the one you named, who keeps `HOME` elsewhere for good. What I looked at is under point 8.

## What is missing

- **Nothing here ran on macOS.** The stand-in is under "Checks". The lookup in the user database ran on Linux only, through the same `nix` call.
- **The embedding model could not be fetched.** The network here refuses huggingface.co. 29 tests need it and fail, the same number and groups as in the round before.
- **My mistake:** the first commit of this report (`342c040a`) carries the machine's default author, not Robin Lange. Putting it right needs a force push, so I left it. The commit on `fix/one-daemon-one-home` has the right author.
- The reranker the build compiles in was taken from this repository's own v0.13.2 Linux release, as before. Both files match the SHA-256s in `crates/brain-index/build.rs`.

## The points

1. **Done.** `Launchctl` has `account_home`, filled in by `launchctl()` in `cli.rs` from `service::account_home()`. That asks the user database by uid with `nix` 0.32, feature `user`, for macOS alone. It was in the lockfile through `zip`, so `Cargo.lock` gains one line. `HOME` and `std::env::home_dir` are not used for it. No unsafe code of ours.
2. **Done, and the repository rule is left as it was.** The variable is `BRAIN_TEST_ACCOUNT_HOME`, read behind `cfg!(debug_assertions)`; empty stands for no home found. A release build of `brain-platform` does not hold the variable's name at all: I looked in the library built on Linux. `confined` in `crates/brain/tests/it/main.rs` sets it to the made-up home. The rule by `BRAIN_LAUNCHCTL` lists what could reach the computer of whoever runs the tests. This variable is not one: without it a made-up home is refused and nothing is touched. So the rule does not ask for it.
3. **Done.** `loaded_from` and its test, the arms for a file that is gone or cannot be looked at, the Trash advice and `is_loaded` are out. So are `service_target` and the output `run` returned. `restart_if_loaded` runs `print` for its exit status alone, as on main.
4. **Done.** One text for every caller:

   > brain runs with the home folder HOME, which is not this account's own, and macOS starts login items from the account's own home folder only, so the daemon was left as it is; run `brain daemon` in a terminal for this brain

   It is true for start, stop, update, init and setup, also when nothing is loaded. Update, init and setup put "brain's daemon did not start:" or "did not restart:" before it, and finish.
5. **Done, and the first sentence was wrong too.** "Already belongs to another brain" is false in a throwaway home with nothing loaded. The reply is now true for both refusals:

   > The background updating on this computer is not this brain's to turn on, so it was left as it is. Say so in plain words, and do not try again unless they ask.

6. **Done.** That comment is true again and unchanged. One other was not: `restart_if_loaded` said a brain with no login item "would otherwise restart the person's daemon", which the new rule stops. It now says that nothing tells brain the loaded daemon is this home's.
7. **Done.** "this account's own home folder cannot be found, so the daemon was left as it is; run `brain daemon` in a terminal for this brain". It covers no entry in the user database, an empty one, and a folder that is not there. In chat the person gets the general reply that it could not be turned on, since no other brain is in the way.
8. **Looked at. Nothing that stops the push.**

   | Place | What it does | Refused now? |
   | --- | --- | --- |
   | `pkg/scripts/postinstall`, `scripts/build-pkg.sh`, `pkg/distribution.xml` | Links brain and writes the PATH line. Starts no daemon and has no `sudo -u`. | No |
   | `scripts/install.sh` | Runs `release-verify`, `install-dir` and `--version`. | No |
   | `scripts/install-meet.sh` | Copies a program. Runs no brain. | No |
   | `scripts/upgrade-check.sh` | A made-up `HOME`, but only `index`, `search` and `status`, on Linux. | No |
   | `scripts/push-wake.py`, `room-wake.py`, `slips-replay.py` and its test, `perf-bench.py` | `brain init` in a made-up `HOME`, each with a stand-in for `launchctl`. A build run from outside the install starts no daemon. An installed one would now be refused, and `init` still succeeds. | Only if installed; harmless |
   | `.github/workflows/ci.yml` | Installs the package into the runner's own home, then runs `--version` and `install-dir`. | No |
   | `.github/workflows/release.yml` | `upgrade-check.sh` and `release-verify`. | No |
   | The setup window, and the server in Claude Desktop, Claude Code, Codex and Antigravity | Nothing in brain sets a `HOME` for them: they get the one of the app that runs them, on a Mac normally the account's own. | No |
   | The daemon's own update | Runs the new brain in its own place and never calls `launchctl`. | No |
   | `sudo brain start`, or `sudo -u` with the caller's `HOME` kept | Used by nothing here. Refused if somebody types it, since the home is not that account's. On main it would write the login item in one person's home and load it for another account. | Yes, rightly |

9. **Done.** Both sides are compared as real paths. The test takes the home through a link, the account's home through a link, and a path with `/./`. On a Mac its temporary folder is itself under `/var`, so it covers `/private/var` there.

## Tests

"Failed on cb906f7e" is the Linux stand-in, not a Mac. Each loop stops at its first failing case.

| Test | Failed on cb906f7e | What it holds |
| --- | --- | --- |
| `service::start_in_a_throwaway_home_starts_nothing` | yes | With nothing loaded and with a daemon loaded: refused with the text, launchd asked nothing, no login item, no log folder. |
| `service::stop_in_a_throwaway_home_stops_nothing` | yes | The same for stop. |
| `service::init_in_a_throwaway_home_starts_and_restarts_nothing` | yes | A first init, and one over a login item there. |
| `service::setup_in_a_throwaway_home_starts_and_restarts_nothing` | yes | The same for setup. |
| `service::an_update_in_a_throwaway_home_restarts_nothing` | yes | With a login item there. With none loaded the old code said nothing; now the reason is given. |
| `mcp::a_yes_for_a_daemon_that_is_not_this_brains_says_so_and_no_more` | yes | The yes in chat, for both refusals: no command, no path. |
| `service::the_persons_own_home_starts_and_stops_beside_a_throwaway_homes_daemon` | yes | The person's own start was refused. |
| `service::an_account_whose_home_is_not_found_changes_nothing` | yes | Start, stop and update. |
| `service::a_home_reached_through_a_link_is_the_same_home` | no | It guards the new comparison. |
| `the_accounts_home_is_the_user_databases` (`brain-platform`) | not run | macOS only, against `id -P`. The function is new. |

`start_writes_the_agent_and_bootstraps_it`, `stop_boots_out_and_disables` and `the_plist_is_not_written_through_a_link` are back to what main holds, with no `print` first, and fail on cb906f7e for that.

The rule broken in a throwaway copy, 66 tests each time:

- The home check taken out: the five throwaway tests in `service::` and the one in `mcp::` fail.
- Compared as written, not as real paths: only the linked home test fails.
- An account's home that is not found let through: only that test fails.
- `check_login_item` no longer called: the `mcp::` test and four of main's own fail.

No test here fails if the lookup reads `HOME` instead, because the made-up homes are handed in. The `id -P` test would, but only where `HOME` is not the account's. So I ran the stand-in's brain by hand without the test variable: `stop` goes on with the account's own `HOME` and with none set, and is refused with another.

## Checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, run by the pre-commit hook on the commit itself. The dash and commit message hooks passed, and `scripts/hooks.test.sh` says ok.
- macOS target: `cargo check --tests` and `cargo clippy --all-targets -- -D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform` pass. A stand-in made empty C objects, and nothing was linked.
- `cargo nextest run --workspace --locked`, without root's power to read closed folders: 3906 run, 3877 passed, 29 failed, 15 skipped. The repository rules passed. The 29 are 23 in `brain::it` `gaps` and `mcp`, 5 in `sessions`, and `brain-index::it telemetry::the_embedder_asks_for_no_telemetry_as_it_loads`; each one's output shows the refused download. I did not run them on `cb906f7e` again; the round before reports the same groups there.
- Stand-in run of the macOS tests: in a throwaway copy, never committed, the macOS conditions in `service.rs`, its tests and `mcp.rs`'s tests were switched to Unix, and `nix` was taken for Unix. 183 selected, 183 passed: all of `service::`, `setup::` and `setup_window::`, and every test with "yes" or "updating" in its name. The copy's files differ from the commit's only in those conditions and that line.

Not run: anything on macOS or Windows, a real launchd, the `team-sync` feature, the doc tests, the desktop screen tests of CI.

## PR text

Title: `fix(daemon): only the account's own home folder changes the daemon`

### What changed and why

A brain run with another home folder no longer takes or stops your own brain's daemon on a Mac. launchd knows the daemon by one label for each account, but start, stop and update looked only at the login item in the home they were given. A brain run with a throwaway `HOME` found none there and took the label.

`brain start`, `brain stop` and a restart now go on only when the home folder brain runs with is the account's own. brain asks the user database for that folder, whatever `HOME` says, and compares both as real paths, so a home behind a link is the same home. macOS loads login items at login from that folder only. Anything else is refused before launchd is asked anything. The check for a brain run under `BRAIN_HOME` is as it was.

This takes `nix`, already in the lockfile, as a direct dependency of `brain-platform` on macOS.

### What a person sees

With the account's own home folder: nothing new.

With another one, `brain start` and `brain stop` refuse. `brain init` and `brain setup` finish and say the daemon did not start or restart, and so does `brain update` where that home has a login item. Each names the home folder brain runs with, says that it is not the account's own and that the daemon was left as it is, and gives `brain daemon` in a terminal for that brain. If the account's home folder cannot be found, brain says so and changes nothing.

A person who says yes in chat to turning background updating on is told that it is not this brain's to turn on and was left as it is, with no path and no command.

### What has run

Format, clippy and the whole workspace on Linux, where 29 tests that need the embedding model fail for want of it. The macOS tests type-check and lint for macOS, and passed on Linux in a throwaway copy with the macOS conditions switched. With the new check taken out there, the tests for a throwaway home fail.

### What is open

- The macOS tests have not run on a Mac.
- Somebody who keeps `HOME` elsewhere for good loses `brain start` and uses `brain daemon` in a terminal.
- An update in the person's own home restarts a leftover daemon that a throwaway home of an older release loaded. `brain start` puts that right.
- In a throwaway home with no login item, a second `brain init` or `brain setup` still says the daemon is not running and offers `brain start`, which then refuses.
- After a refusal in chat, a later session offers to turn background updating on again.
- A release without this fix, run from a throwaway home, still stops the daemon.

### Vision

Serves principle 2, never in the way: trying brain in a scratch home no longer stops the person's own. It bends principle 3 for one person: whoever keeps `HOME` elsewhere for good must now run `brain daemon` themselves. Nothing new is asked of anyone else.

### Personal details

None in the title, the body, the commits or the files.
