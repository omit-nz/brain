# One daemon, one home: report, second round

- Branch: `fix/one-daemon-one-home`, one commit on top of `9694cda4b1b88f25b42b8b9bc595c4a273bad93f`, pushed without force.
- Head: `cb906f7e8eca0c518023d1a8e3ca980d771cc6b8`
- `git diff --shortstat 9694cda4`: `4 files changed, 164 insertions(+), 28 deletions(-)`. Outside tests: `crates/brain-platform/src/service.rs` (50 added, 17 removed) and `crates/brain/src/mcp.rs` (7 added, 2 removed).
- No pull request was opened.

## What stopped me or is missing

- **Nothing here ran on macOS.** This machine is Linux. The stand-in is under "Checks".
- **The embedding model could not be fetched.** The network here refuses huggingface.co. 29 tests need it and fail, and the same 29 fail on `9694cda4` here.
- The reranker the build compiles in was taken from this repository's own v0.13.2 Linux release, as in the first round. Both files match the SHA-256s in `crates/brain-index/build.rs`.

## The points

1. **Done.** `stop` without `BRAIN_HOME` did refuse the person's own login item when its folder could not be looked into. The loaded path is now compared with this home's login item as written, before anything is resolved. The three tests asked for are there. Still refused: a folder that cannot be looked into, when launchd holds the same path spelled another way.
2. **Done, with other words than proposed.** "Run this command again" is true for start and stop, and wrong for update: the new release is already in place, so a second `brain update` says it is the newest and restarts nothing (`update`, `crates/brain/src/cli.rs`). It is wrong for `brain init` and `brain setup` too: a second run starts nothing, or restarts whatever is loaded, which is the leftover. What works after all of them is `brain start`, or `brain stop` to have none. The text for all is now:

   > the loaded daemon came from FILE, the login item of another home folder, so it was left as it is; run `brain daemon` in a terminal for this one. Only if that file is a leftover, move it to the Trash, then run `brain start` to have this brain's daemon in its place, now and at every login, or `brain stop` to have none

   Tests take the file away after a refused start, stop and update, and run the step named.
3. **Done.** Both refusals (the loaded daemon, and the login item of another brain in this same home folder) now answer the chat with:

   > The background updating on this computer already belongs to another brain, so it was left as it is and this brain's was not turned on. Say so in plain words, and do not try again unless they ask. If they ask how to go on: `brain daemon` in a terminal keeps this brain up to date while it runs, and `brain start` there names the file in the way.

   The first sentence is the reason. The rest is for the AI tool, and gives a command only when the person asks, as the other replies do. The reply holds no path. The file still goes to the server's log. **Not changed:** a later session makes the offer again, since brain keeps no record of the refusal and did not get a no. It is in the PR text as open.
4. **Done, split.** `check_owner` now answers nothing but the refusal, and `start` and `stop` call it. `is_loaded` answers whether one is loaded, and `restart_if_loaded` calls it. launchd is still asked once.
5. **Done.** `service_target()`.
6. **Added, but its last part is wrong as given.** `brain start` or `brain stop` from the person's own home does not always put it right. While the other home's daemon is loaded and its file exists, both are refused, which is this branch's own check. They work once that daemon is stopped, its file is gone, or a new login has loaded the person's own item. The PR text says that. Taken out: that the reading had not met a real `launchctl print` answer.

## Tests

"Failed on 9694cda4" is the Linux stand-in, not a Mac.

| Test | Failed on 9694cda4 | What it holds |
| --- | --- | --- |
| `service::stop_knows_its_own_login_item_when_it_cannot_look_at_it` (new) | yes | Point 1: it was refused as another home's. |
| `mcp::a_yes_refused_for_another_brain_says_why_and_how_to_go_on` (new) | yes | Point 3: both refusals, no path. |
| `service::start_leaves_a_daemon_another_home_loaded`, `service::stop_leaves_a_daemon_another_home_loaded`, `service::init_from_an_installed_brain_leaves_a_daemon_another_home_loaded` (changed) | yes | Point 2: the words name `brain start` and `brain stop`. |
| `service::a_loaded_item_that_cannot_be_looked_at_is_left_alone` (new) | no | Start and stop. The code was right and nothing held it. |
| `service::a_loaded_item_whose_folder_is_now_a_file_is_replaced` (new) | no | The `NotADirectory` half. The same. |
| `service::a_loaded_item_whose_file_is_gone_is_replaced_or_stopped` (was `..._is_replaced`) | no | Now stop as well as start. |
| `service::an_update_leaves_a_daemon_another_home_loaded` (changed) | no | Now also `brain start` once the file is gone. |

For the ones that did not fail, I broke the new code in the throwaway copy and ran `service::` each time:

- `NotADirectory` taken out: only `a_loaded_item_whose_folder_is_now_a_file_is_replaced` fails.
- A file that may not be looked at taken for gone: only `a_loaded_item_that_cannot_be_looked_at_is_left_alone` fails.
- `theirs.is_some()` taken out: the same test fails, and only it.

## Checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, run by the pre-commit hook on the commit itself. The dash and commit message hooks passed, and `scripts/hooks.test.sh` says ok.
- macOS target: `cargo check --tests` and `cargo clippy --all-targets -- -D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform` pass. A stand-in made empty C objects, and nothing was linked.
- `cargo nextest run --workspace --locked`, not as root: 3907 run, 3878 passed, 29 failed, 15 skipped. The repository rules are among those that passed. The 29 are 23 in `brain::it` `gaps` and `mcp`, 5 in `sessions`, and `brain-index::it telemetry::the_embedder_asks_for_no_telemetry_as_it_loads`, every one for want of the embedding model. I ran those 29 on `9694cda4`: all 29 fail there too.
- Stand-in run of the macOS tests: in a throwaway copy, never committed, the macOS conditions in `service.rs`, its tests and `mcp.rs`'s tests were switched to Unix. 53 selected, 53 passed: all of `service::`, the `turn_updating_on` tests in `mcp::`, and the property list and `launchctl print` tests in `brain-platform`. The copy's files were compared with the commit's and differ only in those conditions.

Not run: anything on macOS or Windows, a real launchd, the `team-sync` feature, the doc tests, the desktop screen tests of CI. A `launchctl print` answer for a home folder with letters outside ASCII has not been seen, by me or on the Mac.

## PR text

Title: `fix(daemon): leave a daemon another home loaded alone`

### What changed and why

A brain run from another home folder no longer stops your own brain's daemon on a Mac. launchd knows the daemon by one label for each person, but start, stop and update looked only at the login item in the home they were given. A brain run with a throwaway home found none there and took the label.

brain now asks launchd which file the loaded daemon came from before it starts, stops or restarts it. If that is another home's login item and the file still exists, or brain may not look, brain changes nothing. If the file is gone, if nothing is loaded, or if launchd's answer names no file, it goes on as before. All three go through one check, with the one that was already there.

What a person sees: `brain start` and `brain stop` refuse, and `brain init`, `brain setup` and `brain update` finish and say the daemon did not start or restart. Each names the file, says it was left as it was, and says to run `brain daemon` in a terminal for this brain. It also gives the way back if that file is a leftover: move it to the Trash, then run `brain start` to have this brain's daemon in its place, or `brain stop` to have none. A person who says yes in chat to turning background updating on is told that it belongs to another brain and was left as it is, with no path, and how to go on if they ask.

What has run: format, clippy and the whole workspace on Linux, where 29 tests that need the embedding model fail for want of it, without this change too. The macOS tests type-check and lint for macOS, and passed on Linux in a throwaway copy with the macOS conditions switched. A real `launchctl print` answer was looked at on a Mac (macOS 27), and its lines have the form the code reads.

What is open:

- The macOS tests have not run on a Mac. An answer for a home folder with letters outside ASCII has not been seen.
- With nothing loaded, a brain in another home can still start, which switches the label on again after the person's own stop, and its stop switches the label off for the next login. This is not new. `brain start` or `brain stop` from the person's own home puts it right once the other daemon is stopped or its file is gone. Until then both are refused, with the words above.
- Once a leftover file is in the Trash, its daemon runs on until `brain start`, `brain stop` or the next login. An update or a second `brain setup` in that time restarts that daemon and not this brain's.
- In a home with no login item, a second `brain init` still says the daemon is not running and offers `brain start`, which then refuses if another home's daemon is loaded.
- After a refusal in chat, a later session offers to turn background updating on again.
- A release without this fix, run from a throwaway home, still stops the daemon.

### Vision

Serves principle 2, never in the way: trying brain in a scratch home no longer stops the person's own. It bends principle 3 a little, since the way back from a refusal is a command; in chat it is given only when the person asks. Nothing new is asked of anyone who is not refused.

### Personal details

None in the title, the body, the commits or the files.
