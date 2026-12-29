# brain-platform

## Inputs

No other brain crate.

## Process

Folders, atomic and private file writes, moves that refuse links, archiving instead of deleting, a folder's file-system identity (`DirId`), the one system window, the clock, the Windows call SQLite makes through brain to start a killed writer's shared memory over (`shared_memory`), and what screen capture asks of the OS (the `Probe` trait with its fake, the catalogue of apps and sites by kind, the Windows probe, which asks UI Automation only whether a password box or web content is in the window, and on Linux the probe's base: the kind of session, the accessibility tree's roles and logind's lock; on Wayland the window in front is the accessibility tree's active window, its app the desktop id its process was started under, and idle comes from GNOME's idle monitor or logind's hint, with no idle signal keeping capture off; on macOS the app in front and its window's title, file, web content and password fields come from the accessibility tree, a Chromium browser's address and incognito mode from AppleScript (an `osascript` killed with its process group at 2 s), and secure input, idle and the lock from the window server, with no probe at all until brain holds the Accessibility grant; no probe reads a window's text or pixels).

Secrets (`secret`, behind the feature of that name) live in the system's own store: the login keychain on macOS, Credential Manager on Windows, where an item stays on this computer, and the Secret Service on Linux. With no store, or one that is locked, it refuses, and nothing found is believed only once the store is shown to take a write. It never falls back to a file (a debug build asked with `BRAIN_TEST_SECRETS=1` does, for tests). On macOS team sync's items are in the data protection keychain, which answers only the signed app. A feed's key kept under the account v0.14.1 used is moved on first read, and the old one is removed only once the new one reads back. A feed's items and team sync's are kept under separate services, and an item's name carries a hash of the data folder, so one `BRAIN_HOME` never reads another's.

A line typed without being shown (`console::read_line_hidden`) puts the terminal back however the read ends; Ctrl-C ends it as an `Interrupted` error, not by stopping the process.

`process::detach` starts a program with its standard streams on nothing, on Unix in a process group of its own. `process::shell_word` quotes a word for the command a person is told to type on their system.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-platform`
