# instructions split: brain offers to load a project's instructions folder by folder

Status: spec, not built. 9 December 2026. Written against `origin/main` at `89d2a821`; brain's own split it cites is on branch `worktree-brain-icm`, its PR pending. One cold review, its findings folded in.

## Why

Claude Code loads a project's root `CLAUDE.md` into every session in that project, whole, whatever the session is working on. A project whose instructions grew past a few thousand bytes pays for all of them in every session, and a rule about one folder sits beside rules about every other. Claude Code also loads a folder's own `CLAUDE.md` when a session reads a file in that folder, and an `@path` import in it loads the imported file with it (probe, 9 December: a session that read `crates/a/src/lib.rs` loaded `crates/a/CLAUDE.md` and the `CONTEXT.md` it imported; a bare session loaded neither). A sentence that only says "read CONTEXT.md" was not followed by haiku, so the import line is what makes it load.

brain did this to its own repository on 9 December (`docs/omit/plans/2026-12-09-brain-icm.md`): each crate holds its part of the old `ARCHITECTURE.md` in a `CONTEXT.md` its one-line `CLAUDE.md` imports, and what spans folders stays in the root as the router. Two readers given the old file and the split answered the same 12 questions 12 of 12. This spec offers the same layout to the person, for their projects, behind one yes.

Robin, 9 December 09:03: the priority is "getting us on the ICM architecture across brain and omit". Robin, 09:15, on whether brain rewrites a person's files in place or writes the new layout alongside: alongside, with undo, "so long as it's done in a way that doesn't end up confusing the LLMs more".

## Vision

Serves never in the way (2: a session loads the rules for where it works, not every rule; the daemon does the work and adds nothing to a hook), no commands (3: one window asks, then the daemon does it) and consent (6: nothing is written before a yes, and undo puts every file back byte for byte).

Bends local first (5: brain rewrites a file it did not create), as memory trim does (`docs/omit/specs/2026-12-06-memory-index.md:11`): only after that yes, only the project's root `CLAUDE.md` and folder `CLAUDE.md` and `CONTEXT.md` files that did not exist before, never a note and never a file in the vault. It reverses a line of the memory trim spec, "No write to ... `CLAUDE.md`" (`2026-12-06-memory-index.md:27`), for this feature alone, and the repo rule `nothing_writes_claude_md` (`crates/brain-repo-rules/tests/rules.rs:351`) gains one exempt module, see Repo rules below.

Bends model agnostic (9): `CLAUDE.md` and its `@` import are Claude Code's. Another tool's instruction file (`AGENTS.md`, Cursor's rules) is not read or written; the split rule below has no Claude-specific step, so a second tool is a new writer, not a new design.

Leaves alone joins what they use (1): the instructions stay in the project where the person keeps them, in files their tool already reads. Nothing moves into the vault or brain's data folder except brain's own copies.

## Done means

1. With a yes for a project, the daemon's next pass replaces its root `CLAUDE.md` with a router and writes one `CLAUDE.md` of exactly `@CONTEXT.md` and one `CONTEXT.md` in each folder that owns a paragraph, so a session working in that folder loads the router and that folder's paragraphs.
2. Every paragraph of the old root `CLAUDE.md` is in exactly one place after the switch, byte for byte: the router or one folder's `CONTEXT.md`. Lines brain adds are only the import line, one header line per `CONTEXT.md` saying brain made it, and one router line per owner folder naming its `CONTEXT.md`.
3. A session that starts at any moment before, during or after the switch, or during undo, never loads a paragraph twice, or any paragraph of the old layout together with any file of the new one, in any folder it works in. One live set at any time. A session already running holds what it loaded at its start, so the switch and the undo wait until no session has written to the project's transcripts for ten minutes (the daemon already reads them, `crates/brain-index/src/sessions.rs:41` keeps each exchange's folder).
4. The window states, before the yes, the bytes and the estimated tokens a session in the project loads at start today, and after the split for a session at the root and for the largest folder.
5. Undo puts the old root `CLAUDE.md` back byte for byte and removes every file the split wrote, leaving any file brain did not write.
6. Without a yes, nothing in the project is written.

## The split

**Which projects.** A project is a folder that holds a `CLAUDE.md` at its root and that brain already knows from the person's past Claude Code sessions. A project is offered only when its root `CLAUDE.md` is at least 8,000 bytes and at least one of its paragraphs has an owner folder. Never offered: the user's `~/.claude/CLAUDE.md` (it has no folders), the vault and any folder inside it, any folder under Claude Code's `projects` folder (memory belongs to memory trim and the memory import), a root `CLAUDE.md` that is a link, is not UTF-8, holds an `@` import or holds anything `holds_secret` matches (`crates/brain-note/src/disclosure.rs:317`).

**Which paragraph goes where.** A paragraph is a run of non-blank lines. A fenced code block belongs to the paragraph it opens in, blank lines inside it included, until its closing fence (fences as the memory trim spec reads them, `2026-12-06-memory-index.md:35`). A heading line is its own paragraph and stays in the router. A path is a backticked span, with no blank inside it, that names a file or folder existing under the project root. A paragraph's owner is the deepest folder below the root that holds every path the paragraph names, so in a monorepo `crates/x/...` paths give `crates/x`, not `crates`. A paragraph that names no path, a path at the root, or paths whose deepest shared folder is the root stays in the router. A folder that already has a `CLAUDE.md` or a `CONTEXT.md`, or sits inside one that does, owns nothing. No model call: the rule is the same for every project and can be checked by script.

**What the router holds.** Every paragraph with no owner, in its order, and after them one line per owner folder naming its `CONTEXT.md`, so a session that has not opened the folder still knows where its rules live. A split that would leave the router larger than the old file is not offered.

**The count.** Bytes are counted on the files, and tokens are estimated at four bytes a token through one named constant beside `REPLY_BYTES` (`crates/brain/src/mcp.rs:144`, whose comment states that estimate). The window says "about" before every token figure. A folder's `CONTEXT.md` counts only for sessions in that folder.

**Projects also not offered:** one with a `.claude/CLAUDE.md` or a `CLAUDE.local.md` at its root, since either loads beside the root file and the count and the one live set would have to model both.

## Staging and the switch

Robin's 09:15 answer, as the chief of staff put it at 09:21: alongside means the new layout is staged where no session reads it, outside any `CLAUDE.md` or rules path, and the switch and the undo each swap it whole, so one live set exists at any time. The split is built in brain's data folder, `instructions-split/<project>/next/`, where `<project>` is the folder name Claude Code gives the project under its `projects` folder (the path with `/` as `-`). Before any write, every file the switch will replace is copied to `instructions-split/<project>/` with memory trim's numbered owner-only copies (`crates/brain/src/memory_trim.rs:176-205`), the same helper.

The switch writes in this order, each write only if the target still holds what the plan read (`replace_unchanged`, `create_new`):

1. each folder's `CONTEXT.md`. Nothing loads a `CONTEXT.md` on its own, so the old layout is still the only live set.
2. the root `CLAUDE.md`, replaced by the router. From here no old paragraph is live; folders without their import line yet load the router alone, a part of the new set.
3. each folder's `CLAUDE.md` import line.

A folder `CLAUDE.md` written before the router would load a folder's paragraphs beside the old root file, the two-sources case Robin ruled out, so the order is fixed. A pass that stops part way leaves a journal in the staging folder, and the next pass finishes the switch, or the undo, before anything else. Any write refused at any step (the root changed since the plan, or a folder `CLAUDE.md` or `CONTEXT.md` appeared) rolls the switch back whole, in undo's order, and the project is asked again only after its root `CLAUDE.md` changes.

Undo writes in the reverse order: the import lines go first, then the root `CLAUDE.md` is put back from its copy, then the `CONTEXT.md` files go. It removes only what is still exactly what brain wrote: a folder `CLAUDE.md` that is still `@CONTEXT.md`, a `CONTEXT.md` byte for byte as written. A file the person edited is left and named. A router the person edited is copied first, so their edit is kept in the numbered copies, and the old root goes back.

**Git.** The switch changes files in the working tree only; brain never runs git. A root `CLAUDE.md` that git tracks changes like any edit, and the person commits it or not.

Open question: should a project whose root `CLAUDE.md` git tracks be offered at all? A checkout or stash that reverts only the root brings back the old file beside untracked folder files, two live sets, and a commit ships the split to everyone on the repo. Recommended: offer only a root `CLAUDE.md` that git does not track or ignores, until the tracked case has its own design; a worktree is then never split, since its root file comes from git.

## Asking

Off until a yes. When a project qualifies, the daemon opens one window, titled brain, with the project's folder name and item 4's numbers, for example: "In journal, every session loads your CLAUDE.md: 21,400 bytes, about 5,400 tokens. Split by folder, a session at the root would load about 1,700 and one in src about 3,000. Your old file is kept and can be put back." Buttons: Not now, Split it. It follows the window rules memory trim set (`2026-12-06-memory-index.md:72`): Not now or a close asks again after 30 days, none where windows cannot open. It is a fourth window in the daemon's one-at-a-time coordination, added to each asker's list at `crates/brain/src/daemon.rs:715` and `:743`. The answer, the last ask and any rolled-back switch are kept per project in `instructions-split.json` in the data folder; one re-ask rule holds: 30 days after the last ask, and after a rolled-back switch only once the root file has changed. `brain instructions split on|off|undo <folder>` is for power users, tests and computers with no window, and is listed in the README as planned until it ships (`crates/brain-repo-rules/tests/rules.rs:837`).

Open question: what is the normal path to undo? A command fails VISION 3 as the only path. Recommended: undo is a second window the daemon opens once, seven days after the switch, "Keep the split instructions in journal? Keep, Put back", and the command stays for later. The alternative, an MCP tool, costs a line in server instructions that sit at the 2,048 character limit.

## Repo rules

`nothing_writes_claude_md` scans every source for the text `CLAUDE.md` and allows none. It gains one exempt file, the module that writes the split and holds the window's text, which names the file, and the exemption is tested by what it must still catch: a second file naming `CLAUDE.md` still fails, and the exempt module's own tests show it writes only a project root `CLAUDE.md` it has a yes and a kept copy for, and folder files that did not exist.

## Tests

- The one live set test (item 3): a model of Claude Code's loader (root `CLAUDE.md` and its imports at start, a folder's `CLAUDE.md` and its imports when a file in it is read), run on a fixture project at every state the switch and the undo pass through, including a stop after each write. In every state, for a session at the root and in each folder, no paragraph loads twice and no old paragraph loads beside a new file. The loader model is pinned to the 9 December probe by the Live check below, not trusted alone.
- Byte for byte: the old file's paragraphs equal the router's and the contracts' paragraphs, the added lines excepted; undo restores the old file's bytes.
- The rule: paths in one folder, two folders, a missing path, no path, a folder with its own `CLAUDE.md`, a heading.
- Skips: a link, non-UTF-8, an `@` import, a key, the vault, the projects folder, a file under 8,000 bytes.
- Consent: without a yes no file in the project changes; a typed off is never asked.

## Live check

- A headless session with an `InstructionsLoaded` hook, in a scratch copy of a split project, after the switch and after undo: at the root it logs the router only, and after reading a file in a folder it logs that folder's `CLAUDE.md` and `CONTEXT.md`; after undo it logs the old root `CLAUDE.md` only. A control session that opens nothing logs the root file only.
- On a scratch copy of the person's largest qualifying project, two fresh readers answer the same questions from the old file and from the split, as brain's own split was measured.

## Measure before release

Count, on Robin's own projects, how many qualify and what share of each root file's bytes moves out, counts only. If no project qualifies or under a fifth of the bytes would move, the trigger or the rule is wrong, and that comes back before the window ships.

## Not goals

- No rewording, merging or ordering of the person's text, and no model call.
- No split of a folder's own `CLAUDE.md`, of `.claude/rules`, or of `~/.claude/CLAUDE.md`.
- No room per folder yet. A split folder is the unit a live room could follow (`docs/omit/specs/2026-12-07-live-rooms-design.md`); naming rooms from these folders is that spec's call.
- No other tool's instruction files.
