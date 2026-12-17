# What a note discloses

Nothing is shared until the person chooses a folder to share. Inside that shared folder a note is shared unless a folder name, the save folder or its frontmatter says otherwise. `brain_note::disclosure` reads what a note's own lines and place say, `brain_note::sharing` scopes that to the choice, and every doubt withholds: a path that failed open would publish a note against its author's intent.

A note gets one of three disclosures:

- **Shared**: `search_company` answers from it.
- **Listed**: its title and a short scrubbed summary may be found, but it may not be read.
- **Private**: it never leaves the person's machine.

## The shared folder

- `brain share <folder>`, or the `share` tool after the person is asked, leaves a request. The daemon opens a system window saying how many notes would be shared, and only a yes there chooses the folder. The window is macOS only at first.
- `brain share off` and the `share_off` tool share nothing again at once, with no window, and clear the choice of every notes folder.
- The chosen folder matches by its exact spelling, so `Work` and `work` are two folders. Renaming it, or moving a note out of it, ends the sharing of what is no longer inside.
- The choice is kept in brain's record, never in a note. A lost or new record shares nothing.

## Where the note sits

These come before the frontmatter:

- A note outside the shared folder is private, and every note is while none is chosen.
- A note in the save folder, where brain saves what your AI writes, is private.
- A note with a folder named `private`, `inbox` or `0-inbox` above it, at any depth and in any case, is private.
- Anything else inside the shared folder is decided by its frontmatter.

Whether a note was kept or skipped from the inbox never decides it.

## What the frontmatter says

For a note the shared folder reaches, read the `visibility` line:

- No frontmatter, or frontmatter with no `visibility` key: shared.
- `shared` or `public`: shared.
- `listed`: listed.
- `private`: private.
- Anything else is private: a typo (`pubic`), an empty value, `yes`, `true`, a list (`[shared]`), a block (`|`), a mapping, a half-quoted value (`"public`).

Before the value is compared, balanced quotes are removed (`"shared"` and `'shared'` read as `shared`), case is ignored, and an unquoted value loses a trailing comment. As in YAML, a comment starts at a `#` that follows a space or tab: `shared  # for the team` reads as `shared`, but `shared#x` is one unknown value and withholds.

## When the frontmatter is in doubt

Each of these makes a note private:

- The frontmatter is broken: it opens with `---` and never closes.
- `visibility` is written twice.
- `visibility` is written any way other than plain `visibility:` at the start of a line: indented or under another key, quoted (`"visibility":`), with a space before the colon (`visibility :`), in another case (`Visibility:`), inside a flow mapping (`{visibility: private}`), or as an explicit `? visibility` key. A reader of plain keys would miss these, so they are never read as absent.

A fence with trailing spaces (`--- `) is still a fence, so a note whose editor left one keeps its `visibility` line.

## The listed summary

Nothing sends a listed note yet. What builds its summary has to read the whole body for credentials before it cuts anything out of it.

## Past sessions

What was said in past sessions is not a note. It is held apart, private to the person: `search_my_brain` may answer from it, inside `<session>` tags, and `search_company` never does. It is never shared or sent. A folder's floor, below, holds sessions too.

## The `no-ai` tag

A note tagged `no-ai` is one its writer marked as reaching no model (`brain_note::kept_from_ai`). The tag is read from the frontmatter's `tags`, or the older `tag` (a block list, an inline list, or one string parted by commas or spaces, in any case, with or without `#`), as YAML reads the whole frontmatter in one pass over its events, under a key however it is spelled; from a comment in the frontmatter that names it, such as `tags: #no-ai`; and from `#no-ai` anywhere in the body. Doubt keeps the note back: frontmatter that does not close or that YAML cannot read (`tags: [#a, #b]` is one: write `tags: [a, b]` to release it); `tags` written twice or in another case; a block scalar or a mapping under the tag key; nesting deeper than 32 levels; and an alias anywhere in the frontmatter, which is never expanded.

From the next release a tagged note, and a room post that says the same, reaches no AI tool through brain, whatever tier its seat has. Search, `show`, `due`, the brief a session starts with, room reads, watches, hooks, slips and every command with no terminal behind it answer as though it were not there, and it is never shared. You read it at your terminal as any other note.

Three limits. The rule reads the whole body, so a note that only mentions `#no-ai`, even between backticks, is held back too. A program that opens its own terminal, or reads the file without asking brain, runs as you and is not stopped. After an update, search holds back a note tagged before it once brain has read the notes again, which it does on its own.

## Who may read a folder

From the next release. Sharing, above, decides what other people may be shown. A floor decides which of your own AI tools may read a folder. A law firm can keep its `retainers/` from a tool on a free consumer plan, and a florist can keep its supplier prices from a tool it does not trust with them.

### The floor on a folder

`brain floor set <folder> --min-tier consumer`, `commercial` or `owner` asks you at a terminal, writes `.brain-floor.toml` in the folder and keeps it as the floor you chose. `--providers` and `--people` narrow it to those names, and an empty list lets no one in. A floor holds for every folder under it: a floor file lower down can tighten it and never loosens it.

A file you write or edit by hand is not taken at its word, since an AI tool can write files too. A tighter floor holds once brain has read it. A looser one changes nothing until you run `brain floor accept <folder>`. Until brain has read a new or changed file, when it cannot make sense of one, when the file is a link, or when you have not accepted it, only you and a tool you connected as `owner` can read the folder. The same holds for a folder brain cannot read, floor file or not.

A folder you delete or rename keeps its floor at the old path, and `brain status` says so. Once brain has read your notes again, `brain floor accept <folder>` with the old name forgets it after a typed yes. Names of notes deleted with the folder may then be shown again.

### What a tool is

`brain connect` records what kind of account a tool runs on. `--tier` is `consumer` unless you say otherwise, `--provider` is the tool's own, and `--person` names whose account it is. Anything above `consumer`, another provider or a person is confirmed at your terminal. A tool above `consumer` also says where it keeps its sessions, with `--sessions <folder>` or `--sessions none`, and that folder needs a floor at least as high.

`brain callers` lists the tools you connected, and `brain callers revoke <digest>` stops one from its next call. A tool brain cannot place reads only what has no floor: one with no registration, a revoked or made up one, or a command with no terminal behind it. `brain status` names the tools still to be connected again. At your own terminal you read everything.

### What a tool below the floor gets

Nothing from the folder through brain. Search, `show`, `due`, the brief a session starts with, hooks, rooms, watches, past sessions, `brain status` and the lists of gaps, misses and unread asks answer as though the folder were not there, or give counts alone. A floored room is a separate, empty room to that tool: what it posts stays there, and the real room never shows it. A floored folder is never shared.

The client list and the hours are not folders. They take a floor in `config.toml`:

```toml
[floors.clients]
min_tier = "commercial"

[floors.hours]
min_tier = "commercial"
```

### Sessions, memory and imported history

A past session is held by the folder of sessions it was read from and by the folder it was held in: a floored folder of your notes, or a code folder outside them that you floor with `brain floor set --code <folder>`. A project's copied memory lands under the same floor. From an import of ChatGPT, Claude or Gemini history, each provider's folder is readable only by that provider's tools, and by you.

### What a tool above consumer writes

A note, a correction or a room post it writes is read as at least its tier wherever it lands, an open folder included, so a fact discussed on a paid seat and saved to the inbox does not reach a free one. Editing the note does not change that.

### What a floor cannot hold

A floor holds through brain's own doors. It is not a wall against software running as you. Such a program can read the files themselves, open a terminal of its own and pass for you, or copy another tool's registration and be taken for it. To keep a tool from reading a file at all, your computer's own permissions or a sandbox have to do it.

That registration is not secret from your own user. A program running as you can already read the id of a connected tool from your disk: in brain's store (`brain.db`, mode 0600, `callers.id`) and, for Claude Code, in the hooks brain writes for it (`claude-plugin/<digest>/brain/hooks/hooks.json`, mode 0644 inside brain's data folder, mode 0700, which carries `--caller <id>`). So connecting a tool again on the same config folder, which keeps its seat without a prompt at a terminal, gives such a program nothing more. The modes are those of macOS and Linux.

There are also gaps inside brain:

- What a tool has read, it can repeat in a later session or note.
- A file a tool writes with its own file tool is open until brain's hook has marked it. A tool with no such hook, as Codex is, marks nothing, and neither does a hook brain cannot make sense of.
- A save made while brain's record cannot be opened can be read from disk until brain's next pass.
- A note renamed and edited between two passes can lose its mark. One deleted and brought back with other words more than a week later is not marked.
- A name once marked stays marked: a new note saved at that name is read at the same tier, and no command lifts it.
- A session file that names no working folder, kept in one of the usual session folders, is held by neither rule above.
- Your hours are counted from what you did, time in floored folders included. Give `[floors.hours]` a floor if that matters.
