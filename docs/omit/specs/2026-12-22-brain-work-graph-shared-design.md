# brain work graph, phase 2b: a graph a team shares

Status: draft design, 22 December 2026. Not planned, not built. It builds on `2026-12-21-brain-work-graph-design.md` (the graph spec) and on team sync, which is not built: on `origin/main` (`105ee05f`) `brain-sync` and `brain-relay` are interfaces with unwritten bodies behind the off-by-default `team-sync` feature (`ARCHITECTURE.md:17-18`), and draft PR 409 implements much of it. Every statement below about sync is about its design.

## Container check

- **Nodes as Markdown files in a shared folder**, which team sync already plans to carry. Ruled out for the reasons the graph spec rules notes out: no closed schema, no atomic check, and two writers of one line become a conflict copy (`crates/brain-sync/src/merge.rs:1-9`).
- **Copying `brain.db`.** Ruled out: it holds private tables, and the storage consolidation design already forbids whole-file copying and asks for an explicit per-table rule (`docs/omit/specs/2026-12-11-storage-consolidation-design.md:24`).
- **Replicating the write door's change log through the shared folder's signed log.** Taken. The door already records each change with writer, before and after, and the log already orders, signs and seals. No server, merge engine or second log is added.

## Why

A promise is often owed by one person and served by others. With a graph per computer, "what is open with this person" leaves out what a teammate holds, and they go back to asking each other.

## Vision

- Principle 3: no new command to share day to day. Sharing a node is one question answered once.
- Principle 5 (local first): every computer holds the whole shared graph and reads it offline. The relay carries sealed entries and sees no title or name.
- Principle 6 (consent): nothing is shared until its owner says so. Removal wipes received rows as it wipes received files.
- It bends principle 5 in one way: a write made offline to a shared node can be refused when it meets an earlier one, and the writer is told.

## The design

**A space.** Each node has a `space`: empty for personal (every node made before 2b), or the id of one shared folder. A migration adds the column; it only adds. A node is shared by moving it into a space, asked once, and it does not move back: what teammates received cannot be unsent.

**What travels.** For shared nodes: `work_nodes`, `work_edges`, `work_moves` and `ruling_links` rows, and pools, which belong to one space. What stays on its computer: `work_clears`, `follow_up_post`, and the rooms they name (room posts are private notes and team sync leaves them out, `crates/brain-sync/src/folder.rs:33-48`).

**Links across spaces.** A personal node may serve or wait on a shared one, and that edge stays local. A shared node's `blocker_ref` and edges stay inside its space, so no teammate holds a pointer to what they cannot read. `ruling_links` in a space may name only a rule note in that folder.

**How it travels.** One batch of the write door is one signed entry of a new record kind in the folder's log: the changes as the door logged them (record, verb, expected version, after). A batch must fit an entry's limits (`crates/brain-seal/src/changes.rs:11-12`); a larger one is refused when written. A receiver applies it through the same door and applier, so the same CHECKs and cycle rules hold.

**Two writers, one version.** The log is a hash chain and a commit that lost the race is refused (`crates/brain-wire/src/body.rs:54-62`), so each folder has one order. A computer applies its own write at once and queues it. When the push is refused it takes its queued batches back (undo), applies the others' entries, then replays its own in order. A replayed batch whose expected version no longer holds is dropped, whole, and its writer sees "not applied, this moved first" with the node as it is now. Every computer reaches the same rows because every computer applies the same order. An entry that breaks an invariant on arrival (two edges that make a cycle together) is dropped the same way, by everyone.

**Who an owner is.** In a space, `owner` holds a person id from the team log (`crates/brain-seal/src/roster/team.rs:21-36`), shown as that person's name; a computer finds its own person through its device. A partner, who has no team log entry, can read and cannot own. Personal nodes keep the name string. Pool load in a space counts the space's active nodes.

**Who closes a waiting node.** Only a computer that armed it, since `work_clears` does not travel. Its close travels as an ordinary batch. If another close got there first, this one is stale and dropped.

**Undo** stays as the door has it: a new batch of inverses, by the writer or a person, refused when a later batch touched the record. It travels like any other.

**Older releases.** An unknown tag fails the whole entry (`crates/brain-seal/src/payload.rs:165-195`), and draft PR 409 skips such an entry and moves past it, so an older client would lose graph changes for good. Team sync has not shipped: the record kind has to be defined, or a kept-for-later rule added, before its first release. This is the one thing 2b asks of team sync now.

## What this asks of phase 1a

Nothing new. Row ids are uuid v7, no row is keyed on a rowid or local path, and the door logs writer, before and after. The 2b migration adds `space` and nothing is rewritten.

## Not built

Sharing with someone outside the team, per-node permissions inside a space (the folder's grant is the permission), a browser view on a server, and moving a node back to personal.

## Tests (red first, two computers over the in-memory relay)

1. A shared node written on one computer is read on the other with the same rows, and a personal node never leaves: the sealed entries are opened and searched.
2. Both write one version offline: one order, one winner, identical rows on both, the loser told.
3. Two edges that make a cycle together: both computers drop the same one.
4. A removed computer's received rows are wiped with its received files.
5. A follow-up and a clearing row never appear in an entry.

## Size and date

About 4 to 6 days of agent work, a guess with no measured basis. It waits on: team sync pushing and pulling on main, the record kind agreed with it, phase 1a, and the maintainer's approval of this draft. No build date can be given until team sync has one.

## Calls made here

- A space is a shared folder, so membership, keys, removal and wiping are team sync's and are not built twice.
- Log order decides a clash; there is no field merge.
- Sharing a node is one way.

Open question: For the maintainer: is one-way sharing right (a shared node never becomes personal again)?
