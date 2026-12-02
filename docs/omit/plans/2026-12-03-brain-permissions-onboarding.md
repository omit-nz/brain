# brain permissions onboarding Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** a person grants brain's microphone and system audio permissions from a panel beside System Settings, brain tests each honestly, and a call never starts or ends with a missing permission unsaid.

**Architecture:** the logic is pure Swift in `MeetCore` behind the protocols it already has (`Capture`, `Terminal`), so every guard is a unit test with fakes. The window, the Core Audio output check and the pane opening are one file in the `brain-meet` target, which no test can build, and are proved by a live check. `brain.app` does not exist yet (menu bar spec), so the panel ships as `brain-meet permissions`, which the app will start; the permission holder moving into the app is the menu bar spec's slice and the launchd spike (task 6) says what it must do.

**Tech Stack:** Swift 6.2, AppKit, swift-testing, Core Audio. No new dependency.

**Spec:** `docs/omit/specs/2026-12-03-brain-permissions-onboarding.md`

## Global Constraints

Every task's requirements include these. Baseline: `swift test` in `plugins/meet` passes 53 tests before this plan.

- "A call never starts with a missing permission unsaid, and never ends with a silent side unsaid." (spec:34 area, done-means 5)
  Guard: test: `aMissingMicrophoneStopsTheCallAndOpensItsPane`, test: `aSystemAudioNotHeardOffersYourSideOnly`, test: `aSideNeverHeardIsNamedInTheNote`. Added in tasks 3 and 4.
- Each permission is shown as granted only when tested, never from a toggle. System audio is tested by a played sound and a tap, with a muted output reported as unknown, not denied.
  Guard: test: `aHeardSoundIsGranted`, test: `silenceWithTheSoundOnIsNotHeard`, test: `silenceWithTheSoundOffIsNotDenied`. Task 1.
- The panel re-checks at most once every 5 seconds, because a test of system audio makes a sound.
  Guard: test: `aSecondCheckWithinFiveSecondsWaits`. Task 2.
- No step needs a command, a path or a restart by hand; words never say "this terminal".
  Guard: test: `noPermissionWordsNameATerminal`. Task 1.
- No TCC reset or write anywhere in the code.
  Guard: test: `noCodeTouchesTheTccDatabase` (a source scan of `plugins/meet/Sources` for `tccutil` and `TCC.db`). Task 1.
- No em or en dashes, emojis or attribution in any text.
  Guard: the repo's own checks over docs and strings (run in task 7).

Codebase care:
- Layering doc: `ARCHITECTURE.md` (brain repo root); `plugins/meet` is its own Swift package, so `MeetCore` holds logic and `brain-meet` only what touches hardware (`Package.swift` comment).
- Pattern: protocols with fakes in `Tests/MeetCoreTests/Fakes.swift`; every spoken line goes through `Terminal.say`. A new fake goes in `Fakes.swift`.
- Invariant: one list. The permission table is the only place that names a pane URL or a permission's public name — Prevents a second hand list going stale — Binds: T1, T2, T3, T5.
- Registry classes and docs: none beyond `docs/omit/specs/2026-12-03-brain-permissions-onboarding.md`, which moves with the code (T7).

## Review Focus

- A muted or zero-volume output at the moment of the test: "your sound is off", never "denied". Pinned in T1.
- Microphone `notDetermined`: asks, and only a `denied` opens the pane. Pinned in T3.
- A quiet call where the other person never speaks reads as an unheard side: the note says "nothing was heard from them", not that a permission is missing. Pinned in T4.
- An old `session.json` with no `unheard` key still reads. Pinned in T4.
- The stamp file is stale after a new build, so the test runs again rather than trusting an old grant. Pinned in T3.

## Second executor

none

## Not Built

- `brain.app` itself and the daemon starting calls through it: the menu bar spec's slice; this plan ships `brain-meet permissions` and learns, by the spike, what the app must do.
- Screen Recording and Accessibility rows: they arrive with screen context (spec slice 4); the table takes them as two rows.
- A `brain status` line for permissions: no Rust change in this PR.
- An unheard side on a call that crashed and is written up by `brain meet retry`: its session never ended, so `unheard` is nil and its note carries no warning. Computing it from the tracks in `Engines.finish` is a follow-up that needs Robin's call on its size.
- Per-channel output volume (a device with no master volume reads as audible).
- The flying ghost icon on drop: a motion detail the spec calls optional.

## Live check

- The panel opens System Settings at the System Audio Recording pane, docks beside it, follows it when moved, and the icon drags into the list. Owner: the executing session with Robin. [needs his screen]
- The tone test on Robin's AirPods heard, muted and unmuted. Owner: the executing session with Robin.
- A real `brain meet` call with permission removed in System Settings shows the before, during and after wording. Owner: Robin. [after merge: Robin]

## Handoffs

- The final PR link: the chief of staff, when opened.
- The spike's result (does a launchd child get charged to the app): the chief of staff, with the PR.

## Library contract

none (AVFoundation, Core Audio and AppKit are Apple's; nothing third-party is wrapped).

---

### Task 1: the permission table and the system audio test (risk point: the tone test)

**Files:**
- Create: `plugins/meet/Sources/MeetCore/Permission.swift`
- Create: `plugins/meet/Tests/MeetCoreTests/PermissionTests.swift`
- Modify: `plugins/meet/Sources/MeetCore/Check.swift:84-90` (its hint)

**Interfaces:**
- Produces: `public enum Permission: CaseIterable, Sendable { case microphone, systemAudio }` with `public var pane: URL` (`x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone` and `...?Privacy_AudioCapture`), `public var name: String` ("Microphone", "System Audio Recording"), `public var missing: String` (the one line said when it is not working).
- Produces: `public enum Verdict: Equatable, Sendable { case granted, notHeard, soundOff }`.
- Produces: `public func testSystemAudio(capture: Capture, outputAudible: @Sendable () -> Bool, playSound: @escaping @Sendable () async throws -> Void, pause: @escaping @Sendable (Duration) async -> Void) async -> Verdict`. Records one second of the them side while the sound plays, as `check` does (same temp-folder and cleanup pattern, `Check.swift:44-48`); `soundOff` when `outputAudible()` is false before it plays; `granted` when `heard` finds a peak; else `notHeard`.

- [ ] **Step 1: Write the failing tests** in `PermissionTests.swift`: `aHeardSoundIsGranted` (FakeCapture sends `.level(.them, 0.5)`), `silenceWithTheSoundOnIsNotHeard` (`.level(.them, 0)`), `silenceWithTheSoundOffIsNotDenied` (`outputAudible` false, expect `.soundOff` and that `playSound` was never called), `aHeardMicNeverCountsAsSystemAudio` (only `.level(.you, 0.9)`: expect `notHeard`), `everyPermissionHasItsOwnPane` (the two panes differ and contain `Privacy_Microphone` and `Privacy_AudioCapture`), `noPermissionWordsNameATerminal` (no `missing` or `name` or the check hint contains "terminal"), `noCodeTouchesTheTccDatabase` (scan `Sources` for `tccutil` and `TCC.db`; red when a planted file holds either).
- [ ] **Step 2: Run** `swift test --package-path plugins/meet --filter PermissionTests`. Expected: compile failure, `Permission` not defined.
- [ ] **Step 3: Implement** the types and `testSystemAudio` in `Permission.swift`. Reuse the temp-folder and `Levels` handling from `Check.swift` by moving the private `Levels` class to `Level.swift` as internal rather than copying it.
- [ ] **Step 4: Change the hint** in `Check.swift` so a silent `you` side says `Permission.microphone.missing` and a silent `them` side says `Permission.systemAudio.missing`, one line per silent side; add a regression test `aSilentThemSideNamesSystemAudioRecordingNotThisTerminal` in `PermissionTests.swift` (red on the old hint, which names "Screen & System Audio Recording" and "this terminal").
- [ ] **Step 5: Run** the suite. Expected: 53 old tests plus the new ones pass.
- [ ] **Step 6: Commit** `feat(meet): a permission table and an honest test of system audio`.

### Task 2: the panel's state machine (pure)

**Files:**
- Create: `plugins/meet/Sources/MeetCore/Panel.swift`
- Create: `plugins/meet/Tests/MeetCoreTests/PanelTests.swift`

**Interfaces:**
- Consumes: `Permission`, `Verdict` from task 1.
- Produces: `public enum PanelState: Equatable, Sendable { case waiting, playing, notHeard, soundOff, heard, alreadyOn }`; `public struct Panel: Sendable { public private(set) var state: PanelState; public init(permission: Permission, alreadyGranted: Bool); public mutating func begin(at: Date) -> Bool; public mutating func finish(_ verdict: Verdict); public var status: String; public var steps: [String]; public var canCheck: Bool; public var closesItself: Bool }`. `begin` returns false (and changes nothing) inside 5 seconds of the last begin. The words are the spec's, verbatim (Ruling 10); the microphone permission's steps are only "Then switch it on".

- [ ] **Step 1: Write the failing tests**: `aSecondCheckWithinFiveSecondsWaits`, `aCheckAfterFiveSecondsRuns`, `anAlreadyGrantedPanelClosesItself`, `aHeardPanelDoesNotCloseItself` (it waits for Done... closes after 1.5 s only for alreadyOn: pin both), `playingDisablesCheckAgain`, `notHeardAndSoundOffHaveDifferentWords`, `theMicrophoneHasOnlyTheSwitchStep`, `statusWordsAreTheSpecsExactly` (all five strings).
- [ ] **Step 2: Run** `--filter PanelTests`. Expected: compile failure.
- [ ] **Step 3: Implement** `Panel` as a value type; no I/O.
- [ ] **Step 4: Run** the suite. Expected: pass.
- [ ] **Step 5: Commit** `feat(meet): the permissions panel's states and words`.

### Task 3: before the call (risk point: call-time warnings)

**Files:**
- Modify: `plugins/meet/Sources/MeetCore/Record.swift` (`record`'s parameters and the opening, before the consent question)
- Create: `plugins/meet/Sources/MeetCore/Stamp.swift`
- Modify: `plugins/meet/Sources/brain-meet/main.swift`, `plugins/meet/Sources/brain-meet/MacCapture.swift:6-10` (the `NoMicrophone` words)
- Test: `plugins/meet/Tests/MeetCoreTests/PermissionTests.swift`, `Fakes.swift` (a `FakePermissions`)

**Interfaces:**
- Produces: `public struct Permissions: Sendable { public var micStatus: @Sendable () -> MicStatus; public var testSystemAudio: @Sendable () async -> Verdict; public var openPane: @Sendable (Permission) -> Void; public var build: String }` and `public enum MicStatus: Sendable { case notDetermined, denied, authorized }`; `record(... permissions: Permissions ...)`. A `Stamp` file `permissions.json` in `env.work` holds `{ build, heardAt }`; `Stamp.fresh(for build:)`.
- Order in `record`: terminal check, then microphone (`denied` says `Permission.microphone.missing`, opens its pane, returns 1 and records nothing; `notDetermined` goes on, since capture asks), then system audio (fresh stamp skips the test; otherwise run it; `granted` writes the stamp; `notHeard` or `soundOff` says its words, opens the system audio pane, and asks "Record just your side for now? [y/N] ", returning 0 and recording nothing on no), then consent. Nothing is recorded or asked of the other people before this.

- [ ] **Step 1: Write the failing tests**: `aMissingMicrophoneStopsTheCallAndOpensItsPane` (capture starts 0, pane opened is the microphone's, return 1, no consent question asked), `aNotDeterminedMicrophoneGoesOn`, `aSystemAudioNotHeardOffersYourSideOnly` (answers "y" continues, "n" stops with nothing recorded, pane opened either way), `aFreshStampSkipsTheTest` (test closure counts 0 calls), `aStampFromAnotherBuildRunsTheTestAgain` (Review Focus), `aGrantedTestWritesTheStamp`.
- [ ] **Step 2: Run** `--filter PermissionTests`. Expected: compile failure on `permissions:`.
- [ ] **Step 3: Implement** `Permissions`, `Stamp` and the opening of `record`; update every existing `record` caller in `RecordTests.swift` through its `run` helper (a `FakePermissions` that is granted and fresh, so the 20 or so existing tests keep their meaning). Change `NoMicrophone`'s words to `Permission.microphone.missing`.
- [ ] **Step 4: Wire** `main.swift`: the real `micStatus` is `AVCaptureDevice.authorizationStatus(for: .audio)`, the real `testSystemAudio` is `testSystemAudio(capture: MacCapture(), outputAudible: outputIsAudible, playSound: playSound, pause: ...)` (`outputIsAudible` is task 5's), `openPane` is `NSWorkspace.shared.open(permission.pane)`, `build` is the executable's size and modification time joined.
- [ ] **Step 5: Run** the whole suite; `swift build --package-path plugins/meet` compiles.
- [ ] **Step 6: Commit** `feat(meet): say a missing permission before the call, and open its pane`.
- [ ] **Step 7: Review** with a sonnet `omit:task-reviewer` (risk point: call-time warnings). Fix findings with regression tests.

### Task 4: during and after the call

**Files:**
- Modify: `plugins/meet/Sources/MeetCore/Record.swift` (the loop), `Session.swift` (field), `Note.swift` (header and body line)
- Test: `RecordTests.swift`, `NoteTests.swift`

**Interfaces:**
- Produces: `Session.unheard: [Side]?` (optional, so an old `session.json` reads); `note(...)` prints `unheard: [them]` in the front matter and, above the lines, "Nothing was heard from them, so this note holds only your side." (or "only their side", or "Nothing was heard from either side" for both) when the array is non-empty, and nothing otherwise.
- During: the first time `SilenceWatch.tick` names a side, `terminal.say` once for that side the words `Permission.microphone.missing` / `Permission.systemAudio.missing` ahead of the status line's device name. It never repeats.

- [ ] **Step 1: Write the failing tests**: `aSideNeverHeardIsNamedInTheNote` (a call with `.level(.you, 0.4)` only: the saved session has `unheard == [.them]`, and the note contains "only your side" and `unheard: [them]`), `aCallHeardOnBothSidesHasNoWarning`, `aSilentSideIsToldItsFixOnce` (the fix line appears once across many ticks), `anOldSessionFileStillReads` (a `session.json` with no `unheard` key decodes), `aCallWithNothingHeardSaysNeitherSide`.
- [ ] **Step 2: Run** `--filter` the new names. Expected: failures (field missing).
- [ ] **Step 3: Implement**: track the sides ever above threshold in `record`'s loop (use `heard`), set `session.unheard` to the sides never heard before saving at the end; add the note lines.
- [ ] **Step 4: Run** the suite. Expected: pass.
- [ ] **Step 5: Commit** `feat(meet): a note says which side was never heard`.

### Task 5: the panel window (risk point only by live check)

**Files:**
- Create: `plugins/meet/Sources/brain-meet/PermissionsPanel.swift`, `plugins/meet/Sources/brain-meet/Output.swift`
- Modify: `plugins/meet/Sources/brain-meet/main.swift` (the `permissions` argument), `scripts/install-meet.sh` is not touched (nothing is installed)

**Interfaces:**
- Consumes: `Panel` (task 2), `Permission`, `testSystemAudio` (task 1).
- Produces: `func outputIsAudible() -> Bool` (default output device not muted and volume above 0, via `kAudioDevicePropertyMute` and `kAudioDevicePropertyVolumeScalar`; a device exposing neither counts as audible) in `Output.swift`; `brain-meet permissions` runs one panel per missing permission in table order and exits 0 when all are granted.

- [ ] **Step 1: Implement** `PermissionsPanel.swift`: a non-activating floating `NSPanel` 296 by 256 pt matching `overlay-v3-five-states-2x.png`; the icon is an `NSView` that starts a drag of the app bundle URL (`NSDraggingSource`, file URL pasteboard); it opens `permission.pane` with `NSWorkspace`, docks 12 pt right of the System Settings window found by `CGWindowListCopyWindowInfo` (owner `System Settings`) on a 0.25 s timer, and falls back to screen right-centre; Return is Check again, Esc is Not now; "Show brain in Finder" runs `NSWorkspace.activateFileViewerSelecting`; re-checks on `NSWorkspace.didDeactivateApplicationNotification` for System Settings through `Panel.begin`. States and words come only from `Panel`.
- [ ] **Step 2: Implement** `outputIsAudible`; reduced motion is read from `NSWorkspace.shared.accessibilityDisplayShouldReduceMotion` for the halo fill.
- [ ] **Step 3: Run** `swift build --package-path plugins/meet`. Expected: builds.
- [ ] **Step 4: Live check** with Robin (headless cannot show it): run the built `brain-meet permissions`, grade the five states against the still, fix what differs, ledger `Live check: panel: <what was seen>`.
- [ ] **Step 5: Commit** `feat(meet): the permissions panel beside System Settings`.

### Task 6: the launchd spike, and the result in the spec

**Files:**
- Modify: `docs/omit/specs/2026-12-03-brain-permissions-onboarding.md` (Ruling 1, open question 1)

- [ ] **Step 1:** in the job's tmp folder, build a throwaway signed app `Spike.app` (a bundle id of its own, `NSAudioCaptureUsageDescription`, a helper that asks for system audio and logs who it asks as) and a throwaway launch agent plist that starts it; register with `launchctl bootstrap gui/$UID`; read `log show --predicate 'subsystem == "com.apple.TCC"' --last 2m` for which client the request names.
- [ ] **Step 2:** remove it: `launchctl bootout`, delete the plist and the app, then show `launchctl print gui/$UID/<label>` returns nothing. Put the observed result, with the log lines that show it, in the spec; no TCC write.
- [ ] **Step 3: Commit** `docs: record what the launchd spike showed`.

### Task 7: docs, checks and the final review

**Files:**
- Modify: `docs/omit/specs/2026-12-03-brain-permissions-onboarding.md` (status, the test sound is the system sound `Glass.aiff` that `check` already plays, not a generated 440 Hz tone)

- [ ] **Step 1:** run `swift test --package-path plugins/meet` and the repo's own CI scripts (`ls scripts/`, the ones the PR workflow runs); fix what fails.
- [ ] **Step 2:** merge `origin/main` into the branch; re-run.
- [ ] **Step 3:** final review per `~/.claude-bot/templates/final-review-vision.md`: opus `omit:adversarial-reviewer` on the diff and this plan, sonnet `omit:finding-verifier` on every finding, each confirmed finding fixed with a regression test, a clean pass, a Vision section in the PR body.
- [ ] **Step 4:** open the PR (draft), no release, no version bump; send the link to the chief of staff.
