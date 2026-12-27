# What works today

Everything the latest release does, in full.

brain keeps a folder of your Markdown notes searchable on your own computer, and gives your AI tool the same search, so it answers from what you have written down. A Rust daemon and command line with a local MCP server. Apache-2.0. Built by [omit](https://omit.nz).

- Search over your notes on your own computer, by words, meaning and links. When no note answers a question it says so, and names the closest few apart, as notes that may not answer it. For three words or fewer it also lists notes holding every one of them, common words such as "the" aside. It says when each note it finds was written, marks one that another note corrects or supersedes, orders by date when you ask for the latest decision, says for a copy whose source it has recorded whether that file has changed since, and keeps the questions nothing answered (`brain gaps`).
- Claude Code and Claude Desktop search your notes, capture new ones into an inbox, correct a note and list what is due for review.
- A background daemon indexes a note soon after you save it (macOS; on Linux you run `brain daemon` yourself).
- Rooms, so AI sessions on one computer can leave each other messages, hear a room live, and have a post for a session reach the room it reads; an ask that session was never shown is raised (`brain slips`) ([rooms.md](rooms.md)).
- A work graph: what is owed, who owns it, what it waits on and when it moved ([work.md](work.md)).
- Follow-up posts on blocked work, held until their time, which you can list and take back ([work.md](work.md)).
- Your own Zernio account, read only: after `brain feed zernio connect`, `brain feed zernio pull` writes a week of your Instagram and YouTube posts and their numbers as a note ([commands.md](commands.md)).
- Sharing: nothing is shared until you choose one folder, which a window asks you to confirm (macOS only at first); `search_company` finds only what is in it. Nothing is sent to anyone yet.
- What a search missed or showed wrong, reported by a session or by you (`brain misses`).
- Your clients, and a week's hours per client (`brain clients`, `brain hours`). Hours turn on only on macOS for now, and are counted from the file an earlier app on this computer kept, once you name it as `[hours] old_capture` in `config.toml`: brain records no time itself yet. Your AI can put any stretch of time on a client, or take it out of the count.
- A Claude Code plugin: a session starts with the notes due for review and the memory indexes you name. What brain reads and decides at each hook is kept on your computer ([docs/traces.md](traces.md) says what, and when it is dropped); the check of a written note keeps nothing.
- Note guards: when Claude Code writes a note, brain says what the write put wrong and offers the fix. It never stops a save. This needs the plugin, which `brain connect claude-code` installs.
- Your past Claude Code sessions, read into a store of their own and searched after your notes ([sessions.md](sessions.md)).
- Copies of Claude Code's auto-memory that follow their sources (`brain memory follow`), and, once you say yes, memory indexes kept short enough to load ([memory.md](memory.md)).
- Import of a learning-loop vault.
- `brain setup`, and `/brain:setup` in Claude Code: your notes folder, the index and the settings in one step.
- A list of your recorded meetings (`brain meetings`) and, on macOS, opening one. Recording takes the meet extension, built from a checkout (macOS 26 on Apple silicon; [commands.md](commands.md)).
- A daily count of brain's own use, sent to omit unless you turn it off ([usage.md](usage.md)).
- Signed releases and updates.

brain is pre-1.0 and early. A Mac with Apple silicon is the platform it is used on. Linux and Windows builds are published and tested in CI; connecting an AI tool is not supported on Windows yet.
