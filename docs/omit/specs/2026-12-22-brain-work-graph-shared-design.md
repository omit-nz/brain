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

**Publishing.** `brain work publish` puts a node in one shared folder, a name of its own because `share` already means two other things. The person answers one yes or no question, in the window the daemon opens for consent, which shows the title, done check, owner, `due`, `target_date` and, on an answer, `answer`; an agent can ask for it and cannot answer it. 2b stores those shown values with the folder, in a `work_published` table, and the file is written from them: a change to a shown field waits there until the person says yes again, whatever rewrites the file. The other fields follow the node without asking, and the question says so. An approved answer is for the one close it was shown with: leaving `done`, or changing `answer`, empties the published answer at once, without asking. The file is `brain-work/<node id>.md`, its frontmatter a closed, flat list: `id`, `publisher`, `title`, `state`, `owner`, `due`, `target_date`, `done_check`, `serves`, `answers`, `answer`, `moved_at`. Every key is always present; `owner`, `due`, `target_date`, `done_check`, `serves`, `answers` and `answer` are empty where there is none, and empty is in each one's set. So a node closed with an answer shows `done` with an empty `answer` until the person says yes, and after a no, and that closes nothing. Nothing else leaves: no `target`, `extensions`, evidence, follow-up, clearing row, blocker text or move history. `serves` is a comma separated list of ids, since a node can serve more than one, and names only nodes published in the same folder, and a node with `answers` is published only in a folder that holds the file it answers. A file that sync would hold back (it looks like a secret) is not written, and the reason is shown.

**Keeping the file true.** On each tick and after each sync pull the daemon works from its rows, never from the files it finds. A published node's file is compared byte for byte and rewritten when missing or different. Any other file named for a local node is removed: an unpublished node's, or a conflict copy. So a failed write, a crash or a teammate's edit is repaired while the publisher's computer is running. Each file is handled on its own: one that cannot be written, such as a folder in its place, is reported on its node and stops no other.

**Not notes.** The index leaves out every `.md` file directly in a folder named `brain-work` whose name starts with a uuid, wherever in the vault it is. That takes in a conflict copy, `<uuid> (conflict, ...).md`, and leaves a person's own notes in a folder of that name searchable. The rule belongs to the index and not to the vault walk, because draft PR 409 finds the files to send with that walk (`folder/local.rs`).

**Reading.** `work open` and `show` list local nodes, then the files whose id is no local node's, marked with their folder; `publisher` is shown and decides nothing. `--owner` filters both on the same plain string, and a team agrees one spelling per person. Files are read when asked and no table holds them. The reader is its own and strict, not the note parser, which never fails: an unknown, repeated or missing key, a value outside its set, any body, a name that is not the `id`, or something other than a file at that name is listed as unreadable and never as open or done. A conflict copy has another name and is ignored. A `serves` chain followed through files visits each node once. A folder that is away is said to be away, not shown as empty.

**Asking a teammate and being answered.** The asker makes the node that waits for the answer, publishes it and arms it. The teammate makes their own node with `work add --answers <that id>`, publishes it in the same folder, and closes it with `work done --answer yes|no`, whose answer leaves only once their person says yes. The sweep reads only files whose id is no local node's. When one that answers the armed node shows `done` with `yes`, and none that answers it shows `no`, the asker's daemon closes the node with evidence `adapter:share:<node id of the answer>`, which releases what it blocked, as in the graph spec. With `no` it closes nothing and `work open` shows the refusal beside the waiting node. No clock is compared, since `moved_at` is another computer's: to ask again, make a new node. 2b's migration adds `answers` and `answer` to nodes and a `work_clears_folder` table (node, folder), and the 1a sweep reads both tables. A row there lives as a `work_clears` row does, and also goes when its node is unpublished. No computer writes another's node.

**Who wrote it.** `publisher` and an answer are claims any member with write access could make. So a forged or edited file can close an armed node, release what waited on it, or show work that is not there; and while the publisher's computer is off, a deleted or changed file hides real work or a refusal. `work undo` reopens a wrongly closed node until something else writes to it; repairing the file does not. Naming the person an answer must come from needs team sync to say who wrote a file, which its design does not offer a reader yet. Until it does, the folder's grant is the whole of the trust, and the publishing question says so.

**Stopping.** `unpublish` removes the publication and then the files named for the node; teammates' copies move to their archive folder, as any synced delete does, and the id leaves other files' `serves`. Undo of a publish is an unpublish. What teammates read cannot be unread. Removing a member wipes the received files that are still as sync wrote them; archived and hand-edited copies stay. There are no work rows to wipe.

**Older releases** keep the files as ordinary notes, searchable and read by agents, and lose nothing. The index rule therefore ships no later than the first release with team sync.

## What this asks of phase 1a

No change to 1a's plan. Files are generated from rows 1a already holds and ids are uuid v7, so two computers never make the same one by chance. 2b adds the columns and tables above, the sweep's second read, and in 1a's applier the removal of a `work_clears_folder` row; it rewrites no data.

## Not built

Editing or closing another person's node, health or load across people, a view on a server, and sharing outside the team.

## Tests (red first, two computers over the in-memory relay)

1. A published node is listed on the other computer with the listed fields, and the file holds no other field.
2. An unpublished node never appears in a file, and neither does its id or the id of a node published in another folder.
3. A `yes` answer closes the armed node on the other computer once and releases what it blocked; a `no` closes nothing and is shown, also beside a second file that says `yes`.
4. An unparseable file, an unknown key or a conflict copy changes no node; an edited or deleted own file is rewritten on the next tick; a folder in one file's place stops no other.
5. A publish with no yes from the person writes nothing. A changed title asks again, and deleting the file before the yes brings back the old title.
6. A file that claims a local node's id, or this person as `publisher`, neither hides a node nor closes one.
7. A node that left `locked` or `active`, or was unpublished, is not closed by an answer.
8. A removed member's unedited received files are wiped, and the uuid-named files in `brain-work/` are sent but do not come back from search, while a person's own note in such a folder still does.
9. An answer an agent gives is in no file until the person says yes to it; until then the file reads `done` with an empty `answer`, is readable, and closes nothing. After an approved `yes`, an undo of the close, or a close with `no`, leaves no `yes` in the file before the person is asked again.
10. A published node with no due date, owner or parent is listed on the other computer.

## Size and date

3 to 4 days of agent work (a guess). Waits on: team sync pushing and pulling on main, phase 1a, and the maintainer's approval of this draft. No build date until team sync has one.

## Open questions for the maintainer

1. Is read-only sharing enough, where a teammate answers with their own node and never edits yours? Recommended: yes.
2. A `yes` or `no` waits for the person's own yes before it leaves, asked in the same window with `answer` as a shown value, so an agent cannot answer for them. Is that the right cost for each answer? Recommended: yes.
3. May an answer in a file close a node by itself, given that any member can forge one? Recommended: yes, as drafted, since the folder is the team and the close can be undone.
