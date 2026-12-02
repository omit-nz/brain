# brain iPhone calls Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** a call Robin records in the iPhone Phone app becomes one private call note on the Mac, with a speaker on every line, written once, held when the person is unknown or no-AI, and never written when the person said no.

**Architecture:** the logic is pure Swift in `MeetCore` behind protocols (`NotesSource`, `TrackSplitter`, `Transcriber`, `People`), so every rule is a unit test over a fake NoteStore built in the test and fake tracks. The real SQLite copy, the AVFoundation split and the people command are thin adapters. Rust gets one action (`brain meet calls`) and a second note shape in `brain meetings`. `brain.app` does not exist, so a pass is run by hand until it does (spec Ruling 9).

**Tech Stack:** Swift 6.2, swift-testing, system `sqlite3`, AVFoundation, CryptoKit; Rust for `meetings.rs`. No new dependency.

**Spec:** `docs/omit/specs/2026-12-03-brain-iphone-calls.md`

## Global Constraints

Baseline: `swift test` in `plugins/meet` passes before this plan (count taken in task 1).

- "A note is published by writing a temporary file in a dot folder beside its destination (the writing folder under meetings, which the indexer skips as hidden: `crates/brain-note/src/vault.rs` `hidden`, pinned by a test) and moving it into place with `renamex_np(RENAME_EXCL)`, which fails if the name exists and is atomic on APFS." (spec:48 area, Ruling 2)
  Guard: test: `aNoteIsPublishedOnceEvenIfTheZoneChanges`, test: `theWritingFolderIsNotIndexed`. Tasks 3 and 6.
- The query "selects no note text, title or any column of a note outside that folder" (Ruling 1).
  Guard: test: `aNoteOutsideCallRecordingsIsNeverSelected`, test: `theQueryNamesNoNoteTextColumn`. Task 1.
- A `record` deny writes no note and deletes the audio copy; an unreadable people answer writes nothing and deletes nothing.
  Guard: test: `aRecordDenyWritesNoNoteAndDeletesTheAudioCopy`, test: `anUnreadablePeopleAnswerWaitsAndKeepsTheAudio`. Task 4.
- A call goes to the held folder unless the person is found, `ai` allows and `[meetings] ai` is on.
  Guard: test: `anUnresolvedNumberIsHeld`, test: `anAiDenyGoesToTheHeldFolder`, test: `aResolvedPersonWithAiAllowedGoesToMeetings`. Task 4.
- A changed format is said once and writes no note.
  Guard: test: `aMissingColumnOnThreePassesWritesOneBrokenFile`, test: `brokenIsSaidOnceAndStopsThePoll`. Task 5.
- Every line of a note has a speaker, Robin's under his name, track 0 his.
  Guard: test: `everyLineHasASpeaker`, test: `trackZeroIsYou`. Tasks 3 and 4.
- No em or en dashes, emojis or attribution in any text.
  Guard: the repo's own checks over docs and strings (run in task 8).

Codebase care:
- Layering doc: `ARCHITECTURE.md` (brain repo root); `plugins/meet` is its own Swift package, `MeetCore` holds logic and `brain-meet` only what touches hardware (`Package.swift` comment).
- Pattern: protocols with fakes in `plugins/meet/Tests/MeetCoreTests/Fakes.swift`; a note's frontmatter strings go through `quoted` in `Note.swift`; a per folder lock is `FileLock` in `Session.swift`; a stale work folder is swept like `expire` there.
- Invariant: one list. `Permission` is the only place that names a pane or a permission's public name. Prevents a second hand list. Binds: T7.
- Invariant: the people answer is one place, the `People` protocol. Prevents a second consent rule. Binds: T4, T7.
- Registry classes: none matched beyond `CODING_STANDARDS.md`, read in task 8.
- Docs that move with the code: the spec's status line (T8). The README stays as released: it says only what a release does (VISION principle 8), so the release adds its `brain meet calls` line.

## Review Focus

- A silent stand-in that later gets its real file under the same media row: one key, written once. Pinned in T4.
- Two recordings with one far end number within two minutes and equal length: one note. Pinned in T4.
- A clock moved across a zone between a crash and a retry: no second note. Pinned in T3.
- A far end number that is also the user's own: dropped, never labelled as the caller. Pinned in T4.
- A torn copy on one pass: no `broken` file. Pinned in T5.

## Second executor

none

## Not Built

- The background poll in the daemon and `brain.app`: the spec's Ruling 9 ships a hand run first.
- A line in `brain status` and `due` for a broken or unreadable state: those commands have no place for an extension's state, so `brain meet calls` says it for now (spec Ruling 7).
- The review's three later rulings are built: a copy read again every pass, the twin rule over the far numbers and the call's end, and a hand run that tries a changed format again.
- Closing the name only decline gap (spec Ruling 5): needs the people lane.
- Releasing a held call: the people lane's window.
- Meet's own move to the exclusive rename: its own change.

## Live check

- Robin makes one real recorded call. Pass: the schema names in spec Ruling 1 hold on his Mac, track 0 is his voice (he says a known word first), `direction` is or is not in Notes, the media row survives the sync and a call makes one media row or two, en_NZ against en_US on the far end. Owner: the executing session with Robin, after the people lane's `may-record` exists. [after merge: Robin]
- Full Disk Access granted through the panel and read by the header test. Owner: Robin. [after merge: Robin]

## Handoffs

- The `may-record` interface (spec Ruling 3): the chief of staff, who recorded it to fold into the people plan, 3 Dec. It now follows the people plan's own shape (one request per scope, `deny`, exit 0 or 10) plus `self`, `found` and `name` in each answer.
- Full Disk Access row and holder: the menu bar lane when `brain.app` exists.
- A `brain status` and `due` line for a broken or unreadable call state (the broken file and the state files in the work folder): the chief of staff, who sequences it with the daemon poll, 3 Dec.

## Library contract

none (system `sqlite3` and AVFoundation only; Backchannel and apple_cloud_notes_parser are read as maps, cited in spec Ruling 1).

---

### Task 1: Read the Call Recordings folder from a copy

**Files:**
- Create: `plugins/meet/Sources/MeetCore/CallsStore.swift`
- Create: `plugins/meet/Tests/MeetCoreTests/CallsFixtures.swift`
- Create: `plugins/meet/Tests/MeetCoreTests/CallsStoreTests.swift`

**Interfaces:**
- Produces: `public struct Recording: Equatable, Sendable { mediaID: String; created: Date; duration: TimeInterval; file: URL; numbers: [String] }`; `public struct SchemaChanged: Error, Equatable, Sendable { let reason: String }`; `public protocol NotesSource: Sendable { func fingerprint() throws -> String; func recordings() throws -> [Recording] }`; `public struct NoteStoreReader: NotesSource { init(container: URL, work: URL) }`; test helper `makeNoteStore(at: URL) -> FakeStore` in `CallsFixtures.swift` that builds a WAL mode SQLite with the real column names, left uncheckpointed, and adds a recording, a note in another folder, and a note in the folder with no two-track attachment.

- [ ] **Step 1: Write the failing tests** (`CallsStoreTests`): `aRecordingInTheFolderIsFound` (media id, creation date from `ZCREATIONDATE3` as seconds since 2001-01-01, duration, numbers scanned from `ZMERGEABLEDATA1`, file at `Accounts/*/Media/<id>/<generation>/<filename>`); `aNoteOutsideCallRecordingsIsNeverSelected`; `aDeletedNoteIsSkipped`; `aMissingColumnThrowsSchemaChangedNamingIt`; `aMissingFolderThrowsSchemaChanged`; `theQueryNamesNoNoteTextColumn` (the query constant contains none of `ZSNIPPET`, `ZTITLE1`, `ZDATA`); `theCopyIsRemovedAfterTheQuery` (work folder holds no copy); `anIdleStoreHasTheSameFingerprint` and `aNewWalWriteChangesIt`; `aStaleCopyOlderThanTenMinutesIsSwept` (clock injected).
- [ ] **Step 2: Run** `swift test --filter CallsStoreTests` in `plugins/meet`. Expected: FAIL, types not defined.
- [ ] **Step 3: Implement `NoteStoreReader`** in `CallsStore.swift`: fingerprint is size and modification time of `NoteStore.sqlite` and its `-wal`; `recordings()` copies both into a new 0700 folder under `work/calls/copy-<uuid>`, opens read-only with `sqlite3_open_v2`, checks `PRAGMA table_info(ZICCLOUDSYNCINGOBJECT)` has every column the query names, runs the one query (Backchannel's four-row join plus the folder row, ordered by creation date), and removes the copy in a `defer`. A tracked guard list of required columns is the constant the schema test reads.
- [ ] **Step 4: Run** the same filter. Expected: PASS.
- [ ] **Step 5: Commit** `feat(meet): read recorded calls from a copy of the Notes database, only the Call Recordings folder`.

### Task 2: Split the two tracks

**Files:**
- Create: `plugins/meet/Sources/MeetCore/CallsTracks.swift`
- Create: `plugins/meet/Tests/MeetCoreTests/CallsTracksTests.swift`

**Interfaces:**
- Produces: `public struct TrackInfo: Equatable, Sendable { seconds: TimeInterval; peak: Float }`; `public protocol TrackSplitter: Sendable { func split(_ file: URL, into folder: URL) async throws -> [TrackInfo] }` (writes `you.caf` and `them.caf` only when there are exactly two audio tracks, and always returns what it found); `public struct AVTrackSplitter: TrackSplitter`; `public let youTrack = 0`.
- Test helper `makeTwoTrackMovie(at:, you: Float, them: Float, seconds:)` in `CallsFixtures.swift` writing a synthetic `.mov` with two AAC tracks of a tone at the given levels.

- [ ] **Step 1: Failing tests:** `trackZeroIsYou` (a movie with a loud track 0 and a silent track 1 gives `you.caf` louder than `them.caf`); `threeTracksWriteNoFiles` (returns three infos, no caf written); `aSilentTrackReportsAPeakUnderTheFloor`; `lengthsAreReported`.
- [ ] **Step 2: Run** `swift test --filter CallsTracksTests`. Expected: FAIL.
- [ ] **Step 3: Implement `AVTrackSplitter.split`** with `AVAssetReader` per audio track writing a `.caf` through `AVAssetWriter` or `AVAudioFile`, measuring the peak while copying.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(meet): split a recorded call into your track and theirs`.

### Task 3: The call note and its exclusive publish

**Files:**
- Create: `plugins/meet/Sources/MeetCore/CallNote.swift`
- Modify: `plugins/meet/Sources/MeetCore/Note.swift` (make `quoted` and `date` internal)
- Create: `plugins/meet/Tests/MeetCoreTests/CallNoteTests.swift`

**Interfaces:**
- Produces: `public struct CallFacts: Sendable { id8: String; started: Date; minutes: Int; number: String?; with: [String]; me: String; speakers: Int }`; `public func callID(mediaID: String) -> String` (first 8 hex of SHA-256); `public func callNote(_ facts: CallFacts, lines: [Line], timeZone: TimeZone) -> String`; `public func callName(started: Date, id8: String, timeZone: TimeZone) -> String`; `public func existingCall(_ id8: String, in folders: [URL]) -> URL?`; `public func publishCall(_ text: String, name: String, into folder: URL) throws -> URL` (throws `CannotPublishWhole` when exclusive rename is unsupported).

- [ ] **Step 1: Failing tests:** `theNoteHasEveryFieldTheLayerNeeds` (parse the frontmatter back: `kind: history`, `visibility: private`, `source: call`, `route: ios-native`, `call`, `direction: unknown`, `number`, `with`, `started` with offset, `minutes`, `consent`, `asked`, `speakers`); `consentAndAskedNameTheIphoneNoticeNotMeetsQuestion`; `anUnresolvedNoteHasNoNumberAndAnEmptyWith`; `everyLineHasASpeaker`; `aCallWithNoSpeechSaysNothingWasHeard`; `aNoteIsPublishedOnceEvenIfTheZoneChanges` (publish, then `existingCall` finds it under a different stamp); `aSecondPublishOfTheSameNameFails`; `thePublishedNoteIsWholeOrAbsent` (the destination never lists a partial file: the temporary file is under `.writing/`); `aVolumeWithoutExclusiveRenameWaits` (an injected rename that returns ENOTSUP).
- [ ] **Step 2: Run** `swift test --filter CallNoteTests`. Expected: FAIL.
- [ ] **Step 3: Implement** in `CallNote.swift`; reuse `quoted` and the date formatter; the heading is `# Call, d MMMM yyyy HH:mm`; the exclusive move is `renamex_np(from, to, UInt32(RENAME_EXCL))`.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(meet): the call note, and a publish that is whole or absent`.

### Task 4: One pass, as an ordered decision list

**Files:**
- Create: `plugins/meet/Sources/MeetCore/CallsPass.swift`
- Modify: `plugins/meet/Tests/MeetCoreTests/Fakes.swift` (add `FakeSource`, `FakeSplitter`, `FakePeople`)
- Create: `plugins/meet/Tests/MeetCoreTests/CallsPassTests.swift`

**Interfaces:**
- Consumes: Tasks 1 to 3; `Transcriber`, `lines()` from `Label.swift`.
- Produces: `public struct PersonAnswer: Equatable, Sendable { isSelf: Bool; found: Bool; name: String?; recordAllowed: Bool; aiAllowed: Bool }`; `public protocol People: Sendable { func answer(_ numbers: [String]) async throws -> [PersonAnswer] }`; `public enum CallState: Codable, Equatable { case waiting(String), written(path: String, number: String?, started: Date, minutes: Int), duplicate, declined, unreadable(String) }`; `public struct CallsPass { init(source:, splitter:, transcriber:, people:, work:, readable:, held:, aiEnabled:, me:, timeZone:, now:) ; func run() async -> [String: CallState] }`.

Decision order for one recording (one named test per row; a row ends the key):
1. settled state (`written`, `duplicate`, `declined`, `unreadable`) is skipped: `aSecondPassWritesNothing`.
2. a `*-call-<id8>.md` already in either folder: `written`: `aCrashAfterPublishDoesNotWriteTwice`.
3. people answer unreadable: `waiting`, audio kept: `anUnreadablePeopleAnswerWaitsAndKeepsTheAudio`.
4. far end = numbers minus `isSelf`; exactly one resolves: `theSelfsOwnNumberIsDropped`, `twoOtherNumbersAreUnresolvedAndHeld`, `aNameIsNeverGuessedFromANumber`.
5. a written call with the same number started within 120 s and a length within 2 s: `duplicate`: `twoNotesForOneCallMakeOneCallNote`.
6. `recordAllowed` false: `declined`, audio copy removed, no note: `aRecordDenyWritesNoNoteAndDeletesTheAudioCopy`, `aNoRecordedAfterTheCallStillStopsIt` (waiting, then a deny on the next pass).
7. tracks: not exactly two, or lengths off each other or `duration` by more than 2 s: `unreadable`: `threeTracksBecomeUnreadable`, `tracksThatDisagreeBecomeUnreadable`.
8. both peaks under 0.01: `waiting: still syncing`, then `unreadable: silent` after 24 hours: `aSilentStandInWaitsThenTheRealFileIsWrittenUnderTheSameKey`, `aSilentStandInAfterADayIsUnreadable`.
9. transcribe both tracks as `en_NZ` (a track with no frames cannot reach here: tracks of unequal length are `unreadable` and two empty ones are silent, rows 7 and 8): `bothTracksAreTranscribedAsEnNZ`; far end label is the name else the number: `theFarEndIsLabelledByNameElseNumber`; `everyLineHasASpeaker`.
10. folder: held unless found, `aiAllowed`, `aiEnabled` and resolved: `anUnresolvedNumberIsHeld`, `anAiDenyGoesToTheHeldFolder`, `aiOffIsHeld`, `aResolvedPersonWithAiAllowedGoesToMeetings`; publish, state `written`, audio copy removed; a `waiting` state older than seven days drops with its audio: `aWaitingKeyOlderThanSevenDaysIsDropped`.

- [ ] **Step 1: Write all the tests above** against fakes (`FakeSource` returns scripted `Recording`s, `FakeSplitter` scripted `TrackInfo`s and tiny caf files, `FakePeople` scripted answers or a throw).
- [ ] **Step 2: Run** `swift test --filter CallsPassTests`. Expected: FAIL.
- [ ] **Step 3: Implement `CallsPass.run`** as the ordered list above in one function, with state written whole under `work/calls/<id8>/state.json` (0600) and a `FileLock` per key.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(meet): a pass over recorded calls, held, declined and waiting as the people answer`.

### Task 5: Fingerprint gate, a torn copy and a changed format

**Files:**
- Modify: `plugins/meet/Sources/MeetCore/CallsPass.swift`
- Create: `plugins/meet/Tests/MeetCoreTests/CallsPassTests.swift`

**Interfaces:**
- Produces: `CallsPass.run` skips the copy when `source.fingerprint()` equals `work/calls/last-fingerprint`; the broken file under the work folder (`reason`, `brain`, `macOS`); `public func callsBroken(work: URL) -> String?` for `brain status` and `due`.

- [ ] **Step 1: Failing tests:** `anIdleDatabaseIsNotCopied` (a fake counting `recordings()` calls); `aTornCopyOnOnePassDoesNotBreakThePoll` (one `SchemaChanged`, then success, no broken file); `aMissingColumnOnThreePassesWritesOneBrokenFile`; `brokenIsSaidOnceAndStopsThePoll` (the fourth pass does not call the source and `callsBroken` returns the reason once); `aNewBrainVersionStartsThePollAgain` (broken file names another version).
- [ ] **Step 2: Run** `swift test --filter CallsPassTests`. Expected: the five FAIL.
- [ ] **Step 3: Implement** the gate, a consecutive trouble count in a trouble file beside it (reset by a good pass) and the broken file; the reason text is the spec's sentence.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(meet): say a changed Notes format once and write nothing`.

### Task 6: Rust: `brain meet calls` and the second note shape

**Files:**
- Modify: `crates/brain/src/meetings.rs` (the `NOT_RECORDING` list, `notes_dir`, `Meeting::named`, the list line)
- Modify: `crates/brain/src/extension.rs` only if the extension must be given `BRAIN_HELD` (read it first)
- Test: `crates/brain/tests/it/meetings.rs`

**Interfaces:**
- Produces: `brain meet calls` asks no client question, and the extension is given `BRAIN_NOTES` (readable) and `BRAIN_HELD` (held); `brain meetings` lists `yyyy-MM-dd-HHmm-call-<id8>.md` beside meetings with its source.

- [ ] **Step 1: Failing tests** in `crates/brain/tests/it/meetings.rs`, in the style of `no_ai_holds_the_call_and_asks_nothing`: `calls_asks_nothing_and_is_given_both_folders`, `meetings_lists_a_call_note_with_its_source`, `a_held_call_is_not_in_the_index`, `theWritingFolderIsNotIndexed` (a file under the writing folder under meetings is not walked; the test is Rust, named `the_writing_folder_is_not_indexed`).
- [ ] **Step 2: Run** `cargo nextest run -p brain meetings`. Expected: FAIL.
- [ ] **Step 3: Implement** the list change (`Meeting::named` gets a second shape), the action and the env.
- [ ] **Step 4: Run** `cargo nextest run -p brain` and `cargo clippy -p brain --all-targets`. Expected: PASS and clean.
- [ ] **Step 5: Commit** `feat: brain meet calls, and brain meetings lists call notes`.

### Task 7: The adapters, the permission row and the subcommand

**Files:**
- Modify: `plugins/meet/Sources/MeetCore/Permission.swift` (a `fullDiskAccess` case: pane `Privacy_AllFiles`, name, steps, messages as switches)
- Create: `plugins/meet/Sources/brain-meet/CallsMain.swift` (the real `People` over `brain people may-record`, one second timeout, JSON on stdin; fail closed)
- Modify: `plugins/meet/Sources/brain-meet/main.swift` (the `calls` argument)
- Modify: `plugins/meet/Tests/MeetCoreTests/PermissionTests.swift`
- Create: `plugins/meet/Tests/MeetCoreTests/PeopleAdapterTests.swift`

**Interfaces:**
- Produces: `Permission.fullDiskAccess`; `public func readsNotesHeader(_ container: URL) -> Bool` (opens `NoteStore.sqlite`, reads 16 bytes, returns true only for `SQLite format 3`); `public struct CommandPeople: People` taking a runner closure so the test fakes the process.

- [ ] **Step 1: Failing tests:** `fullDiskAccessIsARowInTheTable` (every case has a pane, a name, steps and a missing message; `allCases` count is 3); `aHeaderReadErrorReadsAsNotGranted`, `aSqliteHeaderReadsAsGranted`; `aSelfHandleIsFlaggedSelf`, `theAnswerArrayMatchesTheBatchInLengthAndOrder`, `anExitOtherThanZeroIsUnreadable`, `aTimeoutIsUnreadable`, `aLineThatDoesNotParseIsUnreadable`, `aDenyOnAiReturnsNoName` (the adapter drops a name sent with an `ai` deny).
- [ ] **Step 2: Run** `swift test`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement** each. The subcommand reads `BRAIN_NOTES`, `BRAIN_HELD`, `BRAIN_WORK`, `BRAIN_ME`, builds `CallsPass` with `NoteStoreReader`, `AVTrackSplitter`, `AppleTranscriber`, `CommandPeople`, and prints one line per state change, never a name or a word of a call.
- [ ] **Step 4: Run** `swift test`. Expected: all PASS.
- [ ] **Step 5: Commit** `feat(meet): Full Disk Access as a permission, the people adapter and brain-meet calls`.

### Task 8: Docs, checks and the live check list

**Files:**
- Modify: `docs/omit/specs/2026-12-03-brain-iphone-calls.md` (status line: built, what waits)

- [ ] **Step 1: Run** the package scripts: `cargo nextest run`, `cargo clippy --all-targets`, `swift test` in `plugins/meet`, and the repo's dash and attribution check named in `CODING_STANDARDS.md`. Expected: all pass.
- [ ] **Step 2: Update** the spec status.
- [ ] **Step 3: Commit** `docs: the iPhone calls spec says what is built`.
