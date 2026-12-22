# brain work graph, phase 2b: a graph a team shares

Status: draft design, 22 December 2026. Not planned, not built. It builds on `2026-12-21-brain-work-graph-design.md` (the graph spec) and on team sync, which is not built: on `origin/main` (`105ee05f`) `brain-sync` and `brain-relay` are interfaces with unwritten bodies behind the off-by-default `team-sync` feature (`ARCHITECTURE.md:17-18`), and draft PR 409 implements much of it. Every statement below about sync is about its design.

## Container check

- **Replicating `brain.db` or the write door's change log.** Ruled out. It makes a database with many writers: replay, versions across computers, a new record kind that older releases would skip for good, and wiping of rows. A cold review of that design found it could not converge.
- **Copying `brain.db`.** Ruled out: it holds private tables (`docs/omit/specs/2026-12-11-storage-consolidation-design.md:24`).
- **One writer per node, published as a file.** Taken. The computer that made a node is the only one that writes it. It writes a generated Markdown file into a shared folder, which team sync already plans to carry, and everyone else only reads it. The graph spec ruled notes out as the truth for mutable state; here the truth stays in that one computer's `brain.db` and the file is a copy of it.

## Why

A promise is often owed by one person and served by others. With a graph per computer, "what is open with this person" leaves out what a teammate holds, and they go back to asking each other.

## Vision

- Principle 3: sharing is one yes or no question the person answers.
- Principle 5 (local first): every computer holds the files and reads them offline.
- Principle 6 (consent): nothing is shared until the person says so. An agent can ask and cannot share.
- It bends nothing else. The cost is in the product: nobody edits or closes another person's node.

## The design

**Publishing.** `share` puts a node in one shared folder. From then on the door, after each batch that changes it, rewrites `work/<node id>.md` there. The person answers yes before the first write. The frontmatter is a closed, flat list: `id`, `title`, `state`, `owner`, `due`, `target_date`, `done_check`, `serves`, `answers`, `moved_at`. Nothing else leaves: no `target`, `extensions`, evidence, follow-up, clearing row, blocker text, move history or personal node's id. `serves` and `answers` name only published nodes. A title or done check is the person's own words and is shown in the question.

**Reading.** `work open` and `show` list local nodes, then published nodes from other people, marked with the folder they came from. They are read when asked; no table holds them. A file whose fields do not parse, or whose name is not its `id`, is listed as unreadable and never as open or done. A conflict copy has another name, so it is ignored, and the publishing computer's next write is the truth.

**Asking a teammate and being answered.** The asker makes the node that waits for the answer, shares it, and arms it. The teammate sees it, makes their own node with `answers: <that id>`, and when it is `done` and published, the asker's daemon closes the asker's node with evidence `adapter:share:<node id>`, which releases whatever it blocked, as in the graph spec. A 2b migration lets a clearing row watch a shared folder for an answer, beside a room. No computer writes another's node.

**Who wrote it.** An answer counts from any member with write access to the folder. Naming the person an answer must come from needs team sync to say who wrote a file, which its design does not offer a reader yet. Until it does, the folder's grant is the whole of the trust, and the sharing question says so.

**Stopping.** `unshare` deletes the file; teammates' copies move to their archive folder, as any synced delete does. What they read cannot be unread. Removing a member wipes received files, and there are no rows to wipe.

**Older releases** keep the files as ordinary notes and lose nothing.

## What this asks of phase 1a

Nothing. Files are generated from rows 1a already holds. Ids are uuid v7, so two computers never make the same one. 2b adds columns (the folder a node is shared into, what a clearing row watches) and rewrites nothing.

## Not built

Editing or closing another person's node, health or load across people, a view on a server, and sharing outside the team.

## Tests (red first, two computers over the in-memory relay)

1. A shared node is listed on the other computer with the listed fields, and the file holds no other field.
2. A personal node, and a personal id named by a shared node, never appear in any file.
3. An answer published on one computer closes the armed node on the other once, and releases what it blocked.
4. A hand-edited or conflicting file changes no node; an unreadable one is listed as such.
5. `share` by an agent without the person's yes writes nothing.
6. A removed member's received files are wiped.

## Size and date

2 to 3 days of agent work (a guess). Waits on: team sync pushing and pulling on main, phase 1a, and the maintainer's approval of this draft. No build date until team sync has one.

Open question: For the maintainer: is read-only sharing enough, where a teammate answers with their own node and never edits yours?
