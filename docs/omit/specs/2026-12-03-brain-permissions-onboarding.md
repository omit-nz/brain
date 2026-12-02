# brain's permissions onboarding: grant each macOS permission once, right there

Status: designed, partly built (the permission table, the tests, call-time warnings and the panel, in `plugins/meet`). 3 December 2026. Written against brain `origin/main` at 0.6.0 (`a3d6f98`), `plugins/meet` on `origin/feat/meet` (0.4.0, not in main), and the menu bar spec (`docs/specs/2026-12-02-brain-menu-bar.md` on `origin/worktree-brain-menu-bar-spec`, not merged). Checked on macOS 27.0.1 on Robin's MacBook, read-only: no TCC reset, no TCC.db write (the database itself is unreadable without Full Disk Access, so no grant was read).

Robin, 3 December 2026, after brain meet's live check heard his mic but not the call ("them: SILENT"): "rex already has access and i ran it in rex? or what needs the access? brain daemon? if so we should do a proper setup/onboarding like rex does where it has an overlay that lets you easily drag the rex app into the various permission boxes and grant it right then and there".

The rulings below are mine, each with its reason. Robin's go is needed before any build (the overlay still is the first thing to look at).

## What is true today

**Who is charged for the permission.** macOS charges a permission to the app responsible for the process, not to the program that calls the API.

- `brain meet` in a terminal: `brain` replaces itself with `brain-meet` (`crates/brain/src/extension.rs:41`, `process::replace_with`), so the recorder is a child of the shell in the terminal. The terminal is charged. That is Rex today (`Check.swift:88` says so too).
- Rex declares `NSMicrophoneUsageDescription` and `NSAudioCaptureUsageDescription` in its Info.plist (`/Applications/Rex.app/Contents/Info.plist`, read), so it can be asked for both. They are two separate entries.
- brain's daemon is a bare binary under launchd (`crates/brain-platform/src/service.rs`); it never records a call. There is no `brain.app` yet (menu bar spec, line 94: designed, not built).
- `scripts/install-meet.sh` signs `brain-meet` with a stable identifier (`nz.omit.brain.meet`) but it is a bare binary, and a bare binary run from a terminal is still charged to the terminal.

**What Robin saw.** "you: heard, them: SILENT" is the signature of microphone granted and system audio not. It is an inference that Rex holds Microphone and not System Audio Recording; the grant cannot be read here. The fix does not depend on which.

**System audio is its own permission.** On this Mac the Privacy & Security extension lists a pane `Privacy_AudioCapture` ("Allow applications to record your system audio") beside `Privacy_ScreenCapture`, read in `/System/Library/ExtensionKit/Extensions/SecurityPrivacyExtension.appex`. Apple's page "Control access to screen and system audio recording on Mac" says a person can allow an app "to record both your screen and audio, or just your audio". A Core Audio process tap needs only the audio kind (TCC service `kTCCServiceAudioCapture`, key `NSAudioCaptureUsageDescription`). Without it the tap succeeds and delivers silence, no error (`SystemAudio.swift:5`). `Check.swift:88` names "Screen & System Audio Recording" for this; that is the pane's name but the wrong list to point at, and it says "this terminal", which stops being true under Ruling 1.

**How Rex does its overlay.** Read from `/Applications/Rex.app/Contents/MacOS/Rex` (strings only; no source): a `RexPermissions` module with `SystemSettingsSidecar` (a panel that sits beside the System Settings window), `DraggableAppIcon`, `GhostDrag` (an overlay that flies a copy of the icon to the drop target), `DropGuide` and `PromptGuide` (the words), `PanelController`, and `SystemSettingsWindow`. It opens panes by `x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone`, `...Privacy_ScreenCapture` and `...Privacy_AllFiles`. Its words: "Drag the icon above into the list in System Settings." and "Click + below the list in System Settings, then drag the icon above into the window that opens." The idea to take: the person never hunts for the pane or the app; the pane opens already, and the thing to drag is on screen next to it.

**Other permissions brain uses today:** none. A search of `origin/main` and `origin/feat/meet` for Full Disk Access, mail, messages, Desktop or Documents access finds nothing; the vault is a folder the person picks (macOS asks per folder if it is in Documents or Desktop, on its own), and `~/.claude/projects` is unprotected. Coming, from the menu bar spec: Accessibility and Screen Recording for screen context. Full Disk Access, for reading recorded calls in Notes (Ruling 3). Automation, Calendars and Contacts are not used.

## Spike result: who is charged when launchd starts the recorder (3 December, this Mac, macOS 27.0.1)

A throwaway launch agent (`nz.omit.spike.daemon`, a bare binary standing in for brain's daemon) started a throwaway app `Spike.app` (bundle id `nz.omit.spike.app`) two ways, and the app asked for the microphone each time. macOS's own log (`subsystem com.apple.TCC`, process `tccd`, read with `log show`, no TCC database read or write) names who it charged:

- The daemon spawned the app's program directly: `Handling access request to kTCCServiceMicrophone, from Sub:{.../daemon-sim} Resp:{identifier=nz.omit.spike.daemon ...}`. The charge went to **the daemon**, not the app, though the program sat inside the app's bundle.
- The daemon started the app through LaunchServices (`open -g -n -a Spike.app`): `from Sub:{nz.omit.spike.app} Resp:{identifier=nz.omit.spike.app ...}`. The charge went to **the app**.

So Ruling 1 holds only if the daemon never spawns the recorder: it starts `brain.app` through LaunchServices and the app records. A spawn makes the daemon a second permission holder, which is the two-list mess the ruling exists to avoid. The same finding explains Robin's silent side: a terminal run charges the terminal.

Removed afterwards: `launchctl bootout`, the plist, the app and the stand-in deleted; `launchctl print gui/501/nz.omit.spike.daemon` answers `Could not find service`, `launchctl list` shows none, no process of either is running. No prompt was answered, so no permission entry was made for them.

What this build does about it: until `brain.app` exists, the holder is the nearest app above the recorder (the terminal, Rex for Robin), found by walking parent processes. Every word the panel and `brain meet` say names that holder ("Drag Rex into System Audio Recording"), and the panel drags that app's own icon and file. Under `brain.app` the holder is brain and nothing else changes.

## Done means

| # | |
|---|---|
| 1 | One app holds every brain permission, so a person grants each once, and `brain meet` run from any terminal needs nothing from the terminal. |
| 2 | Setup walks the permissions brain needs for the features the person turned on, one at a time, each with its pane open and the app's icon beside it to drag. |
| 3 | Each permission is shown as granted only when it was tested, never from the toggle alone. |
| 4 | Returning from System Settings re-checks by itself and the overlay says the result. |
| 5 | A call never starts with a missing permission unsaid, and never ends with a silent side unsaid. |
| 6 | No step needs a command, a path or a restart of anything by hand. |

## Rulings

1. **One holder: `brain.app`.** The menu bar spec's signed app is the single permission holder, and the recorder (`brain-meet`) ships inside its bundle (`Contents/Helpers`) and is started by it. Reason: a permission follows the responsible app, so a terminal run charges the terminal (today's two-list mess: Rex, Terminal, iTerm each asked, each forgotten). `brain meet` in a terminal asks the running app to record (the same channel the menu item "Record a call..." uses), so the terminal and the menu bar give the same result. Spike before build: a helper inside `brain.app` started by the app, and one started by the daemon through the app, are both charged to `brain.app`, and the grant survives `brain update` (the same Developer ID identity, as `install-meet.sh` says). If a bare daemon child cannot be charged to the app, the app starts the recorder itself and the daemon only asks it to.
2. **Permissions by feature, asked when the feature is turned on.** Microphone and System Audio Recording when the person turns on call recording. Accessibility and Screen Recording when the person turns on screen context (menu bar spec, call 2 of its "what it asks"). Nothing is asked at install. Reason: a prompt with no reason in front of it is refused; the one plain question per feature already exists (`feedback_brain_no_commands_for_users`), and the permission follows it.
3. **Full Disk Access is asked only for call notes.** It is a row in the table, asked when the person turns on call notes from iPhone recordings (`docs/omit/specs/2026-12-03-brain-iphone-calls.md`, Ruling 9), after one plain yes or no question, and for nothing else. This overrides the earlier ruling here, "Full Disk Access is not asked", made when no feature needed it. Robin, 3 Dec 2026, on reading his iPhone's Call Recordings through brain on the Mac: "ah nice yea let's do that", and he accepts Full Disk Access for brain for it. Reason: the biggest ask on the Mac exists only for the one feature that needs it, and the table takes it as one more row (Ruling 8). Its test opens `NoteStore.sqlite` in the Notes container and reads its first 16 bytes, the file's header and no note.
4. **The app is the one thing to drag.** The overlay shows `brain.app`'s icon and nothing else. Reason: the person is told one thing to do per pane.
5. **Detection is a test, not a read.**
   - Microphone: `AVCaptureDevice.authorizationStatus(for: .audio)`, which is honest (notDetermined, denied, authorized). `notDetermined` triggers `requestAccess` and the system dialog; `denied` opens the pane.
   - System Audio: no public status call exists. brain tests it: it plays a short system sound (`Glass.aiff`, the one `brain meet check` already plays) from a separate process (`afplay`; the tap excludes brain's own process, `SystemAudio.swift:19`, so the sound must come from another one) and runs a short tap, with the person's output as it is. A peak above 0.01, the floor `heard` uses (`Level.swift:23`), means granted. Before the tone, brain reads the output device's mute and volume; a muted or silent output reports "your sound is off, so brain cannot tell yet", not "denied". Reason: only the thing that fails, failing, is honest; a toggle can be on while the recorder is not charged to the app that holds it (Ruling 1's whole point). Not used: the private `TCCAccessPreflight` call some apps use for this; it is not public API and can vanish in a macOS update.
   - Screen Recording and Accessibility (later): `CGPreflightScreenCaptureAccess` and `AXIsProcessTrusted`, both public and honest.
6. **The overlay is a small panel docked to System Settings.** Opened by pane URL (`x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture`, `...Privacy_Microphone`, later `...Privacy_ScreenCapture`, `...Privacy_Accessibility`; the first two confirmed present on this Mac). It floats beside the Settings window, follows it as it moves (window position from `CGWindowListCopyWindowInfo`, which needs no permission for position and owner), and carries: the heading, one line, the draggable icon, and one status line. A drop on the Settings list is a drag of the app's file URL, the same as Finder; the "+" path ("Click + ... then drag") is Rex's second line and brain's too, only if the list has no row to drop on. Rex's flying "ghost" copy that shows where to drop is taken as a motion detail for the build, not a requirement.
7. **Re-checking: when the person comes back, and by a button.** The panel re-runs the test when System Settings stops being the active app (the person finished) and when the panel is clicked, no oftener than once every 5 seconds, since a test of system audio makes a sound. Microphone status is read every 2 seconds while the panel is open (silent). When a test passes the ring closes and the button becomes Done (Return), which opens the next permission's panel if any. Only a panel opened on a permission that already works closes itself, after 1.5 seconds. A muted output is watched and the test runs again by itself when it is turned up. The panel never closes on a guess.
8. **One list, in code.** The permissions are one table (permission, pane URL, public name, feature it serves, test), and the overlay, the call-time check, `brain status` and the menu bar's state all read it. Reason: a second hand list goes stale (`feedback_lists_maintain_themselves`); adding Full Disk Access later is one row.
9. **At call time, a missing permission is said before and during, never after.**
   - Before: starting a call (menu bar or `brain meet`) reads Microphone status and the last test stamp (the app's version and signature, and the date of the last passing system audio test). A missing microphone, a never-tested system audio, or a stamp from a different build or older than a week opens the overlay for that pane instead of starting, with the words "Brain needs ... to hear this call". A stale stamp re-runs the one second tone test rather than asking again if it passes.
   - During: if the them side stays at zero for 15 seconds, the call's panel says so in place ("brain cannot hear the other side. Fix it", one button opens the overlay) and the call keeps recording the mic. Reason: a muted call and a missing permission look the same, and 15 seconds is long enough for a quiet start and short enough to still save the call.
   - After: the meeting note records which side was never heard, in its header, and the audio kept is marked "you only". The person is told in the same words. A call never leaves a note that reads as if it had both sides.
   - `brain meet check` uses the same test and the same words, and no longer says "this terminal".
10. **Words, one line each.** Heading: "Let brain hear your calls". Steps: "Drag brain into System Audio Recording", "Then switch it on" (the microphone pane has only the second). Status: "Listening for a test tone", "No tone yet. Check brain is switched on and your sound is up, then Check again.", "Test tone heard". A muted output, read before the tone, says "Your sound is off. Turn it up and brain will check again." Reason: one thing to do per pane (`feedback_one_line_under_headings`).

## Goals, non-goals, anti-goals

**Goals:** a first call recorded with both sides, with no terminal and no hunting through System Settings; every future permission added as a table row.

**Non-goals:** Full Disk Access beyond call notes (Ruling 3); screen context's capture itself; a Windows or Linux flow; resetting or reading TCC; a pre-granted install through an MDM profile.

**Anti-goals:** a permission shown green from a toggle that the recorder does not honour; a silent side in a note; a command in any step a person sees; asking for a permission before the feature that needs it is on; the overlay covering the Settings list it is pointing at.

## The overlay

See `overlay-v3-five-states-2x.png` (stills sent to Robin; not committed). A 296 by 256 point dark panel with brain's ring as the one motif. The halo around the app icon is the status and is not a perfect circle: an open arc whose gap faces the Settings list, the way the icon is to travel. Five states: waiting (open arc), tone playing (a short bright arc sweeps the ring), not heard (the arc turns amber, the one accent, with a wider gap), heard (the ring closes solid), already on at open (the same closed ring, "Nothing to do. brain can already hear your calls." and Done; it closes itself after 1.5 seconds). The icon is 80 points with a lifted shadow and a grip of three dots, so it reads as the thing to drag. Two numbered steps ("Drag brain into System Audio Recording", "Then switch it on"), a status line that names what is waited for, and real 30 point buttons with their keys shown: Check again (Return, disabled while the tone plays), Not now (Esc), Done when heard. "Show brain in Finder" is the way in for a person who will not drag. The steps are instructions, not progress: brain cannot see the list, so a dragged-but-not-switched-on app and a missed drag look the same, and the not-heard line covers both. Success is one signal, the closed ring (the steps dim, no ticks, no success line). Contrast measured against the panel's #121212: key hints 6.65 on the panel and 8.0 on the light button, the Not now outline 5.76 (needs 3), the dimmed steps 3.6 at 0.4 and so shown at 0.55.

Motion (build detail): the icon lifts as the drag starts and a copy flies to the list row; the halo fills over 300 ms on success; reduced motion makes both a cut.

Meets the ten heuristics (desktop): status is the ring and the line, on the control (1); the words are the person's, not "TCC" (2); Esc and Not now exit, and the call starts anyway on the mic alone and says so (3); one panel for every permission (4); the pane is opened per permission so a drop cannot land on the wrong list (5); icon, steps and pane are visible together (6); Return and Esc are the fast path (7); one job on the panel (8); the not-heard line says what to check (9); the line is the help, at the point of need (10).

## Open questions

- Open question: none left from the spike (below). The Bluetooth question stays for the live check.
- Open question: should the test sound play when the output is a Bluetooth headset? Recommended: yes, the same test; the live check measures it on Robin's AirPods.

## Build slices

1. The permission table and the tests (Rust and Swift): status read, pane URLs, the tone test through a fake tap at the boundary (`Capture` is already a protocol, `Level.swift:17`, and so is `Terminal`, `Record.swift:8`, so tests inject them).
2. The overlay panel in `brain.app` for Microphone and System Audio, opened from the menu bar's "Record a call..." and from `brain meet`.
3. Call-time before, during and after (Ruling 9), with a regression test that a note records the side it never heard.
4. Screen Recording and Accessibility rows, with the menu bar spec's slice 1b.

## Design marks (cold sonnet marker, two rounds, 3 December)

Round 1 on the first still: 52.5 of 100, Rework. Round 2 on `overlay-v3-five-states-2x.png`: 67.5, gates pass, no Fail, Rework because C2 (hierarchy) and C3 (product specificity) are Weak. Over 60, so the direction stands. The rubric allows two rounds before raising it with Robin; it is raised. Taken from round 2 and already in the words above: name the destination, one short not-heard line. All of round 2's open points are now in the still (`overlay-v3-five-states-2x.png`): draggable tile, asymmetric halo, one success signal, amber not-heard, tone-playing and already-on states, contrast measured. Round 3 was not marked: the rubric allows two rounds before Robin's look.
