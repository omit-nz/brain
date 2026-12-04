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
- Principle 6, consent first: met by the owner's yes plus a hold, as Robin ruled on 3 Dec. brain reads other people's messages to the account owner. The permission it needs is the owner's; the other people are not asked, exactly as with mail. The bend is softened by a one-step hold per chat and by never recording a call.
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

**R5. A held chat is not recorded at all, and what was recorded is deleted.** Not written to a note, and the store keeps only its chat id and who held it (no name, no date). Existing lines, the chat's notes and its folder are deleted, not archived: they are brain's own copy of other people's messages, a copy the person has now said they do not want, and an archive would keep exactly the text the hold is meant to drop (for a no-ai company, text that Principle 5 says is never written). This bends the 'archives instead of deleting' half of Principle 6, which protects things a person made; the chief is told (Robin accepted the owner-plus-hold reading on 3 Dec). brain meet's way (hold the call in a separate folder, unindexed) is not used, because it keeps text on disk for no reader.

**R6. A delete-for-everyone is honoured.** The sender took their words back; brain clears the line's text from the store and the note, and purges its index rows, vectors and traces, as for a note removed. Same reason as R5: this is a copy of text the other person withdrew.

**R7. Everything is on at link, holds are the exception, and nothing is a note until the person has had the chance to hold.** Robin's words ("how a user excludes a chat in one step") assume chats are read by default. The window says so before the code appears. After the link, history arrives into the store only (not indexed, not embedded, not a note, so no model can see it), and the window's second screen lists the chat names found with a hold tick on each. Notes are rendered only after the person closes that screen; a hold ticked there deletes the lines before any note exists. Principle 4 puts the privacy hole first, so holds are built before notes (build order).

## Linking

The first run asks one question through an agent tool: "link your WhatsApp so brain can read your chats? it never sends or replies." On yes, the daemon opens a window showing the QR code and the plain words: "on your phone, open WhatsApp, Settings, Linked devices, Link a device". The window is the daemon's own dialog (`brain_platform::dialog`, added by own-store plan 2 with `Ask::Confirm`); a window that shows an image is a small addition the plan names. The pairing-code flow (a code typed on the phone) is the fallback when a QR cannot be shown. macOS only at first, as `share` is; Linux and Windows say so.

The account is read, never written to, with these rules, each held by a test:

- **Read only.** The client never sends a message, reaction, read receipt, presence or typing state. The outbound stanza set is an allowlist (acks, delivery receipts the protocol requires, key and app-state traffic, and the connect-time stanzas Task 4 lists); a test drives recorded fixtures through the client over a recording transport and fails on any tag outside the list. That test is the gate, so the rule does not depend on anyone remembering it.
- **Presence.** brain sends no presence and does not turn the port's presence features on. The port does send an active IQ after every connect (`src/client/node_io.rs:1798`, `set_passive(false)`, with the comment that WhatsApp Web does the same, and the offline backlog drain follows it). Whether that makes the phone stop notifying is not known and is not claimed: Task 4 lists the port's real connect-time stanzas from a recorded fixture, tests whether skipping the active IQ is possible and what it does to the offline drain, and the first live test (spare phone) measures notifications. The allowlist below is derived from that list, not from a guess.
- **Human-like reconnect, ported from Postbox.** brain turns the port's own reconnect off (`set_auto_reconnect(false)`, `src/client.rs:2079`) and drives reconnects itself, as Postbox's `reconnect.go` did on real accounts: the wait is `2^attempt` seconds, capped at 5 minutes, with jitter, and the counter resets only after a connection stays up. Postbox used full jitter (anywhere in 0 to the base), which can wait almost nothing twice running; brain uses half the base plus a random half, so the first retry is never under half a second (this is brain's call). A stream replaced (another client took the slot), a logged out, or a rejected user agent (connect failure 409, Postbox's `userAgentRejected`) stops reconnecting for good until the person links again; a crash-looping daemon is covered by the same counter, which is kept in the store so a restart does not start the count again. This is the storm guard for openclaw #16270 (about 3,500 reconnect cycles in three hours, a 72 hour ban, every failed re-pair resetting the timer): one stable connection, bounded backoff, never a re-pair loop.
- **No bulk pull.** brain takes the history the phone offers during the link and asks for nothing older; it never calls an on-demand history request. Postbox set the history window at pairing to 365 days (`device_props.go`: `FullSyncDaysLimit` 365, quota 2048 MB) and treated on-demand backfill as a bonus; brain does the same at pairing if the port exposes the setting (Task 4 checks) and otherwise takes what the phone sends. What this gives, plainly: about three months of recent chats at link, up to a year with that setting, and 1:1 chats are the unreliable part (Postbox's note: on-demand backfill for 1:1 fails silently and works better for groups), so brain says "recent history, not everything" in the window and never promises a full archive.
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

WhatsApp's terms bar unofficial clients, and the port's own README says so. An account can be warned, restricted or banned, and brain cannot promise otherwise. The window, the README and the release notes say it in the same words. The profile below is from brain's own notes (`whatsapp-ban-risk-profile-for-personal-unofficial-clients`, `local-first-daemon-architecture-mitigates-whatsapp-ban-risk-by-design`, `whatsapp-prekey-fingerprinting-undermines-ip-based-ban-mitigation`, `blend-in-deviceprops-fingerprint-not-distinctive`, `whatsapp-detection-surface-vs-enforcement-policy-distinction`) and from Postbox's Go code, which ran on real accounts (`~/dev/mcp-messaging/whatsapp/`: `device_props.go`, `reconnect.go`, `ban_handling.go`, `lid_retry.go`, `connector.go`). The behaviour is ported, not the code.

What brain does, each held by a test where a test can hold it:

- **Blend-in device identity.** The DeviceProps `Os` is `Chrome (Linux)` and the platform is desktop, through the port's `with_device_props` (`src/bot.rs:1572`), as Postbox's `defaultBrandOs`. A distinctive string makes every brain user one cohort that a single query finds. Test: `device_props_blend_in`. No brand option ships.
- **One stable connection.** One account per connection, one connection, a residential IP (the person's Mac, which is residential by construction), bounded jittered backoff, and no re-pair loop (Linking, above).
- **Signed prekey rotation.** Unofficial clients are known to never rotate it, which is itself a fingerprint. The port has a rotation job mirroring WhatsApp Web's `RotateKeyJob` (`src/features/rotate_key.rs`); brain keeps it on, and Task 4's test `signed_prekey_rotates_when_due` drives it on the harness with a fake clock. The daemon is long-lived, so the job actually fires.
- **LID three-step fallback.** WhatsApp is moving contacts to LIDs and `AddressingMode` is unreliable. A line's sender resolves by: the contact's phone number when the event carries it, then the port's LID-to-phone lookup, then a `wa_pending_lids` row retried later with additive backoff (1 s per consecutive rate-limit answer, capped at 30 s, as `lid_retry.go`). Until resolved the line shows the LID's short form, never blank, and it is renamed when resolved. brain never sends, so Postbox's rule "send to the phone JID, never the LID" has nothing to apply to here.
- **Read only means send pacing does not apply.** Postbox's `send_pacing.go` (1 to 5 s jitter, under 20 outbound an hour, typing indicators) exists for sending. brain never sends, so it is not ported, and a parked connection after a temporary ban (`ban_handling.go`) matters only for what it says: brain records a temporary ban's code and expiry, says it once in `status`, and keeps reading.
- **Read-only allowlist and presence** as above.

What is left, after all of this:

- **The prekey fingerprint is not masked.** WhatsApp can infer client type from prekey ID patterns (Gegenhuber et al., arXiv 2504.07323, official clients only; whether this port's behaviour differs from the Web client is unknown). Rotation and the blend-in identity narrow it and do not remove it. A residential IP does not hide it.
- **Detection is not enforcement.** Enforcement is a policy Meta can change without warning. whatsmeow #810 (May 2025) shows warnings sent to clients that only replied to messages, and #989 (November 2025) shows a `BULK_MESSAGING` label on an account that rate-limited itself to five messages: the label reflects client identity, not volume. Reading only does not put brain outside this.
- **The port is not what Postbox ran.** Postbox's evidence is whatsmeow on real accounts. This port has no track record of ours, and its macOS support is unqualified by its own docs.
- **The active IQ** the port sends on connect (Presence, above) is unmeasured.

**Can the first live link be Robin's main number? No: recommended, a spare number first.** Everything above lowers the odds and none of it removes the structural risk, and the port is untested by us on a real account. A spare number costs a SIM and a phone; a ban on the main number costs the business conversations this is meant to serve. The first live test runs on a spare number and phone for at least a week with no warning, and the main number is linked only when Robin says so after that. The call is Robin's; this is the recommendation. No real WhatsApp account is linked while the spec and plan are written, and tests use recorded or synthetic fixtures only.

## Where it sits in brain's own store

The account is not a `sources` row: that table's `kind` is a closed list and its `path` is required (`0001_store.sql`, plan/own-store-0-7), and widening a CHECK needs a table rebuild, which the only-add rule forbids. It is its own table, so the walk of sources never meets it. The next store migration adds:

- `wa_account(id, vault, state, number_tail, reviewed)`: `state` is `linked` or `unlinked`; `reviewed` is set when the person closes the hold screen, and nothing renders before it.
- `wa_session(key, value)`: encrypted blobs; the port's storage traits (about 80 methods in four traits, including prefix scans and batches) are written over this table with namespaced keys, which is a task of its own.
- `wa_chats(id, vault, jid_hash, name, dir, group)`: `dir` is the folder name fixed when the first note is written; a later rename of the chat changes the note header and nothing else. Held chats have no row here. Session keys hash JIDs with a key derived from the Keychain key, so no plaintext JID is a key in `store.db`.
- `wa_holds(jid, held_by)`: `held_by` is `person` or `crm`. A held chat is only this row.
- `wa_lines(chat, msg_id, at, day, sender, kind, text, quote, voice, state)`: `state` is `live`, `edited` or `deleted` (text null); `quote` is a reply's quoted start; `voice` is `none`, `pending` or `done`; `media_ref` holds the voice note's media key and path so a `pending` one can be fetched again later (it is a secret, kept encrypted like the session). A delete or edit that arrives before its original is stored as a row with `state = deleted` and no text, or as a row in `wa_pending(chat, msg_id, kind, payload, at)` for an edit, kept 7 days and dropped on a hold; an original arriving for a deleted tombstone is dropped. This table is the one place the words live besides the notes it renders.
- `wa_pending_lids(lid, first_seen, tries)`: LIDs not yet resolved to a phone number.
- `wa_backoff(attempt, last_up_at)`: the reconnect counter, so a restart does not reset it.
- `wa_days(chat, day, note_path, wrote_hash, stopped, rendered_at)`: what the renderer last wrote. After writing the file the renderer sets the hash on the note's own-store record the way `capture` does, so a pass reading it sees brain's own write and not a person's edit. `stopped` is set when the person edited, moved, archived or deleted the day's note: brain then renders nothing more for that day, never recreates the file, says so once in `status`, and keeps the lines.

A chat note is a derived copy of `wa_lines`, and CODING_STANDARDS.md's rule for derived copies is met as follows: a sender's edit or delete re-renders the day; a person's edit, move, archive or deletion of the note stops that day (above); a hold deletes everything (R5); an unlink keeps notes and lines; a note that goes missing from disk for any other reason is the person's act and is read the same way. History in the record is written by `who = 'pass'`: a note gets `new`, `changed` events like any note brain made. `confirmed` and `review` never apply: a chat note is never due. The daemon task renders after each batch and at most once a second per chat. A partial migration is covered by the store's pre-migration copy and its upgrade test.

## Testing

All with recorded or synthetic protocol fixtures and fakes at the boundary (the network, the Keychain, the clock, Apple's transcriber). No test links a real account.

- Task 0 gate: the port compiles on macOS beside brain's crates, `cargo tree` shows no second SQLite, and a recorded handshake and message fixture decrypts.
- Outbound allowlist test, backoff test with a fake clock, logged-out test (session and key gone, notes kept, one `status` line), held-chat test (a message from a held chat reaches no table), edit and delete tests with a regression for each, group-day test, voice-note test with a fake transcriber and with none installed, media-reference test (no download is ever called), Keychain-fake test (a missing item writes nothing), a leak test that greps `store.db`, the vault, logs and traces for the key and for session bytes.
- Search test set: the cases listed under Principle 7.

## Build order

1. Task 0, the gate above (builds, one SQLite, tokio features compatible with the daemon's runtime, a fixture decrypts). 2. Store migration and the Keychain key. 3. The port's storage traits over `wa_session`. 4. The client task in the daemon, read-only allowlist (derived from the real connect-time stanzas) and backoff. 5. Link window, hold screen, tool, unlink, logged-out. 6. Holds. 7. Lines, rendering, edits, deletes, media references, groups, gated on `reviewed`. 8. Voice notes and `brain meet transcribe`. 9. Calls. 10. Docs, search cases and the CRM hold hand-off. 11. First live test on the spare number, after Robin says so.

## Rulings after the second review

4 December, against `origin/main` at `5b83ae6`. Where one of these differs from a line above, this one holds.

- **Chats may be searched by a model.** Robin ruled on 4 December that Claude may search WhatsApp chats and that new client agreements will cover it. Until a client who signed the old terms signs new ones, that client's chats are held. This is a condition of linking any number that has such chats.
- **The code is a crate of its own, `brain-whatsapp`.** Why: tests must reach it, and the port stays out of every other crate. Its store methods live in `brain-index`, and each write is one transaction that checks the hold.
- **Two Keychain items.** `brain whatsapp session` encrypts the session and is deleted on logout. `brain whatsapp names` keys the hashes of chat addresses and is kept. Why: holds must still match after an unlink and relink.
- **The Keychain item takes the default access of the program that made it.** Why: an access group needs entitlements brain's signed binary does not have. Whether a self-update reads it without a prompt is a live check.
- **Own-store plan 2 comes first.** Its migration is `0002`, so this one is `0003`, and its `dialog` is where the windows go.
- **Windows are scripts, not a native app.** The tick list is AppleScript's list chooser. The code window is a script that draws a window with the image. `reviewed` is set only by an explicit confirm; a closed or timed out window leaves it unset and the tool can open it again. A chat first seen after that is read, and the person is told they can hold it. The pairing-code fallback is cut: it needs a phone number box for a case macOS does not have.
- **An agent cannot destroy on its own.** A hold stops recording at once. If brain already has lines for that chat, deleting them waits for a yes in a window; a no leaves the chat held and its notes where they are. `brain whatsapp hold` typed by the person deletes at once. `unhold` asks in a window, because it widens. `resume` archives the person's edited file before it writes.
- **A number hold covers its person everywhere.** A held number matches the phone address and the linked id, applies to a chat not yet seen, and a `crm` hold also drops that sender's lines in groups. A name that matches nothing holds nothing and says so.
- **Deletion is the daemon's work.** The vectors, the index's log and the traces are purged by the daemon from a queue in the store, since it alone writes the index. A tool call's chat name is not recorded in the traces. The store keeps its newest seven copies whatever their age, so brain does not say the words age out in seven days.
- **After a restore of the store** the session, the lines and the parked edits are cleared and `reviewed` is unset, so the person sees the hold screen again before anything renders.
- **Blend-in identity beats a longer history.** The year-long history window belongs to the Windows desktop registration, not to Chrome. brain asks for nothing and takes what the phone sends.
- **Only a real logout deletes the session** (401 or device removed). An account locked, a temporary ban, a server error and an unknown code keep it. The port ends its run on every disconnect, the restart it asks for after pairing included, and brain's backoff decides what follows each. A temporary ban waits for its expiry; brain cannot read while banned.
- **A message is stored before it is acknowledged** (the port's durability hooks), and is keyed by chat, sender and message id.
- **The outbound allowlist is written by hand** and keyed on tag, type, category and destination. The port itself sends `message` stanzas to the person's own devices (key requests) and receipts. The `message`, `sender` and `peer_msg` traffic is allowed to the own account only. The protocol's own replies to other people stay allowed: delivery receipts of type `inactive`, `retry` receipts, the call offer receipt, acks and nacks; never `read`, `played` or presence. Why: without them the server redelivers, a message that fails to decrypt is never resent, and the client stops looking like a web client. What it costs: a sender sees a message as delivered while only brain is online.
- **Calls come from the incoming call event alone**, keyed on call id: with call control off the port does not report a live missed call. The port sends the caller an offer receipt; it is on the list and the window says calls are seen.
- **A day note** carries `date:` and `visibility: private`, is not listed as something to keep or skip in the inbox, and splits into a second file before it reaches 1 MiB.
- **No hash is set on the note's record**: nothing reads one. A person's edit is found by the hash in `wa_days`.
- **A newer store says "update brain"**, which is what a released daemon already says.
- **Chat notes never reach a git remote.** A save folder can be a git repository with a remote. Before a day note is written, brain makes sure `whatsapp/.gitignore` ends with a rule that ignores everything in that folder, itself included, so nobody has to edit a file. If that rule cannot be written, no note is written. A test makes a repository, adds everything and finds nothing from the folder. A person who forces a file into git has done it themselves.
- **A hold takes the chat out of search at once.** From the moment a chat is held, nothing of it is found or recalled, whether or not the deletion has had its yes. A no keeps the files on disk and still out of search. Why: holding a chat in one step, stored words included, is what a client can be promised.
- **The link offers a notice to send.** The window that closes the link shows a short text the person can copy to a chat: that brain keeps these messages, that the person's AI assistant may read them, and that the other side can ask for them to be left out. brain never sends it.
- **The code image is the one file holding a secret of the link.** It is private, removed with its window and at daemon start.
- **A deleted chat can still be named.** A hold keeps, on its own row, a hash of the chat's name under the Names key: no readable name, and case makes no difference. `unhold "<name>"` matches it, so a group, which has no number, can be read again, through the same window. Several chats of that name are lifted by one window that says how many.
- **A company hold deletes only the group days brain still owns.** A day brain has not stopped and whose file is still what brain wrote, compared as it is deleted, is deleted and rendered again without that sender. A day the person edited or moved keeps its file and its row, marked `stopped`; that file is out of search from the moment of the hold, a later hold of the group included, and `status` says held words remain in a note they changed while brain can find one. A day whose file is nowhere to be seen is not settled either way, since the folder may be an empty stand-in. Its way out, like a stopped day's, is `resume`, which takes any day with held words, stopped or not; that is owed to Task 7. brain says on the day's row that it is deleting the file before it does, so a daemon that dies in between still purges what it holds of it. The limit: out of search goes by the day's path and its note's record, so a copy of the file, or an edit and a move at once that brain takes for a new note, is searched. A kept day's index rows, vectors and traces stay, and an unhold does not bring it back.
- **Once anything is held, nothing of the account's own chat is stored before it is acknowledged.** The port's pending row is opaque, and a history carrier inside it could hold held words. This is the one exception to storing a message before it is acknowledged, and it is accepted: a crash can then lose a history chunk or a note to self.
- **An unhold waiting its turn is still asked.** One that waits behind another window is not dropped as stale while that window is up. While it waits, the held row keeps when it was asked and the last four digits of the number it named.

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

Settled 3 Dec by Robin (relayed by the chief of staff): Principle 6 is met by the owner's yes plus a hold. In his words, "Yes, owner + hold": the owner can hold a chat out of brain, and holds survive deletion (a held chat's id stays held after its notes are gone and after an unlink and relink). The deleting hold (R5) stands as a call, not reopened.

Open question 1: which spare number and phone will run the first live test, and for how long before the main number is considered? Needs Robin; Task 11 waits for his go. Recommendation: a spare for at least a week with no warning.
