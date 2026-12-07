# brain CRM: people, companies and deals kept by brain

Status: design, 7 December 2026. Not planned, not built. Written against brain `origin/main` (`e478b22`, with brain hours from #110) and the people slices: slice 1 (consent) on main, slice 2 (wiring, the `person` and `person_tell` tools) on the open meet watch branch. Every decision the owner did not make is marked as a Ruling with its reason; the owner's calls are listed at the end.

This spec replaces one non-goal of the people spec (`2026-12-03-brain-people.md`): "Deals, tasks, stages, companies. A CRM owns those." From this spec on, brain owns them for a person who has no CRM, or whose CRM is too rigid to keep. Everything else in the people spec stands, and this spec builds the parts of it no plan has taken yet: handles, links, proposals and merges (its Q2 and the `person_links` table).

## Vision

The people work was always going to know who a person is, what they agreed to and where they work. A CRM kept beside it holds the same people a second time, edited by hand in two places, and its fixed shapes (one company per contact, one open deal, a typed client badge) fight how work really goes. So the CRM moves into brain, and the old one is a lesson, not a model.

- **Principle 1 (joins what the person already uses).** brain keeps people, companies and deals only when the person has no CRM, or chooses brain over the one they have. A person who keeps another CRM links its records by id (Q9), and brain keeps no second hand list of them.
- **Principle 3 (no commands).** The normal path is an agent tool and a yes or no the person gives in a window on the Mac, or on their phone through an approver they connected (Q7). Nobody fills in a form.
- **Principle 5 (local first).** The records live in brain's own store. Only what the person said yes to leaves the Mac, and only to the service they named (Q9).
- **Principle 6 (consent first).** Nothing is deleted: archive and merge are undone, never lost. A person's no to being recorded or read by a model, and their no to being contacted, are facts brain keeps and nothing an agent does removes.
- **Model agnostic.** Matching, merging and client state are rules, not a model. A local model may propose a pair, as the people spec allows; it never decides.

Bends principle 3 once, openly: until a person connects an approver, a guarded change waits for them at the Mac.

## Why

A CRM built as fixed tables taught these lessons, each from a real failure:

1. **Matching on one key makes duplicates.** Leads matched on email or domain only, so a lead from a social profile became a second company. Matching needs many keys, and a match should propose, not decide.
2. **Agents could create and not undo.** Agents made records and could not archive, merge or delete them, so the same duplicates were raised with the owner again and again. No row said which session made it, so "undo what you made" could not be built.
3. **A missing verb gets misused.** With no way to edit a contact, the lead creator was used as one, and opened stray deals.
4. **A typed status means two things.** A hand-set "client" badge sat beside a client state other parts read from engagements, won deals, logins and signed agreements. Setting the badge changed nothing those parts saw.
5. **Fixed stages and one open deal per company** did not fit work where one company buys twice.
6. **One company per contact** left a moved person's deals, calls and threads under the old company with nothing saying when they moved.
7. **A step handed to a screen that did not exist** silently never happened, and work waiting for a person expired.
8. **A guard that only says no** is a hand-off with nowhere to go.

What worked and carries over: one write path every surface goes through, versioned writes refused when stale, verbs agents may use named one by one (new ones refused until named), approvals of the exact change decided on the phone, research kept on the record it is about, and an opt-out that can never be deleted away.

## Goals

- One model for people and companies: names, handles, links to other systems, proposals and undoable merges.
- Membership as dated facts: a person can work at several companies, and moving leaves history where it happened.
- Deals with stages the person shapes, any number open per company.
- Client state worked out from facts, never typed.
- Every write says who made it and in which batch, and can be undone.
- A guarded change from an agent is a request the person answers, never a flat no.
- An always-on service that must act while the Mac is off (sending, unsubscribing, a client's login, a signature, a web form) gets what it needs from brain by id, and gives back the facts it learns.
- A one-time import from an existing CRM that keeps its ids, so nothing pointing at them breaks.

## Non-goals

- A screen. The person reads and changes the CRM through an agent and answers requests in a window or on the phone. A screen can come later over the same write path.
- Sending mail, pitches, marketing or agreements. The service that sends keeps those, linked by id (Q9).
- Tasks. A task is a note, or a dropped ask, which brain already keeps.
- Custom fields. Loose facts about a record live in notes linked to it, as the people spec keeps a person's loose part.
- Sharing the CRM with a colleague, a room or `search_company`. Like people, these records are private to the person.
- Syncing between the person's computers. Records use uuid v7 ids so sync can carry them later; that is sync's slice.

## Anti-goals

- A model deciding a match, a merge, a stage or a client state.
- Two lists of the same companies, both edited by hand. hours' client directory becomes a reading of brain's companies (Q5).
- A status badge that can disagree with the facts.
- An agent refused with nowhere to go.
- Anything deleted that cannot be brought back, except what forget removes on the person's word.

## What exists

- **The store** (`crates/brain-index/migrations/store/`): uuid v7 text ids, migrations only add, an upgrade fixture per released schema, seven daily copies, `db::open` the one opener. `history` (`0001_store.sql:69`) records note changes only, with `who IN ('pass', 'command', 'sync')`.
- **People** (`0003_people.sql`): `people(id, display_name, kind, made_by, created_at)` with `kind IN ('self', 'person')`, `person_names` with a folded form, `person_facts` append only, scopes `record` and `ai`. `may_record` is the one reader of facts.
- **People slice 2** (open branch): `person` and `person_tell` tools; a lift as a request file the daemon turns into one window. `person` leaves out anyone with an `ai` decline.
- **The window** (`brain_platform::dialog`): a yes or no the daemon opens, macOS only. `share`, the people lift and hours' loosen request (`crates/brain/src/clients_cmd.rs`, `loosen_requests` in `crates/brain-hours/migrations/0001_hours.sql`) use it.
- **hours' client directory** (`hours.db`): `clients(id, name, active, no_ai)` keyed by "a CRM's company id, or any word", `client_domains`, `client_contacts`, `projects`, `project_signs`.
- **Agent identity.** The MCP server reads `CLAUDE_CODE_SESSION_ID` (`crates/brain/src/mcp.rs:850`).
- **Sources** (spec on the open sources branch, not built): a source is a program brain runs on a clock, holding its own credentials, printing JSON lines and a cursor, added by a window yes. Its `company` key ties to hours' directory by domain.

## Words

- **Record**: a person, a company or a deal.
- **Handle**: a parsed, exact key that names one record: an email address, a phone number, a profile URL, a domain, a registry number.
- **Link**: the id a record has in another system.
- **Batch**: a group of writes made together by one writer; the unit of undo.
- **Request**: a guarded change waiting for the person's yes.
- **Approver**: a program the person connected that shows requests on their phone and returns the decisions.
- **Service**: an always-on program, run by the person outside the Mac, that must act on some of these records while the Mac is off.
- **Bridge**: the program brain runs that carries records to a service and facts back from it.

## The design

### Q1. One model for people and companies

A company has the same shape as a person, in its own tables. Ruling: two tables with one shape, not one table with a kind. Reason: `people.kind` has a closed CHECK the store cannot widen, and the people consent code reads `people` alone; a company never says yes or no to being recorded.

- `companies(id, display_name, made_by, created_at)`, `made_by` as for people.
- `company_names(id, company, name, folded, origin)`. The folded form is the people fold, and drops a trailing legal word (`limited`, `ltd`, `llc`, `inc`, `pty`, `gmbh` and the like, a closed list in code) for matching only.
- `person_handles(id, person, kind, value, origin, batch)` and `company_handles(id, company, kind, value, origin, batch)`. Kinds are open columns read through an enum with an unknown arm. Person kinds: `email`, `phone`, `profile`. Company kinds: `domain`, `profile`, `registry`. `value` is only what the handle parser returns: an email lowercased, a domain lowercased with `www.` dropped, a profile URL reduced to host and path, a phone in E.164 under the people spec's region rule.
- `links(id, record_kind, record, system, external_id, batch)`, unique on `(system, external_id)` among live rows. This is the people spec's `person_links`, widened to companies and deals.
- `archived(record_kind, record, batch, at)`: a record is archived while it has a row here. Archive and unarchive are changes like any other.

The code is generic: one `Names`, one `Handles`, one merge, over a record kind. The people spec's `person` page and the company page are two readings of it.

### Q2. Finding, proposing and merging

The people spec's ordered rules hold for both kinds, with handles now real:

1. **Exact handle.** A handle equal to a live record's handle of the same kind is that record. A handle held by two live records proposes the pair.
2. **Folded name.** Every record with an equal folded name is returned as a candidate. A name never grants, merges or adds a handle.
3. **A domain is a company's.** An email address whose domain a company holds, and which no other record holds, makes that company the person's candidate employer. It proposes a membership; it writes none. Free mail domains (a closed list in code) name no company.
4. **Finding only reads.** Making a record is a separate write.

**Creating never duplicates silently.** Creating a record with a handle another live record holds returns that record and writes nothing. Creating one whose folded name equals another's writes it and files a proposal for the pair in the same batch, so the possible duplicate is visible at once. Ruling: create and propose, over refusing a name match. Reason: two real companies share names, and refusing teaches agents to reach for the wrong verb (lesson 3).

**Proposals.** `pairs(id, record_kind, a, b, state, evidence, batch)`, with `state` `proposed`, `accepted` or `refused`. Refusal is remembered in either order. Agents and the local model may propose; accepting is a merge.

**Merge.** The loser points at the winner (`merges(id, record_kind, loser, winner, batch)`); its handles, links, memberships, deal ties and note links move to the winner, and every moved row is recorded in the batch so undo puts it back. Names stay on each record. Facts never move: a person's consent and contact facts are read across the merge component, as the people spec rules. A merge into `self` is refused. A merge of two records whose links name the same system with different ids is refused with both ids shown: two ids in one system means that system thinks they are two, and the person settles it there first.

### Q3. Membership as dated facts

`memberships(id, person, company, role, since, until, source, batch)`. A person may hold several at once. Moving a person is ending one membership (`until` set) and starting another, in one batch. `since` and `until` are the source's own dates where it has them, else the write's time, and are never dated in the future.

Ruling: history stays where it happened. A deal, a note link or a fact made while a membership held keeps the company it was made under; nothing is re-pointed when a person moves. Reason: lesson 6, and re-pointing is a guess about what the old row meant.

A person's current companies are their memberships with no `until`. An outreach decline on a company (Q8) covers every person while they are a current member.

### Q4. Deals and stages

- `pipelines(id, name, batch)` and `stages(id, pipeline, name, position, role, batch)`. `role` is open, read through an enum: `open`, `won`, `lost`, unknown. An unknown role is treated as `open`: it starts and ends nothing.
- `deals(id, pipeline, company, title, value_minor, currency, created_at, made_by)`. `company` may be empty; `value_minor` and `currency` are optional and kept as given.
- `deal_people(deal, person, role, batch)`: who is on the deal, any number.
- `deal_moves(id, deal, stage, at, batch)`, append only. A deal's stage is its latest move.

A company may hold any number of open deals. A pipeline's stages are data the person or an agent shapes: add, rename and reorder are free changes. A stage with deals in it cannot be removed; its deals are moved first. A new person gets one pipeline with stages `new`, `talking`, `proposed` (open), `won` and `lost`, which they reshape at will.

Moving a deal into a `won` stage starts an engagement in the same batch (Q5). Moving it into `lost`, or out of `won` or `lost`, is a status change and is guarded (Q7).

### Q5. Client state, worked out from facts

`engagements(id, company, state, at, source, evidence, batch)`, append only, `state` `started` or `ended`. A company's client state is read from its newest engagement fact by `(at, id)`:

| Newest engagement fact | State |
|---|---|
| `started` | client |
| `ended` | past client |
| none | prospect |

Nothing else sets it, and it is never stored as a column. An engagement starts from a deal moved to `won`, from a service fact such as a signed agreement (Q9), or from the person saying so. It ends only on the person's word. A relation that is not a sale, such as a partner or a supplier, is a dated `relations(id, company, kind, since, until, batch)` row with an open `kind`; it never changes the client state.

hours' client directory becomes a reading of this: a client is a company whose state is client, its domains are the company's `domain` handles, and hours keeps its own projects and signs keyed by company id (Q11).

### Q6. Every write: who, batch and the way back

All CRM writes go through one function, `crm::write(writer, batch, changes)`, in one store transaction. It is the only code that writes the CRM tables, as `items::take` is for sources; a repo rule holds every `INSERT`, `UPDATE` and `DELETE` on them to it.

- `batches(id, writer_kind, writer, at, label, undoes)`. `writer_kind` is `person`, `agent`, `bridge`, `import` or `daemon`; `writer` is the agent's session id, the bridge's name or empty for the person. An agent with no session id writes as an unknown agent, which can undo nothing freely.
- `changes(id, batch, record_kind, record, verb, before, after)`, the row before and after as JSON, in write order.
- Every record carries `version`. A write that names an older version is refused with the record as it now is.

**Undo** writes a new batch whose changes are the inverses of the old one, in reverse order, and sets its `undoes`. Nothing in the log is deleted. Undo is refused, naming the record, when a later batch changed a row the old batch wrote; the person may still undo the later batch first. An agent may undo any batch its own session wrote, freely. Undoing anyone else's batch is guarded.

**Verbs, not fields.** Each verb is named with its guard (Q7). A verb not named is refused to agents. Ruling: verbs, over a field allowlist. Reason: the guard follows what a change means (a stage into `won`), not which column it touches.

### Q7. Guarded changes are requests

An agent asking for a guarded change gets a request, not a refusal. `requests(id, asked_by, at, changes, hash, state, decided_at, decided_via)`, `state` `waiting`, `approved`, `refused`, `stale` or `done`.

- A request carries the exact changes and the versions they were made against; `hash` is over both. One request may carry many changes, so six duplicates are one yes.
- It is decided in the window on the Mac, or on the phone through an approver (below). The window shows what changes, in plain words, and the records' names reach it on standard input, as the people lift does.
- On yes brain rechecks every version. If any record moved since, the request is `stale`, nothing is written, and the agent is told to ask again. Otherwise the changes are written as one batch whose writer is the agent and which names the request.
- Requests never expire. A request waits until it is answered or goes stale.
- The agent can read its request's state, and `approved` and `refused` are told apart.

**What is guarded** (Ruling, reason: the owner's rule that destructive changes and status changes need his approval, and an agent may undo its own work freely):

| Free to an agent | Guarded |
|---|---|
| create a record, add a name, handle, link or note link | archive or unarchive |
| start or end a membership | merge, or undo a merge it did not make |
| make, reshape and move deals between `open` stages | move a deal into or out of `won` or `lost` |
| propose a pair | start or end an engagement by word |
| undo its own batch | undo another writer's batch |
| archive or merge records its own session made and nothing else has changed since | forget; add or end a relation |

Never to an agent, guarded or not: lifting a decline of any scope, removing a handle that carries an outreach decline. Those are the person's alone, in the window.

**The approver.** A program the person connected, run like a source: a list of arguments with no shell, its own credentials, added by a window yes, run by the daemon. brain hands it waiting requests (id, a title, a summary in plain words, the hash) as JSON lines on standard input and reads back decisions (`{"id", "hash", "decision"}`). A decision with a hash that is not the request's current one decides nothing. An approver can approve or refuse; it cannot write anything else. The approver is how a phone reaches a Mac that is on; a Mac that is off picks up decisions when it wakes. Ruling: brain ships the contract and a test approver, never a phone app. Reason: the person already has a phone approval route they trust, and principle 1 says join it.

### Q8. Outreach opt-outs

A person's no to being contacted is a fact, as their no to being recorded is. `person_facts` gains a scope `outreach` (the column is open). A company gains `company_facts(id, company, scope, source, state, at, evidence_key, batch)` with the same rules, for a company that asked never to be contacted.

- A person may be contacted only when neither they, nor any company they are a current member of, has an outreach decline as its newest fact for that scope, read across merges. A source can add a decline; only the person lifts one, in the window.
- An outreach decline is not a recording decline and is never copied to one, as the people spec rules.
- A handle carrying a decline cannot be removed, and forgetting a person with an outreach decline keeps keyed hashes of their handles, as forget does for a recording no, so the address stays refused.

### Q9. The line between brain and an always-on service

brain owns the records. A service that must act while the Mac is off (refusing a send to an opted-out address, honouring an unsubscribe link, letting a client sign in, matching a web form to a company, taking a signature) keeps only what it needs to act, fed by brain by id, and sends back the facts it learns. It keeps no list a person edits by hand.

**The bridge** is one program the person adds, run like a source: arguments with no shell, its own credentials, a time limit, a cursor each way, added by a window that shows exactly what leaves.

- **Out.** The window names the kinds and fields the bridge may carry, from this closed list: a company's id, names, domains and client state; a person's id, name, email handles and current companies; outreach facts; deal ids, company and stage role. Nothing else leaves: no notes, no deal titles or values, no relations, no recording or `ai` facts. brain gives the bridge, on standard input, one line per record that changed since its out cursor, as the record now is, with its links. A merge is sent as the loser's id pointing at the winner's. An archived record is sent as archived.
- **In.** The bridge prints facts, each written through `crm::write` as a batch whose writer is the bridge:
  - an outreach decline for a handle or a company (an unsubscribe, a stop reply);
  - an engagement started, with evidence (a signed agreement);
  - a new person or company from a form or a reply, by handle, which goes through Q2's create;
  - a link: the service's id for a record brain sent.
  A bridge cannot archive, merge, end an engagement, move a deal or lift anything. A line naming a verb it may not use is refused and counted, and the rest of the run is taken.
- **Who wins.** A field brain owns is brain's; the service's copy is overwritten on the next run. A fact the service learned (a decline, a signature) is the service's, and brain only adds it. The service decides with the Mac off from its last copy; brain sends a change on the next run after it is written, so the gap is the bridge's clock.

Ruling: the bridge is outside this repo; brain ships the contract and a test bridge. Reason: a service's tables and API are the person's own, and this repo is public.

### Q10. Moving in from another CRM

A one-time import reads a file of record lines in the bridge's in format, widened to every record kind (people, companies, memberships, deals with their moves, engagements, relations, outreach facts, archived marks), each carrying its id in the old system.

1. A dry run writes nothing and reports counts, the pairs Q2 would propose, and every line it would refuse.
2. Committing is a guarded change: one request, never expiring, decided in the window or by the approver.
3. On yes the whole file is one batch, writer `import`. Each record keeps its old id as a link, `system` the name the person gave the import, so anything pointing at the old id still finds it. Duplicates the keys find become proposals, never merges. Archived records come in archived. Undoing the batch removes the import whole.
4. Notes, research and calls from the old CRM come in as notes brain writes into its own import folder, each linked to its record by id. Ruling: brain-made notes, over loose text in the store. Reason: notes are what search reads, and brain made the files, so principle 5 holds.

What a service still holds (sent mail, pitches, marketing drafts, agreements, client logins) stays there, linked by the old ids, which are now links on brain's records.

### Q11. hours, sources and people

- **hours.** The client directory reads companies: its `clients` rows become the companies whose state is client, keyed by company id; `client_domains` reads the company's `domain` handles; `client_contacts` reads its current members' names and email handles. hours keeps `projects`, `project_signs`, spans and weeks, keyed by company id. Its own list is migrated once (each client becomes a company with a link `system = hours` when no company holds its id) and then only read. Ruling: one list, the CRM's. Reason: the anti-goal of two hand-kept lists.
- **No no-ai mark.** A company carries no flag that hides it from models. What keeps a person's words from a model is their own `ai` decline (people spec), which still leaves them out of every agent reply. hours' `no_ai` flag is hours' to keep or drop; this spec reads none.
- **Sources.** A source's `company` key ties to a company by its `domain` handle, by the same longest-suffix rule.
- **People.** `person` and `person_tell` gain handles, links, memberships, proposals, merge and undo. A person with an `ai` decline stays out of every CRM reply, as `person` already rules; such a person is managed by the person in the window, and the bridge still carries their outreach facts.

### Q12. The tools

Ruling: `person` and `person_tell` (people slice 2) cover people; two new tools, `crm` and `crm_tell`, cover companies, deals, pipelines, requests and batches. Reason: the people tools exist and are being rehearsed; one tool per record kind would spend the server's instruction budget. The wording of all four is rehearsed before release, as brain's tool changes are.

- `crm`: find a company by name or handle; show a company (names, handles, links, current and past members, deals by stage, client state with the fact it rests on, relations, outreach state, waiting pairs and requests); show a deal or a pipeline; show a batch; list what the session's requests are waiting on.
- `crm_tell`: one change or a list of changes, made as one batch: every free verb of Q7, `undo` of a batch, and any guarded verb, which returns the request instead.

## Tests

Written first, each shown red. Made-up names only (`Ana Example`, `ana@example.test`, `Example Trading Ltd`, `example.test`).

- Each rule of Q2 by name: a handle match returns the record; a name match proposes and never merges; a free mail domain names no company; creating with a held handle writes nothing.
- Merge then undo restores every moved row, compared table by table; facts are read across the merge; a merge of two links in one system is refused.
- Moving a person leaves every deal and note link on the old company.
- Client state: each row of Q5's table; a deal moved to `won` starts an engagement in the same batch; no column holds a state.
- Undo: an agent undoes its own batch; undo of another's is a request; undo refused after a later change, naming the record.
- Every CRM write goes through `crm::write`: the repo rule fails on a planted `INSERT` elsewhere.
- Requests: a stale version writes nothing on yes; a hash mismatch from the approver decides nothing; a waiting request a week old still waits; `approved` and `refused` read apart.
- Outreach: a company decline covers its current members and not its past ones; a handle with a decline cannot be removed; forget keeps the hash.
- Bridge: out carries only the closed list (a note body, a deal title and a recording fact planted in the store never appear); a bridge line that archives is refused and the rest taken; a decline in comes in once however often it is sent.
- Import: dry run writes nothing; commit is one batch; undo removes it whole; every old id resolves through links.
- hours reads companies: a company that becomes a client appears in the directory with its domains, and none is kept twice.

## Slices

Each slice is one lane and one release, in this order. An existing CRM's screens are retired only after slice 6.

1. **Records and the log.** Companies, names, handles for both kinds, links, archived, memberships; `crm::write` with batches, changes, versions and undo of an agent's own batch; Q2's finding and creating; `crm`, `crm_tell`, and the person tool verbs for handles, links and memberships. Needs people slice 2 merged.
2. **Proposals and merge.** Pairs, merge and its undo, the local model's proposal seam from the people spec.
3. **Requests.** The guard table, requests, the window, the approver contract and a test approver.
4. **Deals and client state.** Pipelines, stages, deals, moves, engagements, relations; hours reads companies (its directory migrated once).
5. **Outreach and the bridge.** The `outreach` scope, company facts, the bridge contract both ways and a test bridge.
6. **Import.** The import file, dry run, commit as a request, notes into the import folder.

Outside this repo, once slice 6 is in: the person's own bridge and approver, the import file written from the old CRM, and then the old CRM's screens and write paths retired.

## What is left to the builder

Table and column names beyond those given; the exact fold for company names and the closed lists of legal words and free mail domains; JSON shapes of the bridge and approver lines within the rules above; plain wording of windows and replies, rehearsed; how `crm` pages a long list.

## Calls made in this spec

1. Companies are a second table with the people shape, not a kind on `people`.
2. Creating with a name match writes and proposes, never refuses.
3. History stays where it happened when a person moves.
4. Client state from engagement facts only; partner and supplier are relations.
5. Verbs carry the guard, not fields.
6. Requests never expire and can carry many changes.
7. brain ships the approver and bridge contracts with test programs, never a phone app or a service's code.
8. One client list: hours reads companies.
9. Old CRM notes become brain-made notes in an import folder.
10. Two new tools beside the people tools, not four.
