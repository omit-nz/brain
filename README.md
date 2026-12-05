# brain, by omit

Leave a brain at home. brain keeps a folder of your Markdown notes searchable on your own computer, and gives your AI tool the same search, so it answers from what you have written down. A Rust daemon and command line with a local MCP server. Apache-2.0. Built by [omit](https://omit.nz).

## What works today

- Search over your notes on your own computer, by words, meaning and links. When no note answers a question it says so, and names the closest few apart, as notes that may not answer it. For three words or fewer it also lists notes holding every one of them, common words such as "the" aside. It says when each note it finds was written, marks one that another note corrects or supersedes, orders by date when you ask for the latest decision, says for a copy whose source it has recorded whether that file has changed since, and keeps the questions nothing answered (`brain gaps`).
- Claude Code and Claude Desktop search your notes, capture new ones into an inbox, correct a note and list what is due for review.
- A background daemon indexes a note soon after you save it (macOS; on Linux you run `brain daemon` yourself).
- Rooms, so AI sessions on one computer can leave each other messages.
- A Claude Code plugin: a session starts with the notes due for review and the memory indexes you name. What brain reads and decides at each hook is kept on your computer ([docs/traces.md](docs/traces.md) says what, and when it is dropped); the check of a written note keeps nothing.
- Note guards: when Claude Code writes a note, brain says what the write put wrong and offers the fix. It never stops a save. This needs the plugin, which `brain connect claude-code` installs.
- Copies of Claude Code's auto-memory that follow their sources (`brain memory follow`).
- Import of a learning-loop vault.
- Your WhatsApp chats as notes your AI tool can search (macOS). WhatsApp's terms bar it, so read [WhatsApp](#whatsapp) before you link.
- `brain setup`, and `/brain:setup` in Claude Code: your notes folder, the index and the settings in one step.
- Signed releases and updates.

brain is pre-1.0 and early. A Mac with Apple silicon is the platform it is used on. Linux and Windows builds are published and tested in CI; connecting an AI tool is not supported on Windows yet.

## Planned, not built

- Upkeep that notices what has gone stale or should be written down.
- Your own email, for your own AI only.
- Screen context, off until you turn it on.
- Sync between your devices and your colleagues, through a relay that only ever holds ciphertext.

None of these exist yet, and the plans can change.

## Install

On a Mac (Apple silicon): download `brain.pkg` from the [releases page](https://github.com/omit-nz/brain/releases) and open it. It installs for you alone, with no admin password, and macOS checks its Developer ID signature and notarisation before it runs. macOS names the signer as Robin Lange (team 5BCNYRT23U), the Apple developer account omit releases under. Then run `brain setup`, which makes your notes folder and starts the daemon. Pointing brain at notes you already keep comes in a later release: until then `brain setup` and `brain init` refuse a folder, other than the one already set up, that holds notes brain did not make, or an Obsidian folder with no notes yet. Or run `brain connect claude-code` first and then `/brain:setup` in Claude Code.

On Linux (x86_64), and for CI and scripted installs:

```bash
curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/install.sh | bash
```

Then `brain update` moves you to each new release once its signature checks. [docs/release.md](docs/release.md) says what is trusted and when, and [SECURITY.md](SECURITY.md) answers the questions a security review asks.

## Auto-memory

`brain memory follow ~/.claude/projects` keeps brain's copies of Claude Code's auto-memory in step: the daemon looks every minute, rewrites a copy whose source changed, and archives a copy whose source it has seen there and two looks in a row then found gone. A copy you have edited is left as it is, a copy you have removed stays removed, and a followed folder that is missing or empty changes nothing. `brain memory run` makes one pass now, and `brain memory unfollow` stops. `brain setup` follows it too, unless you have said no (`--memory off`, an `off` in guided setup, or `brain memory unfollow`) or brain has copied memory before with nothing followed now; nothing starts following on an update. A copy takes the day its memory says it was changed. A copy made before 0.3.0 is given that one line on the first pass after the update: brain says how many, and lists them in `dated-copies-<date>.txt` in its data folder before it writes them. A release before 0.2.11 that writes the config forgets a recorded no.

The followed folder is `[memory] projects` in the config. Releases up to 0.2.11 look for `[memory] follow`, so a daemon of theirs left running copies nothing a newer brain chose to follow; restart it after an update. Going back to one stops following, and `brain memory follow <projects folder>` starts it again.

A memory that looks like it holds a key or password is not copied: a note in its place names the source file and holds none of its words, and `brain status` names it. Take the key out of the source and the memory is copied, unless you have written in the note or removed it. A copy you have edited is never written over: one holding a key or a `withheld: credential` line is not searched, by you or your AI. Copies already archived, or archived because their source was gone when brain was updated, stay as they were, and so does your notes folder's git history, or any other copy of the folder: change a key that was in one. brain looks for known shapes of key and for a value given to a name such as `password` or `token`. A value that reads as a placeholder, or as the next word of a sentence (`token: stored in the keychain`), passes. So does a web address or a path given to such a name, unless the address holds a long run of letters and digits past its host; the webhook addresses of Slack, Discord, Teams, Zapier and Telegram that carry a key are caught wherever they are. It is not every secret: one written in plain prose is not caught.

Archiving is undone when the source returns: the same file comes back under the same id. If its words changed while it was away, a new copy is written under that id and the old one stays in `_archive`. An archived memory is out of search, and `brain status` says how many there are. Archiving does not purge it from brain's traces. Deleting the archived file brain would bring back does, once two passes have found it gone, and that memory is not copied again. If it returned with other words it kept its id, so removing the new copy can purge the old words' traces too.

When a project's memory folder becomes a link to another project's, its copies move to the new name; where brain had already copied a memory under both, the copy under the old name is archived, or kept if you edited it. To move a project's memory yourself, run `brain memory unfollow`, move it, link the old name to it, and follow again; run no import in between.

## Past sessions

`brain setup` turns this on unless you have said no (`--sessions off`, an `off` in guided setup, or `brain transcripts off`), and nothing starts it on an update. `brain transcripts on` has brain read your past Claude Code sessions from `~/.claude/projects` into a store of its own, `transcripts.db`, apart from your notes. It takes only what you and Claude said, never a tool's input or output, and keeps a question with its answer as one piece; what Claude said back to something nobody typed, such as another session's message, is kept without a question. The daemon reads a session file once it has not changed for ten minutes, newest first, a few megabytes at a time. What is older than 90 days is dropped (`brain transcripts keep` takes 7 to 365), and what brain read stays for that long even after Claude Code removes the file. A turn that looks like it holds a key or password is left out, by the same check as for memories, which is best effort: it misses some keys.

`search_my_brain` answers from past sessions too: up to three of them after your notes, marked as what was said then, where ONNX Runtime can rank them. `search_company` never does, and a question only a session answers still counts as one your notes do not. `brain transcripts search` searches what was said, and `brain transcripts status` says what is read and held. `brain transcripts pause`, `brain transcripts resume` and `brain transcripts off` stop and start reading; off leaves what was read, unused. `brain transcripts skip` leaves a project's folder out and drops what it gave. `brain transcripts delete` takes a session, or a span of days, out of the store for good: it says what it would take until you add `--apply`, purges the calls brain recorded as answered from it, and never reads it again, nor the same words in a resumed or forked copy (a session file already gone before brain could look is one it cannot cover, and it says so). Your Claude Code session files, notes and memories, and later sessions that quote what you deleted, stay. What a session's agents said is left out unless you ask with `brain transcripts agents`. A store brain cannot read is named by `brain status`, and `brain transcripts reset` sets it aside, keeping what was deleted and the folders left out where the old store can still give them.

## WhatsApp

brain can link to your WhatsApp account as one more linked device and keep your chats as notes. This needs macOS, and nothing happens until you ask for it: ask your AI tool to link WhatsApp, or run `brain whatsapp link`.

WhatsApp's terms bar unofficial apps like this one. Your account can be warned, restricted or banned, and brain cannot promise otherwise.

**Before you link.** Try it on a spare number and phone first, for a week with no warning, before the number your work depends on. If anyone's messages must not reach your AI tool, such as a client whose agreement with you does not allow it, hold them first: `brain whatsapp hold --number <number with the country code>`. That keeps out their own chat and what they write in groups ([Limits](#limits) says when it can come late).

**Linking.** A system window says what will be read and asks you. brain then shows a code to scan with your phone, and after the scan a window lists your chats so you can tick the ones to keep out. Nothing becomes a note until you have answered.

**What is read.** Your direct and group chats, what you send and what others send you, and that calls came in. You get recent history, not everything. Disappearing messages are kept. The people you chat with are not asked or told; brain shows you a message you can copy and send them, and never sends it itself. brain sends no message and no reaction, marks nothing read or played, and shows no typing or online state. It does send what the connection itself needs, delivery receipts among them, so a sender may see a message as delivered while only brain is online.

**What a note holds.** Each chat becomes one note a day under `whatsapp/` in the folder AI writes are saved in, private and kept out of git. A message reads as a time, a name and its words. Photos, videos, documents and other media are named and never downloaded, and a call reads as a line saying whether it was voice or video and from whom. Your AI tool searches these notes, and what it reads of them goes where its model runs, as with any of your notes. The link's keys are kept in brain's store, encrypted under a key in your Keychain. The words of your messages are not encrypted, in the store or in the notes.

**Changes.** A message its sender edits or deletes for everyone changes in the note too, and the words it had leave brain's store, search and traces, though copies brain made of its own records may still hold them. Delete for me changes nothing. A note you change, move or delete is left alone, and `brain whatsapp status` counts the ones that may still have such words; `brain whatsapp resume <chat> <day>` archives what stands in its place and writes the day again.

**Voice notes** need `brain meet`, which writes them out on your Mac in English; brain keeps no copy of their audio. Releases do not carry `brain meet` yet: from a checkout, `scripts/install-meet.sh` builds and installs it (macOS 26 on Apple silicon). Without it a voice note reads as not transcribed, and is written out once you install it.

**Keeping chats out.** `brain whatsapp hold <chat>` keeps a chat out and deletes what brain had of it. Or ask your AI tool: asked there, the hold takes effect at once and a system window asks before anything is deleted. `brain whatsapp unlink` signs brain out and deletes the link's keys; your notes and what brain had of your chats stay.

## Limits

- brain writes no id into a note it finds: a note with no id in its frontmatter is known by its path, and one that repeats another note's id is too, so renaming or moving it reads as one note removed and another added. Notes that already carry an id keep it. (`a_pass_writes_nothing_into_a_note_with_no_id`, `a_duplicate_id_leaves_both_files_alone`)
- Only a kept note of yours, or of nobody's, can be marked still true: not one in the inbox or under `private/`, which brain would never ask about again, and not a room post, and not one whose owner brain cannot read. (`confirm_refuses_what_is_not_the_persons_to_confirm`, `a_room_post_is_neither_offered_nor_confirmed`, `confirm_never_replaces_an_owner_it_cannot_read`, `an_owner_past_a_blank_or_comment_line_is_still_an_owner`)
- A copy of a memory you marked still true loses that when the memory changes: the words are new. (`a_confirmed_copy_still_follows_its_source`)
- A project's memory folder moved before the old name is linked to the new one gets new copies, ones you had removed included. The old copies are archived, or kept if you edited them, and the archived ones come back if you move the folder back. (`a_folder_moved_with_no_link_is_copied_anew`)
- A notes folder renamed under 0.6.0 or earlier, before the update, is not tied back: copies of memory made under its old name stay as they are and stop following their sources. (`a_folder_renamed_before_the_update_keeps_no_tie`)
- `brain import` run between a memory folder's move and the next pass copies that project again under its new name. (`an_import_between_a_move_and_the_first_follow_copies_the_project_again`)
- A linked project whose new name brain has never copied: a file of the same name there is taken for the old memory renamed, and the copy takes its words. If it was a different memory, the old words are not kept. (`a_linked_name_never_copied_takes_the_old_copy_and_its_words`)
- A copy you removed is written again if its project was linked to one that has its own copy of that memory and you later undo the link. (`a_removed_copy_is_made_again_after_a_link_is_undone`)
- A pass killed after writing copies and before saving its record leaves those copies reading as yours, so they stop following. (`a_pass_killed_before_the_ledger_save_leaves_its_copies_as_the_persons`, `a_changed_copy_cut_short_before_the_ledger_save_is_not_taken_for_the_old_one`)
- A followed folder that is reset takes those memories out of search until it is restored. (`a_folder_reset_and_restored_in_halves_leaves_the_vault_as_it_was`)
- A `supersedes` naming a memory copy does not count when the copy reads as later than the note naming it, even if that date is only something the memory mentions. `corrects:` with the copy's id or path counts whatever the dates say. (`a_later_date_in_a_memory_copy_outdates_a_supersedes_naming_it`)
- A memory that is removed and written again every few minutes moves its file each time. (`a_source_that_comes_and_goes_moves_its_file_each_time`)
- An archived file you move elsewhere, or rewrite without its id, reads as deleted and its memory is not copied again; one you moved into your notes is a note there, and its traces stay if the index has seen it by then, as it does while the daemon runs. So does every one of them read as deleted if your notes folder is copied without `_archive`. (`an_archived_file_rewritten_without_its_id_reads_as_deleted`, `an_archived_file_moved_into_the_notes_keeps_its_traces`, `a_vault_without_its_archive_folder_reads_as_the_files_deleted`)
- An archived file you move back by hand while its source is still gone is archived again. (`an_archived_file_moved_back_while_its_source_is_gone_is_archived_again`)
- After you follow a different folder, memories archived before are not brought back; one that returns is copied afresh, and the archived file stays. brain no longer tracks that file, so deleting it purges nothing. (`another_followed_folder_restores_nothing_and_takes_no_id`)
- `brain import` of an archived memory's source writes a fresh copy with a new id, and the archived file stays. brain no longer tracks that file, so deleting it purges nothing. (`an_import_copies_an_archived_memory_afresh`)
- WhatsApp is linked on macOS only: the question and the code to scan come in system windows. (`a_link_is_only_asked_of_a_running_daemon`)
- WhatsApp names some people by a linked id and not by their number. `brain whatsapp hold --number` meets such a person once brain has learned which number the id is: until then their messages are kept, and the hold takes them when it is learned. (`a_linked_id_shows_its_short_form_until_its_number_is_learned`, `a_pair_learned_from_a_message_takes_what_the_linked_id_had`)
- A hold without `--number`, from your AI tool or the command line, keeps out that chat only: what the same person writes in a group is still read. (`a_persons_hold_of_a_number_leaves_their_group_lines`, `a_companys_number_hold_takes_the_senders_group_lines`)
- What a sender deletes for everyone leaves brain's store but stays in the daily copies brain had made of that store. The newest seven copies are kept, however old they are. (`a_daily_copy_of_the_store_keeps_words_deleted_after_it`, `the_newest_seven_copies_are_kept`)
- A held chat whose delete you answered no keeps its day notes as they were, out of brain's answers: they keep words their sender has deleted since. (`a_held_chat_answered_no_keeps_deleted_words_in_its_files`, `held_chat_leaves_search_before_any_yes_and_stays_out_after_a_no`)
- A piece of WhatsApp history brain cannot store is not acknowledged, and your phone may not send it again: an edit or a delete in it is then missed. (`a_history_chunk_that_cannot_be_stored_gets_no_receipt`)
- A conversation in that history which brain cannot decode is skipped, and nothing says so. (`a_conversation_that_does_not_decode_is_skipped_without_a_word`)
- The names saved in your phone's address book are kept in brain's store as plain text, for people you have no chat with too. None is taken in for yourself or for a person you have held. (`a_saved_name_is_kept_in_plain_text_with_no_chat`, `no_saved_name_is_kept_of_a_held_person_or_of_oneself`)
- A call line does not say whether the call was missed or answered. A call that rang while brain was not connected makes no line, nor does one that names anyone held, nor a group call that names no group. (`a_call_nobody_answered_is_a_line_that_does_not_say_missed`, `a_call_offered_while_brain_was_away_is_no_line`, `any_hold_of_anyone_a_call_names_keeps_it_out`, `a_group_call_that_names_no_group_chat_is_no_line`)
- A voice note is written out only where `brain meet` is installed, only as English, and not at all if it is over fifteen minutes. (`no_meet_means_a_not_transcribed_line_then_a_later_fetch_from_media_ref_fills_it_once`, `a_voice_note_is_written_out_as_english`, `a_note_over_fifteen_minutes_is_not_heard`)
- A voice note brain cannot fetch or hear is tried three times over about a day, then stays not transcribed. (`a_note_is_tried_three_times_a_while_apart_then_given_up`)
- An edit that arrives before its message waits seven days for it, then is dropped. (`parked_edits_expire_after_seven_days_and_go_with_a_hold`)
- A WhatsApp day note you changed or moved is not written again, so it can keep words their sender has since edited or deleted. `brain whatsapp status` counts such days. (`a_withdrawn_line_in_a_stopped_day_is_said_in_status`)
- If the `brain whatsapp names` item in your Keychain is lost or changed, brain cannot tell who is held: it reads nothing from WhatsApp and refuses to hold, unhold or link, and this release has no way back. (`a_lost_or_changed_names_key_never_reads_as_no_holds`, `no_link_is_made_once_the_names_key_is_not_the_holds`)
- If brain's store is brought back from a daily copy, holds made since that copy are gone, and those chats are read again once you link again. The list of chats you are shown then has only the chats the copy knew, so someone you held by number and never had a chat with is not on it: hold them again before you link. With no copy that can be read brain starts a fresh store, and every hold is gone. (`a_hold_made_since_the_copy_is_gone_after_a_restore`, `a_fresh_store_has_no_hold`)
- A hold deletes a chat's whole folder, in your notes and in their archive. A file you put in it goes too. (`hold_deletes_lines_notes_folder_index_vectors_and_traces_and_hashes_history_paths`)
- brain knows a chat folder it made by a file it keeps in it, `.brain-chat`, which it matches to a person with a key in your Keychain. If that key and brain's store are both lost, or you renamed or copied the folder or removed that file before the store was lost, the chat gets a new folder and a hold deletes only the new one: the old notes stay in search until you delete them. (`under_another_names_key_old_notes_are_left_as_they_are`, `a_copy_of_a_chats_folder_is_left_alone`, `a_folder_marked_for_no_chat_or_another_is_left_alone`)
- After brain's store is lost, a hold reaches the chat's own folder by that file and nothing else brain once recorded: a day note you had moved elsewhere stays in search, and so does what other chats' old notes keep of the person. (`after_a_lost_store_a_hold_reaches_only_the_chats_own_folder`)
- The archive keeps no `.brain-chat`. After brain's store is lost, a hold reaches a chat's archived notes only where the chat's folder of the same name still stands in your notes: with that folder gone, they stay on disk in the archive, out of search, until you delete them. (`after_a_lost_store_the_archive_alone_is_no_chats`)
- While brain cannot read a folder's `.brain-chat`, it does not take that folder back after a loss, and the daemon's log says "brain could not write a chat's note", with the kind of error. The chat is written in a new folder, and a hold leaves the old notes in search until the file can be read; brain then asks you before deleting them. (`a_hold_reaches_a_folder_with_an_unread_mark_only_once_it_is_read`)
- A hold, or a delete for everyone, does not reach what brain kept of your past AI sessions. If a session quoted a chat, `search_my_brain` can still answer with those words. `brain transcripts delete --session <id> --apply` takes a session out, with the id a search of past sessions names. (`a_hold_leaves_what_a_past_session_quoted`)
- `brain whatsapp unlink` keeps your chats: the notes, and the messages in brain's store, in plain text, those of a link you left before choosing what to keep out too. No command deletes all of them at once. (`unlink_signs_out_and_clears_everything`)
- `brain whatsapp hold` on a command line deletes at once, with no window, so an AI tool that can run commands on your computer can delete that way. (`the_command_line_deletes_at_once_with_no_window`)

## Connect your AI

- Claude Code: `brain connect claude-code`. It runs Claude Code's own `claude mcp remove` and `claude mcp add` for a user-scope server named `brain`, so it replaces any server of that name you added yourself, and it writes no file of Claude Code's itself; start a new session afterwards. It also installs a plugin through `claude plugin`, from a folder in brain's own data folder, with five hooks that each call `brain hook`, and the commands `/brain:setup`, `/brain:tutorial` (also `/brain:walkthrough` and `/brain:guide`) and `/brain:help`. Setup run there for the first time goes on into the tutorial: four short steps on your own notes, each a question you answer in chat. Before brain is set up its fifteen tools only say how to start setup. A hook answers within 250 ms or says nothing, and never blocks a session. After Claude Code writes or edits a note in your notes folder, brain tells it what that write put wrong (frontmatter brain cannot read) with the fix to make; the save has already happened. Two more checks are off until `config.toml` asks for them: `[guards]` with `dashes = true` (no em or en dash in a note's words), `require = ["source"]` (frontmatter keys a note has) and `require_in = ["3-permanent"]` (the folders `require` holds in; every folder when left out; `brain status` names one outside your notes folder). With `dashes = true`, `capture` and `correct` make those dash fixes in your words before saving them, and say which lines they changed. Notes changed any other way are not checked. The check after a write runs only from that plugin, so an AI connected to brain's tools alone gets none; `brain status` says when `brain connect claude-code` has not written the plugin. A session starts with the notes due for review; name a memory folder with `--index <folder>` and its `MEMORY.md` is shown too, unless it looks like it holds a key or password. What brain records about each one is in [docs/traces.md](docs/traces.md).
- Claude Desktop: open `brain-<version>.mcpb` from the release page. The extension's copy of brain hands every connection to the brain you installed, so it needs the install above first.

Both reach your notes through the same fifteen tools: search your brain, search only the folder you chose to share, ask to share a folder, stop sharing, capture, correct, say a note is still true, due, four for rooms, WhatsApp, setup, and the guided first run.

## Rooms

A room lets your AI sessions leave each other messages on this computer, even sessions signed in to different Claude accounts. A room is the folder `rooms/<name>/` in your vault and each post is a private note in it, so search finds posts and nothing leaves the machine. `room_post` writes a post (to `squads` unless a room is named), `room_new` shows the posts a session has not seen yet, `room_read` shows a room's newest posts whether or not it has seen them (and marks none seen), and `room_list` lists the rooms. Give each session its own name with `brain connect claude-code --as "<name>"`, or pass `as` on a call; without one, posts carry the name brain was set up with. The same works from a terminal: `brain room post <text>`, `brain room new`, `brain room read --last <n>` and `brain room list`.

## Commands

- `brain setup`: set brain up, taking the defaults, or `--guided` to be asked. On a brain already set up it restarts a running daemon and starts none.
- `brain init`, `brain status`, `brain update`: set up over an empty folder or one of brain's own notes, see what the index holds, install the newest signed release.
- `brain start`, `brain stop`, `brain daemon`: keep the index up to date at every login or in a terminal.
- `brain whatsapp link`, `brain whatsapp status`, `brain whatsapp unlink`, `brain whatsapp resume <chat> <day>`: link your WhatsApp account, see where it stands, unlink it, and write a day's note again ([WhatsApp](#whatsapp)).
- `brain whatsapp hold <chat>`, `brain whatsapp unhold <chat>`: keep a chat, by its name or its number with the country code, out of brain, or ask to have it read again. A hold records nothing more and deletes what brain had of the chat; copies brain made of its own records may still hold it. `--number` is for a number your company's records keep out, which also drops what that number wrote in groups. A group day note you changed or moved keeps those words: brain leaves it out of its answers and `brain whatsapp status` says so. A copy you made of it is searched like any note.
- `brain share <folder>`, `brain share off`: ask to share one folder of your notes, which a system window asks you to confirm (macOS only at first), or share nothing again, at once.
- `brain index`, `brain search`, `brain show`, `brain gaps`, `brain due`: index now, search, print a note, list unanswered questions, the oldest 20 notes due for review (`--all` for every one) and recent notes with something left open.
- `brain add`, `brain correct`, `brain inbox`, `brain inbox keep`, `brain inbox skip`: write a note into the inbox, correct one, and work through the inbox.
- `brain connect`, `brain mcp`: connect an AI tool, and serve it.
- `brain meetings`, `brain meetings open`: list your recorded meetings by date and length, and open one in TextEdit. brain prints no name and no word of them. `brain meet` records one, once the meet extension is installed: from a checkout, `scripts/install-meet.sh` builds and installs it (macOS 26 on Apple Silicon). Then `brain meet check` proves both sides are heard, `brain meet --no-ai` records a call your AI will not see, and `brain meet retry` and `brain meet drop` deal with one that was never written up.
- `brain calls`: the last tool calls your AI tools made and what each asked. No reply and no captured text is kept.
- `brain memory follow`, `brain memory run`, `brain memory unfollow`: follow Claude Code's auto-memory.
- `brain transcripts status`, `brain transcripts on`, `brain transcripts off`, `brain transcripts pause`, `brain transcripts resume`: whether past sessions are read.
- `brain transcripts keep`, `brain transcripts skip`, `brain transcripts unskip`, `brain transcripts agents`: what of them is kept.
- `brain transcripts run`, `brain transcripts search`, `brain transcripts reset`: read what is due now, search it, set the store aside.
- `brain transcripts delete`: take a session or days out for good; it only says what it would take until `--apply`.
- `brain import learning-loop`: copy another brain's notes in. A copy gets no review date until you say it is still true: then brain asks again in 90 days, or `[review] days` in `config.toml` (7 to 365).
- `brain import clear-review-dates --imported-on <day>`: take out the review dates 0.2.5 and earlier stamped on what they imported. It only lists them until `--apply`. A date you confirmed stays.
- `brain room post`, `brain room new`, `brain room read`, `brain room list`: leave and read messages between sessions.
- `brain usage`, `brain usage on`, `brain usage off`: see and set what omit is sent.
- `brain setup reminders`: turn brain's reminder to run setup off or on.

## What omit sees

omit looks at usage, never at notes. brain sends one report a day of counts of its own use, and never note text, titles, questions or paths. [docs/usage.md](docs/usage.md) lists every field, and `brain usage off` stops it. Sending is on by default. brain also downloads its search model from Hugging Face on first use, and the installed daemon checks GitHub for updates. Once you link WhatsApp, the daemon also connects to WhatsApp: for the link itself, for a version number from `web.whatsapp.com`, and, from WhatsApp's media hosts, for the audio of voice notes and any history too big to come over the link.
