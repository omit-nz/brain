# brain iPhone calls: a recorded call becomes a call note on the Mac

Status: built on `spec/brain-iphone-calls` (the plan: `docs/omit/plans/2026-12-03-brain-iphone-calls.md`), not released. 3 December 2026. What waits: the people lane's `may-record` (Ruling 3), `brain.app` for the background poll (Ruling 9), and Robin's live call. Written against brain `origin/main` (`a3d6f98`, 0.6.0) with `plugins/meet` and the permissions work from PR #56 (`spec/brain-permissions-onboarding`, open, merged into this branch so the permission table is real; this branch carries its commits until #56 merges). The people spec (`spec/brain-people`, not merged) is a contract this spec reads, not code that exists.

Robin, 3 Dec 2026, via the chief of staff: he wants calls taken on his phone, out and about, to reach brain so that "anything i promise, or we agree on can get actioned by the proactive layer of the brain". He chose the route from the research ("ah nice yea let's do that"): he taps record in the iPhone Phone app, Apple plays its announcement and saves audio and transcript to Notes, Call Recordings, and brain on the Mac reads those recordings and writes call notes. He accepts Full Disk Access for brain for this. His phone is an iPhone 17 Pro on current iOS.

Robin was not in the loop for the calls below, so each is a Ruling with its reason.

## Vision

Serves principle 1 (joins what the person already uses): the recorder is Apple's own, in the Phone app; brain adds no number, no app and no second recorder. Serves principle 2 (never in the way): a call is read in the background and nothing waits on it. Serves principle 3 (no commands) once `brain.app` exists: the normal path is then the app and one plain question when the person turns call notes on, and `brain meet calls` is for tests and power users. Until the app exists a pass is run by hand (Ruling 9), which bends principle 3 for that interim and is said in the PR. Serves principle 5 (local first, nothing written into notes brain did not create): brain reads Notes through a read-only copy and writes nothing into it, the audio and the transcript never leave the Mac, and a held call is read by no model. Serves principle 6 (consent comes first): the note is written only when the other side has been told (Apple's notice), and a standing no from the people spec stops it, deleting brain's audio copy. Serves principle 8 (say only what a release does): the note's `consent` and `asked` say what happened, which is Apple's notice and not a question brain asked. Bends principle 6 in one place, named under "Consent": brain did not ask, Apple told, and the person pressed record. Bends none of the others.

## Why

Calls are where a person says "I'll send it Friday" and "we'll book you in". Today those words are gone the moment the call ends. brain meet already turns two audio tracks into a private note with a labelled speaker on every line, and the "Who's waiting" bet (starting Mon 7 Dec, `2026-11-30-brain-moonshot.md`) wants real calls to read promises from. The iPhone already records and keeps both sides on separate tracks. What is missing is a front door that takes a finished recording instead of live capture.

## What it does

1. Robin taps record on a call that matters. Apple plays its notice to both sides and saves a note in Notes, Call Recordings.
2. Once `brain.app` holds Full Disk Access (Ruling 9), a minute or two after the call ends, brain notices a new recording, matches the caller's number to a person, checks the person has not said no, transcribes each side on the Mac, and writes one note.
3. The note reads like a meeting note with a few more facts (below). Robin's lines carry his name, the other side's carry theirs. Nothing is shown to Robin and nothing is asked: the first he sees is the note in `brain meetings` or in recall.

## Goals, non-goals, anti-goals

**Goals.** Every recorded call becomes exactly one note, with the words and who said them. A call from a person who said no, or a no-AI client, is never readable by a model. A change in Apple's format is said once and writes nothing wrong.

**Non-goals.** Starting the recording (nothing on the iPhone can: the research found no trigger). Calls Robin forgot to record. WhatsApp and other apps. Apple's summary. Reading any other note in Notes. A Twilio route (research step 2; it would land the same two-track audio at the same reader, so nothing here blocks it). Notes of calls with more than one other person (Apple records one other person only). Releasing held calls to a model (the people lane's window does that).

**Anti-goals.** A note written from a half-read recording, a partly changed schema or a guessed side. A call note in a place a model can read when the person was a no-AI client or unknown. A second note for the same call. Any write, move or delete in Notes.

## Rulings

### 1. Read only the Call Recordings folder, through a copy

**Ruling.** brain copies `NoteStore.sqlite` and its `-wal` file into a new 0700 folder under its work folder, opens the copy read-only, runs one query, and deletes the copy before it does anything else. The query joins only notes whose folder is Call Recordings (note row's `ZFOLDER` to a folder row whose `ZTITLE2` is `Call Recordings`) to their two-track attachment and media rows (Backchannel's four-row join, MIT, used as a map and not as a dependency), and selects no note text, title or any column of a note outside that folder. A copy older than ten minutes is swept by the next pass, as `sweepLeftovers` does for test audio.

**Reason.** The copy is the only way to read a database Notes holds open without ever touching it. The copy does hold every note on disk for the moment it exists, so its life is short, private and bounded, and the query never names another note. Backchannel does not scope to the folder (it matches the attachment kinds and the title); this spec does, because Robin's Notes hold much else.

**Where each name comes from.** Read on 3 Dec from two published parsers, neither run against Robin's Notes. apple_cloud_notes_parser (threeplanetssoftware, `lib/AppleNoteStore.rb`, `lib/AppleNoteStoreVersion.rb`) tracks the schema by version and knows versions up to iOS 26; Backchannel (`backchannel.py`) says it was tested on macOS 27.2 with calls recorded in November 2026, and is the only source for the current release.

| Column (all in `ZICCLOUDSYNCINGOBJECT`) | Used for | Source |
|---|---|---|
| `ZFOLDER` | a note's folder | parser, the note query's `folder_field`, iOS 12 and later (iOS 11 kept it in another table) |
| `ZTITLE2` | a folder's title | parser, the folder query and `rip_folders` (`ZTITLE2 IS NOT NULL`), modern stores |
| `ZTITLE1` | a note's title | parser, the note query; Backchannel |
| `ZCREATIONDATE3` | a note's creation date | parser, from iOS 15 (`ZCREATIONDATE1` before); Backchannel |
| `ZMEDIA`, `ZIDENTIFIER`, `ZFILENAME`, `ZTYPEUTI` | the attachment's media row and file | parser (`AppleNotesEmbeddedPublicAudio`); Backchannel |
| `ZGENERATION1` | the media file's folder under `Media/<id>/` | Backchannel; the parser says `ZGENERATION` appeared in iOS 17 (its name there is `ZGENERATION`, Backchannel's query reads `ZGENERATION1`, so the guard checks the name present) |
| `ZPARENTATTACHMENT`, `ZNOTE`, `ZMARKEDFORDELETION`, `ZDURATION`, `ZMERGEABLEDATA1` | the two-track fragment under its attachment, deleted notes, length, numbers | Backchannel only; the parser does not read them for audio |

So the folder join is the best covered part, and only for iOS 26 and earlier; the two-track join rests on one tool tested on macOS 27.2. Every name in the table is in the schema guard (Ruling 7), and a name in neither parser's version history or Backchannel's would have been refused, not guessed. The live check confirms; it is not where the names are first learned. The folder's name is English ("Call Recordings"); a phone set to another language is not covered.

**What the two parsers settle, and what they do not** (read 3 Dec: apple_cloud_notes_parser v0.24, last commit 25 Jul 2026, detects versions up to iOS 26 by the column `ZATTRIBUTEDSNIPPET`; Backchannel, last commit 2 Dec 2026, tested on macOS 27.2 with calls recorded in November 2026).

- **`ZFOLDER` and `ZTITLE2`: settled for iOS 12 to 26, open for iOS 27 and macOS 27.** The parser reads a note's folder from `ZFOLDER` (`lib/AppleNoteStore.rb`, the note query, `folder_field`) and a folder's title from `ZTITLE2` (the folder query and `rip_folders`) in every modern store, and has no version that moved either. Backchannel never joins on a folder, so the one tool tested on 27 says nothing about them. The guard (Ruling 7) is what makes a change on 27 loud.
- **The attachment join: settled in shape.** The parser's `ZMEDIA` indirection (an attachment's `ZIDENTIFIER` to its `ZMEDIA` row, then that row's `ZIDENTIFIER` and `ZFILENAME`, `AppleNotesEmbeddedObject.rb` and `AppleNotesEmbeddedPublicAudio.rb`) is the same join Backchannel uses and this query uses. `com.apple.m4a-audio` is a type the parser knows as audio. The parser has no model of a call recording, the `public.mpeg-4-audio` child or the two-track `.MOV`, so those rest on Backchannel alone.
- **Call direction: no source has it.** Neither tool reads, stores or prints whether a call was incoming or outgoing; Backchannel's `list` shows time, length and numbers only, and the parser's schema notes and docs never mention calls. There is no evidence a field exists, so `direction: unknown` stays and is not an oversight. The live check looks at the attachment data once; if a field is there it is a later change.
- **One media row per call: not settled.** Backchannel says a call "can show up in two notes, one created when the call starts and one when it ends" and that "both hold the same audio" (its README and skill), without saying whether the two notes point at one media row or at two rows holding the same file. Both are handled: one media row gives one key, so the second note is already settled; two rows give two keys, and the twin rule in Ruling 2 stops the second note. The live check counts the rows.
- **A call saved in pieces.** Backchannel says one note then holds several recordings, "part 1", "part 2". Each recording is its own media row here, so each piece becomes its own call note with its own `call:` id, and the twin rule does not join them (their lengths differ). This is stated, not solved: joining pieces waits for a real example.

### 2. A recording is noticed by polling a stat, and keyed by its media row

**Ruling.** A pass copies the database only when its own size or modification time, or the `-wal` file's, differ from the last pass (a `stat`, no copy). Each recording is keyed by the media row's own identifier (`ZIDENTIFIER` of the row `ZMEDIA` points to, the same value Notes uses for the file's folder), never by the audio's bytes. The first eight hex digits of the SHA-256 of that identifier are the call's `id8`, written in the note's `call:` field and in its name (`yyyy-MM-dd-HHmm-call-<id8>.md`). Before publishing, the pass looks for any `*-call-<id8>.md` in both the vault's `meetings/` and the held folder (names only); one there ends the key as `written`. Under a per key file lock (meet's `FileLock`) that makes publishing once by construction, whatever the clock or time zone says when a crash is retried. A note is published by writing a temporary file in a dot folder beside its destination (`meetings/.writing/`, which the indexer skips as hidden: `crates/brain-note/src/vault.rs` `hidden`, pinned by a test) and moving it into place with `renamex_np(RENAME_EXCL)`, which fails if the name exists and is atomic on APFS. A volume that lacks it (not APFS) leaves the key `waiting: this folder cannot publish a note whole`, and nothing is written.

**Reason.** The research flagged that nothing here is documented, so every identity is the most stable one on offer. The audio's bytes are not stable: a recording still syncing is a silent stand-in of the right length (Backchannel measured about -91 dB) whose bytes differ from the real file's, so a hash would give the stand-in and the real file two keys, and the stand-in's key would later expire as silent for a call that was written. The media row is the same row before and after the sync (assumed, and the live check looks at it). Notes makes two notes for one call, one when it starts and one when it ends, "both hold the same audio" (Backchannel's README, not verified by this spec), so a second guard stands behind the key: a media row whose far end number matches a call note of the last two minutes before it, with a length within two seconds, is `duplicate` and writes no note. The temporary folder is hidden from the indexer, so a model or the person's search never sees half a call. Meet's `writeNote` creates the final name and then writes into it; calls take the move, and meet's can follow as its own change.

**States.** Each key has one state in brain's work folder (`calls/<key>/state`, written whole): `waiting` (with its reason), `written` (the note's path), `duplicate`, `declined` (a person said no), `unreadable` (a check failed; Ruling 7). A pass handles `waiting` keys again and skips the rest. A `waiting` key older than seven days becomes `unreadable: waited seven days` and its audio is deleted, so a recording Notes still holds is not started again every pass. The audio is copied into `calls/<key>/` only after the person's answer is read and says yes, and read again from Notes on every pass while the key waits (Notes rewrites the file as it syncs, so a copy kept from the first pass would hide the real recording); it is removed when the key leaves `waiting`.

**Not yet ready.** Both tracks below the floor `heard` uses (`Level.swift`, 0.01) is `waiting: still syncing`, retried each pass under the same key. After 24 hours it becomes `unreadable: silent`, said once, because a call that was never heard is not a call to write.

### 3. Who: the exact handle, and nothing looser

**Ruling.** The far end is the phone number in the attachment's data (`ZMERGEABLEDATA1`, scanned for `+` and 10 to 15 digits, as Backchannel does), less every number the people store says is the `self` person's. Exactly one number left is `number`. Zero or several is unresolved, and the note says so (`with: []`, no `number`). The number is looked up by exact handle only (people spec Q2 row 1); a name is never guessed from a number, a contact photo or Apple's transcript. The reader sends every number found on the recording to the people store through the people spec's `brain people may-record` (JSON on stdin, never argv, one second timeout) and reads back, for each number, whether it is the user's own, the person's display name if one is found, and the `record` and `ai` verdicts. The people spec's answer line names none of that beyond the verdict (its Q3 row 2 skips `self` silently), so this spec states the exact words below as the contract the people build must meet; the people spec is not edited here, the chief has recorded the contract to fold into the people plan, and the wiring of the real adapter waits on that build.

**The interface this spec needs from people (the contract the people build must meet).** One hidden command, `brain people may-record`, the people spec's own; this spec adds only fields to its answer.

- Two requests per call, one for scope `record` and one for `ai`, each the people plan's own shape with the handles as strings: JSON on stdin, `{"scope": "record", "who": [{"names": [], "handles": ["+6421..."]}, ...]}`, one entry per number on the recording, in order.
- Answer, one JSON line, an array of the same length and order: the people plan's `{"deny": bool, "why": ...}` and three fields this spec adds, `"self": true|false` (a handle of the user's own `self` person, which the reader then drops), `"found": true|false` and `"name": "Ana Example"|null` (the person's display name, or null). A handle with no person is `found: false`, `name: null`, and the verdicts follow the people spec's rule for an unknown person; the calls reader holds an unfound number itself (Ruling 4). The reader keeps `name` only when the `ai` answer is not a deny, so a no-AI client's name is never in this reader's output.
- Exit 0 is allow and 10 is deny, as the people plan says, and the JSON line is authoritative. Any other exit, a timeout (1 second, ended by killing the process) or a line that does not parse is unreadable, and Ruling 3's default holds: the call waits.
- Tests the people build owes: `a_handle_returns_the_name_and_found`, `a_self_handle_is_flagged_self`, `the_answer_array_matches_the_batch_in_length_and_order`.

**Reason.** The people spec made the exact handle the one match that cannot merge two people and never reads a model. A wrong name on a promise sends a card to the wrong person, so an unresolved number stays a number. Dropping `self` is how "your own number appears on every recording" (Backchannel) stops being a second caller.

**When the answer is unreadable.** No people command, a timeout, any error: the key stays `waiting: consent unreadable`. Nothing is copied, written or deleted: the audio stays in Notes, where it already was. This is the people spec's fail closed (an unreadable store is a deny) with the difference that a call is not lost, because a waiting key is tried again for seven days. Until the people lane's command exists, every call waits, and the build ends with the real adapter wired behind a fake that the tests use; the PR says that the live check needs the people lane merged.

### 4. Held, as meet holds a no-AI call

**Ruling.** A note goes to the held folder (`meetings::held`, brain's data folder, never indexed, read by no model) and not to `meetings/` in the vault when any of these is true: the person's `ai` verdict is deny (the people bridge writes `ai` declines for people at a no-AI company, source `crm`, people spec Q6), the number is unresolved, `[meetings] ai` is off, or the person is unknown to the store. Otherwise it goes to `meetings/`, a private note the person's AI and the proactive layer may read.

**Reason.** `brain meet` decides the folder the same way (`--no-ai`, a client on the call, `ai` off) and asks a person when it starts. A call read afterwards has no person to ask, so the question becomes the resolved answer, and where the answer is missing the call is held: the miss that reads a client's call is worse than the miss that holds a stranger's. An unknown number that is a client's new phone is exactly that case. A held call can be released by Robin's yes later through the daemon's window (outside this spec).

### 5. A standing no means no note and no audio

**Ruling.** A `record` verdict of deny (people spec Q3) ends the key: no note, the audio copy in brain's work folder deleted at once, the state `declined` (no name, no number, only the key and the time). Notes keeps its own copy, because brain never deletes from Notes; the person can delete that in Notes themselves. The no is read again on the pass after any `waiting`, so a no recorded between the call and the first pass still stops it.

**The gap, stated.** A no recorded only by a name (a meet guest typed no number) is not matched by a number, because this reader never guesses a name from a number (Ruling 3). That call is read by number, found unresolved or unfound, and held (Ruling 4): a note is written to the held folder and no model reads it, but the "no note, no audio" of this ruling does not hold for it. Closing it needs the people lane to link that guest to a handle when the person next speaks; it is not built here.

**Reason.** Robin, 3 Dec: "it just doesn't get recorded if someone we know inside of brain already opted out". The call is already recorded by Apple, on the phone, with the person's notice; what brain controls is whether it keeps or reads it.

### 6. Transcribe the two tracks on the Mac, never Apple's transcript

**Ruling.** The two-track file's first audio track is Robin's side and the second the far end (Backchannel: track 0 you, track 1 the far end), each written out to `you.caf` and `them.caf` and handed to meet's own engines: `AppleTranscriber` (SpeechAnalyzer) for both, locale `en_NZ` for both, no diarisation, because a call has one other person. Apple's transcript and summary are not read.

**Reason (locale).** Meet reads the far end as `en_US` because its system audio is a video call from anywhere. A phone call from Robin's iPhone is, in the cases he named, with people in New Zealand; the locale is the recogniser's vocabulary and place names, not a claim about the speaker, and en_NZ is one of Apple's supported call transcription languages (research, section 6). The live check transcribes one call under both locales and keeps whichever misses fewer words; the code takes the locale from one constant per side so the change is one line. **Reason (not Apple's transcript).** It sits in a CRDT protobuf Apple does not document and Backchannel does not decode, it carries no per line times, and its speaker split is the thing two tracks already give exactly.

**Lines.** Meet's `lines()` merges the two tracks by time, with Robin's name from `BRAIN_ME` on his lines. The far end's label is the resolved name, else the number, passed to `lines()` as its one `with` entry (it names the far voice when there is one voice and one `with`, which a call always has), so it never prints "Speaker 1". A track with no frames is not given to the transcriber, as `Engines.finish` does (`hasAudio`): the transcriber never returns from one.

**Track order.** Track 0 is Robin and track 1 the far end is Backchannel's claim and nothing else here supports it. One constant (`youTrack`) holds it, and the live check is a gate: Robin says a known word first on the call, and the note must put it under his name before this PR is queued. A swap would put his promises on the other person and nothing at run time could tell.

### 7. When Apple changes the format: say it once, write nothing

**Ruling.** A pass checks, in order, and the first failure ends that key: the copy opens; table `ZICCLOUDSYNCINGOBJECT` has every column the query names; the Call Recordings folder row exists; the media file is on disk; it has exactly two audio tracks; the tracks' lengths agree with each other and with `ZDURATION` to within two seconds. A copy can be torn (the database and its `-wal` file are copied one after the other while Notes writes), so a failure counts only when the same reason repeats on three passes in a row, and a pass that fails fewer times says "brain could not read Notes this time" and tries again. Then, because it affects every call, it writes one file, `calls/broken`, holding the reason, the macOS version and brain's version, and stops the poll. `brain meet calls` says it: "brain cannot read call recordings on this Mac any more. Nothing was written. Reason: <reason>." The poll starts again by itself when brain or macOS changes version, and a pass run by hand always tries once more (one more failure of the same reason is the third). A failure of the last three affects one call: its key becomes `unreadable`, its audio copy is deleted, `brain meet calls` names the reason once, in the pass that settles it, and it never becomes a note.

**Not built here.** A line in `brain status` and `due` for either state: those commands have no place for an extension's state yet, so it waits on the menu bar and the daemon's poll (the Handoffs of the plan).

**Reason.** The research flagged that Apple documents neither the schema nor the file and may change either in any update. A wrong note (one side swapped, a line from another call) is worse than none, because a promise would be taken from it. Saying it in the pass that finds it, with a restart rule, stops both silence and a nag every minute.

### 8. The note

**Ruling.** Meet's frontmatter, with these added and these truthful:

```
kind: history
visibility: private
source: call
route: ios-native
call: <id8>
direction: in | out | unknown
number: "+6421..."          (E.164; absent when unresolved)
with: ["Ana Example"]        (the resolved name; [] when unresolved)
started: 2026-12-03T14:05:00+13:00
minutes: 6
consent: "the iPhone's own recording notice, played to both people when the recording started; brain did not ask"
asked: "iPhone call recording notice, played by Apple"
speakers: 2
```

The body is the heading `# Call, 3 December 2026 14:05` and then `**Name** (m:ss): text` lines, as meet's. A call with no speech says "Nothing was heard."

**Reason (fields).** `source: call` and `route` let recall tell calls from meetings. `direction` is written only when Notes carries it; the research did not find it, so unless the live check finds a field it is `unknown`, and `unknown` is honest where `in` would be a guess. `number` in E.164 is the key the people store and the proactive layer match on. `started` carries the offset so "by Friday" and "tomorrow" resolve against the real day; it is the creation date of the first row seen (rows come oldest first) in the zone the Mac is in when the note is written (a call taken abroad and read later is labelled with the Mac's offset; the live check does not cover this). `consent` and `asked` say what happened: Apple's notice, played on the press of record. Meet's consent line is a question Robin asks; the iPhone's is a notice, so the fields name that.

**Where it lands.** `meetings/` in the vault (or the held folder, Ruling 4), named `yyyy-MM-dd-HHmm-call-<id8>.md`. `meetings.rs` reads names of the form `...-meeting[-n].md` today (`Meeting::named` splits on `-meeting`, and its list prints no source); it gets a second shape, `...-call-<id8>`, and the list prints the source, so `brain meetings` shows a call beside a meeting. The "Who's waiting" bet reads the folder `brain meetings` lists, so calls need no second reader, and it skips held notes by construction.

### 9. Permission: Full Disk Access, one more row

**Ruling.** Full Disk Access is a row in the permissions table (`Permission.swift`), with pane `Privacy_AllFiles` (the pane Rex opens, per the permissions spec), the same drag panel and the holder the table already finds (brain's app once it exists, the terminal before). It is asked only when the person turns call notes on (permissions spec Ruling 2), after one plain yes or no question ("Can brain read your recorded calls from Notes?"). Its test is the thing that fails, failing: open `NoteStore.sqlite` in the Notes container for reading and read its first 16 bytes (`SQLite format 3`); success means granted and a permission error means not. Listing the folder is not used, because it may pass without the grant or raise macOS's separate prompt for other apps' data. brain reads no note, and the 16 bytes are the file's header. `Permission` today is a two case enum built on ternaries (`Permission.swift`), so the row means turning its pane, name, steps and messages into switches with a third case, then the table the permissions spec's Ruling 8 describes.

**Reason.** One table, so one more row (the permissions spec's Ruling 8). The permissions spec ruled "no Full Disk Access" because no feature needed it; this feature does, and Robin accepted it. His override is recorded in that spec's Ruling 3, with his words.

**The holder, and what ships first.** The permission follows the responsible app (permissions spec spike). The reader runs inside `brain-meet` under `brain.app` when that exists, and the daemon asks the app to run the pass and never reads Notes itself: a daemon that read the database would be a second holder, and a launchd child would not carry the grant. `brain.app` does not exist yet, so the first release is a pass run by hand, `brain meet calls`, from the terminal that holds the grant (the panel names it, as it does for the microphone). The background minute is delivered when `brain.app` and its spike are, and this spec does not claim it before.

## What the build is made of

- **Swift, in `plugins/meet`.** No new target. The pure parts go in `MeetCore` beside meet's: the database reader (a protocol, so tests give it a fake), the pass and its states, the two-track split, the call note builder and the exclusive publish. `AppleTranscriber` and `FluidDiariser` stay in the `brain-meet` executable (`Engines.swift`), which injects the transcriber through the existing `Transcriber` protocol. `quoted` and the date formatter in `Note.swift` become internal so the call note shares them; `note()` takes a meet `Session`, so the call note is its own builder next to it. A `brain-meet calls` subcommand runs one pass.
- **Rust, in `crates/brain`.** The existing `brain calls` lists AI tool calls from the trace store (`cli.rs:87`, `calls.rs`), so nothing here uses that name. A pass is `brain meet calls`, added to meet's actions that ask no client question (`NOT_RECORDING` in `meetings.rs`). brain gives it both folders, the vault's `meetings/` as `BRAIN_NOTES` and the held folder as `BRAIN_HELD`, since it decides which per call (Ruling 4). `meetings.rs` lists calls (Ruling 8).
- **People.** The people spec's `may-record` is called through a one-method protocol on the Swift side (a fake for tests, the real command later).
- **No new dependencies.** SQLite is the system library (`sqlite3`), SHA-256 is CryptoKit, the audio split is AVFoundation.

## Tests, on synthetic fixtures

Each is written first and shown red first. No test reads Robin's Notes; the fixtures are made in the test.

- **A fake NoteStore.** A SQLite file built in the test with the real column names and types, in WAL mode left uncheckpointed (so new rows sit in the `-wal` file, as Backchannel's fixture does), holding call recordings in a Call Recordings folder, a note of another title in another folder, and a note in the same folder with no two-track attachment.
- **A fake two-track file.** Two tracks of synthetic speech (a generated tone burst per spoken stretch, stub transcriber by the `Transcriber` protocol; the engines are the boundary).
- **Reads only that folder.** `a_note_outside_call_recordings_is_never_selected` (a recording with the right shape in another folder is not found); `the_query_names_no_note_text_column` (the SQL text is checked).
- **Exactly once.** `two_notes_for_one_call_make_one_call_note` (the duplicate rule), `a_second_pass_writes_nothing`, `a_crash_after_publish_does_not_write_twice_even_if_the_zone_changes` (the note present under a different time stamp, then a retry), `the_writing_folder_is_not_indexed`, `a_volume_without_exclusive_rename_waits_and_writes_nothing`.
- **The stat gate.** `an_idle_database_is_not_copied` (a fake that counts copies).
- **Not ready.** `a_silent_stand_in_waits_then_the_real_file_is_written_under_the_same_key`, `a_silent_stand_in_after_a_day_is_unreadable`.
- **Who.** `one_far_end_number_resolves_by_exact_handle`, `the_selfs_own_number_is_dropped`, `two_other_numbers_are_unresolved_and_held`, `an_unreadable_people_answer_waits_and_keeps_the_audio`, `a_name_is_never_guessed_from_a_number`.
- **Held.** `an_ai_deny_goes_to_the_held_folder`, `an_unresolved_number_is_held`, `ai_off_is_held`, `a_resolved_person_with_ai_allowed_goes_to_meetings`.
- **A no.** `a_record_deny_writes_no_note_and_deletes_the_audio_copy`, `a_no_recorded_after_the_call_still_stops_it` (waiting, then deny).
- **A changed format.** `a_torn_copy_is_retried_and_does_not_break_the_poll`, `a_missing_column_on_three_passes_writes_one_broken_file_and_no_note`, `broken_is_said_once_and_stops_the_poll`, `a_new_brain_version_starts_the_poll_again`, `tracks_that_disagree_become_unreadable_not_a_note`, `three_tracks_become_unreadable`.
- **The note.** `the_note_has_every_field_the_layer_needs` (parsed back from the file), `consent_and_asked_name_the_iphone_notice_not_meets_question`, `direction_is_unknown_when_notes_has_none`, `started_carries_the_offset`, `every_line_has_a_speaker`.
- **Permission.** `full_disk_access_is_a_row_in_the_table` (the overlay, the call-time check and `brain status` read it), `a_header_read_error_reads_as_not_granted`.
- **Rust.** `brain meetings` lists a `-call-` note with its source; a held call is not in the index; `brain meet calls` asks no question and is given both folders.
- **Mutations.** Dropping the folder filter turns `a_note_outside_call_recordings_is_never_selected` red; replacing the exclusive move with an overwrite turns `a_crash_after_publish_does_not_write_twice` red; reading the second track as Robin turns `every_line_has_a_speaker` red.

## Open questions

- Open question: none of Robin's. The live check confirms what the parsers could not settle (Ruling 1): `ZFOLDER` and `ZTITLE2` on iOS 27, that the attachment data carries no direction, that a call is one media row or two and how a call in pieces looks, and also that track 0 is his side, that the media row survives the sync and which locale transcribes the far end better. Robin makes one real recorded call, with the builder there on his word, after the people lane's command exists.

## Not in this spec

Starting a recording; the Twilio route; WhatsApp; calls with several far-end people; releasing a held call; deleting anything in Notes; the "Who's waiting" reader itself; a Windows or Linux reader.
