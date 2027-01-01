# brain-platform

## Inputs

No other brain crate.

## Process

Folders, atomic and private file writes, moves that refuse links, archiving instead of deleting, a folder's file-system identity (`DirId`), the one system window, the clock, the Windows call SQLite makes through brain to start a killed writer's shared memory over (`shared_memory`), the private channels to the daemon (`ipc`: the inference endpoint and the control endpoint, each a `0600` socket, or on Windows a pipe only this user may open, whose random name is published in the data folder), the web host's listener (`web`: `127.0.0.1` alone, at a port the system picks), the browser opener (`browser`: a file in the default browser for `http`, never in the default app for `.html`), and what screen capture asks of the OS (the `Probe` trait with its fake, the catalogue of apps and sites by kind, the Windows probe, which asks UI Automation only whether a password box or web content is in the window, and on Linux the probe's base: the kind of session, the accessibility tree's roles and logind's lock; on an X11 desktop the active window's app, title and id (the app by the half of its `WM_CLASS` that is gated, else by its command's or program file's name where that one is gated, else by the half the catalogue knows, else none where the desktop id its process was started under is gated, since a child inherits it, else by its class) and the server's idle clock; on Wayland the window in front is the accessibility tree's active window, its app the desktop id its process was started under, and idle comes from GNOME's idle monitor or logind's hint, with no idle signal keeping capture off; on macOS the app in front and its window's title, file, web content and password fields come from the accessibility tree, a Chromium browser's address and incognito mode from AppleScript (an `osascript` killed with its process group at 2 s), and secure input, idle and the lock from the window server, with no probe at all until brain holds the Accessibility grant; no probe reads a window's text or pixels).

`throwaway::check` refuses a brain that a test or a live check started unless its home folder, `BRAIN_HOME`, data, config and client folders are all inside the system's temporary folder: `BRAIN_TEST_TEMP` names it, set by the harness that starts brain, and a brain under nextest without it is refused too. `main` asks it before it opens or writes anything, in a debug build only, and after `--home` on `mcp` and `hook` has set `BRAIN_HOME`, so that folder is looked at too.

Secrets (`secret`, behind the feature of that name) live in the system's own store: the login keychain on macOS, Credential Manager on Windows, where an item stays on this computer, and the Secret Service on Linux. With no store, or one that is locked, it refuses. Nothing found is believed only once the store is shown to take a write (macOS, Windows) or the keyring is seen unlocked (Linux). It never falls back to a file (a debug build asked with `BRAIN_TEST_SECRETS=1` does, for tests). On Windows every call takes its turn on one named mutex a user, with an end to the wait. On macOS `Team` items are in the data protection keychain, which answers only the signed app. `Service` settles everything a lookup goes by (service, account, Mac keychain, Linux hex). `Feed` is the form v0.14 wrote, and `Sync` (what `store`, `load` and `forget` use) is that same form; neither changes, so no update moves a key; `Team` is team sync's, under a resolved folder. A feed's items and team sync's are kept under separate services, and an item's name carries a hash of the data folder, so one `BRAIN_HOME` never reads another's.

The daemon's login item (`service`) asks for normal priority. An earlier one that says background is rewritten when the daemon starts, where `brain start` would be let, and macOS reads it at the next login or `brain start`; until then the daemon stays in the background.

`Launchctl::uninstall` unloads the login item and deletes it, unless it is another brain's. One launchd runs from another home's file is left running, and where that file is gone or launchd names none, unless the program it runs is the one this item names (with no program said either, the item is kept); and from a home that is not the account's own only the job of this very file is unloaded.

A line typed without being shown (`console::read_line_hidden`) puts the terminal back however the read ends; Ctrl-C ends it as an `Interrupted` error, not by stopping the process.

`service::daemons` names a brain's `brain daemon` processes, the one holding `daemon.lock` and any waiting, by who has that file open to write and says `daemon` in its command line (`lsof` and `ps`, macOS; either one failing is an error, never no daemon), and `service::end` sends one `SIGTERM` or `SIGKILL`.

`process::detach` starts a program with its standard streams on nothing, on Unix in a process group of its own, with the caller's environment less the variables named, and returns a thread that finishes when the program does. `process::runs_as_owner` says whether this process runs as a folder's owner, which `brain take-over` asks before it touches anything. `process::shell_word` quotes a word for the command a person is told to type on their system.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-platform`
