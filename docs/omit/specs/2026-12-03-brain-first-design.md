# brain first: agent sessions ask brain before they write, and keep what they learn in it

Status: designed, not built. 3 December 2026. Written against `origin/main` at `7ab7bbc`.

## Why

An agent session is told to search brain before it answers about someone's work and to keep what a conversation settles. Both are instructions followed by hand. A busy session writes about a person without searching, and writes a call recap or a decision into a scratch folder brain never reads.

## Done means

1. A Claude Code session that writes a new Markdown file recording a conversation, a decision or a person, outside the notes folder, is told so at once, with the exact path to write it to and told to search brain for it first. The write is never blocked.
2. Scratch files stay quiet: briefs, prompts, reviews, plans, reports of machine runs, and anything inside a repository.
3. A typed or sent prompt that holds a name brain was told about gets at most three note references and a line to search before answering.
4. A held meeting note, a withheld memory and anything under brain's data folder reaches no model through either path.

## Not goals

- No search inside a hook. A full search takes 1 to 8 s on a loaded Mac (installed 0.6.0, 11,301 notes, load average 150 to 217; idle timings not measured) and a hook has 250 ms (`crates/brain/src/hook.rs:24`). No socket from a hook to the daemon.
- No guessing who or what a person's notes are about.
- No blocking, no automatic move or copy of a file, no model call.
- No screen history, chat or other store: only the note index and brain's own record are read.
- Claude Desktop and other tools without hooks get the server instructions only.

## Measured

Counts from this Mac, 3 December. Throwaway scripts; no note or prompt text was kept.

| What | Result |
|---|---|
| Prompts replayed (typed or briefed, from 30 days of traces) | 480, from 120 sessions |
| Names taken from the vault's folder names and tags | would add text to 24 to 25% of prompts; commonest matches are tool and topic words |
| Names taken from uncommon title words | 21 to 28%; same kind of noise |
| A hand list of 18 client, person and project names | 4.6% (22 prompts), one name per firing at the median. How many of those were useful was not labelled |
| Entities the vault declares today | 1 note with `aliases`; 8 uses of a `client` tag |
| Markdown files sessions wrote outside the vault, in places the destination rule reads | 466; the rule flags 2, a call notes file and a record of decisions, both knowledge |
| Report files on disk in the lanes' report folder | 950; flags 2, both records of decisions (one of them also in the row above) |
| The two lane briefs and the call recap given as examples | both briefs quiet; the recap flagged by its name and by its tags |

The first row of the destination measurement excludes the retired vault, and treats removed repositories and worktrees as repositories. How many knowledge files the rule misses is unknown: only the flagged files were read.

## Part 1: where knowledge goes

`brain hook post-write` already runs after every `Write` and `Edit` (`plugin/hooks.json`) and says nothing for a file outside the notes folder (`crates/brain/src/post_write.rs:83-92`). It gains one case for such a file.

**Ruling 1: advise after the write, on creation only.** The same hook, no sixth event. `tool_response.type` is `create`. An edit of an existing file says nothing, so a session is told once per file.

**Ruling 2: the line is positive evidence only.** The file is knowledge when either holds:

- its name (less a leading date) or its first `# ` heading holds, as whole words, `recap`, `minutes`, `debrief`, `decisions`, `call notes`, `call recap`, `call summary`, `meeting notes`, `meeting recap` or `meeting summary`, with an optional number after `call` or `meeting`;
- its frontmatter `tags` include `client`, `person`, `people`, `meeting` or `decision`.

There is no list of scratch shapes to maintain: a brief or a review is quiet because it claims none of these.

**Ruling 3: places that are always quiet.** The notes folder (the existing guards own it), brain's data folder (held meeting notes live at `plugins/meet/notes` there, and must never be advised into a folder a model reads), the system temporary folder, any file with a `.git` in a parent folder, any path with a folder named `memory`, a link, a file over 2 MiB or not UTF-8, and a file `holds_secret` matches. A path that cannot be resolved is quiet.

**Ruling 4: what it says.** As added context, with the file's path fenced and escaped as note text is:

> brain: this file reads as a record to keep, and it is outside your notes, so brain will not find it. Search brain for it first (`search_my_brain`) and update the note you find rather than add another. Otherwise write it to `<save folder>/<file name>` instead. If it is only a working copy, leave it.

`<save folder>` is where `capture` writes (`0-inbox` today; the chosen save folder from 0.8.0), as a full path. If that name is taken, the path offered is the next free one by `capture`'s numbering. An inbox note is private, so a client record offered there is shared with no one (`crates/brain-note/src/disclosure.rs:66-69`). The existing guards then check the note when it is written there. Nothing from the file is quoted.

Like all of `post-write`, it records nothing, answers within 250 ms or not at all, and exits 0.

## Part 2: what brain already knows

**Ruling 5: the trigger is the prompt, and the hook only points.** A reflex `known-name` at the prompt point, the first entry in `REGISTRY` (`crates/brain-reflex/src/lib.rs:136`, empty today). It matches names, and the session's own `search_my_brain` does the ranking, warm and in full. A `PreToolUse` hook on writes is rejected: by then the text is composed. Part 1 covers the moment of writing.

**Ruling 6: names are declared, never inferred.** A name comes from:

- `about:` in a note's frontmatter, one name or a list;
- `aliases:` in a note's frontmatter, as Obsidian writes it;
- names a person told brain for a note it did not make, kept in `store.db` (an additive table), so nothing is written into their file.

Folders, tags and title words are never names (see Measured). A name is at least three characters and matches whole words, case ignored, with any run of spaces, hyphens or punctuation equal.

Two ways in:

- `capture` takes an optional `about` list and writes the `about:` line.
- A new MCP tool, `about`, takes a note (id or path) and a list of names and records them; an empty list removes them. Its description says to call it only when the person agrees. `brain status` counts declared names.

**Ruling 7: the budget.** At most three note references per prompt, across at most two names, newest `said` first, a note another note has overtaken left out. Each is id, path and title (cut at 200 characters), never a body. At most 800 bytes. Each name speaks once a session, through the engine's pick keys (`crates/brain-reflex/src/fire.rs:107-145`). Inside `<brain-notes>`, marked as data, then: "Before you answer or write about `<name>`, search brain."

The index gains a table of name and note id, filled by the reindex, so the hook reads one indexed table and the record. While brain is updating, or if the index is another vault's, it says nothing.

**Ruling 8: client data.** The reflex reads only the index and the record. Held meeting notes are never walked, so they have no row (`crates/brain/src/meetings.rs:4-6`). A withheld memory has none either (`crates/brain-index/src/reindex.rs:249-261`). A title, path or name that `holds_secret` matches is left out. Private notes are referenced, as `search_my_brain` already answers from them for the person's own AI. A reference names its note as the source of the trace span, so removing a note purges it (`docs/traces.md`). No store of screen history or chat is read.

**Ruling 9: the instructions say it too.** The server instructions (`crates/brain/src/mcp.rs:75-84`) and `plugin/SKILL.md` gain: search before writing about a person, client or project, not only before answering; and a record of a call, a person or a decision goes into brain, not a scratch folder.

## Limits

- A file written by a shell command or an editor is not seen.
- A prompt that only points at a file ("read this brief and do it") names nobody, so Part 2 is silent; names met in tool results are not matched. Subagent prompts are not matched unless Claude Code calls the prompt hook for them (not checked).
- With no declared names Part 2 says nothing. The vault declares almost none today.
- Whether a session acts on the advice is not enforced.

## Changes elsewhere

`docs/traces.md` and `ARCHITECTURE.md` (first reflex, and `post-write`'s second case), the README's tool list, and the tests that pin tool names and registry stage. The hook entries do not change, so `plugin/hooks.json` and the repo rule that pins five hooks stay.

## How we know it works

- Tests for Part 1: one per quiet place and per rule arm; a brief-shaped and a review-shaped file stay quiet; a recap is advised with a free path; a held note path is quiet; an edit is quiet; nothing is recorded.
- Tests for Part 2: each name source; whole-word matching; once per session; the three-reference and byte caps; a held note and a withheld memory give nothing; a secret-looking title is left out; a removed note purges its runs.
- Before release, headless Claude Code sessions over a scratch copy, installed through `brain connect claude-code`, several runs each: a session asked to write a call recap into a scratch folder reaches the write, is advised, and moves it or says why not; a session asked about a declared name searches before answering. A run that never reaches the step does not count.
- The prompt replay is run again with the declared names. The hits are read and labelled before Part 2 speaks.

## Build order

Part 1 and Ruling 9 first: they need no new store and answer the failure seen. Then Part 2. Part 2's tables sit beside the own-store plans still to be built; its `store.db` change only adds.

## Open for Robin

Open question: how do existing notes get names? Recommended: the `about` tool, with a session offering names for the client and people notes it finds, one yes per batch. Alternatives: you add `about:` lines by hand, or brain ships Part 2 with `capture` and frontmatter only and no new tool.

Open question: does `known-name` speak from its first release? Recommended: yes, once the labelled replay shows at least four in five hits are about the name. It is deterministic, only declared names fire, and its worst case is a few stray references, each name once a session. This breaks the rule that every reflex ships in shadow (`crates/brain-reflex/tests/it/fire.rs:252-256`); nothing writes verdict labels today, so a shadow week would not label itself. Socrates argued for shadow first.

Open question: is the knowledge line wide enough? Recommended: ship it as in Ruling 2, near zero false alarms and a known blind spot for plain notes about a person that neither the name nor a tag declares. The wider choice also takes any file that mentions a declared name, which would have flagged working briefs.
