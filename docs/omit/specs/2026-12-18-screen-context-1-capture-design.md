# Screen context 1: capture on every OS, kept on the device

Status: designed, not built. 18 December 2026. Written against `origin/main` at `8e705d36`, the screen port on `origin/menu-bar-1a-store` at `d554c302` (closed PR #47, "the port"), the menu bar spec (`docs/specs/2026-12-02-brain-menu-bar.md` on `origin/worktree-brain-menu-bar-spec`) and the hours spec (`docs/omit/specs/2026-12-07-brain-hours-design.md`). Part 2 (`2026-12-18-screen-context-2-decider-design.md`) decides on the device what a stretch becomes; this part builds what it reads from. Review 1 (`docs/omit/reviews/2026-12-18-screen-context-spec-review-1.md`) split the first draft in two.

## Open questions

The maintainer's calls, recommendation first; the spec is written as if each is taken.

1. **Keys in the data protection keychain, with a provisioning profile.** `Brain.app` carries a Developer ID profile and `keychain-access-groups`, so the screen store's key and end-to-end sync's device key are readable by brain alone, after first unlock, never in iCloud. Costs one App ID and one profile in the developer portal. Alternative: the login keychain, no profile, no accessibility class.
2. **The indicator is a helper process.** `brain-tray`, a second binary in the release, shows the tray; the daemon captures only while it holds its lock. The `brain` binary stays free of GUI libraries, which matters on headless Linux. Alternative: the menu bar spec's Swift app on macOS and nothing elsewhere.
3. **Windows and Linux start at login too.** A per-user Task Scheduler task on Windows and a `systemd --user` unit plus an XDG autostart entry for the tray on Linux, as launchd does on macOS. Without them a person on those OSes runs `brain daemon` by hand, which is a command.

## Vision

- Serves 5 (local first): pixels and window text never reach a file brain writes; the store is encrypted under a key in the OS's key store.
- Serves 6 (consent first): off until one yes; each OS permission is asked after it.
- Serves 3 (no commands): one yes turns it on; the tray and the agent handle the rest; `brain screen` is for power users and tests.
- Serves 2: capture work runs on its own thread, and the tray in its own process.
- Bends 4 (make it work first): three OSes are built before one is polished, since the platform code is what can still change the design.

## Container check

Kept: the port's store, capture loop, gates, scrub and `Probe` trait (the port has the trait and a fake only; the macOS probe is new code from the port's source); the menu bar spec's menu, deletes, 90 day expiry, one capturer, read guard and canary; brain hours and its rules; `brain_platform::fs::Lock` (`crates/brain-platform/src/fs.rs:514-516`) for the indicator's liveness; `brain_platform::dialog` for the one window. New, each for a named gap: the app bundle (a bare binary cannot carry a profile or a stable identity for permissions), `brain-tray` (brain has no indicator anywhere), and a dialog and login start on Windows and Linux (`dialog.rs:47-49` and `service.rs:13` are macOS only). No new store: segments go where the port put them.

## Done means

1. With screen context on, on macOS 14 or later, Windows 11 and Linux on X11 (Wayland with accessibility on), every active minute becomes segments in the encrypted store, and any window text read (part 2) is held in memory only.
2. Nothing brain writes (store, logs, temp files, crash output) holds a pixel, window text or OCR text. The OS paging memory to disk is outside brain's control and said in `docs/limits.md`.
3. A gated window (section 3) is never read beyond its metadata.
4. Capture runs only while `brain-tray` holds its lock.
5. "Mark this moment" and the shortcut record a mark on the current stretch in under a second.
6. On macOS brain is one signed, notarised, stapled `Brain.app`; permissions and keychain items survive an update; an install of the last bare-binary release updates into it.
7. The real-screen check (section 7) passes on a Mac, a Windows machine and a Linux machine.

## Not goals

Deciding what a stretch becomes, entries and the search door (part 2). OCR on Linux, pixels on Wayland. Search over raw segments (menu bar call 5 stands). Calls from the tray.

## How it works

### 1. The app bundle (first; shared with end-to-end sync)

- `Brain.app/Contents/MacOS/brain` (the same binary, identifier `nz.omit.brain`), `Contents/MacOS/brain-tray`, the runtime library in `Contents/Frameworks/`, `embedded.provisionprofile`, `LSUIElement`. Minimum macOS 14 (window capture uses `SCScreenshotManager`).
- **The bridge release.** The installed updater checks `brain` and `lib/<runtime>` at the release folder's root (`crates/brain/src/update.rs:217-235`) and restarts the daemon from the root binary, so the first bundle release carries both layouts: the root copies for the old updater, the bundle for the new. The root binary, on its first start beside a `Brain.app`, points `~/.local/bin/brain` and the launch agent into the bundle and restarts from it, once. `brain.pkg` installs the bundle; the Claude Desktop extension keeps its own signed copy of the binary. The new updater checks the bundle with `codesign --verify --strict --deep` against the team requirement, and a later release drops the root copies. `~/.local/bin/brain` links into the bundle.
- **The launch.** The spike (below) decides between the launch agent running the bundle's binary with `AssociatedBundleIdentifiers` and starting the bundle through LaunchServices (the port's last commit); the route that makes macOS charge `Brain.app` for Screen Recording wins.
- **Signing.** Inside out, hardened runtime, the entitlements, notarised, stapled. `sign-macos.sh` refuses a profile that expires within 180 days, since an expired profile stops the bundle from launching and with it the update that would replace it, and `brain status` says so from 30 days before an installed profile lapses.
- **Spike, on a Mac from a signed build, before the slice merges:** first grant charged to `Brain.app`; grants and the keychain item survive an update; the item reads with no prompt after an update and while locked; a program signed by the same team but another identifier cannot read it.
- **Price:** about 16 hours (layout 2, signing and verify 4, install and bridge update 5, launch 1, profile 2, spike 2). The maintainer makes the App ID and profile and adds it as a release secret.

### 2. What is captured

| What | When | Where | How long |
|---|---|---|---|
| Segment: app id and name, scrubbed title, host and path, start, end, private flag, mark | each 10 s sample, as the port | encrypted store | 90 days |
| Window text from the accessibility tree | each sample of a stretch past its first 30 s whose text hash changed, distinct lines appended up to 6,000 characters | memory | until part 2 has decided the stretch, at most 2 hours |
| Pixels of the focused window | when accessibility gives under 50 characters and no text field has focus, at most once a minute | memory | one OCR call |

A **stretch** is a run of segments on one window (same scrubbed title, or same host in a browser), closed after 2 minutes on other windows, on idle, pause or lock, or at 15 minutes. Text and pixels are read only while part 2's model is on; until then part 1 reads metadata alone, and a closed stretch's text, if any, is cleared at once. Hours place stretches with their rules, as the hours spec.

The store is the port's, without its text tables (the hours spec, section 1), with two columns added to `screen_segments`: `stretch_id` and `marked`. It is encrypted with SQLCipher. Main builds rusqlite with `bundled` and `functions` (`Cargo.toml:15`); this part switches `bundled` to `bundled-sqlcipher-vendored-openssl` and keeps `functions` and brings the port's `db::open_keyed` into `crates/brain-index/src/db.rs`, the one opener (`crates/brain-repo-rules/tests/source.rs:317-323`). A CI job slower by more than a third stops the slice for the maintainer.

### 3. What is never read

Applied before any text is read; each gates the whole window, which then keeps app and times only:

- pause, off, locked, idle, no tray, another capturer;
- secure input (macOS) or a focused password field (all OSes);
- a private window, or one whose privacy cannot be told; on Windows and Linux, until the probe spike finds a signal for a browser, its windows are gated;
- an uncatalogued app showing web content, and a browser whose address cannot be read;
- the never list; the catalogue's sensitive apps and sites (password managers, banks and payments, health, mail and webmail, personal chat), off unless turned on;
- a client the person said never to read (brain's client directory carries no no-ai mark since 8 December, so this is a `client` kind in the port's `never` table, holding a client id the directory names): by its domains in the address or its name or a contact in the title (an editor's or terminal's title carries its folder; no OS gives brain a window's folder otherwise); and, once text is read, by the same names in the text, which clears the text before anything else sees it (the port's source applied this rule only when an agent read; here it runs first);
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
| Login start | launchd | Task Scheduler at logon | `systemd --user`, XDG autostart for the tray | same |
| Out of backups | `NSURLIsExcludedFromBackupKey` | said in the README | said in the README | same |

- **The key on Windows and Linux** keeps the store from other users and from an offline copy, not from the person's own programs: DPAPI and Secret Service answer any program of the same user. On macOS only brain reads it. Said in `docs/limits.md`.
- **No Secret Service, no tray host, no accessibility bus:** capture stays off and `brain status` says why. Stock GNOME has no tray host; with the AppIndicator extension (Ubuntu ships it) it has one. `brain-tray` needs GTK 3 and libayatana-appindicator on Linux; `brain` needs neither.
- **Wayland browsers** expose their address only with accessibility on; until the probe spike shows a browser's address and private state there, its windows are gated.

### 5. The tray, the mark and the shortcut

- `brain-tray` is a binary crate with no platform code of its own: the tray and the shortcut live in `brain-platform` behind a `gui` feature that only `brain-tray` turns on, and releases build `brain` and `brain-tray` in separate cargo runs, so `brain` links no GUI library and the rule that platform code lives in one crate (`crates/brain-repo-rules/tests/source.rs:436`) holds. It holds `tray.lock` in the data folder (`brain_platform::fs::Lock`, freed by the OS when it dies). The daemon checks it before every sample; quitting or crashing the tray stops capture until it is back. It talks to the daemon only through `brain screen` commands, so every action has one implementation.
- **Menu:** the menu bar spec's ("The menu bar item"): state line, pause for an hour, until tomorrow, resume, the three deletes, "Don't record" and "Not recorded", "Turn off screen context...", plus **Mark this moment**. The Swift app of the menu bar spec, `nz.omit.brain.menu`, is not built.
- **Mark this moment** and **the shortcut** (the `global-hotkey` crate; Control Option Command K on macOS, Control Alt Shift K elsewhere; none on Wayland, where the tray item is the way) set the current stretch's mark: "the person said this matters". Part 2 keeps a marked stretch. A mark on a gated window marks nothing, and the icon shows that once. A tag is added later by asking the agent, so no text box is needed.
- **Not in the tray:** the menu bar spec's "Client hours this week" is the `hours` agent tool, which exists; "Record a call..." stays `brain meet` in a terminal until its own spec.

### 6. Turning on, seeing, deleting

- **Turning on:** one window, "Let brain keep a private record of what is on your screen, on this computer only? You can pause or delete any of it from the tray." Windows and Linux get the window brain lacks today through `brain_platform::dialog`, as end-to-end sync's plan builds it (its Task 9b); whichever lands first builds it to that interface. With no way to ask, it stays off. Part 2 asks its own question before any text is read.
- **Deleting:** the tray's three deletes and `off --delete` remove segments and any waiting text in the span in one transaction. `brain screen` commands as the menu bar spec, none printing screen text.
- **Read guard and canary:** the menu bar spec's, unchanged; the canary also scans every file under the data and temp folders for a window text and an OCR canary after a run.

### 7. The real-screen check

On a Mac, a Windows machine and a Linux machine, through the real install path, with made-up pages (a payment page, a password page, a private window). Counts only, each step asserting it was reached: turn on, segments rise; the password and private windows keep app and times only; mark a stretch, the mark is there; delete the last 15 minutes, the span is empty; quit the tray, segments stop, restart, they rise. Part 2's check adds the text canary. On Linux the check starts Xvfb, an AT-SPI bus, a tray host and a key store first.

## Slices

A. The bundle (section 1), with its spike. First.
1. The store: SQLCipher, `open_keyed`, the port's store without text tables, the one-door rule and canary.
2. Capture core: stretches, gates, text in memory, the fake probe; every OS in CI.
3. macOS probe and permissions; one capturer; moving older history (menu bar calls 1 and 4).
4. Windows probe, dialog and login start.
5. Linux probe, dialog and login start.
6. `brain-tray`, the mark and the shortcut.
7. The real-screen check.

3, 4, 5 and 6 run side by side once 2 is in; 3 needs A.
