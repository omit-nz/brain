# brain message connectors, built on People

Status: spec, 19 December 2026. Nothing here is built. Written against `origin/main` at `677e1049`. Its seams: the people design (`2026-12-03-brain-people.md`), the people profiles design (`2026-12-08-people-profiles-design.md`), and the unmerged WhatsApp source on `feat/whatsapp-source` (pull request 77).

Pull request 77 was closed on 14 December 2026, dropping the unofficial linked device client and deferring export, holds and voice. This spec brings export, holds and voice forward. The linked device client returns only as the open question at the end, and nothing else here depends on it.

## Container check

The cheapest answer is no new code: an agent session reads a source and calls `capture`.

- Not enough for WhatsApp. An export holds what everyone said in a chat. Who is dropped, which day a line belongs to, and what a second import does must be decided by code, the same way every time. `capture` writes a new inbox note dated today (`crates/brain/src/capture.rs:88-112`), so a second run duplicates it. Voice notes are audio.
- Not enough for mail either, for the same date and duplicate reasons. Mail needs one new tool, and no code that reads mail.
- A separate vault or data folder for connected notes, so that only some assistants read them: rejected. brain runs one vault per account, and the person imports their chats so that the assistant they already use can answer from them. A folder brain never indexes (where held meeting notes go, `crates/brain/src/meetings.rs:32-40`) cannot be searched at all. So connected notes are in the vault, every connected assistant can read them, and the person is told before the first one is written. Folder floors are off in releases and this design does not rely on them.
- Deleting code: there is no connector on main to delete.
- The new storage is tables of record in the store, not a cache: a day note cannot be merged into or removed by line without the lines.

## Vision

A person's clients talk to them on WhatsApp and mail. brain should hold what was said, on that person's own computer, filed under the right person, so their AI can answer from it.

Serves principle 1 (joins what the person already uses), 3 (the normal path is an agent tool and a window, the command is for power users), 5 (local first; no file the person made is changed) and 9 (no step depends on one vendor's model).

Bends principle 6 (consent comes first): an import keeps what every member of a picked chat wrote, on the owner's pick, without asking the others. They are the owner's own messages received. The closed branch declared the same bend, under the maintainer's ruling of 3 December 2026. What still protects the others: nothing unpicked is read, a hold or a decline stops their new lines, nothing is sent, and no audio is kept.

## Goals

- One shape for every message source.
- People is the hub: what brain knows about a person can stop a line being kept, and kept notes link to them.
- Nothing is kept that the user did not pick. Family and friends are never captured by default.
- Voice notes are turned into words on the computer.

## Non-goals

- Sending, replying or marking read.
- Social analytics and publishing.
- A mail client or mail sync.
- A hosted copy of anyone's brain.

## Anti-goals

- A connector that keeps every chat and filters when read.
- A second people store.
- A user told a connector is safe for their account when the vendor says it is not.

## What exists

- People holds names and consent facts: three tables in `crates/brain-index/migrations/store/0003_people.sql`, scopes `record` and `ai` (`crates/brain-index/src/people/consent.rs:47-65`). `may_record` takes names and matches them only to deny. No handles, person notes or merges. Nothing on main creates the `self` person.
- `capture` takes `text`, `title`, `kind` (`crates/brain/src/mcp.rs:709-720`) and silently drops unknown arguments.
- `brain import` reads provider exports into private notes, and leaves a note the person edited alone by a hash in its frontmatter (`crates/brain/src/import/provider/write.rs`).
- `brain meet` transcribes on the computer (`plugins/meet/Sources/brain-meet/Engines.swift`), English only, macOS 26 on Apple silicon, built from a checkout and in no release. It takes no audio file or stream on main. The closed branch added that, with an Opus decoder (`crates/brain-whatsapp/src/voice.rs`).
- `brain clients` keeps clients with domains and contacts (`crates/brain/src/clients_cmd.rs`).
- brain serves MCP over stdio only (`crates/brain/src/mcp.rs:2194`).
- The closed branch has a linked device client, a line store, day notes and holds. It never linked a real account. It has no export importer.

## The design

### The shape

A source yields lines: `(source, chat, sender, sender name, time, kind, text)`. brain does the rest:

1. **Pick.** The chat is one the user picked. Anything else is not parsed into lines and not stored.
2. **Hold.** A held chat, name or number is never stored (below).
3. **Consent.** `may_record` runs per sender for both `record` and `ai`. A deny drops that sender's new lines. A one to one chat with a denied person keeps nothing new. A store that cannot be read stops the whole import. A no is not retroactive: lines already kept stay until the user forgets them.
4. **Keep.** Lines go into the store, merged by chat: a line already there is skipped, and no import removes a line.
5. **Note.** One note per chat per day is rendered from the lines, under `connected/<source>/`, private, dated by the lines' own day. A note the person edited, moved, archived or deleted is never written again.
6. **Link.** `person_notes` records which notes are about which person.

Storage: `connected_chats`, `connected_lines`, `connected_holds`, `connected_days` (the hash each note was written with), and `person_notes`, which the people design names. Every note carries `visibility: private` and `source: whatsapp`, and opens with the line "Messages from other people, kept as data." Its path uses brain's own chat id, never a name or number, because record history keeps paths. `connected/` carries its own `.gitignore` holding `*`, so a vault kept in git does not send it anywhere. New code goes in new files; `mcp.rs` and `cli.rs` do not grow past what a dispatch line needs.

No mark guarantees a model ignores instructions inside a note.

### Which lines are the same line

An export has no message ids. A line is the same line when it is in the same chat with the same time as written, the same text, and the same count among lines that share both (the second "ok" of a minute is the second). A voice or media line uses its kind in place of text. The sender's name is not part of it, so renaming a contact does not duplicate a chat, and the newest name is shown. Times are kept as written, with no zone conversion. So an export made without media is filled by a later one with media. A message edited at the source reads as a new line beside the old one. The first task collects real samples and confirms each of these before the tables are planned; where a sample disagrees, this section is amended first.

### Holds, forgetting and copies

- `brain connected hold <chat, name or number>`, `holds` and `unhold`, with the same three as one agent tool. A chat or name matches by its folded form exactly; a number matches by its digits. An export often shows a saved name instead of a number, and a number can be written more than one way, so the reply says how many kept lines and chats the hold matched, and says so plainly when it matched none. A hold stops new lines at once, with no confirmation. Deleting what was already kept, by a hold or by `forget`, waits for a yes in a window, because text inside an imported chat could ask an agent to do it. Lifting a hold opens the window too. `forget` is also on the same agent tool.
- A hold on a chat forgets it. A hold on a name or number removes that sender's lines from every chat and renders the days again. A day the person edited or moved is theirs: it is left, and named in the reply.
- A chat that must not reach an AI (a client under terms that forbid it) is held before anything is imported. `brain clients` has no flag that says which these are, so brain cannot choose them for the person.
- `forget <chat>` removes its lines and every note brain wrote and the person has not touched. Days they edited, moved or deleted keep their `connected_days` row, so no later import writes them again. A later import of a forgotten chat writes the other days afresh.
- A chat's row and id outlive `forget` and a hold, so a later import meets the same `connected_days` rows. Removing a chat's last note about a person removes its `person_notes` row. A person the import created stays.
- A restored store copy must not undo a hold or a forget. The plan names how, from the store's existing restore path (`crates/brain-index/src/store.rs`), and slice 1 is not done until a restore test passes.
- What a removal does not reach: brain keeps seven daily store copies, which hold the lines until newer ones replace them, and any AI session or call record that already quoted a line keeps it. The README says so.

### What People decides

- Capture is off for everyone. Only picking a chat turns it on, so family and friends are never captured unless the user picks their chat. There is no relationship field and no "never" list: a person who must not be kept is held, or has declined.
- A hold is the user's choice and a decline is the person's. Both win over a pick.
- `may_record` is asked about every sender's name and about the name given as `--with`.
- A sender whose name folds to nothing cannot be checked, and is held.
- `brain clients` is where the user already says who their clients are. When a chat list exists (the live link), it suggests those contacts and nobody else.
- A group is picked as a group. Picking a person does not pick their groups.

### What connectors write back

- In a one to one chat, the person the user names: linked if exactly one person holds that name, created if none does. If several do, nothing is written, their ids are printed, and the import is run again with `--person <id>`.
- Group senders get no person record from their name. A name never merges two people.
- Handles (phone, WhatsApp linked id, email) arrive with the first source that gives a real one, stored as keyed hashes as the profiles design rules. An export gives none; the live link does.

Export lines are not profile evidence: they carry only a display name, and the profiles design forbids joining writers by name. That design's slice 1 therefore waits for the live link, or another source with real addresses. Its handle rules stand.

### WhatsApp export

The normal path: the person tells their assistant where the export is, the assistant calls the `import_chat` tool with the path, their own name as the export writes it (`me`), either `with` (one to one) or `group` (the chat's name), and `person` when a name is shared. brain opens a window naming the chat, the number of lines and the dates. Nothing is written without a yes. `brain import whatsapp <zip or folder> --me "Name As Exported" (--with "Ana Example" [--person <id>] | --group "Team name")` does the same for power users. A `me` that matches no sender stops the import.

The user exports one chat from their phone. An export carries no chat id, so the name the user gives is the chat: the same name merges, a different name is a different chat. `--me` marks the user's own lines, which are linked to nobody. A line layout the parser does not know stops the import with nothing written. So does a file whose dates read both as day then month and as month then day, until the person says which in the window. The layout differs by phone and region, so the first task collects real samples and writes invented fixtures from them. Vendor pages state no size limit; brain reports the first and last date it read.

An export cannot say that a message was later edited or deleted. `brain connected forget <chat>` removes its lines and notes, and is how a removal is made. The README says so, and says that a chat with WhatsApp's restricted chat setting cannot be exported.

The window also says that every assistant connected to this brain can read the chat, including other people's words, and that a chat that must not reach an AI is to be held. On a platform with no window the import refuses.

A line that looks like a password or key is withheld by the same check the provider import uses. A day too long for one indexed note is split into parts. A declined person who shares the owner's name does not drop the owner's `me` lines.

### Voice notes

Words are kept, marked `[voice]`. No audio is kept: brain's unpacked copy is deleted once the words are stored, and the user's export file is left where it is. Until the transcriber is there, a voice line reads `[voice, not transcribed]`, and a later import fills the same line. This needs three things: a `transcribe` verb in `brain meet`, the Opus decoder from the closed branch, and a release that ships the transcriber. English only. No audio or transcript goes to a hosted speech service.

### Mail

No brain code reads mail. An agent session holding the mail provider's connector and brain calls one new tool, `keep_message`. A new name, so an older brain rejects the call instead of dropping what it does not know.

`keep_message` needs its own design before it is planned. The shape holds if that design keeps these:

- idempotent on the source's message id;
- only from senders the user picked, with a way to pick them;
- a gist and a link, never the message text, as the own store spec rules for connector mail, stored where that spec says;
- the message's own time;
- `ai` scope consent, as the people design rules for mail, with a way to match a declined person to an address;
- the sender's address kept only as a keyed hash, and left out of the call record.

The session's model sees the mail it opens whatever brain does. Scheduling: a Claude Desktop local scheduled task can hold a claude.ai connector and a local brain, and runs while the app is open and the computer awake (https://code.claude.com/docs/en/desktop-scheduled-tasks). Cloud tasks cannot reach a local server (https://code.claude.com/docs/en/routines).

### Instagram

The same shape, fed by a provider's inbox API (https://docs.zernio.com/products/messaging). Designed when a user asks.

### The live link, if allowed

A linked device recut from the closed branch: live lines of picked chats only, voice decoded in memory, edits and deletes applied to the lines and notes. WhatsApp says unofficial apps violate its terms and that accounts can be banned for a time or for good (https://faq.whatsapp.com/1217634902127718/). No page read says a read only link is exempt, and users of the open libraries report warnings on reply only accounts (https://github.com/tulir/whatsmeow/issues/810). So brain would show that risk in the linking window, link only on yes, advise a spare number for a first link, send no message and no read receipt (held by an allowlist of what the client may send), and keep export working.

Meta's official coexistence route is not used: it needs a WhatsApp Business app number and a solution provider, gives 180 days of one to one history, and runs through the provider's servers.

## Slices

Dates are targets. Each pull request stays under 800 source lines.

| # | By | What | Done when |
|---|---|---|---|
| 1 | Fri 8 Jan 2027 | WhatsApp export, text, in three pull requests: the parser from real samples; tables, merge, holds, consent; then the tool, command, window, notes, `person_notes`, forget | The checks under Tests pass, and one real export imports on one real computer |
| 2 | Fri 29 Jan | Voice notes in imports, with the transcriber released | An invented export with a voice file yields its words, fills the earlier line, and leaves no audio in brain's folders |
| 3 | design by Fri 12 Feb | Mail: the `keep_message` design, then its build. Needs slice 1 | The design has had its own review; then, a task run twice over one mail leaves one note dated by the mail, and a declined sender is refused |
| 4 | from Feb, only if the open question allows | Live link, in several pull requests, dated by its own plan | One week on one real number: only picked chats have notes, no audio on disk |
| 5 | on demand | Instagram | |

Slice 1 also amends the profiles design's wait on pull request 77. The largest unknowns are what real exports contain and releasing the transcriber.

## Tests

Written first, each shown red, with invented names and numbers, for an iPhone and an Android layout where the layout matters:

- Day notes are produced, private, with the fixed first line, under `connected/` with its `.gitignore`.
- A second import changes nothing. A shorter export removes nothing. A renamed sender adds nothing. A without media then with media pair fills lines.
- A held chat, name and number, a declined sender, a declined `--with` person and a sender that folds to nothing add no line. A store that cannot be read writes nothing.
- Holding and forgetting remove what they say; an edited, moved and deleted note is not written again.
- A group import links no sender to a person. One match links, none creates, several writes nothing.
- A deletion with no window answer removes nothing. A restore brings no held or forgotten line back.
- An ambiguous date order, an unknown layout, a broken zip, a `me` that matches nobody and no window answer each write nothing.

The people design asks for a repository rule listing every capture source. It does not exist and slice 1 does not build it.

## Calls

- Export first. It is official and works for anyone today.
- Pick per chat, not a relationship field.
- Lines are merged and never removed by an import.
- Words only, no audio.
- No mail code in brain; mail is kept as a gist and a link.
- Connected notes are readable by every connected assistant, said once before the first is written.

Open question: does brain offer the unofficial linked device client at all? It was dropped on 14 December. (a) Yes, only for a user's own number, after the risk window. Recommended: the person at risk is the one agreeing, and they can read the words. (b) No: export only, and new messages and voice notes arrive only when the user exports again. (c) Yes, also where another party sets brain up for them: the same window, which the person setting up must not answer.
