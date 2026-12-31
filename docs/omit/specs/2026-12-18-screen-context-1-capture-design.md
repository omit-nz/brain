# Screen context 1: capture on every OS, kept on the device

Status: designed, not built. 18 December 2026. Written against `origin/main` at `8e705d36` and checked against `d7186f09`, the screen port on `origin/menu-bar-1a-store` at `d554c302` (closed PR #47, "the port"), the menu bar spec (`docs/specs/2026-12-02-brain-menu-bar.md` on `origin/worktree-brain-menu-bar-spec`) and the hours spec (`docs/omit/specs/2026-12-07-brain-hours-design.md`). Part 2 (`2026-12-18-screen-context-2-decider-design.md`) decides on the device what a stretch becomes; this part builds what it reads from. Review 1 (`docs/omit/reviews/2026-12-18-screen-context-spec-review-1.md`) split the first draft in two.

## Open questions

The maintainer's calls, recommendation first; the spec is written as if each is taken. Each answer from the walk of 18 December is recorded on its question.

1. **Keys in the data protection keychain, with a provisioning profile.** `Brain.app` carries a Developer ID profile and `keychain-access-groups`, so the screen store's key and end-to-end sync's device key can be read by programs the team signs that carry a profile and claim brain's keychain group, by no other, after first unlock, never in iCloud. No other program of the team may claim that group (shown by a signing test on a signed bundle, 30 Dec). Costs one App ID and one profile in the developer portal. Alternative: the login keychain, no profile, no accessibility class. **Walked 18 Dec: taken.**
2. **The indicator is a helper process.** `brain-tray`, a second binary in the release, shows the tray; the daemon captures only while it holds its lock. The `brain` binary stays free of GUI libraries, which matters on headless Linux. Alternative: the menu bar spec's Swift app on macOS and nothing elsewhere. **Walked 18 Dec: taken, and the tray installs and starts with brain by default, not only after the screen yes, unless the person turns the icon off (section 5).** Roles for who may do what in which folder (for companies) go to their own spec.
3. **Windows and Linux start at login too.** A per-user Task Scheduler task on Windows and two `systemd --user` units on Linux, the tray's bound to the graphical session so it restarts after a crash (an XDG autostart entry does not; changed after the walk on a cold read), as launchd does on macOS. Without them a person on those OSes runs `brain daemon` by hand, which is a command. **Walked 18 Dec: taken, with "Start brain at login" in the tray to turn it off and an uninstall in the tray (section 6).**
4. **Wayland waits.** On a Wayland session capture stays off and `brain status` says so, until a Wayland desktop is in the real-screen check; X11 sessions, including XWayland apps on an X11 desktop, are covered. No CI runner or cloud session has a Wayland desktop to check against. Alternative: build the AT-SPI probe for Wayland now and check it on a desktop the maintainer runs. **Walked 18 Dec: the alternative, built now.** A headless GNOME Wayland session (`gnome-shell --headless` with a virtual monitor) runs in the Linux CI job and the cloud session, so it is checked there, not on a desktop the maintainer runs. The Linux probe is one base PR (AT-SPI, logind, session detection, the CI session) and then X11 and Wayland in two cloud sessions side by side. The shortcut stays X11 only this round; on Wayland "Mark this moment" is in the tray.

## Vision

- Serves 5 (local first): pixels and window text never reach a file brain writes; the store is encrypted under a key in the OS's key store.
- Serves 6 (consent first): off until one yes; each OS permission is asked after it.
- Serves 3 (no commands): one yes turns it on; the tray and the agent handle the rest; `brain screen` is for power users and tests.
- Serves 2: capture work runs on its own thread, and the tray in its own process.
- Bends 4 (make it work first): three OSes are built before one is polished, since the platform code is what can still change the design.

## Container check

Kept: the port's store, capture loop, gates, scrub and `Probe` trait (the port has the trait and a fake only; the macOS probe is new code from the port's source); the menu bar spec's menu, deletes, 90 day expiry, one capturer, read guard and canary; brain hours and its rules; `brain_platform::fs::Lock` (`crates/brain-platform/src/fs.rs:514-516`) for the indicator's liveness; `brain_platform::dialog` for the one window. Not kept: the menu bar spec's read guard (a hook refusing tool calls that name the screen folder), since the store is encrypted under a key in no file and a path match guards nothing a shell cannot rename around. `brain.db` is not the segment store: its migration copies and backups would keep segments a delete never reaches. New, each for a named gap: the app bundle (a bare binary cannot carry a profile or a stable identity for permissions), `brain-tray` (brain has no indicator anywhere), and a dialog and login start on Windows and Linux (`dialog.rs:47-49` and `service.rs:13` are macOS only). One new store, the keyed screen file in its own folder, where the port put segments; no store brain has may hold them (above).

## Done means

1. With screen context on, on macOS 14 or later, Windows 11 and Linux (X11, and Wayland on GNOME), every active minute becomes segments in the encrypted store, and any window text read (part 2) is held in memory only.
2. Nothing brain writes (store, logs, temp files, crash output) holds a pixel, window text or OCR text. The OS paging memory to disk is outside brain's control and said in the README's privacy section.
3. A gated window (section 3) is never read beyond its metadata.
4. Capture runs only while `brain-tray` holds its lock; the tray starts with brain and at every login after, unless the person turned the icon off.
5. "Mark this moment" and the shortcut record a mark in under a second; the daemon puts it on the stretch it falls in.
6. On macOS brain is one signed, notarised, stapled `Brain.app`; permissions and keychain items survive an update; an install of the last bare-binary release updates into it.
7. The real-screen check (section 7) passes on a Mac, a Windows machine and a Linux machine.

## Not goals

Deciding what a stretch becomes, entries and the search door (part 2). Reading window text or pixels: part 1 has no code that can (part 2 adds it). The shortcut on Wayland (the tray's "Mark this moment" covers it). OCR on Linux. Search over raw segments (menu bar call 5 stands). Calls from the tray.

## How it works

### 1. The app bundle (first; shared with end-to-end sync)

- `Brain.app/Contents/MacOS/brain` (the same binary, identifier `nz.omit.brain`), `Contents/MacOS/brain-tray`, the runtime library in `Contents/Frameworks/`, `embedded.provisionprofile`, `LSUIElement`. Minimum macOS 14 (window capture uses `SCScreenshotManager`).
- **The bridge release.** The installed updater checks `brain` and `lib/<runtime>` at the release folder's root (`crates/brain/src/update.rs:217-235`) and restarts the daemon from the root binary, so the first bundle release carries both layouts: the root copies for the old updater, the bundle for the new. The root binary, on its first start beside a `Brain.app`, points `~/.local/bin/brain` and the launch agent into the bundle and restarts from it, once. `brain.pkg` installs the bundle; the Claude Desktop extension keeps its own signed copy of the binary. The new updater checks the bundle with `codesign --verify --strict --deep` against the team requirement, and refuses a bundle with code inside it signed by anyone else. Every bundle release keeps the root copies as plain files: the installed updater takes the newest release when no newer patch exists, so a bare-binary install can skip the bridge, and its check refuses a release without them. The root `brain` is the same binary signed without the bundle's restricted entitlements (a bare binary carrying them is killed at launch, and without them it cannot read the data protection keychain); on every start beside a `Brain.app` it replaces itself with the bundle's binary (`execv`, same arguments). So every MCP door and hook a connect registered with the root path (`connect::installed`, `plugin/hooks.json`) keeps working and reads the keychain as the bundle, while everything written from the bundle release on names the bundle's binary. Dropping the root copies waits for an updater that steps through a bridge release.
- **The launch.** The spike (below) decides between the launch agent running the bundle's binary with `AssociatedBundleIdentifiers` and starting the bundle through LaunchServices (the port's last commit); the route that makes macOS charge `Brain.app` for Screen Recording wins.
- **Signing.** Inside out, hardened runtime, the entitlements, notarised, stapled. `sign-macos.sh` refuses a profile that expires within 180 days, since an expired profile stops the bundle from launching and with it the update that would replace it, and `brain status` says so from 30 days before an installed profile lapses.
- **Spike, on a Mac from a signed build, before the slice merges:** first grant charged to `Brain.app`; grants and the keychain item survive an update; the item reads with no prompt after an update and while locked; a program without a profile that claims brain's keychain group cannot read it (the identifier is not the boundary: a same-team program that claims the group with a profile can).
- **Price:** about 16 hours (layout 2, signing and verify 4, install and bridge update 5, launch 1, profile 2, spike 2). The maintainer makes the App ID and profile and adds it as a release secret.

### 2. What is captured

| What | When | Where | How long |
|---|---|---|---|
| Segment: app id and name, scrubbed title, host and path, start, end, private flag, mark | each 10 s sample, as the port | encrypted store | 90 days |
| Window text from the accessibility tree | each sample of a stretch past its first 30 s whose text hash changed, distinct lines appended up to 6,000 characters | memory | until part 2 has decided the stretch, at most 2 hours |
| Pixels of the focused window | when accessibility gives under 50 characters and no text field has focus, at most once a minute | memory | one OCR call |

A **stretch** is a run of segments on one window (same scrubbed title, or same host in a browser), closed after 2 minutes on other windows, on idle, pause or lock, or at 15 minutes. Text and pixels are read only while part 2's model is on; until then part 1 reads metadata alone, and a closed stretch's text, if any, is cleared at once. Hours move onto these segments in part 1 (walked 18 Dec, so the port's source can stop): inside the screen store's door, `brain-hours`' rules classify each closed segment into an hour span, a screen delete removes the unlocked hour spans in its span, and `hours_bridge` retires once brain's own capture is on. Blocks the rules leave undecided stay undecided until part 2's model fills them.

The store is the port's, without its text tables (the hours spec, section 1), with two columns added to `screen_segments`: `stretch_id` and `marked`. It is encrypted with SQLCipher. Main builds rusqlite with `bundled` and `functions` (`Cargo.toml:15`); this part switches `bundled` to `bundled-sqlcipher-vendored-openssl` and keeps `functions` and brings the port's `db::open_keyed` into `crates/brain-index/src/db.rs`, the one opener (`crates/brain-repo-rules/tests/source.rs:317-323`). A CI job slower by more than a third stops the slice for the maintainer.

### 3. What is never read

Applied before any text is read; each gates the whole window, which then keeps app and times only:

- pause, off, locked, idle, no tray, another capturer;
- secure input (macOS), or a password field anywhere in the window, focused or not, read again at the end of every sample (all OSes);
- a private window, or one whose privacy cannot be told; on Windows and Linux, until the probe spike finds a signal for a browser, its windows are gated;
- an uncatalogued app showing web content, and a browser whose address cannot be read;
- the never list; the catalogue's sensitive apps and sites (password managers, banks and payments, health, mail and webmail, personal chat), off unless turned on. The port's catalogue turns off only password, finance and system apps and a short list of one country's banks and health sites; here every sensitive kind is off by default, the site lists are by kind for any country, and each app has its id on each OS (macOS bundle id, Windows executable or app user model id, Linux desktop id or `WM_CLASS`). An app with no id on an OS is uncatalogued there, so web content in it is gated (line above). Every Chromium browser is read as Chrome is, and a browser whose address the probe cannot read is gated;
- a client the person said never to read (brain's client directory carries no no-ai mark since 8 December, so this is a `client` kind in the port's `never` table, holding a client id the directory names): by its domains in the address or its name or a contact in the title (an editor's or terminal's title carries its folder); a project word sign of the client's in the title gates too, as a whole, when it is two words or more, typed apart (one word may be an ordinary one, so it is left out); and while any client is on the list, a title with one sign that folds to a letter or digit and is not a plain one is gated, since it cannot be read for sure; where the OS names the window's file (`AXDocument` on macOS), a file under a folder marked private, under a folder whose floor shuts out any seat, or a note tagged no-ai gates the window too; and, once text is read, by the same names in the text, which clears the text before anything else sees it (the port's source applied this rule only when an agent read; here it runs first);
- a site the person marked private, or a folder they marked private named in the title;
- an unreadable directory, never list or catalogue, until it reads again;
- a window that changed while it was read: that sample is dropped.

The hours spec's model-stage filter (its section 5) was never built; this list is the one a model stage reads (part 2).

### 4. Each OS

All of it in `brain-platform`, one module per OS, behind the port's `Probe`.

| | macOS | Windows | Linux X11 | Wayland |
|---|---|---|---|---|
| Front app, title | `NSWorkspace`, Accessibility | `GetForegroundWindow`, UI Automation | EWMH `_NET_ACTIVE_WINDOW` | AT-SPI focus |
| Address, text | Accessibility; Chrome family by AppleScript | UI Automation | AT-SPI | AT-SPI |
| Password field | `AXSecureTextField`, secure input | `IsPassword` | AT-SPI password role | same |
| Idle, lock | `CGEventSource`, session lock | `GetLastInputInfo`, session lock | XScreenSaver idle, logind lock | logind |
| Pixels, OCR | ScreenCaptureKit, Vision | `Windows.Graphics.Capture`, `Windows.Media.Ocr` (none without an installed OCR language) | none | none |
| Key | data protection keychain | DPAPI | Secret Service | Secret Service (all through `brain_platform::secret`, end-to-end sync's Task 9) |
| Permission | Accessibility, Screen Recording (macOS 15 asks again from time to time; the tray says when it lapsed), Automation per Chrome-family browser | none | none | the desktop's accessibility switch |
| Login start | two launch agents, daemon and tray | two Task Scheduler tasks at logon | two `systemd --user` units, the tray's bound to the graphical session | none (question 4) |
| Out of backups | `NSURLIsExcludedFromBackupKey` | said in the README | said in the README | same |

- **UI Automation cost on Windows:** asking a Chromium or Electron window for its tree makes it build one; a sample must stay under 100 ms at p95 on a heavy window (the probe's live check), or such windows keep app and title only.
- **The key on Windows and Linux** keeps the store from other users and from an offline copy, not from the person's own programs: DPAPI and Secret Service answer any program of the same user. On macOS only programs the team signs with a profile and brain's keychain group read it, and only brain may claim that group. Said in `docs/limits.md`, pinned by a test that reads the key from a second program of the same user.
- **No Secret Service, no tray host, no accessibility bus:** capture stays off and `brain status` says why. Stock GNOME has no tray host; with the AppIndicator extension (Ubuntu ships it) it has one, and `brain-tray` asks D-Bus for one itself, since the tray crate stays silent without it. On Linux `brain-tray` uses the tray crate's StatusNotifierItem backend over D-Bus, so it needs no GTK; `brain` needs no GUI library at all.
- **Wayland** (question 4, walked 18 Dec): the front app and title come from the AT-SPI window whose state is active, idle from GNOME's `org.gnome.Mutter.IdleMonitor` (logind's idle hint elsewhere), lock from logind as on X11. A Wayland desktop with no accessibility bus or no idle signal keeps capture off and `brain status` says why.

### 5. The tray, the mark and the shortcut

- `brain-tray` is a binary crate with no platform code of its own: the tray and the shortcut live in `brain-platform` behind a `gui` feature that only `brain-tray` turns on, and releases build `brain` and `brain-tray` in separate cargo runs, so `brain` links no GUI library and the rule that platform code lives in one crate (`crates/brain-repo-rules/tests/source.rs:436`) holds. It holds `tray.lock` in the data folder (`brain_platform::fs::Lock`, freed by the OS when it dies). The daemon checks it before every sample; quitting or crashing the tray stops capture until it is back. It talks to the daemon only through `brain screen` commands, so every action has one implementation.
- **Starting it.** The tray installs and starts with brain: wherever the daemon's login item is registered, the tray's is registered beside it (section 4's table) and started at once, from the release that sets `READY` on. Screen context off, the menu holds the yes ("Turn on screen context...", `brain screen on`) and the tray's own controls. "Hide this icon" (`brain tray off`) removes the tray's item and quits it, and stops capture with it; opening brain again (`Brain.app` on macOS, the Start menu entry on Windows, the desktop entry on Linux, `brain tray on` for power users) brings it back. `brain screen off` leaves the tray running. A tray that crashed is started again by the item (launchd, Task Scheduler and systemd restart it).
- **Menu**, from the menu bar spec, each item one `brain screen` command:

```
Screen context is recording          (paused: "... is paused until 15:40", then Resume)
Mark this moment                     brain screen mark
Mark with tag                      > last five tags, one line each: brain screen mark --tag <word>
Pause for an hour                    brain screen pause --for 1h
Pause until tomorrow                 brain screen pause --until tomorrow
--
Delete last 15 minutes               brain screen forget --last 15m
Delete last hour                     brain screen forget --last 1h
Delete today                         brain screen forget --today
--
Don't record this app                brain screen never --front-app
Don't record this site               brain screen never --front-site     (browser in front only)
Not recorded                       > brain screen again --app|--site, one line each
--
Turn off screen context...           brain screen off (asks whether to delete it all)
--
Start brain at login              [x] brain start | brain stop
Hide this icon                       brain tray off
Uninstall brain...                   brain uninstall (one yes)
```
 The Swift app of the menu bar spec, `nz.omit.brain.menu`, is not built.
- **Mark this moment** and **the shortcut** (the `global-hotkey` crate; Control Option Command K on macOS, Control Alt Shift K elsewhere; a key another app holds is said once in the tray, and the menu item still works) record a mark: `brain screen mark` writes the time into the store at once, and the daemon puts it on the stretch that time falls in at its next sample or when the stretch closes, so only the daemon writes a stretch. "The person said this matters". Part 2 keeps a marked stretch. A mark on a gated window marks nothing. Every press is acknowledged on the icon alone (walked 18 Dec), no dialog, no sound: the icon swaps to a green tick for about a second and back when the mark is recorded, or to a cross when the window was gated or the mark failed; the shape carries the meaning, so it reads without colour. A window outline shrinking into the icon may come later; a screenshot thumbnail would read pixels and is not built. A tag (walked 18 Dec) is either picked at the time, from "Mark with tag" in the tray listing the last five tags (`brain screen mark --tag <word>`), or added later through the agent (`brain screen tag --last <word>`); no text box is built. Untagged marks are raised, never waited on: the `due` tool and the session brief carry one line, "2 marks today have no tag: ask what they were for", counts and times only, so the agent asks the person at the next chat. A tag is the person's own word, not screen metadata, and may reach a door.
- **Not in the tray:** the menu bar spec's "Client hours this week" is the `hours` agent tool, which exists; "Record a call..." stays `brain meet` in a terminal until its own spec.

### 6. Turning on, seeing, deleting

- **Turning on:** one window, "Let brain keep a private record of what is on your screen, on this computer only? You can pause or delete any of it from the tray." Windows and Linux get the window brain lacks today through `brain_platform::dialog`, as end-to-end sync's plan builds it (its Task 9b); whichever lands first builds it to that interface. With no way to ask, it stays off. Part 2 asks its own question before any text is read.
- **Deleting:** the tray's three deletes and `off --delete` remove segments and any waiting text in the span in one transaction, written by the command itself; the daemon's next write re-reads them inside its own transaction. `brain screen` commands as the menu bar spec: none prints a title, address or app name, `state` included (on, off or paused and until when, and counts); the tray names the front app and site from its own probe.
- **Not before the check:** `brain screen` stays hidden and `on` refuses until the real-screen check (section 7) passes on three machines.
- **Canary:** the menu bar spec's, for what part 1 holds: a made-up title, address and app name go through capture, and afterwards no MCP tool, hook or command, `brain screen state` included, shows them and no file under the data or temp folders holds them in plain text. Part 2 adds the text canary.
- **Never list writers:** `brain screen never` takes `--app`, `--site`, `--client <id>` (an id brain hours' directory names), `--folder <name>`, and `--front-app` and `--front-site`, which read what is in front at that moment and print nothing, so the tray never reads a window itself and macOS asks its permissions of brain alone; `again` takes the same. One `never` table in the store holds all four kinds. A client row keeps the client's names, domains and contacts as they were when it was written, so a client renamed or removed in the directory stays never read.
- **Older history** (menu bar calls 1 and 4): once, after the yes, the port's source's segments (metadata only, closed rows) are copied in, keyed by their source row id, so a rerun copies nothing. The source is never written; closed rows there are never edited, so a later change to the source has nothing to follow. Its client list is not copied: brain hours' directory is the one list.

- **Uninstall** (walked 18 Dec): "Uninstall brain..." in the tray, and `brain uninstall` for power users, asks one yes and then removes the program (`Brain.app`, the root copies, `~/.local/bin/brain`, the Windows install folder), both login items, and every MCP door, hook and plugin folder `connect` registered. It leaves the notes folder and brain's data folder (the screen store stays encrypted, its key kept, so a reinstall reads it). A step that fails is said and the rest still run.

### 7. The real-screen check

On a Mac, a Windows machine and a Linux machine, through the real install path, with made-up pages (a payment page, a password page, a private window). Counts only, each step asserting it was reached: turn on, segments rise; the password and private windows keep app and times only; mark a stretch, the mark is there; delete the last 15 minutes, the span is empty; quit the tray, segments stop, restart, they rise. Part 2's check adds the text canary. On Linux the check starts Xvfb, an AT-SPI bus, a tray host and a key store first, and runs twice: under Xvfb (X11) and under headless GNOME (Wayland).

## Slices

A. The bundle (section 1), with its spike. First.
1. The store: SQLCipher, `open_keyed`, the port's store without text tables, the one-door rule and canary.
2. Capture core: stretches, gates, marks, the fake probe; every OS in CI.
3. macOS probe and permissions; one capturer; older history.
4. Windows probe, dialog and login start.
5. Linux: a base (AT-SPI, logind, session detection, the CI session), dialog and login start; then the X11 and Wayland probes side by side.
6. `brain-tray`, the mark and the shortcut.
6b. Uninstall.
6c. Hours from these segments; the bridge retires.
7. The real-screen check.

3, 4, 5 and 6 run side by side once 2 is in; 3 needs A.
