# WhatsApp as a brain source: what you say to people there becomes part of your context

Status: designed, not built. 3 December 2026. Written against `origin/main` at `a3d6f98` (0.6.0 plus the own-store spec, #54), VISION.md from PR #53 and the own-store plan 1 record as built (`~/.claude-bot/reports/2026-12-02-brain-sync-continuation-3.md`, plan/own-store-0-7 at 4bbfab4). Build waits for own-store plan 1 to merge and for own-store plan 2's `brain_platform::dialog` (the window the link uses); if plan 2 is not merged when the build starts, Task 5 builds the window kinds it needs and says so.

Robin, 3 Dec: "yes whatsapp as a brain source please asap - i and others do a lot of business over whatsapp". Earlier: "surely adding whatsmeow in rust to the brain isn't hard". The chief of staff, 3 Dec, relaying Robin: "ideally rust so it goes into the existing daemon".

## Intent

A person links brain to their WhatsApp the way they link WhatsApp Web: scan a code on the phone. From then on brain reads what comes in and goes out, turns each chat's day into a note, and recalls it beside their email, calls and notes. It never sends, never replies, never marks anything read. It is for Robin first, then for everyone who runs a business over WhatsApp.

## Vision

- Principle 1, joins what the person already uses: serves it. WhatsApp is where the work already happens; nothing moves.
- Principle 2, never in the way: serves it. The client runs inside the daemon on its own tasks; no hook, save or session waits on it. It surfaces one thing, the link going wrong, and only when it matters.
- Principle 3, no commands: serves it. The normal path is one agent tool behind one plain question ("link your WhatsApp?") and a window the daemon opens with the code. Commands exist for power users and tests.
- Principle 4, work then right then fast: the build order below ships a working read path before polish; the two jumps are a privacy hole (held chats) and the ban risk.
- Principle 5, local first: serves it. Messages and keys stay on the Mac; notes go to the save folder, which is private. Content a person holds, or that belongs to a no-ai company, reaches no model because it is never written.
- Principle 6, consent first: bends, and this is for the chief to confirm before the build (Open question 1). brain reads other people's messages to the account owner. The permission it needs is the owner's; the other people are not asked, exactly as with mail. The bend is softened by a one-step hold per chat and by never recording a call.
- Principle 7, recall regressions: serves it. Chat notes join the search test set before release: one case per kind of note (a day, an edit, a deleted line, a voice note, a group).
- Principle 8, say only what a release does: the README and the app name the ban risk plainly and claim only what the shipped release reads.

## Goals, non-goals, anti-goals

Goals: link by QR; read direct and group chats live and what the phone offers as history at link time; notes searchable like any other; a chat held in one step; the first live test on a spare number.

Non-goals: sending, replying, reactions, status posts, newsletters, communities, receipts of any kind, calls audio (that is brain meet's system tap), WhatsApp Business API, a second phone number for brain.

Anti-goals: anything that makes a person's WhatsApp account worse (a ban, a phone that stops notifying, blue ticks they did not send); a note about a chat they held; a key in a file the vault or a log can show.

## Rulings

Each is a call made without Robin, with its reason.

**R1. Rust, `whatsapp-rust`, inside the daemon; no Go helper.** Evidence gathered 3 Dec from the repository and GitHub:

- `oxidezap/whatsapp-rust` (the repository was `jlucaso1/whatsapp-rust`; the old name redirects): MIT, 1,174 stars, 203 forks, 3 open issues, 30 contributors, v0.8.0 released 30 Nov 2026, last push 2 Dec 2026, releases every one to three months since March. About 8,500 test functions across the workspace, with synthetic-data protocol tests, a handshake integration test, history-sync, durability and retry conformance tests.
- Coverage, from its README and `wacore/src`: QR and pairing-code login with persistent sessions, end-to-end encrypted direct and group messages, media download, receipts, history sync, app-state sync, edits (`message_edit.rs`), reactions, groups. Its Signal layer is its own port under MIT and BSD-3-Clause (`wacore/libsignal/Cargo.toml`), not Signal's AGPL crate, so brain's licence is not touched.
- Storage is a trait (`src/store/traits.rs`), so brain can hold the session in its own store and keep the key in the Keychain (R4). Defaults (SQLite, Tokio, ureq) are replaceable; `voip` and `plugins` are off by default and stay off.
- Whatsmeow, for comparison: MPL-2.0 (file-level copyleft), 8,008 stars, pushed 2 Dec 2026, Go. Mature, but it means a second language and toolchain in the release build, a second binary to sign, update and supervise, and a pipe protocol to design. The port's own docs name whatsmeow and Baileys as second opinions, so the two track the same protocol. The Go path saves reliability only if the Rust port cannot hold a connection; nothing found says it cannot.
- Not found, and not claimed: the support matrix (`agent_docs/support.md`) lists Windows and macOS as "unqualified" (Linux CI only). I could not compile it on this Mac in the spec session, so macOS build, linking beside brain's SQLite (a `links = "sqlite3"` clash is the classic failure) and decrypting a recorded fixture are Task 0 of the plan, a gate before any other task. If Task 0 fails, the build stops and the chief takes it to Robin with the exact failure and the Go helper as the named alternative, with the numbers: a second signed binary in the release, a pipe protocol, about two extra release steps. It is not switched to on the lane's own say.
- Other Rust ports found: `YASSERRMD/Whatsmeow-rust` (1 star, last push Dec 2025), not considered.
- Single main maintainer risk: pin an exact release and vendor by git rev only when a fix we need is unreleased. A protocol change by WhatsApp breaks every client until the port catches up; whatsmeow shares that risk.

**R2. One note per chat per day.** Reasons: a "conversation" has no boundary WhatsApp gives, and a guessed one moves lines between notes after the fact; a day is a fact, matches `said`, keeps a note small enough to search, and makes edits and deletes touch one note. The cost is a conversation across midnight reading as two notes; the day note's header links yesterday's.

**R3. The store holds the lines, the note is a rendering.** An edit or a delete is an update of one row and a re-render of that day's note. No parsing of a file to find a line, no special case for the day's last line. brain made the note and records the hash it wrote; if the person edited the note by hand, brain stops rendering that day, says so once in `status`, and keeps the lines.

**R4. Keys live in the Keychain, session in the store.** See Linking.

**R5. A held chat is not recorded at all, and what was recorded is deleted.** Not written to a note, and the store keeps only its chat id and who held it (no name, no date). Existing lines, the chat's notes and its folder are deleted, not archived: they are brain's own copy of other people's messages, a copy the person has now said they do not want, and an archive would keep exactly the text the hold is meant to drop (for a no-ai company, text that Principle 5 says is never written). This bends the 'archives instead of deleting' half of Principle 6, which protects things a person made; the chief is told (Open question 1 covers it). brain meet's way (hold the call in a separate folder, unindexed) is not used, because it keeps text on disk for no reader.

**R6. A delete-for-everyone is honoured.** The sender took their words back; brain clears the line's text from the store and the note, and purges its index rows, vectors and traces, as for a note removed. Same reason as R5: this is a copy of text the other person withdrew.

**R7. Everything is on at link, holds are the exception, and nothing is a note until the person has had the chance to hold.** Robin's words ("how a user excludes a chat in one step") assume chats are read by default. The window says so before the code appears. After the link, history arrives into the store only (not indexed, not embedded, not a note, so no model can see it), and the window's second screen lists the chat names found with a hold tick on each. Notes are rendered only after the person closes that screen; a hold ticked there deletes the lines before any note exists. Principle 4 puts the privacy hole first, so holds are built before notes (build order).

## Linking

The first run asks one question through an agent tool: "link your WhatsApp so brain can read your chats? it never sends or replies." On yes, the daemon opens a window showing the QR code and the plain words: "on your phone, open WhatsApp, Settings, Linked devices, Link a device". The window is the daemon's own dialog (`brain_platform::dialog`, added by own-store plan 2 with `Ask::Confirm`); a window that shows an image is a small addition the plan names. The pairing-code flow (a code typed on the phone) is the fallback when a QR cannot be shown. macOS only at first, as `share` is; Linux and Windows say so.

The account is read, never written to, with these rules, each held by a test:

- **Read only.** The client never sends a message, reaction, read receipt, presence or typing state. The outbound stanza set is an allowlist (acks, delivery receipts the protocol requires, key and app-state traffic, and the connect-time stanzas Task 4 lists); a test drives recorded fixtures through the client over a recording transport and fails on any tag outside the list. That test is the gate, so the rule does not depend on anyone remembering it.
- **Presence.** brain sends no presence and does not turn the port's presence features on. The port does send an active IQ after every connect (`src/client/node_io.rs:1798`, `set_passive(false)`, with the comment that WhatsApp Web does the same, and the offline backlog drain follows it). Whether that makes the phone stop notifying is not known and is not claimed: Task 4 lists the port's real connect-time stanzas from a recorded fixture, tests whether skipping the active IQ is possible and what it does to the offline drain, and the first live test (spare phone) measures notifications. The allowlist below is derived from that list, not from a guess.
- **Human-like reconnect.** brain turns the port's own reconnect off (`set_auto_reconnect(false)`, `src/client.rs:2079`) and drives reconnects itself. After a drop: wait 5 s, then double up to 15 min, with random jitter of up to a quarter, and never a tight loop. A "stream replaced" (another client took the slot) or a "logged out" stops reconnecting and says so once. A reconnect storm is a test with a fake clock.
- **No bulk pull.** brain takes the history the phone offers during the link and asks for nothing older. It never calls an on-demand history request.
- **Cap on attention.** One connection, no group metadata sweeps, no contact lookups beyond what a message needs.

## Where the keys live

The session (identity keys, Signal sessions, sender keys, app-state keys) is a secret as strong as the phone's. It is stored in a table in `store.db`, each value encrypted with AES-256-GCM under a 32-byte key made at link time and held only in the macOS Keychain (item `brain whatsapp`, this device only, not synced to iCloud). The store never sees the key; a copy of `store.db`, a daily backup or the vault never opens a session. The key is never printed, logged or put in a note or a trace; the encrypted values never appear in `status`. Reading it uses the `security-framework` crate (MIT or Apache-2.0), which the plan names in its commit. The item is made with an access rule naming brain's Developer ID signing identity, so a self-update signed the same way reads it without a prompt (`crates/brain-platform/src/codesign.rs` already checks that identity); a live check confirms it across a real update. A missing item reports "needs a link again"; a locked Keychain or a refused access reports "brain needs Keychain access" and never deletes the session or reads as unlinked. Neither falls back to a file and neither writes.

## When the phone unlinks it

WhatsApp tells the client it was logged out (the port's `LoggedOut` event). brain then: deletes the session rows and the Keychain item, stops, marks the source `unlinked` in `sources`, keeps every note and line, and tells the person once, through `status` and the next `due`, in plain words: "WhatsApp unlinked brain from your phone; chats stop here until you link again." A link made again resumes the same chats, matched by chat id. A phone not seen for 14 days drops linked devices on WhatsApp's side; the same path handles it. brain also offers "unlink" by agent tool: it signs the device out, deletes the session and key, and marks `unlinked`.

## What becomes a note

Where: the save folder, whatever own-store says it is (`<save folder>/whatsapp/<chat dir>/<yyyy-mm-dd>.md`; on an upgraded vault the save folder is `0-inbox/`), so every chat note is private and unshared by the own-store rule (a note outside the shared folder is private whatever it says). A chat name that is a phone number uses the number; names are made safe as file names and a collision gets the chat id's short hash. Note text is indexed and recalled like any other; frontmatter says `source: whatsapp`, the chat, whether a group, the participants (names) and the day; brain writes `said` as the day.

Lines: `HH:MM Name: text`, in the Mac's time zone when the message arrives. The message carries an epoch time and no zone, so the day a line belongs to is fixed at arrival and a later change of zone moves nothing. Sender is the contact's saved name, else the push name they set, else their number. You are `Me`.

- **Media** is a reference, never a copy: `HH:MM Name: [photo: caption]`, `[document: file name, 240 KB]`, `[video, 0:31]`, `[sticker]`, `[location: place name]`. The file is not downloaded. A later release may fetch one on a person's ask.
- **Voice notes** are downloaded to memory, decoded (Ogg Opus, 16 kHz mono), transcribed on the device with the engine `brain meet` uses (`plugins/meet/Sources/brain-meet/Engines.swift`, Apple's SpeechTranscriber, on-device model required as in brain meet; if it is not available the line is left untranscribed), and the audio is never written to disk: `HH:MM Name: [voice, 0:23] words`. The decoder is a small Rust crate for Ogg Opus the plan picks and names; the transcribe call is a new `brain meet transcribe` mode that reads 16 kHz mono PCM on stdin and writes text on stdout so Rust never links Apple's framework. Without brain meet installed, the line reads `[voice, 0:23, not transcribed]` and is filled in when it appears, by a re-render.
- **Calls** are log lines from the call events (the events exist with `voip` off, `wacore/src/types/events.rs:264`; Task 9 confirms they fire without it, and if they do not there is no call line): `HH:MM [call: voice, from Name, 12 min]` or `[call: video, missed]`. No audio, ever; recording a call is brain meet and its consent rule, not this source.
- **Groups** are one note per group per day; each line shows its sender. The participants list is the members who spoke that day.
- **Edits** replace the line's text and add `(edited)`; the earlier text is not kept. **Deletes for everyone** replace the line with `[deleted by sender]` (R6). **Deleted for me** on the phone changes nothing here. **Reactions** and **replies**: a reply shows the quoted first 80 characters as `> ...` on the line above; reactions are dropped.
- **Disappearing messages** are kept: the person saw them, and the sender's timer is theirs. This is stated in the link window so no one is surprised.
- A message that cannot be decrypted is a `[could not read this message]` line, with a count in `status`, retried when the protocol resends.

## Privacy and holds

Robin ruled on 3 Dec that customer information may go to AI (training opted out). The holds that remain:

- **A chat the person marks private is held.** One step, by agent tool: "don't keep my chat with Mum" (a name, a number or a group name), no permission question because it only narrows. It takes effect at once: the chat's lines are deleted from the store, its notes and folder are deleted, the index rows, vectors and traces are purged, the record's history paths are replaced by their hashes straight away (not after seven days, since a chat folder name can be a phone number), and the chat is recorded only as a held id and who held it. The daily store copies age out in seven days and the release notes say so. `unhold` is the same tool; a held chat's past is not recovered.
- **A company marked no-ai in omit's CRM stays held.** brain does not read omit's CRM; omit hands brain numbers. `brain whatsapp hold --number <e164>` is the one door, and the omit side (a CRM no-ai flag turning into a hold on every phone number of that company's contacts, and lifting it when the flag lifts) is a separate small piece named in the plan's last task as a hand-off to the lane that owns the CRM, not built here. Until it ships, the CRM-held list is empty, and the spec says so rather than claim it.
- A held chat's messages are dropped on arrival before they reach the store; the only trace is its chat id and `held_by` in `wa_holds`.
- **Nothing is shared.** Chat notes live in the save folder; moving them is the person's choice, as for any private note.
- **Consent of the other side.** brain says so in the link window: "brain reads what people send you, as your email does. It never replies and you can hold any chat." Whether this is enough for Principle 6 is Open question 1.

## The ban risk, stated plainly

WhatsApp's terms bar unofficial clients, and the port's own README says so. An account can be restricted or banned, and brain cannot promise otherwise. The window, the README and the release notes say it in the same words. How brain keeps the risk low: it only reads, never sends, shows no presence, reconnects slowly with jitter, pulls no history beyond what the phone offers, keeps one connection, and uses the port's protocol version handling rather than a spoofed client. The first live link runs on a spare number on a spare phone, never Robin's main number, until Robin says so; the plan's first live task says "wait for Robin" and the run asks him. No real WhatsApp account is linked while the spec and plan are written, and tests use recorded or synthetic fixtures only.

## Where it sits in brain's own store

The account is not a `sources` row: that table's `kind` is a closed list and its `path` is required (`0001_store.sql`, plan/own-store-0-7), and widening a CHECK needs a table rebuild, which the only-add rule forbids. It is its own table, so the walk of sources never meets it. The next store migration adds:

- `wa_account(id, vault, state, number_tail, reviewed)`: `state` is `linked` or `unlinked`; `reviewed` is set when the person closes the hold screen, and nothing renders before it.
- `wa_session(key, value)`: encrypted blobs; the port's storage traits (about 80 methods in four traits, including prefix scans and batches) are written over this table with namespaced keys, which is a task of its own.
- `wa_chats(id, vault, jid_hash, name, dir, group)`: `dir` is the folder name fixed when the first note is written; a later rename of the chat changes the note header and nothing else. Held chats have no row here. Session keys hash JIDs with a key derived from the Keychain key, so no plaintext JID is a key in `store.db`.
- `wa_holds(jid, held_by)`: `held_by` is `person` or `crm`. A held chat is only this row.
- `wa_lines(chat, msg_id, at, day, sender, kind, text, quote, voice, state)`: `state` is `live`, `edited` or `deleted` (text null); `quote` is a reply's quoted start; `voice` is `none`, `pending` or `done`; `media_ref` holds the voice note's media key and path so a `pending` one can be fetched again later (it is a secret, kept encrypted like the session). A delete or edit that arrives before its original is stored as a row with `state = deleted` and no text, or as a row in `wa_pending(chat, msg_id, kind, payload, at)` for an edit, kept 7 days and dropped on a hold; an original arriving for a deleted tombstone is dropped. This table is the one place the words live besides the notes it renders.
- `wa_days(chat, day, note_path, wrote_hash, stopped, rendered_at)`: what the renderer last wrote. After writing the file the renderer sets the hash on the note's own-store record the way `capture` does, so a pass reading it sees brain's own write and not a person's edit. `stopped` is set when the person edited, moved, archived or deleted the day's note: brain then renders nothing more for that day, never recreates the file, says so once in `status`, and keeps the lines.

A chat note is a derived copy of `wa_lines`, and CODING_STANDARDS.md's rule for derived copies is met as follows: a sender's edit or delete re-renders the day; a person's edit, move, archive or deletion of the note stops that day (above); a hold deletes everything (R5); an unlink keeps notes and lines; a note that goes missing from disk for any other reason is the person's act and is read the same way. History in the record is written by `who = 'pass'`: a note gets `new`, `changed` events like any note brain made. `confirmed` and `review` never apply: a chat note is never due. The daemon task renders after each batch and at most once a second per chat. A partial migration is covered by the store's pre-migration copy and its upgrade test.

## Testing

All with recorded or synthetic protocol fixtures and fakes at the boundary (the network, the Keychain, the clock, Apple's transcriber). No test links a real account.

- Task 0 gate: the port compiles on macOS beside brain's crates, `cargo tree` shows no second SQLite, and a recorded handshake and message fixture decrypts.
- Outbound allowlist test, backoff test with a fake clock, logged-out test (session and key gone, notes kept, one `status` line), held-chat test (a message from a held chat reaches no table), edit and delete tests with a regression for each, group-day test, voice-note test with a fake transcriber and with none installed, media-reference test (no download is ever called), Keychain-fake test (a missing item writes nothing), a leak test that greps `store.db`, the vault, logs and traces for the key and for session bytes.
- Search test set: the cases listed under Principle 7.

## Build order

1. Task 0, the gate above (builds, one SQLite, tokio features compatible with the daemon's runtime, a fixture decrypts). 2. Store migration and the Keychain key. 3. The port's storage traits over `wa_session`. 4. The client task in the daemon, read-only allowlist (derived from the real connect-time stanzas) and backoff. 5. Link window, hold screen, tool, unlink, logged-out. 6. Holds. 7. Lines, rendering, edits, deletes, media references, groups, gated on `reviewed`. 8. Voice notes and `brain meet transcribe`. 9. Calls. 10. Docs, search cases and the CRM hold hand-off. 11. First live test on the spare number, after Robin says so.

## Settled in review

Calls made after the spec and plan reviews of 3 Dec, each with its reason.

- **A hand-edit stop has an exit, and a sender's delete still wins in the store.** A stopped day (the person edited, moved, archived or deleted the note) is cleared by the tool's `resume` action for that chat and day, which renders it afresh. A delete-for-everyone clears the line in `wa_lines` always; in a stopped day the person's own file is left alone and `status` says a withdrawn line remains in a note they edited.
- **The daemon does not take requests over a channel.** The tool writes a request into `wa_account` (`linking`, `unlink`) and the daemon's task polls it each second; holds are written straight to the store by the CLI or tool in one transaction, the way `brain transcripts` commands are, and the daemon task checks `wa_holds` inside the transaction that inserts a line, so a hold and an arriving message cannot race. "Say it once" is a stored `told` column on `wa_account`.
- **The client runs on its own thread with its own multi-thread tokio runtime**, since the daemon is a synchronous loop and the port needs `rt-multi-thread`.
- **Hold by name that matches more than one chat** holds nothing and returns the candidates for the person to choose.
- **Voice notes and the Swift side.** brain-meet's engine takes a file; the new mode takes PCM on stdin and feeds the transcriber audio buffers, so no temp file is made. The daemon runs it as a child process (`std::process::Command`), not through `extension::run`, which replaces the process. Its pure parts live in `MeetCore`, which has tests; the executable target cannot be tested, so "no audio on disk from the Swift side" is a live check, and the Rust side's guard is a test that its work folder holds nothing after a voice note.
- **Allowlist entries are (tag, type) pairs**, so a `receipt` of type `read` is not a `receipt` of type `delivery`. Its contents come from a recorded connect fixture. Guards also cover the other 'low risk' lines: no on-demand history request is ever built (test over the port's calls from brain), and one connection only.
- **Deleted text really goes.** A hold or a delete runs with `secure_delete` on, and the store's free pages are cleared by an incremental vacuum after it; the daily store copies keep the text up to seven days and say so. Traces are purged for the note ids the chat had (`daemon::forget`).
- **A released daemon meeting a newer store** says it is updating, as the store already does, and does not touch it.
- **Plan 2's dialog is an osascript text window.** A QR window is a new kind (a window that shows an image, redraws on each QR refresh the port emits and closes on pair success or timeout) and the QR drawing uses a small QR crate chosen by the plan. It is built in this plan unless plan 2 has it.
- **Stream replaced** (another client took the slot): stop, mark `needs attention`, say once, and do not reconnect until the person links again.
- **Chat rename** changes the header only, never the folder.

## Left to the builder

The Ogg Opus decoder, the exact line wording within the shapes above, the QR image rendering in the dialog, the backoff constants within the stated shape, how the participants list is built, the file-name safe-ing.

## Open questions

Open question 1 (if the answer is no, the build stops after the link task and nothing reads a message): does the account owner's yes, plus a one-step hold per chat, satisfy Principle 6 for people whose messages brain reads, or must brain ask each contact? It also asks the chief to accept that holds delete and do not archive (R5), a bend of Principle 6's second half. Recommendation: the owner's yes suffices, as with mail; the link window says what is read and the hold is one step. Asking each contact is not workable and would make the source useless.

Open question 2: which spare number and phone will run the first live test, and is it ready? Needs Robin; the build cannot start Task 10 without it.
