# brain work graph, phase 2b: a graph a team shares

Status: draft design, 22 December 2026. Not planned, not built. It builds on `2026-12-21-brain-work-graph-design.md` (the graph spec) and on team sync, which is not built: on `origin/main` (`105ee05f`) `brain-sync` and `brain-relay` are interfaces with unwritten bodies behind the off-by-default `team-sync` feature (`ARCHITECTURE.md:17-18`), and draft PR 409 implements much of it. Every statement below about sync is about its design.

## Container check

- **Replicating `brain.db` or the write door's change log.** Ruled out. It makes a database with many writers: replay, versions across computers, a new record kind that older releases would skip for good, and wiping of rows. A cold review of that design found it could not converge.
- **Copying `brain.db`.** Ruled out: it holds private tables (`docs/omit/specs/2026-12-11-storage-consolidation-design.md:24`).
- **One writer per node, published as a file.** Taken. The computer that made a node is the only one whose rows say what it is. It writes a generated Markdown file into a shared folder, which team sync already plans to carry. The graph spec ruled notes out as the truth for mutable state; here the truth stays in that one computer's `brain.db` and the file is a copy of it. One writer is a convention the publisher repairs, not a lock: anyone with write access to the folder can edit or delete a file.

## Why

A promise is often owed by one person and served by others. With a graph per computer, "what is open with this person" leaves out what a teammate holds, and they go back to asking each other.

## Vision

- Principle 3: sharing is one yes or no question the person answers.
- Principle 5 (local first): every computer holds the files and reads them offline.
- Principle 6 (consent): nothing is shared until the person says so. An agent can ask and cannot share.
- It bends nothing else. The cost is in the product: nobody edits or closes another person's node.

## The design

**Publishing.** `brain work publish` puts a node in one shared folder, a name of its own because `share` already means two other things. The person answers one yes or no question, in the window the daemon opens for consent, which shows the title, done check, owner and date; an agent can ask for it and cannot answer it. A later change to any shown field of a published node asks again before it leaves. The daemon reconciles its files against its rows on each tick and after each sync pull: a file that is missing, edited or stale is rewritten, so a failed write, a crash or a teammate's edit is repaired and a CLI write cannot leave an older one in place. The file is `work/<node id>.md`, its frontmatter a closed, flat list: `id`, `publisher`, `title`, `state`, `owner`, `due`, `target_date`, `done_check`, `serves`, `answers`, `answer`, `moved_at`. Nothing else leaves: no `target`, `extensions`, evidence, follow-up, clearing row, blocker text, move history or unpublished node's id. A title or done check that sync would hold back (it looks like a secret) is refused at publish with the reason. The vault's indexing leaves `work/` out, so these files are not notes in search or in what agents read.

**Reading.** `work open` and `show` list local nodes, then files whose `publisher` is not this person, marked with their folder; `--owner` filters both on the same plain string, and a team agrees one spelling per person. They are read when asked and no table holds them. A file that does not parse, or whose name is not its `id`, is listed as unreadable and never as open or done; a conflict copy has another name and is ignored. A folder that is away is said to be away, not shown as empty.

**Asking a teammate and being answered.** The asker makes the node that waits for the answer, publishes it and arms it. The teammate makes their own node with `work add --answers <that id>`, and closes it with `work done --answer yes|no`. When the file shows `done` with `yes`, the asker's daemon closes the armed node with evidence `adapter:share:<node id>`, which releases what it blocked, as in the graph spec. With `no` it closes nothing and `work open` shows the refusal beside the waiting node. 2b's migration adds `answers` and `answer` to nodes and a `work_clears_folder` table (node, folder, since), and the 1a sweep reads both tables. No computer writes another's node.

**Who wrote it.** `publisher` and an answer are claims any member with write access could make. Naming the person an answer must come from needs team sync to say who wrote a file, which its design does not offer a reader yet. Until it does, the folder's grant is the whole of the trust, and the publishing question says so.

**Stopping.** `unpublish` stops the reconcile first and then deletes the file; teammates' copies move to their archive folder, as any synced delete does, and ids of it are dropped from other files' `serves`. Undo of a publish is an unpublish. What teammates read cannot be unread. Removing a member wipes received files, and there are no rows to wipe.

**Older releases** keep the files as ordinary notes and lose nothing.

## What this asks of phase 1a

No change to 1a's work. Files are generated from rows 1a already holds and ids are uuid v7, so two computers never make the same one. 2b adds the columns and table above and the sweep's second read, and rewrites nothing.

## Not built

Editing or closing another person's node, health or load across people, a view on a server, and sharing outside the team.

## Tests (red first, two computers over the in-memory relay)

1. A published node is listed on the other computer with the listed fields, and the file holds no other field.
2. An unpublished node, and its id named by a published one, never appear in any file.
3. A `yes` answer closes the armed node on the other computer once and releases what it blocked; a `no` closes nothing and is shown.
4. An unparseable file or a conflict copy changes no node; an edited or deleted own file is rewritten on the next tick.
5. A publish with no yes from the person writes nothing, and a changed title asks again.
6. A removed member's received files are wiped, and `work/` files do not come back from search.

## Size and date

3 to 4 days of agent work (a guess). Waits on: team sync pushing and pulling on main, phase 1a, and the maintainer's approval of this draft. No build date until team sync has one.

Open question: For the maintainer: is read-only sharing enough, where a teammate answers with their own node and never edits yours?
