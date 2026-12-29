# Team sync to main Implementation Plan

> **For agentic workers:** Execute this plan task by task with omit:executing-plans. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A note written on one Mac appears on a second Mac in a shared folder, end to end encrypted, shown on video, with the code on main behind the `team-sync` switch.

**Architecture:** The code exists on the integration branch and passed end to end on one Mac with two brain homes. It lands as a chain of pull requests cut by what each one proves, not by who built it. Each is cut from the one tree, so what is on main after the last step is what the integration branch holds plus the fixes named here.

**Tech Stack:** Rust 2024, SQLite, a Cloudflare Worker with Durable Objects and R2.

**Reuse:** `feat/sync-integration-2` (all of `brain-seal`, `brain-relay`, `brain-sync` and the `team-sync` code of `brain`), `feat/sync-relay-carry` (the Worker around the relay), `feat/sync-task-9-stores` (key stores on Windows and Linux), `feat/sync-members-6` (fuzz targets), `feat/sync-owner-rules-2` (owner rules), `fix/sync-join-window` (the join window and the clipboard). Nothing is written again that one of them holds.

**Spec:** the team sync plan of 18 December 2026 on branch `docs/b2-e2ee-sync-plan`. Its Design and Owner rules sections hold; this plan replaces its order of work.

## Container check

The spec's answer is kept: a relay that holds ciphertext, one client crate, one crate for the cryptography. No cache, IPC or storage layer is added.

## Working back from the end

| To see this | this must work | proven by | task |
| --- | --- | --- | --- |
| The note appears on the second Mac | two signed apps and a deployed relay | the video | 10 |
| Two signed apps | keys in the Keychain from a signed bundle | a signed build that keeps its keys | 9 |
| A deployed relay | the Worker around the relay | two homes through staging | 8 |
| Two homes on one Mac | the daemon, the commands and the windows | test: `two_homes_share_a_folder_end_to_end` | 7b, 7a |
| The second computer is let in | joining by two codes | test: `a_second_computer_joins_by_two_codes` | 6 |
| The saved note is on the other side | applying a folder | test: `a_note_saved_on_one_computer_appears_on_the_other_and_so_does_its_edit` | 5 |
| The folder has readers | a team and a share | test: `a_shared_folder_lists_the_owners_the_kit_and_every_computer_of_the_people_named` | 4 |
| Two computers agree on one log | pull and push | test: `two_clients_converge_and_a_race_is_rebased` | 3 |
| Only listed computers can read | the roster and its keys | the roster tests and the fuzz targets | 2 |
| Only listed keys can fetch or write | the relay's checks | the relay's tests | 1 |

Why not all of #409 at once: it is about 28,000 lines and nobody can read that in one go. Why not one thin slice through every layer: the layers are written, and thinning them would be new code with new faults. The cuts above follow the tests that exist, so every step runs something real.

## Global Constraints

- The `team-sync` feature stays off by default. Guard: test: `the_default_build_has_no_team_sync`
- The relay links nothing that decrypts. Guard: tests: `the_relay_never_links_a_decryptor`, `the_deployed_relay_links_no_c_cipher`
- One pull request is open at a time, and the next opens after the last is on main. No mechanical guard here: it is the lane's rule.
- Each pull request names the older ones whose work it holds. An older one is closed only when all its work is on main, and only on the maintainer's yes.
- No client uses team sync before the outside read of its cryptography. Guard: the feature flag above.
- A step that changes what is stored leaves a brain without team sync as it was, with a test that shows it.
- Two rounds of attack on our own code by readers who did not build it: the first on the code as pushed, beside the tasks; the second on the release build, before anyone runs it. Each true finding gets a test that fails on the old code.
- What each task leaves out compiles: a function whose body lands later keeps the `todo!` it has on main, and nothing in the default build calls it.

### Codebase care

- Layers: `ARCHITECTURE.md`. Its entries for the sync crates move with the code of each task.
- Platform code only in `crates/brain-platform`.
- One rule for what is never synced: `crates/brain-sync/src/folder/exclude.rs`, used on what is sent and what arrives.
- Migrations only add. `0002_state_machines` stays a second step, since a file made by the demo build exists.

## Tasks

Every task runs the same steps:

- [ ] Merge main into the integration branch, resolve, and run its sync tests.
- [ ] Cut the task's paths from that tree onto a branch from main.
- [ ] For each fix the task names: write the test, see it fail, then fix.
- [ ] Run `scripts/test.sh` for the crates touched, and clippy with and without `team-sync`.
- [ ] Open the pull request, take both reads at its head, fold them in one commit, and hand it over for its label.
- [ ] When it is on main, merge main back into the integration branch. The rest of the diff must shrink by what landed.

### Task 1: The relay checks and stores

**Files:** `crates/brain-relay/` without `src/join.rs`; `feat/sync-relay-carry:crates/brain-repo-rules/tests/relay.rs`. About 1,700 lines of source and 2,300 of tests.

**Fix:** the guard against decryptors passes while the tests link OpenSSL through `rusqlite`. The guard asks about the build that is deployed, and says so.

**Proof:** a key the list does not hold can neither read nor write, and an object made by an older relay gets the tables of now.

### Task 2: Who may read, and the keys

**Files:** `crates/brain-seal/src/roster/`, its tests, `crates/brain-seal/fuzz/`. About 1,100 and 2,000, and the fuzz targets of #318.

**Rule added:** no rotation uses up the epoch numbers later ones need. test: `an_epoch_that_leaves_no_room_to_rotate_is_refused`. An entry counts only when the computer that sent it signed the operation in it, and the roster itself holds that.

**Proof:** the roster tests, and each fuzz target run clean for two minutes.

### Task 3: Two computers agree on one log

**Files:** `crates/brain-sync/src/log/`, `src/state/`, `migrations/`, `crates/brain/tests/it/sync_log.rs`. About 2,100 and 2,100.

**Proof:** test: `two_clients_converge_and_a_race_is_rebased`, run against the relay of Task 1.

### Task 4: A team and a shared folder

**Files:** `crates/brain-sync/src/team.rs`, `src/team/pass.rs`, `crates/brain/tests/it/sync_team.rs`; the recovery kit's text and the name rules of `crates/brain-seal/src/codes.rs`, which making a team needs. About 900 and 1,400.

**Fixes:** those the reads of this code named, kept by the lane until they are mended. Each comes with its test.

### Task 5: The note appears on the other side

**Rule:** one file, name or entry that cannot be taken is set aside and shown, and the rest of the folder goes on both ways. test: past a path that cannot be written, a locked file and a read only file, every other file still goes out and comes in. A note that is not judged yet, or whose judging failed, is found by nothing. test: a search finds it only after it was judged.

**Files:** `crates/brain-sync/src/folder/`, `src/pass.rs`, `src/merge.rs`, `crates/brain/tests/it/sync_pass.rs`. About 2,100 and 3,200. Holds #345.

**Fixes:** those the reads of this code named, kept by the lane until they are mended. Each comes with its test.

### Task 6: A second computer joins

**Files:** the join codes of `crates/brain-seal/src/codes.rs`, `src/join.rs`, `crates/brain-relay/src/join.rs`, `crates/brain-sync/src/join.rs`, `crates/brain/tests/it/sync_join.rs`. About 1,700 and 2,300.

### Task 7a: Windows

**Files:** `crates/brain-platform/src/dialog.rs`, and the machine hash of `src/secret.rs`. About 800 and 1,000.

**Proof:** a question whose window cannot open is an error, never a yes.

### Task 7b: Two homes on one Mac

**Files:** `crates/brain/src/sync.rs`, `src/sync_asks.rs`, `src/sync_run.rs`, `src/sync_http.rs`, `src/sync_actor.rs`, `crates/brain-sync/src/threads.rs`, `crates/brain/tests/it/sync.rs`. About 3,000 and 1,800. Holds #353.

**Changed:** the window for the recovery kit, as decided on 22 December 2026. The window that shows the kit and asks for three of its groups by number does not land. The kit is never shown: one window offers to copy it into a password manager and paste it back, or to print it and type the check characters at its foot. brain clears the clipboard before it asks for the paste, and never writes the kit to a file. The copied and pasted invite takes the work of `fix/sync-join-window`: brain reads a pasted invite at once and names it, and clears a copied one.

**Added:** two whole brains share a note through the relay's own code, and nothing the relay received, answered or stored holds a word of the note, a name of a file, folder or person, or a group of the kit. A line sent in the clear on purpose is found, so the search is known to work. test: `the_relay_never_holds_a_word_of_a_note`

**Fixes:** those the reads of this code named, kept by the lane until they are mended. Each comes with its test.

### Task 8: The deployed relay

**Files:** the Worker shell as a crate of its own above `brain-relay`, since a crate brain links may not build as a `cdylib`; `crates/brain-relay/src/front.rs`, `feat/sync-relay-carry:crates/brain-relay/src/edge.rs` and `carry.rs` beside it, `wrangler.toml`. About 1,500 in all. Holds #342.

**Proof:** two homes share a folder through staging, and the stored objects and tables show nothing readable.

### Task 9: The signed app

**Files:** `pkg/`, `scripts/sign-macos.sh`, `.github/workflows/release.yml`, `crates/brain/src/update.rs`, `src/update/bundle.rs`. About 400 and 700. With it the store of team sync's keys: the data protection keychain, which answers only the signed app and is in no backup, taken from #367. A feed's key stays in the login keychain, so `secret.rs` picks the store by service. This one changes the default build, so it stands alone. It does not hold up Task 10, which can use an app signed from its branch.

**Fixes:** the signing check starts the bundled brain, so a wrong profile fails there and not on a person's Mac; the installer package is not relocatable.

### Task 10: The video

- [ ] Build and sign the app from main with `team-sync` on.
- [ ] On two Macs: create, invite, join, share, accept, then a save each way.
- [ ] Record both screens, and the relay's stored bytes for that note.

### The order after the video

Decided on 27 December 2026. Each is used and stress tested on the maintainer's own computers before anyone outside the project hears of it:

1. Team sync to release: the tasks below.
2. Partner grants: a person of another organisation is given a folder. Who, which folder, read or write and until when are plain settings, with no fixed shape. Task 14.
3. A person's own computers, with their private notes, under a rule of its own so that nothing private ends up in a shared folder.
4. brain's own record between those computers.

**Before the first real log is written**, since a log's rules are dear to change afterwards: a log can say that it needs a newer brain. An owner's computer writes it, one format at a time, and a brain that does not know that format stops there, says it has to be updated, and changes nothing. Without it an older brain skips an entry it does not know and reads on, and two brains disagree on who is listed. test: `a_brain_that_knows_an_older_format_stops_and_changes_nothing`

### After the video, before any release with team sync

- **Task 10d, stress.** Right after the video, and automated. Before anyone outside the project hears of team sync, each with a shown result, against a local relay in the sandbox or on CI:
  - A new computer reads a folder log of over 100,000 entries and 256 MiB.
  - Ten computers write one folder at once, with the network cut and back, and all end with the same notes.
  - The app is killed in the middle of a send and of a pull, and nothing is lost or sent twice.
  - Every fault the reads and attacks found is listed beside the test that failed before its mend.
- **Task 10b, the way in.** From making a team to the first shared note, in windows and in the menu bar item. A design with each window's words first, then code on the maintainer's yes. No one outside the project makes a team before it is in:
  - Approving shows which computer asks, since when and for which invite, before anything is added, and says what is proven (the code) and what the computer only claims (its name).
  - Copying an invite leaves it open. One not used yet can be copied again until it is used or runs out.
  - The relay's address and ticket are asked for in one window, so copying one never costs the person the other.
  - The press on Join also accepts the folders already shared, as decided on 22 December 2026. Its window says where they are kept and that a removal deletes the received copies, since that press is the consent to it. A folder shared later arrives in the same place without another press.
  - An invite works once and for a day: the relay keeps a record of each, and the team's ticket is no longer in it but comes sealed in the welcome.
  - An owner adds a new person, or another computer of someone in the team, themselves included.
  - An invite not used yet can be cancelled. Its number is shown as proven only once the owner's computer has checked it against the invite it keeps.
  - The kit's window promises recovery only once restoring from the kit works, and that comes before anyone outside the project makes a team.
  - The menu bar item makes and copies an invite, shows who waits for approval and accepts a folder. It says whether this computer is up to date, when it last synced and with whom each folder is shared. The commands stay.
- **Task 10c, no terminal.** The installed brain runs team sync by itself and comes back after a restart or a crash, on every system a team runs on. Task 19b of the plan of 18 December.
- **Task 11, removal.** `remove.rs`, `wipe.rs`, receipts; about 600 and 1,500. Holds #350. Release condition: what the docs say of a removed computer's copies is what the code does, with a test.
- **Task 12, key stores on Windows and Linux.** #367, then #439.
- **Task 13, owner rules.** `feat/sync-owner-rules-2`, after its cold read is folded in. Cut the same way when its turn comes.
- **Task 13b, managing a team.** One place in the menu bar item, no terminal: who is in the team, their computers and folders; invite, approve, remove a computer or a person, take someone out of a folder, make someone an owner. It starts from what a person wants to do, works with the keyboard alone and with a screen reader, and tells nothing by colour alone; someone who has not seen it walks the pictures before they are shown. On top of Tasks 11 and 13. Pictures first, then code on the maintainer's yes.
- **Before anyone outside the project makes a team:** Tasks 7b, 10b, 10c, 10d, 11, 13 with restoring from the kit and removing a lost owner's computer, and 13b.
- **Task 14, partner grants: a folder shared outside the organisation.** Five pieces: a join on a folder's own log; a grant to read or to write, with an end date or none, chosen in the window; how that computer learns of a change; a click that takes it back and rotates the key; one test from invite to nothing new arriving. The window says that the reader sees the folder's whole history, deleted notes too.

## Review Focus

- A teammate's edit while this Mac was asleep: it arrives on wake, and nothing here is lost. Task 5.
- The shared folder on a disk that is not mounted: nothing is deleted for anyone. Task 5, by the emptied folder test.
- Two saves at once on the two Macs: both texts are kept. Task 5.
- An invite pasted with spaces or a line break: it works. Task 7b.
- A person who has never seen a recovery kit saves it and proves they did, with nothing to count. Task 7b.
- No network while sharing: the person is told, and it finishes later. Task 7b.

## Second executor

none

## Not Built

- A new, thinner sync: the code exists and passed end to end.
- The invite as a link: it belongs to the client path, after Task 14.

## Live check

- The keys are kept by a signed app and read back after a restart (Task 9).
- A window opens on the second Mac's screen and takes an answer (Task 10).
- [after merge: the lane] a save reaches the other Mac within a few seconds; the last run took 17 seconds and the cause is not known (Task 10).

## Handoffs

- To client brain: Task 14 as cut above, for its question to the maintainer.

## Library contract

none: the libraries and their rows are in the spec.
