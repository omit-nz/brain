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

What was said in past sessions is not a note. It is held apart, private to the person: `search_my_brain` may answer from it, inside `<session>` tags, and `search_company` never does. It is never shared or sent.

## Filters

A filter is a named rule that keeps the notes it matches back from an audience (`brain_note::FILTERS`). brain keeps, with each note it reads, the names of the filters that matched it. There is one filter so far, the `no-ai` tag, and it keeps notes back from AI models. Folder rules and sharing are not filters yet: they work as the sections above and below say.

`brain filters` (from the next release) shows you, at your own terminal, each filter with what it does with a new note and the notes it keeps back, and apart from them what brain could not judge and so keeps back: a note whose record holds no verdict (brain has not read it again since an update, or could not the last time), a list of filters it cannot read or does not know, a file that is too large, not UTF-8 or unreadable, a folder it cannot list, and a link that is named as a note or leads to a folder. It judges as search does, so a file changed since the last pass is judged as it is now, but a note you have just untagged stays listed until brain reads it again. A note that left search and is back since may be listed as open until the next pass; `show` judges such a file by its words as they are now, and reads none from disk to a model while the record holds a filter or a list brain does not know. Folders brain never reads (`_archive`, and those whose names start with `.` or `_`) are not listed. Run with no terminal or with a caller id, it names nothing. A name that holds control characters is printed shortened, with `--json` too: they, and what a terminal sequence among them covers, are left out, and a line break or tab becomes a space, so a file cannot be opened by such a name as printed.

### The `no-ai` tag

The `no-ai` tag is how a note's writer asks that it be kept from AI models (`brain_note::kept_from_ai`). The tag is read from the frontmatter's `tags`, or the older `tag` (a block list, an inline list, or one string parted by commas or spaces, in any case, with or without `#`), as YAML reads the whole frontmatter in one pass over its events, under a key however it is spelled; from a comment in the frontmatter that names it, with or without `#` and beside any punctuation, such as `tags: #no-ai`; and from `#no-ai` anywhere in the body, in emphasis or after a dash or a slash too, and at the end of another tag, as in `#tag--no-ai`. Doubt keeps the note back: frontmatter that does not close or that YAML cannot read (`tags: [#a, #b]` is one: write `tags: [a, b]` to release it); `tags` written twice or in another case; a block scalar or a mapping under the tag key; a tag key with no space after its colon as all the frontmatter holds; nesting deeper than 32 levels; an alias anywhere in the frontmatter, which is never expanded; frontmatter that opens with `---` and more on the same line, or ends a line with a return alone; and a file that is not UTF-8 text or holds a NUL.

Some ways in hold the tag today and others do not yet. These do, with folder floors on or off, for everyone but you at your own terminal:

- `search_my_brain`, `search_company` and `brain search`, the links a search follows from the notes it found included.
- `brain show`, which reads the tag from the file as it is now.
- `due` and `brain due`, the notes brain lost track of included.
- `confirm`, `correct` and the other ways of naming a note through brain's search index.
- The due notes and the memory indexes a session start or a first tool call is given.
- `tutorial`, the guided first run, in the notes it names and counts.

A tagged note is also never shared, whoever asks. A note brain cannot judge is kept back by every filter.

A memory index is left out whole while any memory under its folder says `no-ai`, those in folders below it included, since its words about that memory cannot be told from the rest. A memory brain cannot read, a folder it cannot list, one with more than 20,000 files and folders under it, and a link in the folder that leads out of it or nowhere count as saying it. The brief says in one line that the index is left out, and not for which memory. An index that says `no-ai` itself, or is larger than a note may be, is left out too, which brain says on standard error.

While brain's record holds a filter this brain does not know or a list of filters it cannot read, or a newer brain has changed its shape, or it cannot be read itself, brain reads no file straight from disk for a model: `brain show` of a file that search does not answer for, the memory indexes of a session start or a first tool call, and `tutorial` give nothing and say to update brain. Search and `show` go on answering the notes they can judge, one by one, and you at your own terminal are shown everything. A session start says nothing at all, not even to update, where the index is still there and the record cannot be opened or a newer brain has changed its shape.

Every other way in does not read the tag yet, and can still give a model a tagged note's words or name: room posts and every read of a room, unread-ask slips, posts held for a later time, the corrections and copies brain writes from a tagged note (they are not tagged for you), memory copies and imports, `brain inbox`, the gap list, status, the call log, reported misses, usage counts, hours, the check of a note a tool just wrote, and past sessions. Publishing to a knowledge service, which is designed and not built, will read it.

Five limits of the ways that do. A correction or replacement that is kept back is not read for what it says it replaces either, so a model is given the older note with no mark that it is out of date. A tag written without changing a file's size or time is met at once only where the file itself is read: by `show`; by `confirm` and `correct`, for the note they take and the notes a miss lists; in the notes `due` lists as left open; and in the memory indexes a brief gives. The rest go by what brain last read until the file changes: search and the links it follows, and the review dates and lost notes that `due`, `brain due` and a brief name. A note tagged and removed before brain read the tag can still be named as one it lost track of. A memory index can describe a tagged file outside its folder, and that line then reaches a tool; and Claude Code loads its own project's memory without asking brain. A program that opens its own terminal, or reads the file itself, runs as you and is not stopped.

After an update, search holds every note back from a tool until brain has read it again, which it does on its own. The rule reads the whole body, so a note that only mentions `#no-ai`, even between backticks, is held back too.

## Folder floors

Folder floors, which say what kind of AI account may read a folder, are not switched on in this release. One limit of theirs is the operating system's user. A program running as you can already read the id of a connected tool from your disk: in brain's store (`brain.db`, mode 0600, `callers.id`) and, for Claude Code, in the hooks brain writes for it (`claude-plugin/<digest>/brain/hooks/hooks.json`, mode 0644 inside brain's data folder, mode 0700, which carries `--caller <id>`). So connecting a tool again on the same config folder, which keeps its seat without a prompt at a terminal, gives such a program nothing more. The modes are those of macOS and Linux.
