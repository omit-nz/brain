# brain-platform

## Inputs

No other brain crate.

## Process

Its rules are its line in ARCHITECTURE.md, with the whole of what it holds here:

Folders, atomic and private file writes, moves that refuse links, archiving instead of deleting, a folder's file-system identity (`DirId`), the one system window, the clock, and what screen capture asks of the OS (the `Probe` trait with its fake, the catalogue of apps and sites by kind, the Windows probe, which asks UI Automation only whether a password box or web content is in the window, and on Linux the probe's base: the kind of session, the accessibility tree's roles and logind's lock; on Wayland the window in front is the accessibility tree's active window, its app the desktop id its process was started under, and idle comes from GNOME's idle monitor or logind's hint, with no idle signal keeping capture off; no probe reads a window's text or pixels). Platform-specific code lives here and nowhere else.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-platform`
