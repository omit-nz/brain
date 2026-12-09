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

## Items

Planned for the next release. What a source reports ([sources.md](sources.md)) is an item, and every item is private: it never leaves the person's machine, `search_company` never answers from it, and it is never shared or synced. A source can narrow that and never widen it:

- A record its source marks `no_ai` reaches no model and is left out of every door an agent uses.
- A personal source keeps no title, gist or link of its records, and no words of them are kept, so only their keys and measures are found.
- An item that names someone who told brain not to give their words to an AI, in its source, id, keys, title or gist, is left out of every door an agent uses, and so is a point that names them in its measure name, unit or dimensions.
- After a store is restored from a daily copy, no item of a source reaches an agent, and none is searched, until the person answers the new yes to adding that source again.
- No words of any item reach an agent until brain can also leave out a person's name that sits in text (the hours name filter). Until then an agent is given an item's source, date, keys and measures, and no title, gist or link.

## The `no-ai` tag

A note tagged `no-ai` is one its writer marked as reaching no model (`brain_note::kept_from_ai`). The tag is read from the frontmatter's `tags`, or the older `tag` (a block list, an inline list, or one string parted by commas or spaces, in any case, with or without `#`), as YAML reads the whole frontmatter in one pass over its events, under a key however it is spelled; from a comment in the frontmatter that names it, such as `tags: #no-ai`; and from `#no-ai` anywhere in the body. Doubt keeps the note back: frontmatter that does not close or that YAML cannot read (`tags: [#a, #b]` is one: write `tags: [a, b]` to release it); `tags` written twice or in another case; a block scalar or a mapping under the tag key; nesting deeper than 32 levels; and an alias anywhere in the frontmatter, which is never expanded.

Nothing reads this rule yet; publishing to a knowledge service, which is designed and not built, will. Search and the other ways in are unchanged by it.
