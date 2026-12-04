# Write guards

brain checks the notes an AI writes. A guard never stops a save: it says what is wrong and offers the fix.

These replace the write checks of the plugin brain succeeds, which refused the save instead.

## What a guard sees

- A `Write` or `Edit` Claude Code makes, through a `PostToolUse` hook with the matcher `Write|Edit` that runs `brain hook post-write` after the file is on disk. It checks the file only when it is a `.md` file inside the notes folder that the vault walk would read: not a dot folder or file, an underscore folder, the archive, a link, a file over 2 MiB or bytes that are not UTF-8. Memory copies (`working-memory/`) are left alone too.
- The `capture` and `correct` tools of `brain mcp`, before they write.

The same hook also reads a newly created `.md` file outside the notes folder, and says when it calls itself a record to keep, with how to keep it. That is not a guard and checks no rule: `docs/omit/specs/2026-12-03-brain-first-design.md`, Part 1.

A note changed any other way (a shell command, an editor, sync, `brain add` or `brain correct` typed by the person) is not checked.

## The rules

Always on, because brain itself loses something when they break:

| Rule | Reported when brain would see | Offer |
|---|---|---|
| unclosed | an opening `---` with no closing one | add the closing `---` |
| twice | a key written twice at column zero | remove one of the two |
| date | a `date` whose first ten characters brain cannot read as a date (empty and lists included) | write it as `YYYY-MM-DD` |
| review | a `review` brain cannot read as a date (empty and lists included) | write it as `YYYY-MM-DD` |
| kind | a `kind` that is not empty and not `knowledge`, `rule` or `history` | use one of the three |

Off until the config asks:

```toml
[guards]
dashes = true
require = ["tags", "date", "source"]
require_in = ["0-inbox", "3-permanent"]
```

- `dashes`: no em or en dash in the body.
- `require`: these frontmatter keys are present and not empty, in the folders `require_in` names (every checked note when it is empty). A key is missing when it is absent, blank, `""` or an empty list. A folder in `require_in` is written from the notes folder or as a full path into it; `brain status` names one that is neither. A missing `date` is offered as today's. A key whose value brain cannot know is named and never filled in. `capture` and `correct` write their own frontmatter, so `require` does not apply to them.

## Only what the write brought

A guard reports what a write added, never what the note already held. The patch Claude Code reports (`structuredPatch`) says which lines the write added and removed; context lines never count.

- A new note is judged whole. New means `type` is `create`, or there is no original file and the patch is there and empty. A payload without a patch is not judged.
- A write that added or removed the opening `---` on line 1 is judged whole for the frontmatter rules only: the body keeps its old words.
- A key's lines are its own line and the lines that continue it.
- unclosed: a changed line is `---`.
- twice, date, review, kind: the write added a line for that key inside the frontmatter. `twice` names the second one.
- require: the write added or removed a line for that key inside the frontmatter.
- dashes: only in a hunk that adds more dashes than it removes, and then on each added body line of that hunk that holds one.

## The dash rule

A dash is exempt inside fenced code (in a quote too), inline code, a wikilink, a Markdown link target or label, a bare web address, an HTML comment or `<code>` or `<pre>` element, and on a line that starts `Source:`, `Sources:` or `Related:`. Frontmatter, the title in it included, is not checked.

The offered fix, for each dash:

- between two digits, an en dash (spaces or not) or an em dash with no spaces: a hyphen with no spaces (`11-17`);
- an en dash with no spaces between two words: a hyphen (`Mon-Fri`);
- a space on one side only, such as a minus sign: no offer;
- beside a straight quote that has no words on its own far side, as a dash named in quotes does: no offer;
- alone in a table cell: a hyphen;
- between words (a letter, digit, closing bracket, quote, backtick, `*` or `_` before it, and a letter, digit, opening bracket, quote, backtick, `*` or `_` after it): `, ` in place of the dash and the spaces round it. The AI may prefer a colon or a full stop;
- anywhere else, such as at the start or end of a line (after a quote mark, list bullet, checkbox or callout tag included): no offer.

A fix is not offered when the dash and the spaces round it come to more than 200 bytes. A corrected line is offered only when every dash on the line has a fix, and never for a line indented as code is (four spaces or a tab, not a list item).

## What it says

To the AI, as added context: that the save went through, the file, and each problem with its line number (line 1 for a missing key or an unclosed block) and its offer; then to apply the fix and tell the person in one line. A dash offer shows the line and the corrected line. For a line over 200 characters it shows the part round the first dash, 60 characters each side (and all that fix takes out), before and after that one fix. Words quoted from the note (a key's name included), and its path, are fenced and escaped as note text is everywhere in brain, and marked as data; the message says that `&amp;`, `&lt;`, `&gt;` and `&quot;` stand for `&`, `<`, `>` and `"`. At most ten problems and 8,000 bytes of them, then a count of the rest. Nothing at all when there is nothing wrong.

## brain's own tools

With `dashes = true`, `capture` and `correct` apply the offered fixes to the words the caller passed (the text, not the title, and nothing brain adds itself) before writing them, and the reply says each line it changed and asks the AI to tell the person. Dashes with no offer stay and are listed. The reply lists at most ten lines, bounded as above, then a count. The always-on rules cannot fire here: brain writes that frontmatter.

## Limits

- The hook answers within 250 ms or says nothing, as every brain hook does, and always exits 0.
- `post-write` is not a reflex: it does not go through the reflex engine and records nothing, no trace, no verdict and no copy of any text, because its payload holds whole files, most of them not notes. `ARCHITECTURE.md` and `docs/traces.md` say so.
- Before brain is set up it says and writes nothing.
- The plugin has five hooks where it had four; the repo rule, the connect test and the README that name four change with it.
- A release older than this one that saves the config drops the `[guards]` table.

## Not ported

- The near-duplicate check. In use it never warned and often ran out of time, and a replay of new notes against older ones found no pair that should have been one note. It comes back only if a later replay finds some.
- Refusing the save.
- Broken wikilink and file name warnings, which belong to a health report rather than a write.
- Duplicate tags and `status` values, which fired almost never.
- Asking at setup whether to switch the opt-in rules on. They are set in the config.
- Checking later whether the advice was followed.
