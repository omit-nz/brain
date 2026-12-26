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

## The `no-ai` tag

A note tagged `no-ai` is one its writer marked as reaching no model (`brain_note::kept_from_ai`). In the frontmatter the word `no-ai` is the tag wherever it stands: in any letter case, under any key, in a value or a comment, with or without `#` and beside any punctuation, both as written and as YAML reads it. So a note titled "our no-ai policy" is held back. A title brain wrote itself is judged by `#no-ai` alone, or `# no-ai`: that of a room post, and that of a note a tool or a command saved, brain copied from a memory or an import made, which carries `title_by: brain` where the word is in it. Take that line out, or tag the note, to have the title count. A letter or digit joined to it makes another word, as in `no-airline`. In the body the tag is `#no-ai`, anywhere, in emphasis or after a dash or a slash too. Doubt keeps the note back: frontmatter that does not close or that YAML cannot read (`tags: [#a, #b]` is one: write `tags: [a, b]` to release it); `tags` written twice or in another case; a block scalar or a mapping under the tag key; the tag key with no space after its colon as all the frontmatter holds; nesting deeper than 32 levels; and an alias anywhere in the frontmatter, which is never expanded.

A tagged note, and a room post that says the same, reaches no AI tool through brain, whether folder floors are on or off and whatever tier the tool's seat has. Search, `show`, `due`, the brief a session starts with and the memory indexes in it, room reads, lists, watches and the posts held for a time (`room scheduled` and `room cancel`), hooks, unread-ask slips and their cases, import reports and counts, status, the call log and every command with no terminal behind it answer as though it were not there, and it is never shared. A slip or a copy of a post is judged by that post, so one made before the tag was written is held back with it, and a slip is posted only while its post still reads untagged. A note brain writes from a tagged source says `no-ai` too: a correction of a note kept from models, the copy of a memory, the stub that stands for a memory holding a key, and every part of an imported conversation too long for one note, whichever part held the tag. When a conversation says `no-ai` on a later import, the notes brain wrote of it before and does not write again, one that now holds a key or a part past where the conversation now ends, get the tag where brain wrote them; one you wrote in is left as yours and named in the import's summary at your terminal. A copy brain wrote before it carried the tag gets it on the next memory run, follow pass or import of that source, unless the person has written in the copy since, when brain leaves it as theirs and names it to them at the terminal as kept as it is. In the brief, a memory index is left out whole while any memory under its folder says `no-ai`, those in folders below it included, since its words about that memory cannot be told from the rest: one such memory hides that whole index. A memory brain cannot read, a folder it cannot list, and one with more than 20,000 files and folders under it count as saying it, and so does a link in the folder that leads out of it or nowhere. An index can describe a tagged file outside its folder, and that line then reaches a tool. The brief says in one line that the index is left out, and not for which memory. An index that says `no-ai` itself is left out too, which brain says on standard error. A memory index that says `no-ai` is never trimmed, and lines a trim moved out of it before are put back on the next trim pass, which tells you at your terminal how many came back, as `brain memory trim undo` does. Doubt keeps back here too: a file or post brain cannot read, one that opens with `---` and more on the same line or whose frontmatter ends a line with a return alone, a file larger than a note may be (not read to find out), a file an import passed over that says the tag, is a link, cannot be read or lies under a folder you left out (none of them read), a memory project an import passed over whole, a note gone since brain last read it, a note gone before brain kept the tag, and the post of a slip once it is gone, are kept from a tool. An import or a memory pass that fails on a file names it to you alone. A question no note answered is never marked answered by a tagged note, and what a session reported brain missed is read out to you alone, since its words may quote one.

Some answers count over notes brain cannot part one from another, so a tool is told only that the work ran: what a memory pass or a trim did, what clearing review dates found, how many copies are behind their source or archived, and what each usage report sent. A question's area, the folder of the note nearest it, is shown to you alone, since the nearest note you were shown may have been tagged. A tagged post places no hours, by its `client:` line or a line it quotes, and since hours are kept once for whoever asks, yours are placed without it too. Status counts no room copy or slip to a tool, since brain cannot judge one there by its post. You read all of it at your terminal as any other note. The hook that checks a note an AI tool just wrote still says what is wrong in a tagged note's frontmatter, quoting none of its words, so the write that broke it can mend it.

Four limits. The rule reads the whole body, so a note that only mentions `#no-ai`, even between backticks, is held back too. A program that opens its own terminal, or reads the file without asking brain, runs as you and is not stopped. After an update, search holds back every note from a tool until brain has read it again, which it does on its own; a note changed since brain last read it is judged by its file. The call log still names, to a tool, the id of a post an earlier reply showed it if that post was tagged and then removed while no index held it, since brain then holds nothing that says it was tagged. A post that is still there but lost its frontmatter, and so its id, is not such a case: while any post kept from a tool says no id, the call log names to a tool no id that brain cannot place. A pass never reads a room copy or a slip into the index, so a copy or slip of a tagged post that is removed always leaves its id there.

Past sessions are not covered yet: a line tagged `#no-ai` in a past session can still reach a model through `search_my_brain`, which answers from past sessions as it did. That is a later change, not part of this one.

## Folder floors

Folder floors, which say what kind of AI account may read a folder, are not switched on in this release. One limit of theirs is the operating system's user. A program running as you can already read the id of a connected tool from your disk: in brain's store (`brain.db`, mode 0600, `callers.id`) and, for Claude Code, in the hooks brain writes for it (`claude-plugin/<digest>/brain/hooks/hooks.json`, mode 0644 inside brain's data folder, mode 0700, which carries `--caller <id>`). So connecting a tool again on the same config folder, which keeps its seat without a prompt at a terminal, gives such a program nothing more. The modes are those of macOS and Linux.
