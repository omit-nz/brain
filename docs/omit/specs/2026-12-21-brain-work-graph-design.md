# brain work graph: promises, work and rules kept by brain, with schedule health computed

Status: design, 21 December 2026. Phase 1a planned, not built. Written against brain `origin/main` (`af08b995`) and the open specs for the CRM (PR 369) and the local web host (PR 395), read as they stood that day. Grounded in three spikes run on 21 December: the read of brain's own code (A), a backtest over real pull request cycle times (B) and a rubric test over merged tasks and coordination history (C). The evidence is quoted where it decides something; nothing in this spec names a client or carries a figure from one.

Public-repo safe: examples are a made-up service business and a software team, never a real vault.

## Container check

Does the existing container do this with near-zero code?

- **Notes with frontmatter** (the container brain is built on). Ruled out for the mutable part by spike A. The parser never fails and keeps unknown keys byte for byte (`crates/brain-note/src/frontmatter.rs:1-2`, `note.rs:124-127`), so a closed schema cannot be enforced there. It cannot read or write a nested map (`frontmatter.rs:24,155,296-299`). `status` is a two-state CHECK (`store/0001_store.sql:46`). A lock check done read-then-write is a race across processes, because the compare-and-swap is two steps (`crates/brain-platform/src/fs.rs:108-109`) and sync resolves two writers of one line as a conflict copy (`crates/brain-sync/src/merge.rs:1-2`). A rule, though, is exactly a note, so rules stay notes (below).
- **Separate vaults or an OS boundary for client isolation.** Used: isolation is per vault, as brain does today. Floors are off in every release build (`crates/brain-note/src/floor.rs:13-29`), so no tenant column is added and none is promised.
- **A new database file or a derived cache.** Ruled out. The graph is a namespace (`brain_work/`) in the existing `brain.db`, as `brain_hours/` is. Health is computed on read from those rows; a projection in `cache.db` waits for a measured trace that shows the read is slow. The proposal put health in `cache.db`; this spec does not, because a graph of some hundreds of nodes is read in one query.
- **Deleting code instead of adding it.** The proposal's four node types collapse to two tables, and its Phase 3 engine is not specified here (see Scope). A commitment is not a second kind of node: it is a node with a due date that other nodes serve. The special case disappears.

So the answer is: one new truth table set in `brain.db`, rules stay notes, nothing derived is stored.

## Why

A plan is hand-edited in several places that drift: a roadmap file, rulings written in chat, and a schedule one person carries in their head. Spike B found that dated promises slip mostly through tooling and dependencies, not through outside waits. Spike C found that a person is asked far more often than there are real decisions to make, and that answers often leave no record. Non-code work misses for the same reason code work does: a missing completion check ("approval queued" counted as "sent"), not a wrong size estimate.

The same mechanics run any workload: a hard date, things that must happen before it, a decision someone must make, finite attention. So the graph is domain-agnostic, and software delivery is one adapter beside others.

## Vision

- Principle 3 (no commands for the person). The person reads promises and answers decisions in a browser view; an agent does the rest through tools.
- Principle 5 (local first). The graph lives in `brain.db` on the person's computer. Nothing leaves it.
- Principle 6 (consent). A dropped node stays in history, and every write is a batch that can be undone. Undoing the batch that created a row removes the row; the batch log keeps what it held, so the log is the archive.
- Principle 9 (model agnostic). Health, tier and every threshold are rules in code. A model may fill a node in; it never decides a state, a health or a tier.

Bends principle 3 until the view ships, and touches principle 7 (below): in Phase 1a and 1b the person has only the `brain work` commands and the agent's read tool, and the browser view arrives in 1c (as a static page before the host exists) and the editable one in Phase 2. It bends nothing else. Principle 1 is not touched because the graph adds no second list of anything a person already keeps: rules stay their notes and roadmap items stay the map's files. Principle 2 because health is computed on read, and the background work is a held room post and one check on the 30 second tick the daemon already runs for held posts, which reads no room while no node waits on an answer and runs beside the daemon's loop, so no hook, save or session waits on it. Principle 4 because Phase 1 ships the whole path (write, health, view) before any tuning. Principle 7 is touched, so it gets a test and not a claim: `room post --replaces` writes one frontmatter key on a room post and `room read` reads it, so the search regression gate runs on that task and the results of a query with no `supersedes` anywhere must not change. Principle 8 because the spec is design only and no public line changes until a release carries it.

## Goals

- Promises with hard dates, the work that serves them, and the order it must happen in, held once.
- Health ("on track", "watch", "at risk") computed from observed durations and never typed.
- Invariants the database enforces: no lock without an owner, no block without a reason, no active work without a way to know it is done.
- Active rules (decisions) linked to the work they bind, so a superseded rule marks that work.
- A read-only view of promises, decisions waiting and load, then an editable one (Scope has the dates and what the second carries).
- Rooms stop carrying schedules and status: they carry exceptions and node ids.

## Non-goals

- Story points, timesheets or any estimate a person types. Durations are observed.
- Auto-tuned thresholds, human capacity calibration, an efficiency pass, momentum auto-slotting, calendar density and the opportunity node (Phase 3, its own spec after a spike on sparse human data).
- A tenant column, or sync of the graph between computers, in phases 1 and 2 (the CRM spec makes the same cut; a shared graph is phase 2b, below).
- A model-written classification of tier or health.
- Building the software adapter inside brain: it is a thin client of the graph API and lives with the repo it serves.

## Anti-goals

- A health or date that a hand edit can contradict.
- Two lists of the same items both edited by hand (the failure the CRM spec names for companies, repeated here for roadmap items).
- A coding word in the core: if the graph only works for repositories, it has failed even if it ships.
- A person notified more than once a day by default.

## What exists (read, not built)

- **The store.** `brain.db` truth and `cache.db` rebuildable (`crates/brain-index/src/files.rs:4-6`); migrations add only, with an upgrade fixture per release (`store/0001_store.sql:1-3`); namespaces `brain_activity/`, `brain_sessions/`, `brain_hours/`. Writes use `BEGIN IMMEDIATE` (`store.rs:323` and six more) and WAL with a 5000 ms busy timeout (`db.rs`, `BUSY_MS`).
- **A typed crate beside the notes.** `brain-hours` holds typed tables with closed CHECK enums (`crates/brain-hours/migrations/brain_hours/0001_hours_truth.sql`). The work graph copies its shape.
- **Rules as notes.** `kind: rule` (`crates/brain-note/src/note.rs:16-31`). A superseded rule is marked by `overtaken_by`, computed at read time over kept notes (`crates/brain-index/src/recent.rs:209-274`, `search.rs:1008-1045`). The `supersessions` table has no writer. There is no event when a rule is overtaken.
- **Rooms.** `rooms/<name>/`, a private note per post, post kinds `status`, `ask`, `red`, `person` (`crates/brain/src/room.rs:44-55`). A post can be held for a time with `--at` (`2026-12-16-dated-room-post-design.md`, merged): the daemon posts it, once, when it is due.
- **The CRM spec (PR 369).** One write door `crm::write` in one transaction; `batches(writer_kind, writer, at, label, request, undoes)` and `changes(batch, record_kind, record, verb, before, after)`; a `version` per record, a stale write refused with the record as it is; undo as a new batch of inverses; guarded changes as `requests` the person answers. It lists "Tasks" as a non-goal ("a task is a note"). Its batch and change tables are already generic over `record_kind`.
- **The web host spec (PR 395).** The daemon serves local views on loopback, behind a one-time launch code and a bearer session; a view is one entry in `crates/brain/src/web/views.rs` with its files and the routes it may call, each marked read or change; every change is a `POST` with a session; note text is shown as text.

## Reuse

Named before any new code.

| Need | Reuse | New code |
|---|---|---|
| Batches, changes, undo, version check, guarded requests | PR 369's Q6 and Q7, with two added columns, `batches.seq` and `changes.version`; its tables take `record_kind = 'work'` | only those columns; see "Shared write door" below |
| Typed truth tables with CHECK enums, migration namespace, upgrade fixture | the `brain-hours` crate shape | `crates/brain-work/` migration `brain_work/0001` |
| Timers for follow-ups and external waits | the held room post (`brain room post --at`), merged | none: a blocked node with a `follow_up_at` schedules one post at the moment it blocks |
| Browser view, session, caps, views table | PR 395's host | one `views.rs` entry and its static files |
| Ids, JSON, SQLite | `uuid`, `serde_json`, `rusqlite`, already in `Cargo.lock` | none |
| Longest path over a DAG; nearest-rank quantile | none worth a crate: `petgraph` is not in the lockfile and the two functions are about 20 and 10 lines | inline, with tests |
| Backtest of health thresholds | spike B's method (rolling P80, 1.5 times promise buffer, 40 percent drift guard) | the plan commits a small fixture of anonymised durations and re-runs the method as the acceptance test |
| A reader for "where did X get to" | an answerer session (a room post that starts a bounded read-only session), specified separately | none here: the graph only gives them `brain work show` and a read tool |
| Roadmap items | the feature map of the repo that owns it (one file per item, status computed, never stored) | an adapter in the repo that owns the map, not in brain |

Searched and found nothing to reuse: there is no kanban, roadmap or critical-path code to carry over, and the lockfile holds no graph or statistics crate.

## Shared write door (a reconciliation, not an open question)

PR 369 and this spec both need a write door that makes a batch, checks versions and can undo. Two copies would drift, so there is one: PR 369's Q6 and Q7 as written, with two added columns, `batches.seq`, which holds write order, and `changes.version`, the version a change was made from, and one added rule, that an undo is not itself undone. Neither is built. What that means for this spec:

- `batches`, `changes` (the only one of the two that carries `record_kind`), the writer rule and the guard table are 369's. `work` takes `record_kind = 'work'`; its verbs join 369's guard table (Q7: a verb not named is refused to agents); the door is `records::write` with an applier for each kind, and a repo rule holds every write to the `work_*` tables to brain-work's applier. The door's tables migrate where 369's plan puts them (the `store` namespace); this spec's `brain_work/0001` creates only `work_*`.
- If 369's plan has not landed when this one starts, task 2 builds the Q6 slice to 369's text (batches, changes, the version check, undo, the writer rule) and the CRM plan deletes its copy. The outbox, requests and approver are not part of that slice. Phase 1 needs none of them, because Phase 1 has no guarded verb.
- What this spec asks of PR 369: one paragraph saying the door serves more than the CRM and that `record_kind` also takes `work`. If it is not there when the door is built, the door is built to Q6's text as above.

Not reused from 369: its Tasks non-goal stands for people's own to-dos, which stay notes. A work node is an owed outcome with a date or a place in a chain to one; the README says so.

## The design

### Storage: `brain_work/` in `brain.db`

Two kinds of thing exist, work and pools. Rulings stay notes.

```sql
CREATE TABLE work_pools(
  id   TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('agent','human','external')),
  cap  INTEGER NOT NULL CHECK (cap >= 0)      -- concurrent active nodes; external has no cap (0)
) STRICT;

CREATE TABLE work_nodes(
  id            TEXT PRIMARY KEY,             -- uuid v7
  title         TEXT NOT NULL,
  tier          TEXT NOT NULL DEFAULT 'brief' CHECK (tier IN ('direct','brief','full')),
  state         TEXT NOT NULL DEFAULT 'queued'
                CHECK (state IN ('queued','locked','active','blocked','done','dropped')),
  pool          TEXT REFERENCES work_pools(id),
  owner         TEXT NOT NULL DEFAULT '',
  target        TEXT NOT NULL DEFAULT '',     -- what the work touches: a quote, an account, a document, a folder
  target_date   INTEGER,                      -- ms; the owner's own date
  due           INTEGER,                      -- ms; a hard date owed. A node with a due date is a promise.
  done_check    TEXT NOT NULL DEFAULT '',     -- trimmed on write
  blocker_class TEXT CHECK (blocker_class IN
                ('owner_decision','external_wait','dependency','missing_ruling','tooling_ci','tooling_access')),
  blocker_ref   TEXT NOT NULL DEFAULT '',     -- the blocking node's id for the three node classes, else a reason
  follow_up_at  INTEGER,
  follow_up_post TEXT NOT NULL DEFAULT '',    -- id of the held room post that nudges at follow_up_at
  adapter_kind  TEXT NOT NULL DEFAULT '',
  adapter_ref   TEXT NOT NULL DEFAULT '',
  extensions    TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(extensions)),
  version       INTEGER NOT NULL DEFAULT 0,
  created_at    INTEGER NOT NULL,
  -- the invariants, as the database's own, not a code path:
  CHECK (state IN ('queued','dropped')
         OR (trim(owner, ' ' || char(9) || char(10) || char(13)) <> '' AND trim(target, ' ' || char(9) || char(10) || char(13)) <> '' AND target_date IS NOT NULL)),
  CHECK (state IN ('queued','dropped') OR trim(done_check, ' ' || char(9) || char(10) || char(13)) <> ''),
  CHECK (state <> 'blocked' OR (blocker_class IS NOT NULL AND follow_up_at IS NOT NULL AND trim(blocker_ref, ' ' || char(9) || char(10) || char(13)) <> '')),
  CHECK (state = 'blocked' OR (blocker_class IS NULL AND blocker_ref = '' AND follow_up_at IS NULL AND follow_up_post = ''))
) STRICT;

CREATE TABLE work_edges(
  id        TEXT PRIMARY KEY,
  from_node TEXT NOT NULL REFERENCES work_nodes(id),
  to_node   TEXT NOT NULL REFERENCES work_nodes(id),
  kind      TEXT NOT NULL CHECK (kind IN ('serves','blocks')),
  UNIQUE (from_node, to_node, kind),
  CHECK (from_node <> to_node)
) STRICT;

CREATE TABLE work_moves(                       -- append only; the source of every duration
  id            TEXT PRIMARY KEY,
  node          TEXT NOT NULL REFERENCES work_nodes(id),
  from_state    TEXT NOT NULL CHECK (from_state IN ('queued','locked','active','blocked','done','dropped')),
  to_state      TEXT NOT NULL CHECK (to_state IN ('queued','locked','active','blocked','done','dropped')),
  blocker_class TEXT CHECK (blocker_class IN ('owner_decision','external_wait','dependency','missing_ruling','tooling_ci','tooling_access')), -- the class in force on the side being left
  at            INTEGER NOT NULL,
  evidence      TEXT NOT NULL DEFAULT '',     -- what closed it: a room post id, an adapter reference, a file hash
  batch         TEXT NOT NULL
) STRICT;

CREATE TABLE work_clears(                      -- a node that closes itself when an event arrives
  node   TEXT PRIMARY KEY REFERENCES work_nodes(id),
  room   TEXT NOT NULL,                        -- the room to watch
  author TEXT NOT NULL,                        -- the post that clears it must come from this author
  since  INTEGER NOT NULL                      -- only a post after this counts
) STRICT;

CREATE TABLE ruling_links(                     -- made by 1b's migration, not by 1a's first
  rule_note TEXT NOT NULL,                     -- the rule note's stable id, never a file stem
  node      TEXT NOT NULL REFERENCES work_nodes(id),
  PRIMARY KEY (rule_note, node)
) STRICT;
```

- `serves`: this node is part of that one (a task serves a promise, or a larger task). `blocks`: this node must finish before that one starts. An outside wait is a node in an `external` pool, measured like any other (see decisions below).
- A **promise** is a node with `due` set that other nodes serve or block. A node with no `due` and no `serves` edge is unattached work and ages out (Phase 3 hygiene; until then it is only listed).
- `done_check` is required before `locked` on every tier, `direct` included (spike C: the one non-code misroute in the sample was a missing check, not a wrong tier).
- **States.** `queued` is unclaimed (a released node keeps its owner, target and date, and stays in that owner's `work open` as `queued`). `locked` is claimed by an owner for a target and date, not yet started. `active` is being worked. The allowed moves, enforced by the door and tested: `queued` to `locked`; `locked` to `queued` (release) or `active`; `active` to `blocked`; `blocked` back to `active` (`unblock`, which also removes the `blocks` edge from its blocker to the node, however it was added, so that a blocker worked around cannot keep the node from being `done`; or its blocker closing); `locked` or `active` to `done` (an event can finish work nobody started, and such a node has no `active` time, so it gives no cycle sample; a `blocked` node is unblocked first); any open state to `dropped`. No write may leave an open node with a path of edges, `blocks` or `serves`, to a `done` node, or a `blocked` node whose blocker is `done`: a `done`, a `link` or an undo that would is refused, and a `dropped` node in the middle of a path does not break it. `done` and `dropped` are final: a reopened item is a new node. `work start` is refused while an open node leads into the node over `blocks`. It is `queued` to `locked` to `active` in one batch, or `locked` to `active` for a node already claimed, so every node that ran has a `locked` move.
- `state` on the node is the truth; `work_moves` is the log the door writes in the same transaction, and health reads durations from it. A test asserts the two never differ after any verb. The log is append only to every writer except undo, which removes the rows its own batch added, as PR 369's Q6 does; an undo batch is not itself undone, since a redo would change a state with no move to show it; a dropped node stays, and no node or move is otherwise deleted. A `work_clears` row is a waiting instruction and not history: the door removes it when its node leaves `locked` or `active`, and undo does not restore it.
- Every write is `UPDATE ... WHERE id = ? AND version = ?`, then `version + 1`. Zero rows changed means the node moved: the write is refused with the node as it is now (PR 369 Q6's rule). A change to an edge, a `ruling_links` row or a `work_clears` row raises the version of each node it hangs off, and every version a write checks is the caller's or one read inside its own transaction. A move writes one `work_moves` row in the same transaction. An edge that would close a cycle, over `blocks` and `serves` taken together, is refused in the same transaction (a recursive query).
- **A decision is a node.** A question for a person is a `direct` node in that person's human pool, `owner` the person who must answer, `done_check` "answer recorded", and it `blocks` the work that waits on it (no 1a verb creates a pool, so pools are empty in 1a and a decision node has none until they arrive). The same holds for any dependency and for an outside wait (a supplier, a client's reply): the blocker is a node, in a pool of kind `human` or `external`. The asker adds the decision node and locks it for the person, so that it can be closed. `work block` takes the blocking node's id (`blocker_ref`), refuses one that is `done` or `dropped`, and writes the `blocks` edge in the same batch, or keeps the one already there (from `link`), against the blocking node's version too, so a `done` computed before the block is refused as stale. When the blocking node goes `done`, each node `blocked` with it as `blocker_ref` returns to `active` in the same batch and its follow-up is cancelled: the answer unblocks the work and does not finish it. A `drop` releases nothing, since no answer is coming: the node stays `blocked`, `work open` shows its blocker as dropped, and its follow-up still fires. The classes `owner_decision`, `external_wait` and `dependency` must name a node, the others name a reason. So "decisions waiting on this person" is the open decision nodes they own, and an answer time is the decision node's `done` move minus its creation. Spike C's gap (unrecorded answers) cannot recur, because the answer is the node closing. In 1a a closed node is never consent: any agent may close one, and nothing may act on it as an answer. `show` says who closed a node, read from the writer of the batch that closed it and never from its evidence: an agent session, a post under an author's name, a terminal, or not known. None of these proves the person, so none prints as the person. A decision asked of the owner that an agent closed reads "closed by an agent, not answered by you", on the node and on each open node it released in `open`. That only the person closes what was asked of them is its own spec after 1a, and it lands before anything reads a node as a yes.
- `extensions` is JSON the core stores and returns and never reads. A repo rule in `crates/brain-repo-rules` (in the shape of `only_the_daemon_grants_a_share`) fails any read of that column outside the adapter-facing API, and a scoped vocabulary test fails the words `repo`, `branch`, `pr`, `merge`, `deploy`, `commit` in `crates/brain-work/` schemas, enums and view files. The test is scoped to that crate because brain-sync legitimately says "commit" and "merge" (`crates/brain-sync/src/merge.rs:1`).
- Names: the proposal's `commitment`, `ruling` and `opportunity` are not tables. In views a promise reads "Promise", a node "Active task", a rule "Standing rule".

### Rules (decisions) stay notes

A rule is a `kind: rule` note. A node is bound by it through `ruling_links`, keyed by the note's stable id, not its file stem (a stem that two notes answer silently links nothing: `recent.rs:199-205,222-228`). A node is **stale-ruled** when any linked rule is overtaken. That is computed at read time with the existing `overtakers` logic. No trigger and no push in Phase 1: spike A found that `overtaken_by` is a read-time mark with no event, and building the push is its own work. Phase 2 posts one exception to the node's owner when a read finds a node newly stale-ruled; until then it appears in the "needs you" band. `rule_note` is `store.notes.id` (`store/0001_store.sql:29`).

An executor checks `stale_rulings` before starting a node and stops when it is not empty. That is a rule in the agent verbs (`work start` refuses with the rule named), not an honour system.

**Standing promises (1b, added 22 December).** A promise with no date ("this will never be kept there") is not owed work, so it is not a node: it is a rule note. Its body holds the exact words, who they were said to and when, and `source` names the message. The gap is that a live rule warns nobody who has not linked it. The planning proposal gave a ruling an `applies_to`, which this design had dropped; matching it against a node's `target` is new here.

- **Format and author.** `applies_to` is a block list of targets. A person or an agent writes the file; `correct` is not the way to replace one, a new note with `supersedes` is. A rule's targets are its own, or if it states none those of every rule it overtakes, taken from the nearest rule back along each chain that states a list, all of them together where there is more than one (a stated empty list means none, and ends its chain), so a replacement cannot drop the warning by silence, `correct` included. The no-ai mark is inherited further: a rule is no-ai if it, or any note reachable along `supersedes` or `corrects` written in it or in a note so reached, is marked (unreadable tags count as marked). The links are followed as written, to a note of any kind, folder or date, and not through the overtaken relation below. A loop ends, since each note is visited once. A link that cannot be followed (no note answers it, more than one does, or the note cannot be read) counts as marked, so doubt hides the words. A newer note that states no tag does not end that.
- **Live.** A kept `kind: rule` note of the configured vault that no other such note overtakes. Only those notes retire a rule: which rules are overtaken is worked out over that set alone, here and for the stale mark, so a correction in the inbox or a note of another kind changes neither. To end a rule on purpose is a kept rule that supersedes it with `applies_to: []`. An inbox note blocks nothing. The `brain` crate reads the rule notes at each `work start` and passes them in; no index column. If it cannot read them, `start` refuses and says so.
- **Refusal and link.** `work start` refuses a node whose `target` a live rule applies to until the node is linked with `work link <node> --rule <note id>`, and the refusal prints the words and source (for a rule marked no-ai, only its id). A rule link hangs off its node: it takes the caller's version, raises it and is undone with its batch; it is no edge, so it needs one node that is neither `done` nor `dropped` rather than two, and the edge refusals do not touch it. The same link clears a stale rule: a node is stale-ruled when a linked rule is overtaken and the node is not linked to every live rule that its chain of replacements ends in; the rules in between need no link. This replaces the stale test above.
- **Read.** `work show <node>` prints every linked rule with its words and source; `work show rule:<note id>` lists the nodes it binds. A no-ai rule, inherited mark included, still blocks, but only its id is printed, never its words or source, and the same for every linked rule in its chain.
- **Limits.** Targets match as exact strings. An order nobody entered as a node is not seen. Only `start` checks, so a rule added later, `unblock`, a released blocker and an event close pass. Nothing judges whether two sentences conflict (no model).
- **Tests, red first.** A rule applies to `sam-bakery-code`: starting a node with that target is refused and prints the words; after the link it starts. A replacement that names no target still refuses a new node. A node linked to an overtaken rule starts once linked to its replacement, and after two replacements once linked to the last one alone. A correction in the inbox, or a note of another kind, that supersedes a rule changes nothing: `start` is still refused and a linked node is as it was. Once a correction of the rule is kept, `start` is still refused, prints the correction's words, and passes after a link to it. After a kept correction of a no-ai rule, and after an untagged rule that supersedes it, two steps deep too, neither the refusal nor `show` prints the new words or source; a replacement of an unmarked rule prints its words. Nor are words or source printed for a replacement dated earlier than the no-ai rule it supersedes, for either of two replacements of one no-ai rule, for a rule that corrects a no-ai note in the inbox, or for any of three rules that supersede each other in a ring with one marked. A ring with none marked returns and prints the words. A rule that supersedes a name no note answers prints only its id. Control: a node with another target starts.

### Health, computed

Health is never edited. It is a function `health(nodes, edges, moves, now)` with its constants in one place.

**Samples.** A node's cycle time is the time it spent `active`, summed over its intervals. Time `locked` or `blocked` is waiting, not work: it is already the predecessor's chain time, so counting it would add the same hours twice, and outages and other people's waits would poison the quantile (spike B finding 8). Samples are grouped by `(pool, tier)`.

**Forecast, three stages (spike B findings 5 to 7).**

1. Fewer than 10 samples: the node is **uncalibrated**. It needs a `target_date` from its owner and is judged on that date, labelled "by the owner's date". A new pool, a client's ops team for example, sits here for months, and that is the honest answer.
2. 10 to 29: the pooled all-tier P90 of the pool.
3. 30 or more: the own-tier P80, taken as the larger of the P80 over the last 10 days and over the last 20 days. Samples are counted per `(pool, tier)`; a window with none is left out, and with neither the node falls to stage 2.

**A promise's finish.** The set is the promise and every open node with a path of edges into it, `blocks` or `serves`, however far back: what holds up its `done`. A `dropped` node on a path takes no time and passes on the latest finish into it; a `done` node adds nothing. A node's finish is its remaining time (its forecast minus its `active` time so far, floored at zero; a node past its forecast is flagged on its own as over forecast) after the latest finish into it, or after now where that is later or there is none. An uncalibrated node has no remaining time: its finish is the later of that start and its `target_date`, where it has one. The promise's finish is its own. It is worked out twice over the same graph, once as above and once with every remaining time multiplied by 1.5; dates are never multiplied. It is a longest path over a DAG, written inline.

**Status** (My call on the tri-level, built on spike B's rule that a flag fires at P80 and a promise sits at 1.5 times P80):

The first that holds, read over the set:

- **Recalibrating**: more than 40 percent of a pool's completions in the last 7 days exceeded the forecast in force for them, whichever stage. The pool's promises show this, never red, because a rolling P80 alone goes red on everything after a regime change (spike B finding 4).
- **At risk**: the finish is later than `due`; or an uncalibrated node's `target_date` has passed; or a node is `blocked` on a `dropped` node, so nothing will release it.
- **Needs date**: a node is uncalibrated and has no `target_date`.
- **Watch**: the multiplied finish is later than `due`.
- **On track**: none of these.

Tests, each on a promise that would else be On track: a node past its date that serves it, blocks it, or serves a node that blocks it, and the promise itself past its date, are each At risk; so is a node blocked on a dropped node. A node dated five days out that blocks three days of work puts the finish at day eight, nine and a half multiplied. A wait through a dropped node is still counted. A task done long ago does not move the finish before now. A late node beside an undated one is At risk, not Needs date.

Any open node in a promise's set blocked on `tooling_ci` adds the line "waiting on tooling" to the root cause and never turns the promise red by itself. Every flag carries one plain line of root cause (which node, which class), shown in the view and returned by the tool. Two tests hold it. Spike B measured per-PR times, not chains, so the first re-runs its per-node method on a committed fixture of anonymised durations: flag at P80, promise at 1.5 times, zero missed and no more than 20 percent false-red in the steady regime, and the drift guard on the shifting one. The second is unit tests of the chain arithmetic on hand-made graphs. No real chain data exists yet, so the tri-level status rule is a prior, and the plan reviews it against the graph's own first 30 days. If it fails either test the plan changes the status rule, not the test. Auto-tuning of the quantile and buffer per pool is Phase 3 and starts from these constants.

**Pool load.** Active nodes in a pool over its `cap` (an `external` pool, cap 0, shows no load): Calm under 60 percent, Full to 100, Squeezed over. A human pool's `cap` defaults to 3 and is set by hand until Phase 3 calibrates it.

### Tiers

Tier is a field in Phase 1, set by whoever adds the node. Phase 2 adds the intake function from the proposal and spike C: five yes/no questions evaluated in order (R1 irreversible or high blast radius, R2 undefined outcome or conflicting rules, R3 new external exposure, R4 crosses two boundaries, R5 outside a standing playbook). `full` is a yes on R1 or R2, or on all of R3 to R5; `direct` is five no; the rest are `brief`; doubt answers yes; a mixed ask splits into linked nodes. Irreversibility is an explicit trigger because size alone would send a tiny irreversible release to `direct` (spike C finding 11), and the function is code, not a model. A `brief` carries a five-field card (outcome, boundaries, constraints, done check, rollback) of at most 940 characters, validated on write; a card that overflows is split or becomes `full`. A `full` node is a set of checkpoints, not a frozen plan: full-tier work re-plans often.

### Surfaces

- **CLI and MCP.** `brain work` with `add`, `show`, `list` (which follows with the view in 1c), `lock`, `start`, `block`, `unblock`, `release`, `open`, `await`, `done`, `drop`, `link`, `health`, `undo`, and a read tool `work` for agents. Agent writes in Phase 1 are all free, and an agent undoes its own batches by PR 369's writer rule (one with no session id undoes none); the guarded set (changing a promise's `due`, dropping a node that serves one) uses PR 369's requests once they exist, in Phase 2. `show` prints the node, its chain, its stale rules and its root cause as text, so the answerer sessions and a person in a terminal read the same thing.
- **The view** on PR 395's host, one `views.rs` entry. Four bands, one layout for every vault. *Needs you*: decisions waiting on this person, promises At risk, stale-ruled nodes, follow-ups past due, at most 5 shown with a count of the rest. *Promises*: each promise, its status in plain words, its one-line root cause. *Bandwidth*: each pool Calm, Full or Squeezed. *Who owns what*: each owner's open nodes, each with its state and the promise it serves (its `serves` chain followed up, or none); read only, from rows 1a already holds, and it shows the state a node was set to, not whether a session is running. Engine terms live one click away in a "Why?" drawer. Titles and notes are text, never markup, as PR 395 requires. A hand edit of the data never reaches the page except through the same read.
- **Rooms.** A post that is about the graph names `work:<id>` or `rule:<note id>` and carries only an exception, a tradeoff or a question. Naming a node closes nothing; only an answer line does (below). Status recaps and schedules stop being posted; a person or the answerer reads `brain work show`. A node that becomes blocked schedules one held post, authored `brain work` in the room `work block --follow-up-room` names, at its `follow_up_at` after its batch commits and stores the post's id in `follow_up_post`. Storing it records where the nudge is held and is no change to the node: it makes no batch and moves no version, so the block can still be undone, and it is refused when the node has moved since the block, in which case the post is cancelled; leaving `blocked` cancels it by that id and empties the field, and an undo back into `blocked` leaves it empty. An undo that takes a node out of `blocked` cancels its post too. `follow_up_at` must be in the future when a node blocks (a held post cannot be in the past), or the write is refused. If scheduling fails the node stays blocked, the view lists it as "follow-up not scheduled", and the read counts any `follow_up_at` past due as needing attention, so the post is the nudge and the read is the safety net. The follow-up needs no polling: the held post is what fires.
- **Notification budget.** One daily digest at most (five decisions, three stale checks) and two interrupts a day: a promise flipping to At risk and a stale rule halting running work. A burst of child slips collapses to one root-cause line. Phase 1b sends the two interrupts only, as plain room posts from the daemon through the existing room post code, so the graph is a producer for whatever push mechanism sessions use (a room post wakes a watcher today; the push slice is specified separately). The digest and the rest are Phase 2.

### What is open with this person

The question a person asks most is "what is left for me", and the answer must come from the graph, not from a plan written earlier. A plan is a document that goes stale the moment a step is done; a node is closed by the thing that does the step. So:

- `brain work open --owner <person>` (and the read tool's same call) returns every node that person owns in a state other than `done` or `dropped`, with its state, its blocker, who it waits on an answer from and in which room (when a `work_clears` row arms it; `show` says the same), and the date it was last moved. A node that never moved shows the date it was created. The list is oldest-moved first, starts with how many are open, and marks a node past its `target_date`. `--all` in place of `--owner` returns every owner's open nodes, each with its owner, for a sweep that cannot know the names. It reads current rows only. It never returns a document.
- **Nodes close on events, not by hand.** A node that an answer can finish carries a `work_clears` row: the room to watch and the author who answers. `work await <node> --room <room> --author <name>` writes it, on a `locked` or `active` node only, and a second one on the same node is refused. `block` writes none: what a blocked node waits for is its blocker, so the row goes on the blocker, such as a decision node. The row lives only while its node is `locked` or `active`, so an answer never marks a `blocked` node done and a released or dropped node leaves nothing behind. A node that was blocked needs `await` again if an answer should finish it, and only an answer posted after that `await` counts. The daemon reads each waiting node's version with its row, before it reads any room, and closes against that version, so a block made meanwhile wins. A post clears the node only when it is in that room, by that author, later than `since` (compared in whole seconds, as post times are) and holds a line that begins `answered work:<node id>` followed by white space or the end of the line, which `await` prints for the asker to pass on. A question that names the node closes nothing, and since a post has no reply link, naming the node is what stops one reviewer post from closing every node that waits on that reviewer. The daemon checks on the 30 second tick that already fires held posts, reading the files of each watched room (no new timer, and a post synced from another computer is seen the same way), and closes the node with the post's id as `evidence`, or for a copy the id it copies. The closer is the door's `done` verb: it needs a node that is `locked` or `active`, which by the invariants already holds an owner, target, date and `done_check`, and that no open node leads into; a `queued` or `blocked` node cannot be closed by an event and the attempt is refused with its state named. Closing is an ordinary write through the door, so it is undoable and writes its move. For anything that is not a room post (a merge, a file changing), the adapter that sees the event calls the same `work done --evidence <what>`, which from the command line takes only an `adapter:` value; the core never learns what a merge is. `evidence` is text with a closed prefix, `room:<post id>`, `adapter:<name>:<ref>` or `hand:<who>`, where `<who>` is the agent's session id, or `person` at a terminal, which has none, or `unknown` for a caller that is neither, so a hand close and an event close are told apart. No adapter exists in 1a, so the merge and the file change in the test are made by calls with the `adapter:` prefix, and the controls cover the room path only. "Last moved" in `work open` is the newest `work_moves.at` of the node, or `created_at` when it has no move.
- **Acceptance test for 1a**, written red first, with made-up names: Sam is asked what is left. A plan lists five steps for Sam. All five are `locked` with an owner, target, date and `done_check`. One of the two that stay open is then started and `blocked` on a decision node the reviewer owns, which carries a `work_clears` row naming the review room and the reviewer. The other three are done by three different events: one has its own `work_clears` row and a reviewer post answers it, one is a merge reported by the adapter, and one a file change reported by the adapter. `work open --owner sam` returns exactly the two steps not closed, each with its state and, for the blocked one, its blocker, and none of the three closed ones. The same call a minute before the events returned five. Then the reviewer answers the decision: the decision node is `done`, and Sam's step is `active` and still listed. Controls, each closing nothing: a post in the right room by the wrong author; a post by the right author before `since`; a post by the right author that names no node; a post naming another node; a post by the right author that asks a question about the node. A second node waiting on the same reviewer in the same room stays open when the first is cleared.
- **An older plan shown as overtaken.** A plan's steps are nodes, so a replaced plan is its old nodes `dropped` and new ones added, and `work open` never serves the old ones. For a plan written as prose in a room, `brain room post --replaces <post id>` writes `supersedes: <that post>` in the new post's frontmatter, and the existing `overtaken_by` mark (`recent.rs:255-274`) then shows the old post as overtaken. The flag does not exist yet. Read from the code: a mark stands only when the view holds both notes (`recent.rs:264`); search with rooms included already marks through `mark_overtaken` over the full view, so it should show the mark once `supersedes` is written; `room read` has no index and reads vault files, so it must read `supersedes` from the posts it lists and mark the post a newer listed post names. That `room read` change is the real work and is sized in 1a. The flag is undefined in four places the plan settles in its first task for this feature: the copies a post writes into addressee rooms carry the same `supersedes`; a held `--at` post stores `replaces` with its other fields; the command prints the new post's id, not a path, so it can be named; and a copy of the old post is marked only if copies record the id of the post they copy, and if they do not, only the original is marked and the spec's docs say so. The test, red first on the `room read` half: post a plan, post its replacement with `--replaces`, and `room read` shows the first as overtaken; search with rooms is a control that must also show it, and is not claimed red.

### Adapters (thin, outside the core)

An adapter writes through the same verbs and keeps its own data under `extensions[<adapter_kind>]` and in `adapter_ref`.

- **Roadmap adapter** (lives in the repo that owns the feature map, its own spec there). The map's files declare items: slug, title, `done when`, plans and PRs. The graph holds dates and state. Mapping: slug becomes `adapter_ref`; title becomes `title`; `done when` becomes `done_check`; plans and PRs go to `extensions.roadmap`; a milestone file becomes a promise (`due`) and each item it lists gets a `serves` edge to it. The adapter creates nodes from files and never writes a date into a file, and the map's status is read from the graph. That removes the second hand-edited list, and it is why the feature map's "status is computed, never stored" and this spec's health agree: there is one computation and it is here. The data contract between that map and this API for the two views is the first thing the adapter spec settles; it must not need a change to the core.
- **Build-pipeline adapter.** Pushes stage changes onto linked nodes and refuses to start a stage while the node is stale-ruled. Its binding to a branch and PR is in `extensions.pipeline_run`. Its own spec.
- **Human-work adapters** (a client's quote, onboarding or follow-up flow): playbook checklists that add nodes with a `done_check` and an external wait. The zero-code contract fixture below is these in miniature.
- **Release adapter** (Phase 2). A promise that waits on a release wakes when that release is published, showing who it was made to, what was promised and a draft mail for the person to approve. Nothing is sent by itself. The release is a node the promise is `blocked` on, so publishing closes it (`work done --evidence adapter:release:<version>`) and the promise returns to `active` with no change to the core; the hook on the publish event and the draft are the adapter's. Until it exists that call is made by hand.

## Scope and phases

| Phase | Carries | Target |
|---|---|---|
| 1a | `brain_work/0001` migration, the write door (shared), CLI and the read tool, invariant tests, `work open`, room-post clearing, `room post --replaces` and its overtaken mark | About 29 Dec: our build time, CI and the merges set it |
| 1b | health function, backtest fixture, `work health`, the `ruling_links` table and its links with read-time staleness, the standing-promise refusal by `applies_to`, and the two interrupt posts (At risk flip, stale rule halting work) | Follows 1a, before 4 Jan |
| 1c | the read-only view on the web host, with the who-owns-what list | 4 Jan as a static page written by `brain work show --html`; the host view follows once PR 395's host has merged and 1b is in |
| 2 | editable view, tier intake, brief cards, the digest, guarded changes through requests, roadmap and build-pipeline adapters | 11 Jan for the editable view with four one-tap actions (approve a brief, defer 48 hours, mark blocked with a reason, add a standing rule); the rest after. Their model: approve adds `brief` (the card) and `approved_at` to the node in a later migration; defer moves `target_date` by 48 hours (the owner's own date, never `due`, which stays a guarded change); mark blocked is `work block`; add a standing rule writes a rule note and a `ruling_links` row |
| 2b | a graph a team shares over brain's team sync | its own spec; no build date until team sync has one |
| 3 | auto-tuning, passive human capacity, efficiency pass, opportunity nodes and momentum, calendar density | its own spec, after a spike on sparse human data |

**Generic and reusable** is a condition of approval. The graph is for any client's or member's workload, not for the team that builds it: no name, path or process of ours is in the core, and the service business fixture (test 7) holds that. Through 1a, 1b and 1c each person gets the graph of their own vault on their own computer, and nothing is shared. Team sync, not yet built, is designed to carry files in shared folders and not `brain.db`, so a shared graph is new work that waits on it: phase 2b, `2026-12-22-brain-work-graph-shared-design.md`. Phase 1 must not block it: every row id is a uuid v7 made by the writer, no row is keyed on a rowid or a local path, and each change is logged with its writer, before and after. The 2b spec keeps one writing computer per node, so no two computers write one version.

Why the free-text box ("say what you need") and the intake classifier are not in the first editable view: they need a model call whose output is a schema-checked mutation preview, and a cheap model route that this spec does not own. They add risk to a date set by the view, not by the engine. The plan can pull either forward if the model route is ready.

Sizing (agent time, from the pieces above, to be corrected by the plan): 1a about three to four days of agent time, the door (not built; `record_kind` is in no crate yet), the room-post clearing and the `room read` change included. It can be used on its own, ahead of health and the view. What waits for it: health (1b), the view (1c), and merge and file events (they reach the graph by calls with `--evidence` until the push slice lands). 1b about two, 1c about one to two once the host exists, Phase 2 about five. The dependency that can move 1c is not this spec's code but PR 395's host and the shared write door.

## Tests (red first, in `crates/brain-work/tests/`)

1. Each invariant fails at the database: insert or update to `locked` without owner, target, date or `done_check`; to `blocked` without a class or follow-up; a blocker field left behind after leaving `blocked`. Each is one assertion on the CHECK, not a code path.
2. A stale version is refused with the current row; two writers racing on one node yield one winner (two connections, `BEGIN IMMEDIATE`).
3. A cycle over `blocks`, `serves` or both is refused; a self-edge is refused. A node an open node leads into is not closed by hand, event or undo.
4. A batch undoes cleanly, and undo is refused when a later batch changed the node.
5. Health: under 10 samples is uncalibrated; 10 to 29 uses pooled P90; 30 and over uses the larger of the two P80 windows; the drift guard turns a regime change into Recalibrating, not red; a `tooling_ci` block adds the line and is excluded from samples. The backtest fixture holds the steady-regime bound.
6. A rule linked to a node and then overtaken marks that node stale-ruled on the next read, and `work start` refuses with the rule named. Control: a rule overtaken that no node links marks nothing.
7. The zero-code fixture: a service business with a quote, a supplier wait, an onboarding checklist and a human pool exercises every Phase 1 capability with no adapter loaded, and the vocabulary lint passes on the crate.
8. The view and `show` print a title containing markup as text; `show --html` and the view share one escaping function, and the test covers both.
9. A node blocked with a follow-up schedules one held post; unblocking cancels it; it fires once.
10. The 1a acceptance test and the replaced-plan test from "What is open with this person", red first.

## What is left to the builder

Column indexes, the exact query shapes, the view's CSS and copy within the vocabulary above, the wording of root-cause lines, and the order of tasks inside a phase. The constants in the health section are priors from spike B; the plan may move them only through the backtest.

## Calls made here (check these while reading)

- Nothing closes past what it waits on (added after review): a `blocked` node is unblocked before it can be `done`, by hand or by event; a node with an open node leading into it over `blocks` or `serves` cannot be `done`; `done_check` is required from `locked`; a cycle mixing the two edge kinds is refused. The one 1a verb that removes an edge is `unblock`, which takes its blocker's; any other edge that no longer holds is cleared by undoing the batch that added it or by finishing or dropping every open node that leads in, however far back.
- A question does not close a node (added after review): only a line beginning `answered work:<id>` does, so a post asking about a decision leaves it open. An undo batch cannot itself be undone, which narrows "every write is a batch that can be undone" by that one case.
- One node table, not four: a promise is a node with a due date; opportunities wait for Phase 3.
- Invariants are SQL CHECKs plus a version column, not a validator.
- Rules stay notes, linked by note id, stale at read time; no trigger in Phase 1.
- Health is computed on read; no `cache.db` projection until a trace asks for one.
- The tri-level status rule (on track, watch, at risk) is mine, built on spike B's P80 and 1.5 times; the backtest can overturn it.
- The first editable view carries four one-tap actions; the free-text box and the tier classifier follow it.
- The software and roadmap adapters live outside brain.

## Open question

Open question: none. Answered by the maintainer on 22 Dec: four one-tap actions in the first editable view, the free-text box and the tier classifier after it; pool capacity stays a fixed number for now.
