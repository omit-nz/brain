# brain-platform

## Inputs

No other brain crate.

## Process

Folders, atomic and private file writes, moves that refuse links, archiving instead of deleting, a folder's file-system identity (`DirId`), the one system window, the clock, the Windows call SQLite makes through brain to start a killed writer's shared memory over (`shared_memory`), and what screen capture asks of the OS (the `Probe` trait with its fake, the catalogue of apps and sites by kind, the Windows probe, which asks UI Automation only whether a password box or web content is in the window, and on Linux the probe's base: the kind of session, the accessibility tree's roles and logind's lock; on Wayland the window in front is the accessibility tree's active window, its app the desktop id its process was started under, and idle comes from GNOME's idle monitor or logind's hint, with no idle signal keeping capture off; on macOS the app in front and its window's title, file, web content and password fields come from the accessibility tree, a Chromium browser's address and incognito mode from AppleScript (an `osascript` killed with its process group at 2 s), and secure input, idle and the lock from the window server, with no probe at all until brain holds the Accessibility grant; no probe reads a window's text or pixels).

Secrets (`secret`, behind the feature of that name) live in the system's own store: the login keychain on macOS, Credential Manager on Windows, where an item stays on this computer, and the Secret Service on Linux. With no store it refuses; it never falls back to a file. A feed's items and team sync's are kept under separate services, and an item's name carries a hash of the data folder, so one `BRAIN_HOME` never reads another's.

A window (`dialog`) is `osascript` on macOS. `ask` is a yes or no, on macOS alone. `typed` also shows a code to read out, offers a value to copy and takes a typed line, on a Windows desktop (PowerShell) and a Linux desktop (`zenity`) too, and at a terminal where Windows or Linux has no screen. A window of words reads them on standard input, never from a file or an argument, and a button label is a fixed word of brain's, the one word that may be an argument. A window's program is named by its full path, never by the environment: `zenity` from the system's program folders, PowerShell from the folder Windows names. A code to read out has no default button on macOS and Windows; `zenity` has no window without one, so there Return is Not now. At a terminal it is done only by `y`, `yes` or the label. A no, a close and a give-up are no answer; a window that could not open or a script that failed is an error. The terminal prompt refuses unless standard input and output are both a terminal, so a call whose input and output are pipes can neither show nor take a code.

`secret::machine_hash` is a hash of this computer's hardware id, to tell a seed copied from another computer. It is written for macOS alone.

A line typed without being shown (`console::read_line_hidden`) puts the terminal back however the read ends; Ctrl-C ends it as an `Interrupted` error, not by stopping the process.

`process::detach` starts a program with its standard streams on nothing, on Unix in a process group of its own.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-platform`
