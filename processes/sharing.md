Nothing is shared until a folder is chosen.
Every shared reader judges a note by `Sharing::effective` over the folder in the record, so a choice holds at once with no pass.
`brain share` and the `share` tool only leave a request in `requests/`, and only while the daemon holds `daemon.lock` (any writer holds `writer.lock`); the daemon takes it, gives it a pass of its own so the count is current, and asks on a thread of its own, so passes go on behind the window.
Only a yes writes the folder, and not when sharing was turned off since the ask (a count, never a clock).
A window left unanswered when a daemon stops is said by the next one and its answer is read by nothing.
The window is macOS only; Linux and Windows say so.
A notice a change owes the person (what stopped being shared at the update, a folder that moved, a pass that cannot tell which folder is the vault, which the daemon raises on each failed pass and takes back at the first that goes through) is kept in the record and said once at each door, `brain status` and a session's start.
