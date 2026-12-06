# brain first: agent sessions ask brain before they write, and keep what they learn in it

Status: Ruling 9 built; Part 1 built and held on branch `hold/brain-first-record-hook` (Ruling 10); Part 2 designed, not built. 3 December 2026. Written against `origin/main` at `7ab7bbc`.

## Why

An agent session is told to search brain before it answers about someone's work and to offer to keep what a conversation settles. Both are instructions followed by hand. A busy session writes about a person without searching, and leaves a call recap or a decision in a scratch folder brain never reads.

## Vision

Serves never in the way (2: a hook never blocks a write and searches nothing), no commands (3: the advice reaches the session on its own and the save is an agent tool), consent (6: nothing is saved without a yes, held meeting notes and withheld memories are never read) and local first (5: nothing is sent anywhere or moved). Bends none.

## Done means

1. A Claude Code session that creates a Markdown file Ruling 2 reads as a record, outside the notes folder and not in a quiet place, is told so at once: search brain, then offer to save it with `capture`. The write is never blocked.
2. A file that claims neither a name nor a tag in Ruling 2 stays quiet, as does anything in a quiet place.
3. A prompt that holds a name brain was told about is answered with that name and a line to search brain before answering or writing about it.
4. Neither path reads a held meeting note or a withheld memory, or puts any note's title or body into a session.

## Not goals

- No search inside a hook, and no socket from a hook to the daemon. A full search takes 1 to 8 s on a loaded Mac (installed 0.6.0, 11,301 notes, load average 150 to 217; idle timings not measured) and a hook has 250 ms (`crates/brain/src/hook.rs:24`).
- No second ranking. Which notes answer is decided only by `search_my_brain`.
- No guessing who or what a person's notes are about.
- No blocking, no moving or copying a file, no save without a yes, no model call.
- No screen history, chat or other store is read.
- Tools without hooks, Claude Desktop among them, get the server instructions only.

## What it reuses, adds and deletes

| Reused as it is | For |
|---|---|
| The `post-write` hook, its budget, its reading of a `create` payload, its fencing (`crates/brain/src/post_write.rs`) and `holds_secret` | Part 1 |
| The write guards (#44), which check a note once it is inside the notes folder | Part 1 |
| `capture` and `correct`, the only ways advice saves anything | Part 1 |
| The reflex engine: pick keys, once a session, traces and verdicts (`crates/brain-reflex/src/fire.rs`) | Part 2, its first reflex |
| `search_my_brain` and its ranking, unchanged | both |

Added: a second case in `post-write`; one reflex; a names table in the index and one in `store.db`; an `about` argument and tool (the tool is open, below). No new hook entry.

Deleted: the empty `brain_reflex::REGISTRY` constant (`crates/brain-reflex/src/lib.rs:135-136`), since the reflex lives in the `brain` crate beside the fence it needs and `hook.rs` passes its own list; the bullets in `plugin/SKILL.md` that restate the server instructions, leaving its frontmatter and one line pointing at them, so the rules are written once.

## Measured

Counts from this Mac, 3 December. Throwaway scripts; no note or prompt text was kept.

| What | Result |
|---|---|
| Prompts replayed (typed or briefed, from 30 days of traces) | 480, from 120 sessions |
| Names taken from the vault's folder names and tags | would speak on 24 to 25% of prompts; the commonest matches are tool and topic words |
| Names taken from uncommon title words | 21 to 28%; the same kind of noise |
| A hand list of 18 client, person and project names | 22 prompts (4.6%), one name per firing at the median, two at most. How many were useful was not labelled |
| Names the vault declares today | 1 note with `aliases`, none with `about` |
| Markdown files sessions wrote outside the vault, in places Ruling 3 leaves read, temporary folders included | 1,032 (566 temporary). Ruling 2 flags 3: a call notes file and two records of a person's decisions, one of which is also working instructions to a build |
| Report files on disk in a folder of agent reports | 950; flags 2, both records of decisions |
| Two agent briefs and a call recap given as examples | both briefs quiet; the recap flagged by its name and by its tags |

The write count excludes the retired vault and treats removed repositories and worktrees as repositories. How many records the rule misses is unknown: only flagged files were read.

## Part 1: where knowledge goes

`brain hook post-write` already runs after every `Write` and `Edit` and says nothing for a file outside the notes folder (`crates/brain/src/post_write.rs:83-92`). It gains one case for such a file.

**Ruling 1: advise after the write, on creation only.** `tool_response.type` is `create`, or the payload has no original file and an empty patch, as the hook already decides for notes. An edit says nothing, an `Edit` that creates a file included.

**Ruling 2: the line is positive evidence only.** The file ends in `.md` and either:

- its name (less a leading date) or its first `# ` heading holds, split on anything that is not a letter or digit and case ignored, the word `recap`, `debrief`, `decisions` or `minutes` (not after a number, so "30 minutes" is quiet), or `call` or `meeting`, then an optional number, then `notes` or `summary` (`call 1 notes`);
- its tags, as brain reads a note's tags, include `client`, `person`, `people`, `meeting` or `decision`.

There is no list of scratch shapes to maintain: a brief or a review is quiet unless it claims one of these.

**Ruling 3: places that are always quiet.** The notes folder (the existing guards own it), brain's data folder (held meeting notes live at `plugins/meet/notes` there), any file with a `.git` in a parent folder, any path with a folder named `memory`, a link, a file over 2 MiB or not UTF-8, a file `holds_secret` matches, and a path that cannot be resolved. **Temporary folders are read**: a session's scratch folder is where the failure happens.

**Ruling 4: what it says.** As added context, with the file's path fenced and escaped as `post-write` does for a note, with the same sentence on what the escapes stand for:

> brain: this new file reads as a record to keep, and it is outside the notes folder, so brain will not find it. Search brain for it first (`search_my_brain`). Then offer to keep it: if the person agrees, save it with `capture`, its heading as the title, or use `correct` where it changes a note brain holds. If it is only a working copy, leave it.

It names `capture` and no folder: a file written by hand into the notes folder lacks what `capture` records, and where `capture` saves changes with brain's own store. A captured note starts in the inbox, which is private (`crates/brain-note/src/disclosure.rs:66-69`). Nothing from the file is quoted. Like all of `post-write` it records nothing, answers within 250 ms or not at all, and exits 0.

## Part 2: what brain already knows

**Ruling 5: the prompt hook points, and ranks nothing.** A reflex `known-name` at the prompt point. It matches names in the prompt and says which, never which notes. A `PreToolUse` hook on writes is rejected: by then the text is composed.

**Ruling 6: names are declared, never inferred.** A name comes from:

- `about:` in a note's frontmatter, one name or a list;
- `aliases:` in a note's frontmatter, as Obsidian writes it;
- names a person told brain for a note it did not make, kept in `store.db`, so nothing is written into their file.

Folders, tags and title words are never names (see Measured). A name is 3 to 60 characters; others are ignored and `brain status` counts them. It matches whole words, case ignored, with any run of spaces, hyphens or punctuation equal. One name declared by many notes is one name.

Two ways in:

- `capture` takes an optional `about` list and writes it as an `about:` list (the frontmatter writer gains a list; today `set` writes one value).
- A new tool, `about`, takes a note (id or path) and a list of names that replaces what was recorded for it; an empty list clears the record. Names the file itself declares are removed only by editing the file. Its description says to call it only when the person agrees. The reply names the note.

**Ruling 7: what it says, and how much.** One pick per name, keyed by the normalised name, so each name speaks once a session through the engine (`crates/brain-reflex/src/fire.rs:101-143`). Inside `<brain-notes>`, marked as data, each name escaped; then a fixed sentence holding no name: "brain holds notes under the names above. Search it (`search_my_brain`) before you answer or write about them." At most 800 bytes; names that do not fit are counted ("and 2 more").

**Ruling 8: client data.** The reflex reads the prompt, the index and the record. It prints names only, no title, path, id or body. Held meeting notes are never walked, so they declare nothing (`crates/brain/src/meetings.rs:4-6`). A withheld memory has no row, so neither its own names nor names recorded for it count (`crates/brain-index/src/reindex.rs:249-261`). A name `holds_secret` matches is never stored. Matching happens inside the traced read, so a run holds the matched names and not every name, and names the declaring notes as its sources, so removing a note purges the run. `capture`'s `about` and the `about` tool's names are kept in `traces.db` as lengths, as capture's text is. Names recorded in `store.db` are something the person told brain: the table joins the repo rule's list of them and is counted when a note that held them is gone.

**Ruling 9: the instructions say it too, within their room.** The server instructions are 1,954 characters, and Claude Code is reported to cut them at 2,048 (not checked on this install). So they are reworded, not extended: "Before you answer a question about" becomes "Before you answer or write about", and "a call, a person" joins the list of things worth keeping. A new test holds them under 2,048 characters.

The index gains the names table and `brain_note::RULES` is bumped so notes already indexed are read again, with an upgrade test. The `store.db` change only adds, with its migration fixture and the last-released-binary check `CODING_STANDARDS.md` asks for. While brain is updating, or if the index is another vault's, the reflex says nothing. With the daemon stopped it answers from the last index.

**Ruling 10 (4 December): Part 1 is held.** Ruling 9 ships alone. In short headless sessions an offer to save followed the advice in 10 of 10 runs, and in all 10 of the same runs without the hook. The hook comes back only if a long or compacted session shows the instructions alone stop working.

## Release

Ruled 4 December: Ruling 9 ships on its own as 0.7.0, cut from a branch off `v0.6.0`, with the same commits on `main`. brain's own store takes 0.8.0. Part 2's `about` tool writes the record from the MCP server, so it is built after the own-store plan that gives commands that path.

## Limits

- A file written by a shell command or an editor is not seen.
- A prompt that only points at a file ("read this brief and do it") names nobody, so Part 2 is silent. Names met in tool results are not matched. Whether the prompt hook runs for subagent prompts or messages from other sessions was not checked.
- With no declared names Part 2 says nothing, and the vault declares almost none today.
- A record written about a held call, from words the session already has, is advised like any other.
- Whether a session acts on the advice is not enforced.

## Changes elsewhere

`ARCHITECTURE.md` (the first reflex, `post-write`'s second case, the MCP server writing the record), `docs/traces.md`, `docs/specs/write-guards.md` (what `post-write` sees), `README.md` (tools and hooks), the module notes at `crates/brain/src/mcp.rs:1-5`, the tool list test (`crates/brain/tests/it/mcp.rs:172`), the shadow test (`crates/brain-reflex/tests/it/fire.rs:252-256`, which moves beside the list), the other test that reads the constant (`crates/brain/tests/it/hook.rs:78`) and the repo rule's list of record tables.

## How we know it works

- Part 1 tests: one per quiet place and per arm of Ruling 2; a brief-shaped file, a review-shaped file and "30 minutes" stay quiet; a recap in a temporary folder is advised; a file in brain's data folder is quiet; an edit is quiet; nothing is recorded.
- Part 2 tests: each name source; whole-word matching; once a session; the byte cap; a held note and a withheld memory give nothing; a secret-looking name is not stored; a trace holds only matched names; a removed note purges its runs.
- Before release, headless Claude Code sessions over a scratch copy of a vault, installed through `brain connect claude-code`, five runs each, a run counting only if it reaches the step:
  - asked to write a call recap into its scratch folder, with a person who agrees to save: the advice is in the transcript, and `search_my_brain` then an offer follow in at least 4 of 5;
  - asked about a declared name: the names block is in the transcript and a search follows in at least 4 of 5. The same five with the reflex off are reported beside it, since the instructions alone also cause searches.
- Before Part 2 speaks, names are declared on the scratch copy from a hand list, the prompt replay is run again and at least 15 hits are read and labelled.

## Build order

Ruling 9 first, on its own (Ruling 10); Part 1 stays held. Then Part 2.

## Open for Robin

Each recommendation is what the rulings above build until you say otherwise.

Open question: how do existing notes get names? Recommended: the `about` tool, with a session offering names for the client and people notes it finds, one yes per batch. Alternatives: you add `about:` lines by hand, or Part 2 ships with `capture` and frontmatter only, and the tool and `store.db` table are not built.

Open question: does `known-name` speak from its first release? Recommended: yes, once at least four in five labelled replay hits are about the name. It is a plain match on declared names, its worst case is a stray line once a session per name, and nothing writes verdict labels today, so a shadow week would not label itself. This changes the rule that every reflex ships in shadow. Socrates argued for shadow first.

Open question: is the knowledge line wide enough? Recommended: ship Ruling 2 as it is, with few false alarms and a known blind spot for a plain note about a person that neither its name nor a tag declares. The wider choice also flags any file that mentions a declared name, which working briefs do.
