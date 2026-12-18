# Screen context specs, review 3: a cold security read, folded

A cold security, privacy and architecture read of both specs at `f068bbfc`, taken outside the repo (another model, verdict HOLD: 5 critical, 6 high, 3 medium, 1 low). Folded after the maintainer's walk of 18 December; where the walk had already ruled, the ruling stands and is named.

| Finding | Disposition |
|---|---|
| C1 floors and no-ai bypassed through `<seen>` | Walk ruling: entries reach commercial and owner seats only, through the model filter (part 2 question 1). Added in part 1: where the OS names a window's file, a file under a private or floored folder or a note tagged no-ai gates the window (section 3; plan T6a stage 3). |
| C2 prompt injection into the decider, `</seen>` breakout | Part 2: the situation sits in a fixed frame naming it as seen text; entries escaped as `<session>` blocks are; 12 injection fixtures, a model steered on more than 1 in 12 is not a default. |
| C3 permanent entries, labels from privacy deletes | Part 2: labels only from what the person does to one entry; span deletes and untouched entries are no label; provenance (how read, keep probability) on each entry, shown as seen, never as stated; question 6 asks whether entries expire. |
| C4 the port's catalogue leaves mail and chat on; one country's banks; macOS ids only; browsers; overlays | Part 1 section 3 and plan T6a: every sensitive kind off by default, sites by kind, ids per OS, every Chromium browser, a password field anywhere gates and is read again at the end of a sample. Overlays and frames: part 2's, which reads text and pixels. |
| C5 the root copy cannot read the data protection keychain | Part 1 section 1 and T1c: the root copy carries no restricted entitlement and replaces itself with the bundle's binary on every start. |
| H1 plaintext in memory, core dumps, the runtime's token | Part 2: core dumps off for the daemon too, waiting text capped at 2 MB in buffers zeroed on drop, an owner-only socket where the build has one, else a key through the environment. |
| H2 transcripts launder `<seen>` into `brain.db`; locked hour spans; backups off macOS | Part 2: session import drops `<seen>` blocks and `screen` tool results, with a test. Locked spans are hours the person confirmed and hold no screen text (plan T13 keeps them). Backups: the store is encrypted; Windows and Linux said in the README as before. |
| H3 the `screen` tool lists a day and deletes silently; `state` contradiction | Part 2: at most 20 entries for a question, a delete only after a yes in a window. Part 1: the canary line no longer excepts `state`. |
| H4 memory, heat, forced runs, the decision endpoint | Part 2: unload on memory pressure, serious heat or low power; no forced run during input; one P(yes) path for every model. Slice 0 picks the model (walk ruling). |
| H5 two TCC principals, AppleScript hangs, UI Automation lag, the Linux tray's restart | Part 1: the tray's "Don't record this app/site" runs a command that reads the front window, so only brain asks for permissions; a hung AppleScript is killed at 2 s; a 100 ms bound on Windows samples; the Linux tray is a systemd user unit that restarts. The yellow capture border is part 2's (pixels). |
| H6 setup integration, always ask | Walk ruling: the tray installs and starts with brain; the screen yes is its own window. Not changed. |
| M1 the consent sentence promises too much | Part 2: the sentence states what the gates and the drop question do. |
| M2 orphaned client rows; uninstall keeps the store | Part 1: a client row keeps its names and domains. Uninstall keeping the data folder is a walk ruling. |
| M3 `due` and entries; no threshold fallback; provenance | Part 2: `due` never lists kind `history`; with no separating threshold keeping stays off; provenance stored. |
| L1 the macOS window writes its words to a temporary file | Plan T2b: words on standard input on all three OSes. |
