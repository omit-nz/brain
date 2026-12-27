# brain-platform

## Inputs

No other brain crate.

## Process

Folders, atomic and private file writes, moves that refuse links, archiving instead of deleting, a folder's file-system identity (`DirId`), the one system window, the clock, the Windows call SQLite makes through brain to start a killed writer's shared memory over (`shared_memory`), and what screen capture asks of the OS (the `Probe` trait with its fake, the catalogue of apps and sites by kind, the Windows probe, which asks UI Automation only whether a password box or web content is in the window, and on Linux the probe's base: the kind of session, the accessibility tree's roles and logind's lock; on Wayland the window in front is the accessibility tree's active window, its app the desktop id its process was started under, and idle comes from GNOME's idle monitor or logind's hint, with no idle signal keeping capture off; on macOS the app in front and its window's title, file, web content and password fields come from the accessibility tree, a Chromium browser's address and incognito mode from AppleScript (an `osascript` killed with its process group at 2 s), and secure input, idle and the lock from the window server, with no probe at all until brain holds the Accessibility grant; no probe reads a window's text or pixels).

Secrets (`secret`, behind the feature of that name) live in the system's own store: the login keychain on macOS, Credential Manager on Windows, where an item stays on this computer, and the Secret Service on Linux. With no store it refuses; it never falls back to a file. A feed's items and team sync's are kept under separate services, and an item's name carries a hash of the data folder, so one `BRAIN_HOME` never reads another's.

A line typed without being shown (`console::read_line_hidden`) puts the terminal back however the read ends; Ctrl-C ends it as an `Interrupted` error, not by stopping the process.

`process::detach` starts a program with its standard streams on nothing, on Unix in a process group of its own.

The daemon's login item (`service`) has the tray as a second item of the same kind. Each item's definition is a file under the person's home, which says whose it is, so a scratch brain leaves theirs alone; `brain stop` disables the item and keeps the file, so it stays theirs while stopped. Where Linux has no user bus, nothing is written or started. The tests run against a stub named by `BRAIN_LAUNCHCTL` or `BRAIN_SYSTEMCTL`, each system's on its own CI job; the second is read in debug builds only.

The daemon's own update does swap the folder it runs from on Windows too: the updater renames the running `brain.exe` aside first, and the ONNX Runtime it has loaded does not block the move.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-platform`
