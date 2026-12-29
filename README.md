# brain, by omit

You want Claude to already know your business.

## Today, every chat starts from zero

So you explain your business again, every time.

Your prices are in your head, your clients in old chats, last month's decision in a document somewhere. Claude sees none of it, so you type it out again, or you skip it and Claude guesses.

## brain closes that gap

Write it down once. Claude is told to look there before it answers.

Ask what you charge, and Claude searches your notes first.

## How it works

Your notes, in a folder on your own computer.

1. One fact, one note: a price, a client, a decision.
2. brain keeps the folder searchable.
3. Claude is told to search it before it answers or writes about your work.
4. When a chat settles something worth keeping, Claude offers to save it. Nothing is saved without your yes.

When no note answers a question, brain says so.

## What it costs

Nothing. brain is free and open source.

## Start

Three steps. You need a Mac with Apple silicon.

1. Download `brain.pkg` from the [releases page](https://github.com/omit-nz/brain/releases) and open it. macOS names the signer as Robin Lange (team 5BCNYRT23U), the Apple developer account omit releases under.
2. Connect Claude. Today that is one line typed in a terminal.
   - Claude Code: `~/.local/bin/brain connect claude-code`, then start a new session.
   - Antigravity: from the next release, `~/.local/bin/brain connect antigravity`, then start a new conversation.
   - Claude Desktop: `~/.local/bin/brain setup`, then open `brain-<version>.mcpb` from the same releases page.
3. In Claude Code, Claude asks in that new session whether to set brain up, and what it may read. Say yes.

brain then makes you a fresh notes folder. It will work with the notes you already keep; that is planned, not built.

brain is pre-1.0 and early. Things still change between releases. [docs/install.md](docs/install.md) has the detail.

## What stays on your computer

Your notes, the search and the index.

- Your notes are plain files in a folder you own. The search runs on your computer.
- brain hands Claude what its tools and hooks return: notes a search or the due list finds, past sessions, room posts, the memory indexes you name, and your clients and hours. An AI that can read files can also open your notes folder itself.
- omit looks at usage, never at notes. brain sends one report a day of counts of its own use, and never note text, titles, questions or paths. [docs/usage.md](docs/usage.md) lists every field and how to stop it. Sending is on by default.
- From the next release, `brain feed zernio connect` and `brain feed zernio pull` send your Zernio key and read requests to Zernio, only when you run them. Nothing else in brain starts a pull.
- brain downloads the model that runs its search from Hugging Face on first use, and checks GitHub for updates.
- From the next release, brain asks Microsoft's ONNX Runtime, which runs its search models, not to report; on Windows this is a request: a start event may still be logged, and Windows tracing can switch the reporting back on, which Windows may then send under its own settings.

## What works today

- Claude Code and Claude Desktop search your notes, capture new ones into an inbox, correct a note and list what is due for review.
- Search runs by words, meaning and links, and says when each note was written.
- A note becomes searchable on its own soon after you save it.
- The installer is signed, and notarised by Apple. [docs/install.md](docs/install.md) says how to check.
- The limits we have found are written down, each tied by name to a test: [docs/limits.md](docs/limits.md).

## The rest

- [Install and connect](docs/install.md): each platform, Claude Code and Claude Desktop.
- [What works today, in full](docs/features.md)
- [Commands](docs/commands.md): for power users and scripts.
- [Auto-memory](docs/memory.md): copies of Claude Code's memory that follow their sources.
- [Past sessions](docs/sessions.md): what brain reads of your earlier Claude Code sessions.
- [Rooms](docs/rooms.md): messages between your Claude sessions on one computer. A post for a session reaches the room it reads, and an ask it was never shown is raised and listed by `brain slips` (from the next release, `brain unread-asks`).
- [Limits](docs/limits.md): what brain does not handle yet.
- [What omit sees](docs/usage.md): every field of the daily count.
- [What brain records about its own work](docs/traces.md), and when it is dropped.
- [Releases](docs/release.md) and [security](SECURITY.md): what is trusted, and when.
- [Vision](VISION.md): what brain is for, and the test each feature has to pass.

## Planned, not built

None of it exists yet, and the plans can change: [docs/planned.md](docs/planned.md).

- Screen context, and your privacy. What was on screen would be kept as each window's app, scrubbed title and address and times, never its text or pixels, in one file encrypted under a key in your system's secret store, for 90 days. A delete takes the span whole and reaches the bytes in the file, not only the rows. On a Mac the screen folder is kept out of Time Machine, but a local snapshot macOS already took keeps the encrypted file until the snapshot expires; on Windows and Linux a backup tool may copy the encrypted file. A delete does not reach those copies.

Built by [omit](https://omit.nz).
