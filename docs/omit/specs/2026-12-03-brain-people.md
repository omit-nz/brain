# brain people: who a call or a chat is about, and what they said yes to

Status: design, revised 6 December 2026 after a cold review against main. Each decision below that the owner did not make is a Ruling with its reason.

## Vision

Serves principle 6 (consent comes first): a standing no is a fact brain keeps, and every capture source asks before it records, failing closed. Serves principle 5 (local first, nothing written into notes brain did not create): people live in brain's own store, no person file is written into the vault, and a person's data never leaves the machine. Serves principle 1 (joins what the person already uses): a person can link to another list by an id, and brain keeps no second hand list. Serves principle 3 (no commands): the normal path is the recorder, an agent tool and the daemon. Serves principle 2 (never in the way): the consent answer is a local read with no model in it.

Bends principle 6 once, openly: to honour a no, brain keeps the name of the person who said it, and the fact that they said it, without their yes. It keeps nothing else about them, and forgetting them keeps only keyed hashes.

## Why

A no is remembered by one place and forgotten by the rest. A call recorder keeps a guest's choice for that call, by name, and the next call starts from nothing. A person who said no on Tuesday and joins a call on Thursday, or a group chat on Friday, is recorded unless the user remembers. brain has no notion of a person: a note holds a name as text.

## What it does

- brain knows people. A person is a small typed record (who, how to reach them, what they agreed to) plus the notes that name them.
- A no is a fact on the person, with where and when it was given. It holds across calls, chats and sources until the user lifts it on that person's word.
- Every capture source asks one function before it records, and treats any doubt as no.
- A local model may propose that two people are one. It never decides, and brain works with it off.

## Goals

- A person who declined once is not recorded by any source, in any later call or chat, with no step for the user. The one exception is a call recorded by hand, where the person at the terminal says they agreed to that call; the no stands.
- A new source adds one call to one function, not its own consent rules.
- Nobody fills in fields. A person exists because a source named them; the typed core is only what a decision needs.
- The check works with the model off, the network off and the daemon down.

## Non-goals

- Deals, tasks, stages, companies. A CRM owns those.
- Recording anything new. People only gate and link what sources already capture.
- Reading people out of old notes. Only names a source or the user gave, plus proposals the user accepts.
- Retroactive deletion. A no stops capture from then on; what brain holds stays until the user decides.
- Showing a person to anyone else. People never enter a room, a shared folder or a colleague's search.

## Anti-goals

- Recording because "they probably did not mind". Unknown is not a yes, and a no is not guessed away.
- A model deciding a match, a consent or a lift.
- A person's words, handles or names reaching a hosted model through this feature. Amended 8 December 2026 by the maintainer's ruling on that spec's Question 2: a people profile (`2026-12-08-people-profiles-design.md`) may show a person's display name and own lines to the person's own agent, as search already does; their handles never.
- Two lists of the same people, both edited by hand.

## What exists

- **The store** (`crates/brain-index/migrations/store/`): records keyed by uuid v7 text, migrations may only add, every released schema has an upgrade fixture, the daemon keeps seven daily copies, and `db::open` is the one place a database connection opens.
- **The window** (`brain_platform::dialog`): a yes or no window the daemon opens from a request file, macOS only. Sharing a folder already uses it.
- **brain meet** (`plugins/meet`): the hand-run recorder asks "Who else is on the call?" in Swift. `crates/brain/src/meetings.rs` only picks the folder and starts it.
- **brain meet watch** (not yet merged): records a call only while every guest agreed, and already speaks to `brain people may-record` and `brain people note-decline` once brain sets `BRAIN_PEOPLE=1`.

## The design

### Q1. What a person is

A typed core in the store and a loose part made of ordinary notes.

**Typed.** These are typed because a decision or a join reads them:

- `people(id, display_name, kind, made_by, created_at)`. `id` is a uuid v7, so two computers can both create people. `kind` is `self | person`; `self` is the user, who is never declined. `made_by` is `source | user | proposal`.
- `person_names(person, name, folded, origin)`: the display name and every alias, with a folded form (NFKD, combining marks dropped, case folded, strokes written plain, only letters and digits kept).
- `person_handles(person, kind, value, origin)`, one handle to one live person. `value` is only what the handle parser returns, never raw text. A phone handle is kept as a keyed hash under a key in the platform's key store, the Keychain on macOS (amended 8 December 2026 by the people profiles design, Ruling 7: the number space is small enough to hash every number; the key store elsewhere is named when that slice is designed). A phone with no country code parses only when the user's region is set; today only `NZ` local numbers parse, and elsewhere such a number stays a name.
- `person_facts(id, person, scope, source, state, at, evidence_key)`: consent facts, append only (Q3).
- `person_links(person, system, external_id, by)`: the same person in another system.
- `person_notes(person, note, via, by, state)`: notes a source says the person attended or sent.
- `person_merges`, `person_pairs`, `person_tombstones`: Q2 and Q4.

A table arrives with the first release that writes it.

Ruling: handles arrive with the first source that gives one. Reason: the recorder gives only names, and a typed parser with no caller cannot be proven against what a source really sends.

**Type safety.** `Name`, `Handle`, `Scope` and the verdict are types that text cannot stand in for: a decision takes parsed values only. In SQL what is closed has a `CHECK`, and what must grow has none (`scope`, `source`, handle `kind`), because the store only adds and a CHECK cannot be widened. An open column is read through a Rust enum with an unknown arm. An unknown value is never written, one read from a newer release is kept, and an unknown scope on a decline denies.

**Loose.** What brain learns about a person is not a column. Ruling: brain writes no person note into the vault. Reason: principle 5, and a person file would be a second copy that drifts. A person's page is what the `person` tool returns. Names typed by guests are fenced in replies, as data.

### Q2. How people are found and merged

An ordered list, each row a named test.

1. **Exact handle.** A parsed handle equal to a live person's handle is that person. Handles naming two people merge nothing and propose a pair.
2. **Name match, every one.** A folded name equal to a name or alias of any person returns every such person. A name match is used only to deny. It never grants, never merges, never adds a handle. Ruling: names are matched loosely only in the direction that can cost a note, never in the one that records someone.
3. **Making a person is a separate, writing step.** Asking only reads. A source makes a person after finding nobody.
4. **Two phones are two people.** A second live value of one handle kind blocks an automatic proposal.

**Proposals.** A pair is `proposed` with its evidence, and moves to `accepted` or `refused` only on the user's word. Refusal is remembered for the pair in either order. Accepting merges: the loser points at the winner, handles, notes and links move, names stay on each person, and every moved row is recorded so undo restores it. Facts never move: consent reads every fact in the merge component. A merge into `self` is refused.

**The local model** answers one question about two cards: `same`, `different` or `unsure`, under a schema. `same` becomes a proposal. Nothing else changes anything. The seam is `local_model.socket` in brain's config, off by default. Ruling: whatever sits behind the socket must run on this machine, with no hosted fallback. The pass runs in the daemon, never in a hook, a capture or a check. A person with an `ai` decline is not sent even locally.

### Q3. Consent

**A fact** says: this person, for this scope, as of `at`, `declined` or `granted`, stated by this source, with evidence (an id, never words: a note id, a room id, or a new id for a no told to the hand recorder, so each telling is a fact of its own). Scope is `record` (brain may capture what they say or write) or `ai` (their words may reach a hosted model). Source is `meet | whatsapp | call | mail | crm | told`. `told` is the user recording that the person said so.

**The decision, in order.**

1. A store that cannot be read, or an unreadable row, is no answer, and no answer is a deny. It is never worded as "someone declined".
2. Resolve every person named (Q2), and look up tombstones (Q4). `self` is skipped.
3. Take each source's latest fact by `(at, id)`, a decline beating a grant at the same instant. If a `told` grant is the newest of all, the person allows. Otherwise any source whose latest fact is a decline denies. A grant from a source this release does not know counts for nothing.
4. A decline with a scope this release does not know denies.
5. Nobody denies: allow. Allow means only that people have no objection; the source still needs its own consent. People can only subtract.

A fact is never dated earlier than the newest fact already held for that person, so a slow clock cannot bury a no. A decline needs no evidence and no confirmation. A `told` grant needs the id of a note brain holds.

**Lifting is the user's act, in a window.** The tool only asks. The daemon opens one yes or no window and writes the grant only on Yes. The request carries ids, never a name, and the newest fact read when it was asked; if a newer fact exists at the Yes, nothing is lifted. With no daemon, no window or no answer, nothing is written. Reason: text brain reads can tell an agent to lift a no. The name shown in the window reaches the window's process on its standard input, never its arguments. On a platform with no window a no cannot be lifted yet, and the README says so.

**Asking.** `may_record` is read only and the one way a decision reads facts. It touches no model and no network.

**The recorder's two commands.** The recorder cannot link Rust, so brain has two hidden commands, not documented to users. Both read one JSON object on stdin, so a name never shows in a process list, and both refuse any argument or unknown field.

- `brain people may-record`: in `{"scope":"record","who":[{"pid":"...","names":["..."]}]}`. Exit 0 with `{"verdict":"allow"}`. Exit 1 with `{"verdict":"deny","pids":[...]}`, the `pid` of each denied entry that has one. Any other exit, any other body, or no answer within a second is not clean. A store that cannot be read exits 3 with no verdict.
- `brain people note-decline`: in `{"scope":"record","source":"meet","evidence":"<room>","who":[{"names":["..."]}]}`. Exit 0 when written.

Neither starts a process of its own. Neither loads a model or migrates the store.

Ruling: the commands read only a store at exactly this release's schema. After an update that adds a store migration, they answer nothing until the new daemon has migrated, so nothing records in between. Reason: one rule, failing closed, over a window of seconds.

**What each source does.**

- meet watch writes a decline for each guest present who said no, and asks about the guests of a clean read. A deny is the same as a guest's own no. The note says "a guest", never who.
- brain meet by hand asks about the names typed, before anything is recorded. When brain denies any of them (they said no before, or brain lost its record), it names them, gives both reasons as possible and asks whether they have agreed to this call: only a typed yes at the terminal records, and an earlier no stands. With no clear answer from brain (or no `BRAIN_BIN` to find it) it records nothing. When not everyone agrees, it asks who asked never to be recorded and writes that with `note-decline`, source `told`, a new id as evidence. It waits 10 seconds for that write; the one second limit is on `may-record`.
- A chat source asks once per message author. A one to one chat with a denied person keeps nothing; a group drops that sender; a sender brain cannot name is held.
- A mail source asks for the `ai` scope only: mail is the user's own correspondence, and its gist is what a model later reads.
- `capture`, the user saving their own words, is not gated.

Every source file brain ships is listed in a repo rule as a capture source, with the call it must make, or as not one, with the reason. A new file fails until it is listed.

A no given by a meet guest is not undone by a later yes in meet, or by anything a guest can do alone. A meet yes writes nothing.

Notes brain already holds are not deleted. They are named once among what is due, for the user to keep or archive.

### Q4. What the user sees, and forgetting

- `person`: find someone and show names (no handle, which is a hash and reaches no agent, as amended 8 December 2026), what they agreed to, where and when, linked notes and waiting proposals. A person with an `ai` decline is left out of the reply, name and notes.
- `person_tell`: one action at a time: a no, a yes or a lift (the window), an alias or handle, accept or refuse a proposal, merge or undo, link or unlink, forget.
- What is due lists open proposals and the notes from before a decline.
- **Forget** removes names, handles, links and note links. If a no stands, it keeps an HMAC of each folded name and handle under a random key held in the store, so the person is still not recorded. A person with no no is removed whole. The store's log is truncated afterwards. Copies brain already made keep earlier states until they age out, and what the user themselves wrote is theirs; the README says so. A forgotten name blocks everyone who types it, until the user lifts it.

Two computers' people merge by union when sync carries them, as its own object. That is sync's slice, not this one.

### Q5. Tests

Written first, each shown red. Names and handles are invented (`Ana Example`, `ana@example.test`, `+64 21 555 0100`). The rows of Q2 and Q3 each have a named test; the plan lists them. A decline survives a merge, an undo, a forget and a newer release's unknown values. The indexes `may_record` uses are asserted by query plan, not by a clock.

### Q6. Other lists

Another system (a CRM, a desktop client) owns its own facts. A person links to it by id through a small bridge outside this repo, which may write `ai` declines with source `crm` and retract them. An outreach opt out is not a recording opt out and is not copied.

### Q7. A guest's name

A watched call can only match a standing no if the consent source gives the guest's typed name to the user's own computer. The recorder compares it locally and keeps it out of logs, posts and notes. A typed name is not an identity: a guest who types another name is not blocked. The README says so.

### Q8. Signed people (later)

A person may later carry verified key fingerprints, and sign grants that lift their own no on one grantee's machine, created only in a window on the grantor's machine; a revoke is a decline and wins at once. This waits for sync's keys. Today `signed` is an unknown source, so its decline denies and its grant counts for nothing. Nothing else is built for it.

## Relation to brain first

The brain first design adds names a note is about. Those are what a note says; people's facts are what a person said yes to. Ruling: people writes neither of the other's tables. A later spec may read `about` names to propose note links.

## Not in this spec

A person file in the vault; a derived summary; finding people in old notes; matching by similarity or voice; a screen beyond the agent tools; phone regions other than NZ.

## Calls

1. Store only, a page by tool, over a person file in the vault.
2. Names match loosely to deny, never to allow, over handles only.
3. Two scopes, `record` and `ai`, over one flag.
4. A no lifts by its own source retracting or a `told` grant with a note, over latest wins.
5. The model proposes only.
6. Nothing is deleted after the fact.
