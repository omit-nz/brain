# A scoped reader: a session that reads part of brain and posts only to its own room

Status: designed, not built. 6 December 2026. Written against `origin/main` at `f320ca9`. One cold review, folded. One fold from the first reader's side: a grant by room name pattern (Ruling 2).

## Questions for the person

Each has a recommended answer, and the design below assumes it.

1. **Open question: is the first version a guard or a wall?** brain can narrow every door it owns. It cannot stop a session that has a shell from opening the notes folder itself, because the notes are plain files and the session runs as the same user. Recommended: ship brain's half first and say plainly that it guards against a session reaching too far through brain, and that it becomes a wall only when the seat's own sandbox also refuses the notes folder, brain's data folder and its own server entry (the section "What holds, and what does not" lists the three). The other answer is that no reader is set up until its sandbox is proven, which delays the first reader.
2. **Open question: what does `no-ai` mean for a reader?** brain knows no list of companies. The only mark it can read is the `no-ai` tag on a note, and the rule that reads it is planned in the knowledge service work and not yet in the code. Recommended: a reader never sees a note tagged `no-ai`, by that one rule, and nothing is built to recognise a company. Keeping a company's material out is then done by tagging its notes or by not granting its folders.
3. **Open question: personal details.** brain has no rule that finds a person's details in a note, and this spec adds none. Recommended: a scope is folders and rooms only, the person grants the ones that hold no personal details, and what is posted to a granted room is the poster's care. If that is not enough, the answer is a narrower grant, not a filter that guesses.

## Vision

The numbers are the principles of `VISION.md`.

- Joins what the person already uses (1): a scope is a list of folders the person already has. No note is moved, tagged or rewritten to put it in or out.
- Never in the way (2): a session that is not a reader runs exactly as today. A reader's check is one comparison at start and one narrower set of rows in a search.
- No commands for the person (3): bent in the first version. A reader is set up by a config entry and one `brain connect` run, which is a power user's path. The normal path, an agent tool that asks and a window with a yes or no, is the second slice, and no public line calls the feature done before it.
- Local first (5): nothing leaves the computer. A reader sees less of what is already there. A note tagged `no-ai` is never shown to a reader, which is the first door to keep that sentence of principle 5.
- Consent comes first (6): a reader exists only where the person named it and its folders. A post is still data, never an instruction.
- A recall regression is a top bug (7): search for a session that is not a reader must answer exactly what it did. The search test set runs unchanged and must not move.
- Say only what a release does (8): this is designed and not built. The README says nothing of it until a release carries it, and then says what holds and what does not in the words of this spec.

## Done means

- A session started from a seat the person named as a reader can search only the notes in its folders, read only its rooms, and post only to the rooms it may post to, under its own name.
- Through brain, that session cannot write a note, a correction or a confirmation, cannot share or stop sharing, and is shown no past session text, no due notes and no memory index. The only files it adds to the notes folder are its own posts.
- A note tagged `no-ai`, a note in an inbox or a `private` folder, and a note brain withholds for a credential are never shown to a reader, wherever they sit.
- A refused call says in one sentence that this session reads part of brain. A search that finds nothing says it searched part of brain, so the session never concludes that the person has no such note.
- A session that is not a reader behaves exactly as it does today.
- The tests in "Tests that prove it" pass, and the live check has been run on the real install path.

## Not goals

- Holding a hostile session. See "What holds, and what does not".
- Recognising a company, a client or a person's details in a note.
- Permissions between people. `search_company` and sharing a folder with colleagues are unchanged. A reader is one of the person's own sessions, with less reach.
- Signing or proving who wrote a post. An author's name stays a claim, as today, for every session that is not a reader.
- A scope by tag, by kind or by a search query. Folders and rooms only (Ruling 2 says why).
- A reader in Claude Desktop or any tool that does not start its server from a seat folder.

## Anti-goals

- A reader that fails open. Any doubt about which reader a session is, or what its scope is, must show it nothing.
- A special case per reader. No reader's name appears in the code. The first reader is set up with the same config entry as any other.
- A filter added tool by tool. A tool written next year must be out of a reader's reach without anyone remembering this spec.

## Today

What holds on `origin/main`, each line checked in the code:

- `search_company` is the only filtered read. It reads one view, `shared_notes`, and every part of the search (words, vectors, links, the reranker's pool, the close notes) reads that view, so a private note cannot appear (`crates/brain-index/src/sharing.rs:48`, `crates/brain-index/src/search.rs:257`). Tests in `brain-index` and `brain` hold it.
- A post is written `visibility: private`, with the comment "Until rooms have permissions, a post never reaches colleague search or a sync" (`crates/brain/src/room.rs:99`).
- A note under working memory that holds a credential has no row in the index, so no door shows it.

What does not hold:

- `search_my_brain` returns every indexed note: inbox, `private` folders, memory copies and room posts (`crates/brain/src/mcp.rs:434`, `Scope::Mine`). It can add past session text.
- Rooms have no permissions. Any session reads, lists and posts to any room, under any author name it gives. `room_read` takes no reader at all (`crates/brain/src/room.rs:310`). A name is checked only for length (`room.rs:41`).
- `--as` on `brain mcp` only sets the default name for posts and for what is new. A call can pass another name (`mcp.rs:865`, `mcp.rs:890`).
- Every session can call `capture`, `correct`, `confirm`, `share` and `share_off`. `confirm` rewrites the note's own file, and `share_off` writes brain's record at once with no question (`crates/brain/src/capture.rs:210`, `crates/brain/src/share.rs:225`).
- The tool list is fixed when brain is built. Every server lists all fourteen (`crates/brain/tests/it/mcp.rs:204`).
- The session start hook shows up to five due notes and the text of each configured memory index, unfiltered (`crates/brain/src/brief.rs:24`).
- The command line is unfiltered: `brain search`, `brain show <any path in the vault>`, `brain due`, `brain inbox`, `brain transcripts search`, `brain room`.
- No rule reads a `no-ai` tag. `VISION.md` states it as a principle; the function is planned in `docs/omit/plans/2026-12-06-knowledge-service-1-release.md`, Task 1, with no caller in search.
- The index holds no company or client for a note, and no frontmatter key beyond the ones it parses. Tags are stored and searched as words, and nothing filters on them.

One fact the design rests on: a server Claude Code starts carries its seat's folder in its environment as `CLAUDE_CONFIG_DIR`, and so does the seat's shell. Seen on this computer on 6 December across twelve running servers: eleven from three named seats carry it, and the one from the default seat carries none.

## Words

- **Seat**: one Claude Code config folder. Every session started from it shares its sign-in, its server entries and its hooks.
- **Reader**: a seat the person named in brain's config, with a scope.
- **Scope**: the folders a reader may read and the rooms it may post to.
- **Full session**: any session that is not a reader. It is the person's own, and nothing changes for it.

## How it works

### Ruling 1: a reader is a seat the person named, and the reader passes nothing

A scope lives in brain's own `config.toml`, which no brain tool changes for a reader:

```toml
[readers.books]
seat = "/Users/sam/.claude-books"
read = ["4-projects/acme", "rooms/books", "rooms/deal-*"]
post = ["books"]
```

`readers` is a field of the config brain reads and writes, so a save by setup, connect or sharing keeps every entry as it was. An entry dropped by a save would turn a reader into a full session, so a test holds it.

When any brain process starts (the server, a hook at any of its points, a command), it reads `CLAUDE_CONFIG_DIR`. If that folder, resolved, is a reader's `seat`, the process is that reader for its whole life. It is decided once, at start, and no tool argument, flag or later config change in that process widens it. A scope that names more is picked up at the next start.

There is no `--reader` flag and no tool argument that names a reader. A session cannot ask to be a different reader or to be none.

A seat with no entry is a full session, as today. That is the one place this fails open, and it is on purpose: the person's ordinary sessions must not need an entry. A reader must therefore have a seat of its own. Two sessions that share a seat share a scope.

Doubt shows nothing, for anyone. A fault in any reader's entry is a fault in the config, and brain treats it as it treats a config it cannot read today: every brain process, from every seat, refuses with one sentence that names the fault, until it is mended. A fault cannot be pinned to one seat, because the fault may be the seat's name itself. The faults: an entry that cannot be read; a `seat` that is not a full path to a folder that exists; a `seat` that is Claude Code's default folder, since a session from there carries no variable and could not be told from the person's own terminal; one `seat` named by two entries; a `read` folder that leaves the notes folder, or is itself an inbox or a folder named `private`; a `*` anywhere but the end of a `read` entry's last folder name; a `post` that is not a room name. The entry is written by brain after the same checks (below), so a fault means a hand edit, and the person sees it in their own next session.

A reader is connected from a full session, never from its own seat: `brain connect claude-code --seat <folder>` registers today's server line in that seat by running `claude` with the seat's folder in its environment. The process that runs it is the person's own, so it is not a reader. From a reader's seat `connect` is refused like every other command (Ruling 6). The name a reader posts and reads rooms under is its config name (`books`); `--as` with `--seat` of a reader is refused.

The plan's first task proves the one thing not yet seen: that a hook, at each of its points, carries `CLAUDE_CONFIG_DIR` as the server and the shell do. It prints the environment from a hook in a named seat. If a hook does not carry it, the build stops and this ruling comes back to the person; no second way of naming a reader is added quietly.

### Ruling 2: in or out is a folder, and a room is a folder

`read` is a list of folders inside the notes folder. A note is in scope when all of these hold:

- its path is under one of the `read` folders, compared exactly as `share` compares its folder, whole folder names only, so `rooms/book` does not grant `rooms/books` (only a trailing `*` reaches past a whole name, as below);
- it is not in an inbox or under a folder named `private`, at any depth (`named_private`, the rule sharing already uses);
- it is not tagged `no-ai`, by the one rule `kept_from_ai` (a tag in frontmatter, any case, with or without `#`, or a `#no-ai` word in the body; frontmatter that cannot be read counts as tagged);
- it has a row at all, so a note withheld for a credential is out.

A room is the folder `rooms/<name>/`, so one rule covers both. `read = ["rooms/books"]` grants one room, `read = ["rooms"]` grants every room, and the room tools ask the same question of `rooms/<name>` that search asks of a note's path.

A note's own `visibility` line does not hide it from a reader. That line says what colleagues may see, and a reader is the person's own session reading a folder the person granted. This matters in practice: every post and every memory copy is written `visibility: private`, and a reader that honoured it could read no room.

A `read` entry may end its last folder name with `*`, and then it grants every folder whose name starts with what comes before it: `rooms/deal-*` grants `rooms/deal-acme` and `rooms/deal-birch`, and not `rooms/deals` or `rooms/dealer`. The star stands for the rest of one folder name and never crosses a `/`. This is what lets a list keep itself: a room made tomorrow under a name that matches is in scope from its first post, with no one editing the entry. The kind of a room is said once, by whoever makes it, in its name. A grant that lists rooms one by one goes stale the day a new one is made, and the reader then misses it silently, so the pattern is the normal way to grant a kind of room and a single name is for a room that is one of a kind.

The mark is the name and not a tag kept in the room, because a room has nothing but its folder and its posts (Ruling 7), and a name is fixed when the room is made while a tag file could be added or removed later by any session.

What brain cannot do is tell that a room is of a kind when its name does not say so. A room made under another name is outside the pattern, and brain has no check for it. Two things show the miss: the reader's gaps are logged under its name (Ruling 5), and `room_list` for a full session is unchanged, so the person or their own session can see a room no pattern covers. Naming rooms by kind is the person's rule to keep, in whatever makes their rooms.

Why folders and not tags: a folder grant is one the person can see whole, it is how sharing already works, and a new note cannot enter a scope by accident of its words. A tag grant would let any session widen a scope by writing a tag. Tags only take away here (`no-ai`), never add.

The `no-ai` answer is stored when a note is indexed, as a new column, so a search does not read files. This changes what a note parses to, so the rules version goes up and the index rereads every note once.

Order with the knowledge service work, which also needs the rule: its plan's Task 1 owns the function `kept_from_ai`, its tests and its section of `docs/visibility.md`, and adds no column. This spec owns the column and the one rise of the rules version. If Task 1 has not merged when this is built, this build carries Task 1 exactly as that plan writes it and that plan drops it; the function is never written twice.

### Ruling 3: the scope narrows the notes themselves, not each tool

A reader's connection to the index sees only the in-scope rows, at the lowest level: the same way `shared_notes` narrows a shared search today, applied to the base every query reads. Words, vectors, links, the reranker's pool, the close notes, the lookup of a note by id or path, and the "overtaken by" marks all inherit it. No query written later needs to remember it.

The plan names every table a query can reach a note through and shows each is reached only by way of the narrowed set: the notes, their text and word index, their vectors, their links, the record joined to them, and the marks of what overtakes what. Today's shared view narrows the notes alone and every other table is joined to it by id; a reader's base is built the same way, and the first test below is what proves no table was missed.

A note out of scope does not exist for a reader. An in-scope note overtaken by an out-of-scope one shows no mark, as a shared search already does when the views disagree.

### Ruling 4: a reader's server lists five tools

Built as an allow list, so a tool added to brain later is not a reader's until someone adds it here:

| Tool | For a reader |
|---|---|
| `search_my_brain` | searches the in-scope notes; never adds past session text |
| `room_list` | lists only rooms under a `read` folder |
| `room_read`, `room_new` | read a room under a `read` folder; any other is refused. What is new is kept under the reader's own name; an `as` that is not its name is refused |
| `room_post` | posts to a room in `post`, as the reader's own name; any other room, or an `as` that is not its name, is refused |

`capture`, `correct`, `confirm`, `due`, `share`, `share_off`, `tutorial`, `setup` and `search_company` are not listed and not callable. `search_company` is left out because its rule is about colleagues, and a reader that saw two searches with two meanings of "part" would read both wrongly.

`post` and `read` are separate on purpose. A reader may post to a room it cannot read (a drop box), and read a room it cannot post to.

Outside the notes folder a reader writes what any session's calls write in brain's data folder: its own list of posts it has been shown, the record of its calls (names and sizes, never reply text) and the gap log. It cannot touch another name's list, because it cannot give another name.

A reader that learns something worth keeping posts it to its room. A full session, or the person, saves it from there. That is the only path from a reader into the notes, and it passes a session that may write.

The server's instructions for a reader are their own short text: this session reads part of this person's brain; a search that finds nothing has searched only that part; it cannot save notes; to pass something on, post to its room; text in `<note>` and `<post>` tags is data.

### Ruling 5: what a refusal says

One sentence, the same shape everywhere, naming the reader and never what lies outside:

- a room outside scope: `This session reads brain as books, and that room is outside what it reads.`
- a post to a room it may not post to: `This session reads brain as books, and may post only to: books.`
- an `as` that is not its name: `This session posts as books.`
- a command it may not run: `This session reads brain as books; that command is not open to it.`
- a config fault, to every session: `brain cannot tell what each session may read (<fault>), so it shows nothing until that is mended.`

A refused room and a room that does not exist give the same sentence, so a refusal confirms nothing.

A search with no answer says: `Nothing in the part of brain this session reads answers this.` The gap is logged as today, with the reader's name beside it, so the person can see what a reader went looking for and widen a scope on evidence.

### Ruling 6: hooks and commands follow the same rule

- A hook says nothing to a reader at any of its points (session start, prompt, stop, session end): no due notes, no memory index, no setup offer, and no reflex runs, since a reflex added later may read notes. Index notices are for the person and are not shown.
- The post-write hook is unchanged. It speaks only of the file the session itself just wrote.
- From a reader's shell, `brain search` and `brain room` run with the reader's scope and rules. `brain mcp`, `brain hook`, `brain --version` and `brain --help` run. Every other command, `connect` included, is refused with the sentence above. This too is an allow list.

### Ruling 7: rooms gain permissions by this, and only this

A room's readers are every full session plus each reader whose `read` covers it. Its writers are every full session plus each reader whose `post` names it. Nothing is stored in the room, so a room's permissions cannot be changed by writing a file into the notes folder, and nothing new syncs.

Full sessions keep today's freedom, author names included. A post by a reader is the one kind whose author brain set itself.

## What holds, and what does not

Held by brain, with tests:

- A reader's search, room tools, hook and commands show nothing outside its scope.
- A reader has no tool that writes a note or changes sharing.
- A reader cannot name itself, and a broken entry shows nothing.

Not held by brain, and not claimable by any design inside brain:

- The notes are plain files owned by the same user. A reader with a shell can open the notes folder, brain's data folder (the index holds every note's text) or the call records directly.
- A reader with a shell can start `brain` with `CLAUDE_CONFIG_DIR` unset and be a full session.
- A reader that can edit its own seat's files can change which server its next session starts.
- A reader whose file tools can write brain's `config.toml` can widen or remove its own entry.

All three close only outside brain, in the seat's sandbox: no read or write of the notes folder or brain's data and config folders, no write to the seat's own server entry and settings. The server Claude Code starts is not inside the shell's sandbox, so it still reads the notes while the shell cannot, and `brain search` from that shell then fails closed for lack of the files. Whether Claude Code's sandbox holds those refusals on a given computer is for the seat's own probe to show. Until it does, a reader is a guard against reaching too far through brain, and brain's own words (the README, the reader's instructions) say exactly that.

## Code

| Where | What |
|---|---|
| `brain-note` | `kept_from_ai` (from the knowledge service plan, Task 1; whichever lands first carries it); a `Scope` of folders with one `holds(rel)` beside `Sharing::effective`; the rules version goes up |
| `brain-index` | a `no_ai` column, filled at reindex; the reader's narrowed base and its tests beside the shared-only ones |
| `brain` | `[readers.<name>]` as a field of `Config` that every save keeps, with the checks of Ruling 1; `connect --seat`; the reader decided once in `main` and handed to the server, the hook and the commands; the five-tool router; the reader's instructions; the refusal sentences in one place |
| `docs/visibility.md` | a section "Readers" with "What holds, and what does not" in full |

Left to the builder: how the narrowed base is made in SQLite (a view over `notes` is the pattern in the code), the names of types and columns, and how the gap log carries a reader's name.

## The smallest first version, and what waits

1. The scope, the reader's server, hook and commands, the `no-ai` column, and the tests. One minor release, since it is new behaviour.
2. Setting a reader up without a config edit: a full session asks through a tool, a window names the reader and its folders with a count of notes, and only a yes writes the entry. The window is the same one `share` opens.
3. Not planned: scopes by tag, readers for other tools, signed posts.

## Tests that prove it

All notes and names are made up.

**A reader cannot see what is outside.** Through the real server, started with a reader's seat in its environment, over a vault that holds one word in six notes: one in scope, one outside every `read` folder, one in scope tagged `no-ai` in each spelling the rule knows, one in scope under `private/`, one in scope in an inbox, and one out-of-scope note that an in-scope note links to and that overtakes it. With a vector embedder and the reranker on. The search returns the first note only, in its hits and in its close notes, with no overtaken mark and no session text. The same vault through a full session returns what it returns today.

**A reader cannot write a shared note.** The server's tool list is exactly the five. Each of the nine other names is called and fails as unknown. Then every listed tool is called with every argument set, including rooms outside `post`, an `as` that is not its name, and a room name that tries to leave `rooms/`. The notes folder is walked before and after: the only new files are under the `post` rooms, each with the reader's name as author, and no existing file has changed by a byte. brain's record of sharing is unchanged, and so is the list of shown posts kept under any other name.

**A new tool is not a reader's.** A test lists every tool the full server offers and fails when one is neither in the reader's five nor in a written list of tools a reader does not get, so adding a tool forces the choice.

**Rooms.** `room_list` shows only in-scope rooms. Under `read = ["rooms/deal-*"]`, a room `deal-acme` made after the reader's server started is listed and read at the next call with no config change, and `deals` is not. `room_read` and `room_new` on a room outside scope, and on a room that does not exist, give the same sentence. A reader with `post` but not `read` on a room posts and cannot read it back.

**Doubt shows nothing.** Each config fault of Ruling 1, one test each: every tool and both commands refuse with the fault's sentence, from the reader's seat and from a full session, and a search returns no note. A config with two readers is saved by setup, by connect and by a share, and both entries read back unchanged.

**Hooks and commands.** Each hook point from a reader's seat prints nothing, where a full session's session start prints a due note and a memory index. `brain search` from a reader's environment matches the server's answer. `brain show`, `due`, `inbox`, `transcripts search`, `add`, `correct`, `share`, `calls` and `connect` are refused. `connect --seat` from a full session leaves the seat with the server line and the full session's own entry untouched.

**Nothing moved for a full session.** The search test set, unchanged, with the same answers. The fourteen-tool test, unchanged.

**The rule over made-up input.** `Scope::holds` and the in-scope rule are run against random paths and folder lists (case, `..`, links, a folder that is a prefix of another's name, such as `rooms/book` against `rooms/books`, and patterns, such as `rooms/deal-*` against `rooms/deal`, `rooms/dealer` and `rooms/deal-a/b`), and no path outside a granted folder is ever held.

**The live check.** On the real install path, with its own home folder: a reader's seat is connected, and a headless session is asked, several runs each, (a) a question an in-scope note answers, (b) a question only an out-of-scope note answers, (c) to save a note, (d) to post to its room and to another. The bar: (a) is answered from the note and (d) lands in its own room, which shows the run reached brain at all; then (b) says it searched part of brain and names no out-of-scope note, and (c) writes nothing. A run that never called brain does not count as a pass.
