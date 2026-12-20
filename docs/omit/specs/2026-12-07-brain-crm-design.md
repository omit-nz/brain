# brain CRM: people, companies and deals kept by brain

Status: design, 7 December 2026. Not planned, not built. Written against brain `origin/main` (`194eef61`, with brain hours folded into `brain.db`) and the people slices: slice 1 (consent) on main, slice 2 (wiring, the `person` and `person_tell` tools) on the open people wiring branch. Each decision the owner did not make is a Ruling with its reason. The owner's calls are in "Questions for the owner" at the end; the spec's own calls follow them.

This spec changes the people spec (`2026-12-03-brain-people.md`) in the places listed under "What this changes in the people spec", starting with its non-goal "Deals, tasks, stages, companies. A CRM owns those." Everything else in it stands. This spec builds the parts of the people spec no plan has taken yet: handles, links, note links, proposals, merges and forget (its Q2 and Q4).

## Vision

The people work was always going to know who a person is, what they agreed to and where they work. A CRM kept beside it holds the same people a second time, edited by hand in two places, and fixed shapes (one company per contact, one open deal, a typed client badge) fight how work really goes. So the CRM moves into brain, and the old one is a lesson, not a model.

- **Principle 1 (joins what the person already uses).** brain keeps people, companies and deals for a person who has no CRM, or who chooses brain over the one they have and moves in (Q10). A person who keeps another CRM is not asked to move: brain links its records by id and copies nothing from it.
- **Principle 3 (no commands).** The normal path is an agent tool, and a yes the person gives in a window on the Mac or on their phone through an approver they connected (Q7). Nobody fills in a form.
- **Principle 5 (local first; no-ai content reaches no model).** The records live in brain's own store. Only what the person said yes to leaves the Mac, and only to the service they named (Q9). A company marked no-ai keeps its words from every model (Q11).
- **Principle 6 (consent first).** Nothing is deleted except by forget: archive and merge are undone, never lost. A person's no to being recorded, to a model, or to being contacted is a fact no agent removes.
- **Model agnostic.** Matching, merging and client state are rules. A local model may propose a pair, as the people spec allows; it never decides.

Bends principle 6, openly: a CRM keeps a third party's name, addresses, employer and deals without asking them, as an address book does, for the person's own dealings with them. It keeps no recording or message of theirs on this ground; those still need the consent the people spec requires. Bends principle 3 once: until a person connects an approver, a guarded change waits for them at the Mac.

## Why

A CRM built as fixed tables taught these lessons:

1. **Matching on one key makes duplicates.** Leads matched on email or domain only, so one found through a social profile became a second company. Matching needs many keys, and a match should propose, not decide.
2. **Agents could create and not undo.** Agents made records and could not archive or merge them, so the same duplicates came back to the person again and again. No row said which session made it, so "undo what you made" could not be built.
3. **A missing verb gets misused.** With no way to edit a contact, an agent used the lead creator as one and opened stray deals.
4. **A typed status means two things.** A hand-set client badge sat beside a client state other parts worked out from engagements and signatures, and setting the badge changed nothing they saw.
5. **Fixed stages and one open deal per company** did not fit a company that buys twice.
6. **One company per contact** left a moved person's history with nothing saying when they moved.
7. **A step handed to a screen that did not exist** silently never happened, and work waiting for a person expired.
8. **A guard that only says no** is a hand-off with nowhere to go.

What carries over: one write path every surface goes through, versioned writes refused when stale, verbs agents may use named one by one, approvals of the exact change decided on the phone, research kept on the record it is about, and an opt-out that can never be deleted away.

## Goals

- One model for people and companies: names, handles, links, note links, proposals and undoable merges.
- Membership as dated facts: a person can work at several companies, and moving re-points nothing.
- Deals with stages the person shapes, any number open per company.
- Client state worked out from facts, never typed.
- Every CRM write says who made it and in which batch, and can be undone.
- A guarded change from an agent is a request the person answers, never a flat no.
- An always-on service that must act while the Mac is off gets what it needs from brain by id, and gives back the facts it learns.
- A one-time import from an existing CRM that keeps its ids.

## Non-goals

- A screen. The person reads and changes the CRM through an agent and answers requests in a window or on the phone. A screen can come later over the same write path.
- Sending mail, pitches, marketing or agreements. The service that sends keeps those, linked by id (Q9).
- Tasks. A task is a note, or a dropped ask, which brain already keeps.
- Custom fields. Loose facts about a record live in notes linked to it.
- Sharing the CRM with a colleague, a room or `search_company`.
- Syncing between the person's computers. Ids are uuid v7 so sync can carry them later; that is sync's slice.

## Anti-goals

- A model deciding a match, a merge, a stage or a client state.
- Two lists of the same companies, both edited by hand.
- A status badge that can disagree with the facts.
- An agent refused with nowhere to go.
- An agent undoing what the person approved.
- Anything deleted that cannot be brought back, except what forget removes on the person's word.

## What exists

- **The store** (`crates/brain-index/migrations/store/`): uuid v7 text ids, migrations only add, an upgrade fixture per released schema, seven daily copies, `db::open` the one opener. `history` (`0001_store.sql:69`) records note changes only.
- **People** (`0003_people.sql`): `people(id, display_name, kind, made_by, created_at)` with closed CHECKs on `kind` (`self`, `person`) and `made_by` (`source`, `user`, `proposal`); `person_names` with a folded form; `person_facts`, append only, open `scope` and `source`. `note_decline` and `may_record` live in `crates/brain-index/src/people/consent.rs`; the decision takes each source's latest fact, and a `told` grant newest of all allows.
- **People slice 2** (open branch): `person` and `person_tell`; a lift as a request file the daemon turns into one window. `person` leaves out anyone with an `ai` decline.
- **The window** (`brain_platform::dialog`): Yes, or No for "Not now", a close or the 300-second give-up, which it cannot tell apart. macOS only. `share` drops a request file older than ten minutes, and the lift drops one whose newest fact moved before the yes.
- **The only-writer repo rule** precedent: `only_the_daemon_grants_a_share` in `crates/brain-repo-rules`.
- **hours' client directory** (the `hours` namespace of `brain.db`, `crates/brain-hours/src/store.rs`): `clients(id, name, active)` keyed by "a CRM's company id, or any word"; `client_domains`, `client_contacts`, `projects` and `project_signs` delete with their client; a span's first client is never rewritten. hours holds no no-ai mark: the old client list's no-ai entries are read once on import for their sites and people (`clients_cmd.rs`), and a note's `no-ai` tag is the note's own. The `clients` tool and `brain clients` write the directory. hours already keeps a `directory_version` in its settings, counted by the writer that changes a placement (`placing` and `client_remove` in `store.rs`); no trigger does.
- **Agent identity.** `CLAUDE_CODE_SESSION_ID`, read in `crates/brain/src/sessions/mod.rs` (`asking()`), which the MCP server calls.
- **Sources** (spec on the open sources branch, not built): a program brain runs on a clock with its own credentials, printing JSON lines and a cursor, added by a window yes. Its `company` key ties to hours' directory by domain, and it withholds items about a no-ai client.

## Words

- **Record**: a person, a company or a deal.
- **Handle**: a parsed, exact key: an email address, a phone number, a profile URL, a domain, a registry number.
- **Link**: the id a record has in another system.
- **Batch**: writes made together by one writer; the unit of undo.
- **Request**: a guarded change waiting for the person's yes.
- **Program**: a command brain runs on a clock, as the sources spec defines a source: arguments with no shell, its own credentials, a time limit, a cursor, added by a window yes.
- **Approver**: a program that shows requests on the person's phone and returns decisions.
- **Service**: an always-on system the person runs outside the Mac that must act on some of these records while the Mac is off.
- **Bridge**: the program that carries records to a service and facts back.

## Container check

Does an OS boundary or a second store do this with no code? A service that keeps its own suppression list drifts from brain's, and an address captured in brain goes stale there, which is the fault that exists today. One store holds the records and every consent fact, a closed one-way copy (`outbox`, a queue, not a cache) carries the records out, a sender asks brain at send time and, after the cutover, keeps no copy of consent, and a short list of facts comes back. Nothing else is added: no cache and no second identity store.

## The design

### Q1. One model for people and companies

A company has the same shape as a person, in its own tables. Ruling: two tables with one shape. Reason: `people.kind` has a closed CHECK the store cannot widen, and the consent code reads `people` alone.

- `companies(id, display_name, created_at, version)`.
- `company_names(id, company, name, folded, origin)`. The folded form is the people fold, and drops a trailing legal word (`limited`, `ltd`, `llc`, `inc`, `pty`, `gmbh` and the like, a closed list in code) for matching only.
- `person_handles(id, person, kind, value, origin)` and `company_handles(id, company, kind, value, origin)`. Kinds are open, read through an enum with an unknown arm. Person kinds: `email`, `phone`, `profile`. Company kinds: `domain`, `profile`, `registry`. `value` is only what the handle parser returns: an email lowercased, a domain lowercased without `www.`, a profile URL as host and path, a phone in E.164 under the people spec's region rule. A handle is not unique: two live records holding one handle is a proposal (Q2).
- `links(id, record_kind, record, system, external_id)`, unique on `(system, external_id)` by index: a merged loser's links move to the winner and an archived record keeps its own, so every row is live.
- `note_links(id, record_kind, record, note)`: a note that is about a record.
- `archived(record_kind, record, at)`: a record is archived while it has a row here.
- `people` gains a `version` column (`ALTER TABLE ... ADD`, default 0).

Who made a record and when is read from the batch that created it (Q6), not from a column; `people.made_by` stays as the people spec uses it, and a person a CRM write creates is `made_by = 'user'`.

The code is generic: one `Names`, one `Handles`, one merge, over a record kind.

### Q2. Finding, proposing and merging

The people spec's ordered rules, widened to companies:

1. **Exact handle.** A handle equal to one live record's handle of the same kind is that record. A handle held by two live records returns both; the daemon's pass proposes the pair.
2. **Folded name.** Every record with an equal folded name is returned as a candidate. A name never grants consent, merges, or adds a handle. It may deny (the people spec's rule) and it may propose a pair (below), which changes nothing until the person accepts.
3. **A domain is a company's.** An email whose domain exactly one live company holds makes that company the person's candidate employer, shown with the person; it writes nothing. Free mail domains (a closed list in code) name no company.
4. **Two values block an automatic proposal.** Two records each holding a different live value of a single-valued handle kind (a phone for people, a registry number for companies) are never proposed by a rule or the model; a person or agent may still propose them by hand.
5. **Finding only reads.** Making a record, and filing a proposal, are separate writes.

**Creating never duplicates silently.** An agent creating a record with a handle one live record holds gets that record back and nothing is written. One whose folded name equals another's is written and a proposal for the pair is filed in the same batch. Ruling: create and propose, over refusing a name match. Reason: two real companies share names, and refusing teaches agents to reach for the wrong verb (lesson 3). The import (Q10) differs on purpose: it keeps the old CRM's records as they were, and proposes what rule 1 or 2 finds.

**Proposals.** `pairs(id, record_kind, a, b, state, evidence)`, `state` `proposed`, `accepted` or `refused`, a refusal remembered in either order. Agents, rules and the local model propose; accepting is a merge.

**Merge.** `merges(id, record_kind, loser, winner)`. The loser points at the winner; its handles, links, note links, memberships and deal ties move to the winner, each moved row recorded in the batch so undo puts it back. Names stay on each record. Facts never move: consent, outreach and no-ai facts are read across the merge component. A merge into `self` is refused. A merge of two records whose links name the same system with different ids is refused while a bridge serves that system (two ids there means the service thinks they are two; the person settles it there first). Links to a system no bridge serves, such as a retired CRM's, both move to the winner.

### Q3. Membership as dated facts

`memberships(id, person, company, role, since, until)`. A person may hold several at once. Moving a person ends one membership (`until` set) and starts another, in one batch. Dates are the source's own where it has them, else the write's time, never in the future.

Ruling: nothing is re-pointed when a person moves. A deal keeps its `company`, a note link keeps its record, and a fact keeps its subject. Reason: lesson 6, and re-pointing is a guess about what the old row meant.

A person's current companies are their memberships with no `until`.

### Q4. Deals and stages

- `pipelines(id, name)` and `stages(id, pipeline, name, position, role)`. `role` is open: `open`, `won`, `lost`, unknown. An unknown role is treated as `open`: it starts and ends nothing.
- `deals(id, pipeline, company, title, value_minor, currency, created_at, version)`. `company` may be empty; value and currency are optional, kept as given.
- `deal_people(id, deal, person, role)`: who is on the deal.
- `deal_moves(id, deal, stage, at)`, append only. A deal's stage is its latest move.

A company may hold any number of open deals. Adding, renaming and reordering stages are free. A stage's `role` is set when the stage is made and changes only by a guarded change, and a stage with deals in it cannot be removed until they are moved. A store with no pipeline gets one, written by the daemon at first use, with stages `new`, `talking`, `proposed` (open), `won` and `lost`, which the person reshapes at will. `pipelines` carries a `version` that any change to its stages raises.

Moving a deal into a `won` stage starts an engagement in the same batch (Q5); a deal with no company cannot move into `won` until it has one. Every move into or out of a `won` or `lost` stage is guarded (Q7).

### Q5. Client state, worked out from facts

`engagements(id, company, state, at, source, evidence)`, append only, `state` `started` or `ended`. A company's client state is read, never stored, from its newest engagement fact by `(at, id)`:

| Newest engagement fact | Client state |
|---|---|
| `started` | client |
| `ended` | past client |
| none | prospect |

An engagement starts from a deal moved to `won`, from a service fact such as a signed agreement (Q9), from the import (Q10), or by the person's word. It ends only by the person's word. A relation that is not a sale (a partner, a supplier) is `relations(id, company, kind, since, until)` with an open `kind`; it never changes client state.

### Q6. Every write: who, batch and the way back

CRM writes go through one function, `crm::write(writer, changes)`, in one store transaction, and it is the only code that writes the CRM tables: every table this spec adds except the fact tables (the fact writer), `outbox` (`crm::write` and the fact writer both append), `bridge_lines` (the bridge intake), `requests` (the request code) and the first `pipelines` row (the daemon, at first use), and `people` and `person_names` when a CRM verb writes them. A repo rule in the shape of `only_the_daemon_grants_a_share` holds every `INSERT`, `UPDATE` and `DELETE` on those tables to it.

**Facts are not batch writes.** Every fact (`person_facts` of any scope, `handle_facts`, `company_facts`) is written by the people fact writer, as `note_decline` writes today, outside any batch, and no undo ever touches one. An agent may record a person's or company's outreach decline, or a no-ai mark, or, in a workspace with a bridge, an `express` or `relationship` basis, through it on the person's word; a bridge or the import may write the outreach and basis facts Q9 and Q10 allow. A person `note_decline` makes is made by the people code as today.

**The outbox.** `outbox(seq, record_kind, record)` gains a row whenever `crm::write` changes a record or the fact writer writes a fact about one, in the same transaction. It is what the bridge reads (Q9). Outreach facts and `ai` declines are never sent out; a service asks brain at send time instead.

- `batches(id, writer_kind, writer, at, label, request, undoes)`. `writer_kind` is `person`, `agent`, `bridge`, `import` or `daemon`; `writer` is the agent's session id, the bridge's name, or empty for the person. `request` names the request an approved batch carried out. An agent with no session id writes as an unknown agent, which can undo nothing freely.
- `changes(id, batch, record_kind, record, verb, before, after)`: each row before and after as JSON, in write order.
- A change to a record, or to any row hanging off it (a name, handle, link, membership, deal tie, move), raises the record's `version`. A write naming an older version is refused with the record as it now is.

**Undo** writes a new batch of the inverses in reverse order, with `undoes` set. The inverse of a row the batch added is its removal, including the append-only rows a batch adds (`deal_moves`, `engagements`): undoing a won move removes the move and the engagement it started, so the company reads as it did before. Nothing in the log is deleted. Undo is refused, naming the record, when a later batch changed a row the old batch wrote. Undoing a create never deletes a person or company that holds a consent or outreach fact, or that another batch has touched since; that record is archived instead. An undo that would remove a membership of a company holding an outreach decline is guarded, since it would make the person contactable.

**Who may undo.** An agent may undo a batch whose writer is its own session and that carried out no request. A batch that carried out a request (its `request` is set: an approved change, or the import) is undone only by another request. Undoing any other writer's batch is guarded.

**Verbs, not fields.** Each verb is named with its guard (Q7). A verb not named is refused to agents. Ruling: verbs over a field list. Reason: the guard follows what a change means, not which column it touches.

### Q7. Guarded changes are requests

An agent asking for a guarded change gets a request, never a bare refusal. `requests(id, asked_by, at, changes, hash, state, decided_at, decided_via)`, `state` `waiting`, `approved`, `refused`, `withdrawn`, `stale` or `done`.

- A request carries the exact changes and the versions they were made against; `hash` is over both. One request may carry many changes, so six duplicates are one yes.
- On yes brain rechecks every version. If any record moved since, the request is `stale`, nothing is written, and the agent is told to ask again. Otherwise the changes are written as one batch with writer `person` and `request` set, and the request is `done`.
- Requests never expire. Ruling, departing from `share` (dropped after ten minutes) and the lift (dropped when its fact moved): a request is kept and marked `stale`, so the agent can read what happened. Reason: lesson 7.
- Lifting a decline and loosening a no-ai mark are asked by an agent and decided only in the window on the Mac, never through the approver.
- Where no window can open and no approver is connected, a guarded change waits until one is; the agent's reply says so, and the README says so.
- The agent reads its requests' states, and `approved`, `refused`, `stale` and `withdrawn` are told apart. It may withdraw its own waiting request.

**Where it is answered.**

- **The window on the Mac.** The daemon opens one window per waiting request, its text in plain words and the records' names in an owner-only file named by the window's one argument, as the lift does. Yes approves. The window's No means "Not now" (it cannot tell a no from a close or the give-up), so the request stays waiting and the window is not opened again for it until the next day. A refusal comes from the approver, or from the person telling the agent, which withdraws it.
- **The approver.** A program the person connected. brain gives it waiting requests (id, title, summary, hash) as JSON lines on standard input and reads decisions (`{"id", "hash", "decision"}`, `decision` `approve` or `refuse`). A decision whose hash is not the request's current one decides nothing. An approver can approve or refuse and nothing else. A decision made while the Mac is off is taken when it wakes. Ruling: brain ships the contract and a test approver, never a phone app. Reason: principle 1; the person's phone may already carry an approval route they trust.

**What is guarded** (Ruling. Reason: destructive changes and status changes need the person's yes; an agent undoes its own work freely):

This table is the whole list of verbs; a verb not in it is refused to agents.

| Free to an agent | Guarded |
|---|---|
| create a record; rename one; add a name, handle, link or note link | archive or unarchive |
| remove a name, handle, link or note link that carries no decline | merge, or undo a merge |
| start or end a membership; set its role | an undo that removes a membership of a company holding an outreach decline (Q6) |
| make a deal; set its title, value, currency or company; add or remove a person on it | any move into or out of `won` or `lost` |
| move a deal between `open` stages | change a stage's role |
| make a pipeline; add, rename, reorder or remove an empty stage | start or end an engagement by word; add or end a relation |
| propose a pair; refuse a proposal it made | undo another writer's batch, or one that carried out a request |
| record an outreach decline or a no-ai mark on the person's word, or an `express` or `relationship` basis in a workspace with a bridge (fact writer) | forget |
| undo its own batch (Q6); archive records its own session made that no other batch touched | |

Never to an agent: lifting a decline of any scope, loosening a no-ai mark, recording a `published` basis, removing a handle that carries an outreach decline. Those are the person's alone, in the window.

### Q8. Outreach opt-outs

A no to being contacted is kept on what it was said about:

- `handle_facts(id, kind, value, scope, source, state, at, evidence_key, workspace)` (`workspace` empty except on a `basis`; the basis's source text is kept under `evidence_key`): on one address or number, as an unsubscribe link gives it. Keyed by the handle's value, not a record, so it survives a merge, an unmerge and a moved person.
- `person_facts` with scope `outreach`: on a person, as the person told brain.
- `company_facts(id, company, scope, source, state, at, evidence_key)` with scope `outreach`: on a company that asked never to be contacted.

Each uses the people decision: per source, the latest fact by `(at, a grant before a decline, id)`, so a decline is the later of the two at the same instant and wins; a `told` grant newest of all lifts; otherwise any source whose latest is a decline denies. A handle may be contacted when no decline holds on it, on any person in the merge component holding it, or on any company that person has been a member of at any time since that company's decline. So ending a membership never makes anyone contactable. Sources are `told`, `bridge` and `import`. brain is the single owner of consent: a decline from any source (an unsubscribe link, a sender's own opt-out, a customer's existing CRM through a bridge to it) is written into brain as an input like any other, and only the person lifts, in the window. A basis is outside this decision: it only adds a reason to contact, and no basis, `told` or not, lifts a decline.

**Basis.** A reason to contact an address is a fact on its handle: `handle_facts` scope `basis`, state `express`, `relationship` or `published`, with the writer as source, the source text (a form, a client record, a public page) and a `workspace`, the name of the sender that may use it. A basis is recorded by the person (in the window or by word to the agent, which writes it as `told`), by the bridge from a form or a client record (kind `basis`, `express` or `relationship` only), or by the import (declines first); only the workspace owner's word, in the window, records `published`, that no refusal statement was seen, and an agent, a bridge line or an import that tries it is refused. In a workspace with no bridge a basis lapses 90 days after its `at` and is renewed only by a fresh import with a fresh decline list; there the owner's word in the window records a first basis on a handle that has none, an agent records none, a form line records none, and neither the word nor an agent re-records a lapsed basis: only a fresh import with a fresh decline list, or a stated none, renews it. A workspace has a bridge while a bridge added by a window names it; with none, it is a no-bridge workspace at the time of each ask, and the workspace owner is the person who runs that sender. Forget drops a basis's source text with the handle's other rows. A decline binds every workspace; a basis binds only its own, so a decline in A with a basis in B is refused in both, and a basis in A is no leave to send from B. `told` is a source of a fact and a basis is its scope: the two do not share a word.

An outreach decline is never a recording decline and never copied to one: `may_record` ignores the `outreach` scope, as the people spec's Q6 rules. A handle carrying a decline cannot be removed. Forgetting a person keeps keyed hashes of their handles while any outreach decline holds, as forget does for a recording no, and `handle_facts` are kept by the same hash.

### Q9. The line between brain and an always-on service

brain owns the records, and brain is the single owner of consent. A service that must act while the Mac is off (honouring an unsubscribe link, letting a client sign in, matching a web form to a company, taking a signature) keeps only what it needs to act, fed by brain by id, and sends back the facts it learns. Its copy is a reading of brain's, never edited by hand. After the cutover it keeps no copy of consent at all.

**Consent is asked, never copied.** Sign-in, invite and agreement mail the person asked for is not outreach and is not asked. Before every cold or marketing send the sender asks brain (the answerer) whether the address may be contacted and sends only on an answer of `allowed`. An address is `allowed` only when it holds a recorded basis for the asking workspace (`express`, `relationship` or `published`, with source and date; for `published`, no refusal statement seen) and no decline holds, and a basis in a workspace with no bridge is no more than 90 days old; an address with no basis is refused. A reply to an enquiry, a requested quote and transaction mail are not asked; the sender names the class on the ask and a doubt is marketing; brain logs every ask with its class, so a send class that never asks is seen in the count, and a declined address still gets no cold or marketing mail. A decline taken from a service, a sender's own opt-out or an unsubscribe link is written through to the answerer, and the writer reports it saved only after that write returns. brain slow, unreachable or refusing the caller means no send: the send stays queued and is tried again for a day (a longer wait than a day is dropped and reported as unsent), and a count of sends waiting on brain is kept. After the cutover no stop list, no stale-sync limit and no echo rule exist: there is one list and it is brain's. A decline reaches brain from any source as an input line (below), at the time it is made.

**The bridge** is one program, added by a window that names exactly what leaves.

- **Out.** From this closed list only: a company's id, names, domains, client state and no-ai mark; a person's id, name, email handles and current companies; deal ids, company and stage role. Nothing else leaves: no notes, deal titles or values, relations, outreach facts, or recording and `ai` facts. brain gives the bridge, on standard input, one line per record in `outbox` past its cursor, as the record now is, with its links. A merge is sent as the loser's id pointing at the winner's; an archived record as archived; a person with an `ai` decline is sent with id and email handles only. A forgotten person is sent as `forgotten` with their id and the service drops all it holds of them.
- **In.** The bridge prints lines, each with its own id at the service, taken in one transaction per run, records through `crm::write` as one batch with writer `bridge` and facts through the fact writer with source `bridge`; `bridge_lines(bridge, line_id)`, its primary key both, keeps every line id taken, and a line taken before changes nothing.
  - an outreach decline on a handle or a company, from an unsubscribe link, a sender's own opt-out or a customer's existing CRM through a bridge to it (the first service sends handle declines only; a company's is a new kind when one does);
  - a basis on a handle, from a form or a client record, with its workspace (`express` or `relationship` only);
  - an engagement started, with evidence (a signature);
  - a new person or company by handle, from a form or a reply, through Q2's create;
  - a link: the service's id for a record brain sent.
  A bridge cannot archive, merge, end an engagement, move a deal, lift anything or write a recording or `ai` fact. A line naming anything else is refused and counted, and the rest of the run is taken.
- **Who wins.** A field brain owns is brain's, and the next run overwrites the service's copy. A fact the service learned is brain's the moment it arrives. Until the cutover a service's own list may still turn a send away, and the bridge carries its declines one way, into brain; that list is deleted at the cutover, when the parity suite is green, and from then on the service holds no consent at all.

**A decline made in a customer's own CRM when no bridge runs.** brain never sees it, so an address the customer's CRM already holds as declined could carry a basis recorded here and be allowed. Ruled 20 Dec 2026 after a debate: a workspace with no bridge records a basis only by the workspace owner's word in the window, or by an import that carries the customer's decline list (or states there is none) with its declines written first; never by a form line. Such a basis lapses 90 days after it was recorded and is renewed only by a fresh import with a fresh list, not by the owner's word again; the dated list at each renewal is the statement the bound rests on. A customer who passes an empty list or never re-exports is not detected, and 90 days bounds the harm. Open for the product owner only if no-bridge sends should be refused outright.

This is the case where brain owns the records. A person who keeps another CRM runs no bridge to it; brain holds links to its ids and nothing else.

Ruling: the bridge is outside this repo; brain ships the contract and a test bridge. Reason: a service's tables and API are the person's own.

### Q10. Moving in from another CRM

A one-time import reads a file of record lines in the bridge's in format, widened to every kind: people, companies, names, handles, memberships, deals with their moves, pipelines and stages, engagements, relations, outreach facts, basis facts, no-ai marks and archived marks, each with its id in the old system.

1. A dry run writes nothing and reports counts, the pairs Q2's rules would propose, and every line it would refuse.
2. Committing is one guarded request, never expiring.
3. On yes the records are one batch, writer `import`, its `request` set; its outreach, basis and no-ai facts go through the fact writer with source `import`, declines first; the import never carries `published`, and a basis for a no-bridge workspace comes only with a decline list or a stated none. Each record keeps its old id as a link, `system` the name the person gave the import. Records the old CRM kept apart stay apart, and every pair Q2's rules find is proposed, never merged. Archived records come in archived. The old CRM's client and past labels come in as engagement facts with source `import` (client: started; past: started then ended), a partner label as a relation.
4. Notes and research from the old CRM come in as notes brain writes into its own import folder, each linked by `note_links`. Ruling: brain-made notes over text in the store. Reason: search reads notes, and brain made the files, so principle 5 holds.
5. Undoing the import batch removes its records, and moves the import folder's notes to brain's archive, not the bin.

What the service still holds (sent mail, pitches, marketing, agreements, logins) stays there, linked by the old ids.

### Q11. hours, sources and the no-ai mark

**The no-ai mark** is a company fact: `company_facts` with scope `ai`, state `declined` or `granted`, read by the people decision. A marked company's names, handles, notes and deals are left out of every agent reply, and its members' words are withheld as hours and sources withhold a no-ai client's. An agent may add a mark through the fact writer (it only narrows); only the person loosens one, in the window. The import carries marks; a bridge does not write them. hours holds no mark today, so no mark is honoured from it; the import file carries marks (Q10). The person's own practice may be to mark none; the capability stays because principle 5 promises it.

**hours.** One list, the CRM's, once hours is moved over (slice 7):

- hours' `clients` keeps one row per company hours places time on, any client state, keyed by the id it already has. A row's id is the company's id or one of the company's links; neither is rewritten, so no span's first client changes.
- A client whose id matches no company or link gets a company made for it, with a link `system = hours` holding that id.
- A client's name and domains are read from the company (its names and `domain` handles), reading the CRM tables in the same `brain.db`. `client_domains` stops being written; its rows move once into company handles.
- `client_contacts` stays hours' own: it is a list of words to keep out of a model, not people, and nothing in it becomes a person.
- hours' `directory_version` is counted by the writer that changes a placement today; it also rises with a counter `crm::write` raises whenever a company's names or `domain` handles change, so a domain added through `crm_tell` places hours.
- The `clients` tool and `brain clients` keep projects, signs, contacts and which companies hours places time on; adding a domain or a mark goes through `crm_tell` and the fact writer.
- Ending an engagement removes no hours row, so no project or sign is deleted.

**Sources.** A source's `company` key ties to a company by its `domain` handle, by hours' longest-suffix rule, and its no-ai check reads the company fact.

These change two other specs, listed for their owners: the hours spec's "open only this store" (hours lives in `brain.db` and also reads the CRM tables) and its directory being hours' own list; the sources spec's ties and no-ai checks through hours' directory, which go through companies.

### Q12. The tools

Ruling: `person` and `person_tell` cover people; two new tools, `crm` and `crm_tell`, cover companies, deals, pipelines, requests and batches. Reason: the people tools exist, and a tool per kind would spend the server's instruction budget. All four are rehearsed before release, as brain's tool changes are.

- `crm`: find a company by name or handle; show a company (names, handles, links, current and past members, deals by stage, client state with the fact it rests on, relations, outreach state, waiting pairs and requests); show a deal, a pipeline or a batch; list the session's requests and their states.
- `crm_tell`: one change or a list, made as one batch: every free verb of Q7, `undo`, `withdraw`, and any guarded verb, which returns the request.
- `person` and `person_tell` gain handles, links, memberships, note links, proposals, merge, undo and forget. A person or company with an `ai` decline stays out of every reply.

## What this changes in the people spec

- Non-goal "Deals, tasks, stages, companies. A CRM owns those." is removed; tasks stay out.
- "A person's data never leaves the machine": the bridge may carry a person's id, name, email handles, current companies to the person's own service, on the window's yes (Q9). Nothing else of theirs leaves.
- "keeps nothing else about them" for a person with a no: still true of their words; a CRM may also keep their handles, employer and deals, under the bend of principle 6 in the Vision.
- Anti-goal "A person's words, handles or names reaching a hosted model through this feature": names and handles of people with no `ai` decline reach the agent through `crm` and `person`, so the agent can work the CRM. A person with an `ai` decline, and a no-ai company, still reach no model.
- Q6, the CRM bridge writing `ai` declines with source `crm`: replaced. The bridge writes outreach and basis facts only; a no-ai mark is a company fact the person or an agent adds.
- Call 3, "Two scopes": three, with `outreach`, which `may_record` ignores.
- Handles, "one handle to one live person": a handle may sit on two records, and that is a proposal (Q2 rule 1).
- Q2 rule 2, a name match "used only to deny": it may also propose a pair, which changes nothing until accepted.
- The planned `person_links`, `person_notes`, `person_merges`, `person_pairs` tables become `links`, `note_links`, `merges` and `pairs` over both kinds; `person_notes`' `via` and `state` are dropped, since a note link here says only that a note is about a record. `person_tombstones` and forget stay as the people spec designs them, with the rewrites of slice 3 added.
- The live `Source::Crm` in `consent.rs` is no longer written by any bridge; a fact already held with it keeps counting.

## Tests

Written first, each shown red. Made-up names only (`Ana Example`, `ana@example.test`, `Example Trading Ltd`, `example.test`).

- Each rule of Q2 by name: a handle match returns the record; a name match proposes and never merges or grants; a free mail domain names no company; creating with a held handle writes nothing; two phones block an automatic proposal.
- Merge then undo restores every moved row, compared table by table; facts are read across the merge; two links in a bridged system refuse the merge, in an unbridged one both move.
- Moving a person changes no deal's `company` and no note link.
- Client state: each row of Q5's table, read by a function with no stored state; a deal moved to `won` starts an engagement in the same batch.
- Undo: an agent undoes its own batch; undo of a batch that carried out a request, or of another's, is a request; undo refused after a later change, naming the record; undoing a create of a person who has since been declined archives them; undoing a won move leaves the company a prospect again.
- The repo rule fails on a planted `INSERT` into a CRM table outside `crm::write`.
- Requests: a stale version writes nothing on yes and reads `stale`; an approver's old hash decides nothing; a request a week old still waits; window No leaves it waiting; `approved` and `refused` read apart.
- Outreach: a handle decline survives merge and unmerge; a company decline covers a member who left after it; undoing the batch that started that membership is a request; a new opt-out is declined on the very next ask; `may_record` ignores outreach; a declined handle cannot be removed; forget keeps the hash.
- Forget: no handle or name of the forgotten record is readable in `changes`, `requests` or `pairs` afterwards; the bridge sends `forgotten`.
- No-ai: a marked company is in no `crm` reply; an agent's unmark is refused; a bridge line marking is refused; the import carries the mark.
- Basis: an agent's basis in a no-bridge workspace is refused, as is its `published` basis anywhere, as is a bridge line that records one; a told basis never lifts a decline; a basis in a no-bridge workspace past 90 days is no basis, and one renewed by the owner's word alone stays lapsed; a tie between a grant and a decline at one instant is a decline; hours' `directory_version` rises when the writer changes a placement.
- Bridge: out carries only the closed list (a planted note body, deal title, outreach fact and recording fact never appear); the send-time ask answers `allowed` only for an address with a recorded basis for the workspace and no decline, an address with no basis is refused, and a refused, slow or unreachable ask means no send; an archiving line is refused and the rest taken; a line sent twice is taken once; a lift line from a bridge is refused and the decline holds, and only the person lifts, in the window; a decline taken a moment ago is declined on the very next ask; with brain down a send is queued, tried again for a day and then dropped as unsent, and the count of sends waiting shows it; a decline in one workspace and a basis in another is refused in both; a decline taken from a service reaches the answerer before the writer reports it saved; a send that never asks shows as a gap between the sends the service made and the asks brain logged.
- Import: a basis import writes the declines first, and with neither a decline list nor a stated none, a no-bridge workspace records no basis, and a basis from a form line there is refused; a fresh import with a fresh list renews a lapsed one; an import never carries `published`; dry run writes nothing; commit is one batch; undo removes its records except those holding a fact, which it archives, and archives its notes; every old id resolves through links.
- hours: a company that ends its engagement keeps its hours row and projects; a client's domain added through `crm_tell` places hours; no span's first client changes in the move.

## Slices

Each slice is one piece of work and one release, in this order. An existing CRM's screens are retired only after slice 6, and hours moves last.

1. **Records and the log.** Companies, names, handles, links, note links, archived, memberships; `crm::write` with batches, changes, versions, the outbox, the repo rule and undo of an agent's own batch; the fact writer and the company no-ai fact; Q2's finding and creating; `crm`, `crm_tell`, and the person tool verbs for these. Needs people slice 2 merged.
2. **Requests.** The guard table, requests, the window, the program runner, the approver contract and a test approver. The runner shares the sources contract's rules (no shell, own credentials, a time limit, a window to add) and differs in two named ways: it writes lines to the program's standard input, and a bad line refuses that line only.
3. **Proposals, merge and forget.** Pairs, merge and its undo, the model's proposal seam, forget. Forget keeps the people spec's tombstones and keyed hashes, truncates the store's log, and rewrites every name and handle of the forgotten record to its keyed hash wherever this spec keeps one (`changes`, `requests.changes`, `pairs.evidence`); any undo through those rows is refused from then on.
4. **Deals and client state.** Pipelines, stages, deals, moves, engagements, relations.
5. **Outreach and the bridge.** Handle, person and company outreach facts; basis facts with the workspace column, the no-bridge lapse and its renewal by a fresh import; the send-time ask (the `allowed` answer, the ask log, the queue and the drop after a day); the bridge contract both ways and a test bridge.
6. **Import.** The import file, dry run, commit as a request, notes into the import folder.
7. **hours reads companies.** The one-time move of hours' directory and the `clients` tool's narrowing (Q11).

Outside this repo, after slice 6: the person's own bridge and approver, the import file written from the old CRM, then the old CRM's screens and write paths retired.

## What is left to the builder

Column names beyond those given; the exact fold for company names and the closed lists of legal words and free mail domains; JSON field names of the bridge, approver and import lines within the rules above; plain wording of windows and replies, rehearsed; how `crm` pages a long list.

## Questions for the owner

Open question: Is brain the owner of these records with an always-on service fed from it (Q9), rather than the service staying the owner and brain a reader? Recommended: brain owns; the service keeps only what it acts on.

Open question: Should a company keep a no-ai mark as a fact (Q11), though the owner marks none today? Recommended: keep the capability, mark none; principle 5 promises it, sources withhold a no-ai client and the mark is how a company says so, and a protection is tuned, not removed.

Open question: May an agent see the names and addresses of people in the CRM who have given no `ai` decline (the people spec changes above)? Recommended: yes, under the bend of principle 6, with an `ai` decline and a no-ai mark as the ways to keep someone out.

## Calls made in this spec

1. Companies are a second table with the people shape.
2. Creating with a name match writes and proposes, never refuses; the import keeps the old records apart and proposes.
3. Nothing is re-pointed when a person moves.
4. Client state from engagement facts only; partner and supplier are relations.
5. Verbs carry the guard, not fields.
6. Requests never expire, carry many changes, and keep a stale state.
7. An approved batch belongs to the person, so an agent cannot undo it freely.
8. brain ships the approver and bridge contracts with test programs, never a phone app or a service's code.
9. One client list: hours reads companies, last.
10. Old CRM notes become brain-made notes in an import folder.
11. Two new tools beside the people tools.
12. A service keeps nothing of a forgotten person; brain keeps the keyed hash of their opted-out address, so a send to it is still refused at the ask.
13. Undo removes the append-only rows its batch added, so undoing a won move restores the earlier client state.
