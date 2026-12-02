# brain people: who a note, a call or a chat is about, and what they said yes to

Status: design, for review. 3 December 2026. Written by the brain people lane for the chief of staff. Robin was not in the loop, so each call below is a Ruling with its reason.

Robin, 3 Dec: "it just doesn't get recorded if someone we know inside of brain already opted out. we should look into adding the concept of people to brain - like a CRM but less mechanical? still deterministic and leveraging the local 9b model, but less stiff of a concept with type safety built in".

Builds on brain's own store (`docs/specs/2026-11-30-own-store.md`, #54; plan 1 as built on `plan/own-store-0-7`), brain meet (`plugins/meet`, `crates/brain/src/meetings.rs`), the meet consent notes spec (omit-monorepo, branch `spec-meet-consent-notes`) and the WhatsApp source lane. Nothing here changes any of them until a plan is approved. No code is written by this lane.

## Vision

Serves principle 6 (consent comes first): a standing no is a fact brain keeps, and every capture source asks before it records, failing closed. Serves principle 5 (local first, nothing written into notes brain did not create): people live in brain's own store, no person file is written into the vault, and the local model never leaves the machine. Serves principle 1 (joins what the person already uses): a person links to an omit CRM contact or any other list by handle, and brain never keeps a second hand list. Serves principle 3 (no commands): the normal path is an agent tool and the daemon; nobody types a command to be matched or blocked. Serves principle 2 (never in the way): the consent answer is a local read with no model in it, so no hook or capture waits on one. Bends none.

## Why

Today a no is remembered by one place and forgotten by the rest. meet keeps a guest's choice for 30 days in its own rows, by name, and the next call starts from nothing. brain meet by hand asks "has everyone agreed?" each time. A person who said no on Tuesday, and joins a call on Thursday, a WhatsApp group on Friday, is recorded unless Robin remembers. brain has no notion of a person at all: a note holds a name as text, so it cannot tell that "Ana" in a meeting note, a phone number in WhatsApp and an address in mail are one human, or that she said no.

## What it does

- brain knows people. A person is a small typed record (who, how to reach, what they agreed to) plus everything brain learned about them, kept as ordinary notes and links.
- A no is a fact on the person, with where and when it was given. It holds across calls, chats and sources until the person (or Robin, on their word, with the note that shows it) lifts it.
- Every capture source asks one function before it records and treats any doubt as no.
- The local model may propose that two people are one, or that a note is about someone. It never decides, and brain works with it off.

## Goals

- A person who declined once is not recorded by any source, in any later call or chat, with no step for the user.
- A new source adds one call to one function, not its own consent rules.
- "Less stiff than a CRM": nobody fills in fields. A person exists because a source named them; the typed core is only what a decision needs.
- The check works with the local model off, the network off and the daemon down.

## Non-goals

- A sales pipeline, deals, tasks, stages, companies. That is omit's CRM in core and stays there.
- Recording anything new. People only gate and link what sources already capture.
- Reading people out of every old note. Only names a source or the user gave, plus proposals the person accepts.
- Retroactive deletion. A no stops capture from then on; what brain already holds stays until the user decides (Q3).
- Showing a person to anyone else. People never enter a room, a shared folder or a colleague search.

## Anti-goals

- Recording because "they probably did not mind". Unknown is not a yes, and a no is not guessed away.
- A model deciding a match, a consent or a lift.
- A person's words, handles or names reaching a consumer model.
- Two lists: brain's people and omit's CRM both edited by hand.

## What exists (read for this spec)

- **The store** (`crates/brain-index/migrations/store/0001_store.sql` on `plan/own-store-0-7`). Records keyed by uuid v7 text, `supersessions(from_note, to_note, kind, by, state proposed|accepted|refused, at, UNIQUE(from_note,to_note,kind))`, `history(.. who IN pass|command|sync)`. Store migrations may only add (`store_migrations_only_add`) and every released schema has an upgrade fixture. Plan 2 (`plan/own-store-2`) adds no store migration today (only `index2/0002`), but another may land first, so the number here is the next free one at execution. This spec is written against own-store plan 1 as built at `4bbfab4`; the plan re-reads the store as merged.
- **How brain confirms a supersession.** A pair is stored `proposed`; accepting it sets `accepted`; refusing sets `refused` and the unique key means the pair is never proposed again. Nothing is written into the notes. People proposals reuse this exact shape (Q2).
- **brain reaches no model today.** A search of `crates/` for llama, resident, ollama, gguf finds none. There is no model client in brain to extend.
- **meet** keeps a guest by name, a derived `pid` and a consent of `ok` or `no_record` for 30 days (`apps/meet/migrations/0001_rooms.sql`). It holds no email or phone. The consent spec's `/device/live` answer carries `pid`s, "never a name", and the state post carries no names.
- **omit's own people.** `crates/people` in omit-monorepo (desk) is one local person per correspondent across channels: `people`, `handles(kind, value, person_id, source)` with an open set of kinds, `handle_claims`, `merge_log` with moved rows for undo, `rejected_pairs`, `crm_links(person_id, crm_contact_id, linked_by match|person)`. Handle parsing is `crates/people/src/handle.rs`: `parse(raw)` has no region argument and hardcodes NZ, its kinds are `Email | Phone | WaLid`, a `<digits>@s.whatsapp.net` address parses as a phone and an LID as `<user>@lid`. brain's `Handle::parse` is a new function with a region argument (Q1), tested against desk's expected outputs where the region is NZ. Suggestions never join two people who each hold a phone (`manual.rs`, `suggestions` doc comment).
- **omit's CRM** is core's contacts and companies (`crm_*` tools). The match index carries `opted_out` (outreach opt-outs, by email) and a `noAi` company list (`crates/desk-crm/src/types.rs:452-500`). `opted_out` means "do not market to them". It is not "do not record them".
- **The local model** is Qwen3.5-9B Q6_K (`crates/resident/src/generate.rs:18`, pinned `3885219b`), run in process through llama.cpp inside `omit-resident`, a LaunchDaemon that desk installs, running as the hidden user `resident` and answering on a socket in `/Users/Shared/omit-resident` that accepts only admin peers (`docs/runbooks/resident-install.md`). It was spun down on 1 Dec 08:56 (`system/nz.omit.resident` disabled, about 8 GB freed) until "it moves into brain and is useful" (brain room `chief`). Measured: 31 to 35 tokens a second, about 1,000 tokens a second reading; strong on short yes or no judgements, weak on long extraction (overlap with Haiku 0.27 to 0.52, nothing returned on 20 percent of notes) (socrates session 28 Nov, resident probe findings). One call at a time.

## The design

### Q1. What a person is

Recommendation: a person is a typed core in the store and a loose part made of ordinary notes and links.

**Typed (the store, additive migration `NNNN_people`, NNNN the next free store number).** These parts are typed because a decision or a join reads them, and a wrong value there records someone who said no:

- `people(id, display_name, kind, made_by, created_at, merged_into, forgotten_at)`. `id` is a uuid v7, never an integer, so two computers can both create people and sync takes the union. `kind` is `self | person` (`self` is the user: they consent to their own recording and are never declined). `made_by` is `source | user | proposal`.
- `person_names(person, name, folded, origin)`: the display name and every alias, with a folded form (NFKD, combining marks dropped, case folded, spaces collapsed) for matching.
- `person_handles(person, kind, value, origin)` with `UNIQUE(kind, value)`: one handle belongs to one live person. `kind` is `email | phone | wa_lid | ...`. `value` is only what `Handle::parse` returns, never raw text. A phone with no country code parses only when the user's region is set in config; with none it is not a handle (it stays a name). A `@s.whatsapp.net` address is a phone, as in desk.
- `person_facts(id, person, scope, source, state, at, evidence)`: consent facts, append only (Q3).
- `person_links(person, system, external_id, by)`: a pointer to the same person in another system, such as the omit CRM (Q6).
- `person_merges(id, winner, loser, evidence, moved, at, undone_at)`, `person_pairs(a, b, evidence, by, state, at)`: Q2.

**Type safety, exactly.** Rust has three types that nothing else can build: `Handle` (a normalised kind and value, only from `Handle::parse(raw, region: Option<Region>)`, whose fields are private to the crate), `PersonId` (a uuid, only from the store or `new()`), `Scope` and `Verdict` (below). A string never reaches a decision: `may_record` takes `&[Handle]` and `&[Name]`, not text, so an unparsed phone cannot slip past as "no match". In SQL, what is closed has a `CHECK` (`state IN ('declined','granted')`, `by`, `origin`, `kind` of person), and what must grow has none (`person_handles.kind`, `person_facts.scope`, `person_facts.source`), because the store only adds and a CHECK cannot be widened. Ruling: an open column is read through a closed Rust enum with an `Unknown(String)` arm, a write of an unknown value is refused, a read of one from a newer release is kept untouched and never dropped, and an unknown `scope` on a decline row means deny. Reason: the schema can grow by a release without a rebuild, and a newer release's no is never lost to an older one.

**Loose (notes and links, no fields).** What brain learns about a person is not a column. It is the notes that name them and the links to those notes:

- `person_notes(person, note, via, by, state)`: `via` is `attendee | sender`, from a source that knows who spoke (meet, WhatsApp), accepted at once. A `mention` via is a later spec. `note` is a record id in `notes`, so a link follows a rename.
- A person's "page" is not a file. Ruling: brain writes no person note into the vault. Reason: principle 5, and a person file would be a second copy of the name and handle that drifts from the store. The page is what the `person` tool returns (Q4): the typed core and the linked notes with their titles. Names typed by guests are fenced in the reply like note text, as data and never instructions (`typed_names_are_fenced`).
- There is no derived summary in this release: the model's two jobs are proposals only (Q2). A summary cache is a later spec.

**Why not a CRM's fields.** No company, role, stage, tag or free-text "notes" column. Those are the stiff parts and omit's CRM owns them. A person starts as a name and a handle from a source and gains structure only as sources add handles and facts.

### Q2. How people are found and merged

Recommendation: exact handle, then a deterministic proposer, then the local model, each only proposing; the person's own yes (the user's) decides.

An ordered decision list, evaluated for every name a source gives brain. Each row has a named test in the plan.

1. **Exact handle.** The source's handles are parsed. If any parsed handle equals a live person's handle, that is the person. If the handles name two different people, nothing is merged and a `pair` proposal is made (`handles_naming_two_people_propose_never_merge`). `exact_handle_finds_the_person`.
2. **Name match, every one.** A folded name equal to the folded name or alias of any live person is a **name match**, and it returns every such person, not only a unique one. This holds whether or not the source also gave handles, and whether or not those handles agree: a returning person with a new phone and the same name is still a name match. A name match is used for one thing only: to deny (Q3). It never adds a handle, never merges, never grants (`a_name_match_never_grants`, `a_name_match_never_merges`, `two_anas_one_declined_blocks_both_for_record_only`, `a_new_phone_with_a_declined_name_still_denies`). Ruling: names are matched loosely only in the direction that can only cost a note, never in the one that records someone. Reason: two people called Ana is a nuisance; one Ana's yes read as the other Ana's is a person recorded who said no.
3. **Making a person is a separate, writing step.** Resolving (rows 1 and 2) only reads and is what `may_record` uses. Making is a write done by a source after resolving finds nothing: a new person with that name, `made_by: source`, and the source's handles. Not made when the source is only a count of strangers (meet's `unknown`). Ruling: `may_record` never writes. Reason: a check that writes can fail a capture on a full disk and can be raced.
4. **Two phones are two people.** A handle of a kind already held by a different live value on the other person blocks an automatic merge proposal, as desk's `suggestions` does (`crates/people/src/manual.rs`, its doc comment: "never two people who each hold a phone, since two different phones are two people"). `two_phones_are_two_people`.

**Proposals.** A pair is `proposed` with its evidence (`same_name`, `shared_handle_of_another_kind`, `same_link`, `model`), is shown by `due` and `people`, and moves to `accepted` or `refused` only on the user's yes. `refused` is remembered by `UNIQUE(a, b)` with `a < b` always stored in order, so swapping the pair cannot bypass it (`a_refusal_holds_for_the_swapped_pair`). Accepting a pair merges: the loser gets `merged_into`, its handles, notes and links move to the winner (names stay on each person; a name resolves to the whole merge component and consent reads every fact in it), and `person_merges.moved` records every moved row (a JSON object `{table: [row ids]}`) so `undo` restores them exactly. A merge never moves or deletes a fact: facts keep their original `person` and are read through the merge chain (Q3), so an undone merge cannot lose or invent a no (`undo_restores_every_fact_exactly`). Merging a person into `self` is refused, so a decline cannot be hidden by it (`a_merge_into_self_is_refused`). An undo that would break a handle's uniqueness is refused whole, with the clashing handle named, and changes nothing (`an_undo_that_clashes_changes_nothing`).

**The local model proposes one thing, short and optional.**

- Given two people's names, handles and the one line of source each came from, answer one of `same | different | unsure` from a fixed set under a JSON schema (the resident constrains output by schema today, `crates/resident/src/link.rs`, which already judges signal links). A `same` becomes a proposal with evidence `model`. `different` and `unsure` change nothing (a `different` is not a refusal; only the user refuses).
A note-mention finder (which people a note is about) is left to a later spec: it needs a source of note text and a short-text limit this release does not build.

Ruling: the model only ever chooses among options brain wrote, never free text that reaches a field. Reason: the 9B is strong at short fixed-set judgements and weak at long extraction (probe findings above), and a schema-bound answer makes it deterministic enough to test.

**What reaches which model.** The local model is local: a person's data goes to it only on the user's own machine. A consumer model (the person's Claude, ChatGPT) never receives a name, handle or fact from this feature, with one exception the user's settings already govern: the `person` tool's reply is read by the user's own agent, as any note search is. That reply leaves out a person who has an `ai` decline (Q3, `ai_decline_hides_a_person_from_the_tool_reply`, name and notes both). `nothing_leaves_for_a_consumer_model_without_ai_scope`.

**Reaching the local model, and when it is off.** Ruling: brain gets one small seam, `LocalModel`, with one caller, the pair judge, and nothing else. It is configured by `local_model.socket` in brain's config, off by default, and for Robin it names the resident's socket. The resident gets one new slot, schema-bound like its link slot, (`people-pair`, in the resident's own wire style) built in omit-monorepo by the chief's lane; brain's repo is public and carries no omit path. The resident is a LaunchDaemon that must be running (it is spun down today), the socket admits only admin peers (Robin's own user is one), and it answers one call at a time at roughly 20 to 45 seconds a call.

When the model is off, down, loading, waiting out memory pressure, over budget or slow:

- Matching and consent are unchanged. Neither reads the model.
- The proposer does only rows 1 to 4 and the deterministic evidence above. Fewer proposals, never wrong ones.
- The model passes run in the daemon's idle pass only, never in a hook, a capture or a source's check, with a bound of a few calls per pass and a timeout. A failure is logged once and retried on a later pass, never raised to the person.
- `brain status` says "people: local model off" in one line. No Claude fallback, ever (Robin, 6 Nov: no fallback).

Other brain users do not have the resident. For them the seam is unconfigured and everything above works at its deterministic level. A later release may point it at a model they run themselves; this spec does not design that.

### Q3. Consent

Recommendation: a decline is a fact on the person with its source. Every capture source asks `may_record` before recording and fails closed.

**A fact.** `person_facts` is append only. A row says: this `person`, for this `scope`, as of `at`, `state` `declined` or `granted`, stated by this `source`, with `evidence` (a meeting note id, a meet room id and the choice, or a WhatsApp chat id: never the words). `scope` is `record` (brain may capture what they say or write: a call, a chat) or `ai` (their words may reach a consumer model). `source` is `meet | whatsapp | call | mail | crm | told`. `told` is the user recording that the person said so. A `told` grant requires `evidence`: the id of an existing note brain holds that shows it (`a_told_grant_with_a_missing_note_is_refused`). A decline never needs evidence: a no is accepted on any word.

**The decision, ordered, each a named test.**

1. A store that cannot be read, an unreadable row, or a clock that fails: `Deny(Unreadable)` (`unreadable_store_denies`).
2. Resolve the people the source named (Q2 rows 1 and 2), following `merged_into`. Every name match counts. A person who is `self` is skipped. Also look up each handle and each folded name in `person_tombstones` (Q4, forget): a hit is a decline with no person (`a_forgotten_declined_name_still_denies`).
3. For each person and the scope: take the latest fact per source, ordered by `(at, id)`, the fact id being a uuid v7, and at equal `at` a decline beats a grant. If a `told` grant is the newest of all of them, it wins. Otherwise any source's latest fact being `declined` means `Deny` (`any_sources_latest_decline_denies`, `a_newer_told_grant_lifts_older_declines`, `equal_times_deny`, `a_decline_made_at_the_same_instant_as_a_grant_wins`). A fact's `at` is never earlier than the newest fact the writing computer had read for that person (`a_grant_cannot_be_dated_before_the_no_it_lifts`), so a slow clock cannot bury a no.
4. An unknown `scope` or `source` on a `declined` row denies (`unknown_scope_decline_denies`).
5. No person denies: `Allow`. `Allow` means only that people have no objection. The source still needs its own consent (meet's ok, brain meet's "has everyone agreed"). People can only subtract (`people_never_grant_a_source_its_own_consent`).

Ruling: lifting a no is the user's act and an agent cannot do it alone. `person_tell` with `granted` or `lift` only asks: brain's daemon opens a yes or no window (`brain_platform::dialog`, own-store plan 2) and writes the grant only on the user's Yes; with no window, no daemon or no answer, nothing is written (`an_agent_call_alone_cannot_lift_a_decline`, `a_lift_with_no_window_is_refused`). Reason: a note brain reads can carry text that tells an agent to lift a no, and a standing no must not fall to injected text. Principle 3 holds: the normal path is a plain yes or no, not a command. A decline needs no such step, since adding one only subtracts. With that, a "no" lifts only by the user's `told` grant with the note that shows it, or, for the machine source `crm`, by the bridge retracting its own `crm` fact when the flag clears. No source other than those ever writes a `granted`. In particular a meet `ok` writes no fact at all (`a_meet_ok_writes_no_fact`). Reason: a no given in a call is not undone by a different channel's silence, by a later call where someone types the same name, or by anything a guest can do alone; and a no must not be lost to a merge, a sync or an older release. Meet itself never loosens a token's choice (`apps/meet/src/store.ts:34-36`) and a typed name is not an identity. Alternatives rejected: latest fact wins across sources (an old "ok" from a sloppier source erases a newer no), and a meet `ok` retracting a meet no (a new token typing "Ana" would lift the real Ana's no).

**`may_record` is one read-only function.** `may_record(store, who: &Who, scope: Scope) -> Verdict` where `Who { handles: Vec<Handle>, names: Vec<Name> }` and `Verdict = Allow | Deny { person: Option<PersonId>, since: Option<Timestamp>, source: Option<Source>, why: Why }` with `Why = Declined | Tombstone | Unreadable`, and an unreadable store never reads as "someone declined" in any text shown`. Text never crosses. It reads only the store, never the model or the network, and writes nothing. It is the only way to read a fact; the store's read of facts is private to the crate. How callers are held to it is Q5. "Fail closed" here means: any error, timeout or unreadable row is a deny, proven by tests, and the latency is a measured budget, 100 ms for 1,000 people and 10,000 facts (`may_record_is_fast_enough`), not a promise.

**Writing a decline is a second function.** `note_decline(store, name, handles, source, evidence)` resolves, makes a person if none matches, and appends a `declined` fact. The recorder calls it through the second hidden subcommand (Q4). It is idempotent per (person, scope, source, evidence). A decline is written whenever the recorder reads a guest row whose consent is `no_record`, present or not, in the live room; a decline made at a knock for a room that never goes live is seen only if the room goes live within meet's 30 days, and that limit is stated rather than hidden.

**Where facts come from.**

- meet: a guest's `no_record` becomes a `declined, record` fact from source `meet`, evidence the room only. Written by the recorder when it sees the choice, not by meet. A meet `ok` writes nothing.
- brain meet by hand: its "Who else is on the call?" names are checked (below). A "no" to "has everyone agreed?" names nobody and writes no fact. If the user names who objected, that is a `told`.
- WhatsApp: a person's message saying not to be kept is not parsed (no model decides consent). The user records it with `person` (Q4), which is a `told` fact.
- CRM: the omit bridge (Q6) writes `ai` declines for a person linked to a no-ai company, source `crm`, and retracts them when the flag clears.

**What each source does.** The check is the source's, the rule is brain's.

- **brain meet watch.** The recorder asks per guest, using the guest's typed name (Q7), and treats a `Deny` as the same state as a no-record guest: `not clean`, reason `guest_declined`, the trim rule in the consent spec Q3 unchanged. The note says "a guest", never who, and never says the no was standing.
- **brain meet by hand.** Its "Who else is on the call?" names (`Record.swift:72`) are run through `may_record`. A `Deny` stops it before it records, with one line: "Not recording: someone on this call asked not to be recorded." It never says who. This closes the hand-run path for Goal 1 and is a change to the consent lane's recorder (Handoffs).
- **WhatsApp (contract for its lane, whose spec is not in brain yet).** One call per message author. A one-to-one chat with a denied person keeps nothing; a group drops a denied sender's messages and keeps the others'; a group message whose sender brain cannot tell is held.
- **Mail (contract).** Mail comes through connectors and brain keeps a gist and a link. It asks for the `ai` scope only (a gist is what an AI later reads), not `record`: an email is the user's own correspondence, not a capture of someone's speech. So a `record` decline does not stop a mail gist or the person tool's reply, by design; an `ai` decline does.
- **`capture`** (the user saving their own words) is not gated: it is the user's note, not a recording of another person.
- **Any future source** calls the same function, is added to the source manifest, and the repo rule (Q5) fails until it does.

**Lifting a tombstone.** A `told` lift names a handle or a name and an existing note as evidence, and deletes the matching tombstone rows (`a_told_lift_removes_a_tombstone`, `a_lift_without_the_evidence_note_is_refused`).

**Before and after.** A decline stops capture from then on. Notes brain already holds about that person are not deleted (principle 6: nothing deleted without a yes). They are named once in `due`: "you have 4 notes from before Ana asked not to be recorded", for the user to keep, archive or close. A person who is forgotten (Q4) keeps only keyed hashes of their handles and names, with the decline.

**A declined person who is not known yet.** A guest with no match who declines is made a person by `note_decline` (row 3), with the name as typed, so the next call blocks. This is how "someone we know inside of brain" comes to be known.

### Q4. Where it lives, and what the user sees

Recommendation: brain's own store, two agent tools, no command needed.

- **Where.** `store.db`, additive migration `NNNN_people`, in `crates/brain-index` as a `people` module, because the store's connection is private to that crate and the layering rules put it there. The tables are added to the store's own list of what it was told (`told()` in `store.rs`), so `store_migrations_only_add` protects declines through every later release. Ids are uuid v7. Facts and merges have uuid primary keys, never autoincrement integers (`people_tables_have_a_text_primary_key`).
- **The user sees it through the agent.** Two MCP tools beside `capture`, `confirm` and `correct`:
  - `person`: find by name or handle and show one: names, handles, what they have agreed to and where and when, linked notes, proposals waiting. A name that matches several lists them.
  - `person_tell`: one action at a time: add an alias or handle, record that a person said no (a `told` decline, no evidence needed) or yes (a `told` grant or `lift`, which needs the note id as evidence), accept or refuse a proposal, merge two people or undo a merge, link or unlink an external id, forget a person.
- `due` lists open proposals and the notes from before a decline, each one line, with the rest of what is due. A proposal is answered in chat ("yes, same Ana") and the agent calls `person_tell`.
- **No command is needed.** Two hidden subcommands exist for the Swift recorder, which cannot link Rust: `brain people may-record` (reads) and `brain people note-decline` (writes a decline). Both take a JSON batch on stdin, never argv, so a typed name never shows in a process list, and answer one line of JSON. `may-record` exits 0 for allow, 1 for deny and anything else is deny. The recorder calls it once per poll for all guests, with a 1 second timeout, and a timeout or error is the same state as an unreachable consent read: not clean (consent spec Q2). They are not documented to users.
- **Forget.** `forget` removes a person's names, handles, note links and facts' evidence and keeps `forgotten_at`. If the person has a standing decline it keeps one thing, in `person_tombstones(key, kind handle|name, scope, source, at)`: an HMAC of each handle and of each folded name, so a declined person who asked to be forgotten is still not recorded, a meet guest with no handle included. The key is a random per-store secret in the store's meta, never in a file the user sees, so phone numbers cannot be guessed back from the hashes. `may_record` reads tombstones (Q3 row 2). A person with no decline is removed whole. Stated cost: a tombstone still blocks everyone who types that name, and the user can lift it with a `told` grant like any no.
- **Sync, later.** The sync design's document is per note ("What changes in sync core" in `docs/specs/2026-11-30-own-store.md`), so people need their own sync object beside it, which sync's lane adds. It carries the person, their names, handles, facts, links and merges. Because facts, merges and links are append-only sets of rows with uuid ids, two computers' people merge by union and a conflict cannot lose a no. A handle claimed by two different people on two computers becomes a pair proposal, never an automatic merge. People are the user's own devices only: they are not part of any shared folder or room.

### Q5. Tests that prove it

Written before the code, each shown red first, with the input or mutation that turns it red. No real personal data: names and handles are synthetic (`Ana Example`, `+64 21 555 0100`, `ana@example.test`).

- **Types.** `a_handle_cannot_be_built_from_raw_text` (compile-fail test; the fields are private), `handle_parse_matches_the_desk_vectors` (desk's expected outputs for its inputs, region NZ), `a_local_number_with_no_region_is_not_a_handle`, `an_unknown_kind_read_from_a_newer_release_is_kept`.
- **Matching.** The Q2 rows, by name. Mutation: a name match that adds a handle turns `a_name_match_never_merges` red.
- **Consent.** The Q3 rows, by name, plus `every_released_store_upgrades_with_what_it_was_told` extended with a people fixture, and `a_decline_survives_merge_undo_forget_and_a_newer_release`.
- **Fail closed.** `unreadable_store_denies`, `a_hung_check_denies` (the recorder's timeout), `no_answer_means_deny` for the hidden subcommand's exit codes.
- **Every source asks.** A `brain-repo-rules` test, `every_capture_source_asks_may_record`, reads a manifest `CAPTURE_SOURCES` of module paths and fails any whose code has no call expression `may_record(` outside comments and strings. Today the manifest holds the one Rust capture source that exists, `crates/brain/src/meetings.rs` (the hand-run path and the watch check); WhatsApp and mail add their modules in their own plans, and the rule is red until they do. The Swift recorder is held by `a_denied_guest_makes_the_read_not_clean` against a recorded `/device/live` fixture, not by this scan. Mutation: delete the call in `meetings.rs` and the rule is red; a manifest entry for a missing file is red too.
- **Model.** `matching_works_with_the_model_off`, `a_model_answer_outside_the_fixed_set_is_dropped`, `model_pass_never_runs_in_a_hook`, `a_model_call_never_blocks_may_record`. The model is faked at its socket, the boundary brain does not own, with real recorded schema answers as fixtures.
- **Privacy.** `ai_decline_hides_a_person_from_the_tool_reply` (name, handles and linked notes all absent from the reply, with a person who is not declined present as the control), `no_person_data_is_in_any_model_input_but_the_local_seam` (every call site that builds a model input is the `LocalModel` seam, checked by a recorded fake that sees all inputs), `people_are_not_in_a_room_or_shared_folder`.
- **Cross-source scenario.** `a_decline_in_meet_blocks_whatsapp_and_the_next_call`: the recorder records a decline for a typed name from a `/device/live` fixture, a WhatsApp fixture message whose sender's contact name folds to the same name is dropped, and a second call with the same typed name goes `not clean`. A guest has no phone, so the link between sources is the name, in the deny direction only.
- **The same-name case.** `two_anas_one_declined_blocks_both_for_record_only`: both are held for `record`, neither is merged, and the next proposal asks the user.

### Q6. How brain people and omit's CRM relate

Recommendation: the CRM owns the business; brain owns the person across sources and what they agreed to. They are linked by handle, and no fact is typed twice.

For Robin, in a line each:

- **What the CRM owns.** Company, deal, stage, task, outreach `opted_out`, and the per-company `noAi` promise. brain people never stores these.
- **What brain people owns.** One identity across call, chat and mail, and capture consent.
- **The link.** `person_links(person, 'omit_crm', contact_id, by)`, written by a small omit-owned bridge that runs on Robin's machines, because brain is public and carries no omit code. The bridge matches by exact email or phone (both sides already normalise the same way) and links only on an exact match; anything else is a proposal in brain's `due`. Neither side imports the other's records.
- **No-ai.** The bridge reads the CRM's `noAi` list and writes `ai` declines (source `crm`) for linked people at a no-ai company, retracting them when the flag clears. brain never reads the CRM itself.
- **Outreach opt-out is not a recording opt-out.** `opted_out` is not copied into `record`. If the user wants a person who opted out of outreach to be unrecorded too, they say so (`told`). Ruling, reason: they are different promises and merging them would make both wrong.
- **Desk's own `crates/people`.** It is omit's local correspondent store for the desk app. It is not replaced here. Where both exist on Robin's Mac the bridge links them by handle (a person in desk carries `crm_links` already), so no fact is typed twice. Three stores hold handles (the CRM, desk's people, brain people); each fact has one owner as listed above and the others link to it by handle, never copy it. Reducing three to two is a later cleanup. A later cleanup may point desk at brain people. Not decided here.

### Q7. What the consent spec must change for this

brain meet watch can only name a guest if meet tells it a name. The consent spec says `/device/live` carries `pid`, "never a name". A `pid` is meaningless outside meet, so a standing no cannot be matched to it. This is more than a field. Each change below is for the consent lane and the chief to accept or refuse; this spec does not assume them and works without them only as the hand-run gate.

1. **`label`.** `/device/live` guests carry `label`, the name the guest typed, on the authenticated bearer route to Robin's own Mac only. The host page already shows these names. `label` is never logged, never in `POST /device/state`, never in a note, and the recorder compares it locally and drops it.
2. **Q1 of the consent spec** ("one rule, computed once, in meet. The recorder asks meet and never decides") becomes: meet's rule decides a call, and brain adds a standing no that can only make the call `not clean`. The recorder decides nothing the server allowed; it can only subtract. The consent spec's anti-goal "a second consent rule beside the one the meet server computes" is therefore bent, and this spec says so rather than hiding it: the second input is subtractive only (`people_never_grant_a_source_its_own_consent`).
3. **Its anti-goal on guest text** ("a name, or any guest text, in an event, a log line or a model input") keeps holding for the recorder's logs, state posts and notes; `label` is the one name that crosses, to Robin's own device, over the bearer route.
4. **Its test list** gains `label_is_never_logged_or_posted`.
5. **Retention and the guest's page.** Meet purges a guest row at 30 days. brain keeps a decline on Robin's Mac until he lifts it. The guest's consent page copy ("The recording stays with omit...") does not tell the guest that a no is remembered. Recommendation for Robin, who owns that copy: add "If you say no, omit remembers that you did." Until the copy changes, a standing decline is held and is the stricter side of the promise, so it breaks nothing the guest was told, but the copy should say it.
6. **A decline made at a knock when no room is live** is seen only if that room goes live within meet's 30 days (Q3 above).

Limit stated plainly: a typed name is not an identity. A guest who types a different name than last time is not blocked. A later change can mint a guest link per person so a name is not needed; that is not designed here.

### Q8. Signed people: permissions to a verified identity (a later slice)

Robin, 3 Dec: "people can also extend our concept of permissions - so that if a user chose to they can grant permission to a specific fingerprinted/signed user". Recommendation: design it here so the people model carries it, build nothing now. It falls out cheaply only in one place, a reserved arm (below); everything else waits for sync's permissions slice, which is itself not designed or built (the sync spec lists "rooms, permissions and time-limited keys" as slice 3 and "grants" under "Not in this slice", `docs/specs/2026-11-29-sync-core.md` lines 155 and 328).

**What sync already has, reused and not duplicated** (sync-core spec, "Keys, computers and recovery", line 210 on): every computer makes its own Ed25519 signing key and X25519 wrapping key; ids are the first 16 bytes of a hash, shown in base32 groups of four (as the recovery code is); a ticket is base64url JSON, a dot, and an Ed25519 signature over a version string and the bytes (`brain ticket v1`); an entry of a kind this release does not know is kept and not applied; every grant is a window the daemon opens ("Every grant is a window", line 300), which a tool can only ask for.

**Fingerprint.** A key's fingerprint is that same hash-prefix and base32 form over its Ed25519 public key. The function is sync's (`brain-sync` codes); brain people imports it and does not define a second one. If sync's slice ships without exposing it, this slice waits for it rather than writing its own.

**Verified.** A person record can carry fingerprints, `person_keys(id, person, fingerprint, verified_by, at, revoked_at)`, beside its handles. A fingerprint is verified only when the user did it in the daemon's window: either by approving that key as a colleague through sync's approval path (the two people say their codes aloud, which is what makes the key theirs), or by typing a fingerprint the person read out and seeing it match. A name a key's owner typed is a claim and never verifies. A verified fingerprint outranks a handle and a typed name: it is the only thing in this design that identifies a person without trusting what they typed.

**A grant.** A grant is a signed statement `brain grant v1`: grantor fingerprint, grantee fingerprint, scope (`record` or a space read), a nonce and a time, signed by the grantor's key. Examples: "Andrew lets Robin's signed identity record his calls" (scope `record`, on Robin's machine it lifts Andrew's standing no for Robin only); the user lets a named signed person read a space (sync's grant entry in a business space, sync's to define; people only names the grantee).

- Only the grantor creates a grant, in the daemon's Yes window on the grantor's own machine, exactly as in Q3's ruling (`an_agent_call_alone_cannot_grant`). No tool, agent or received message creates one.
- The receiving brain stores it as a fact with source `signed`, `evidence_key` the grant's hash, after checking the signature against a verified fingerprint of the grantor's person and that the grantee fingerprint is this machine's own. It applies no window on the receiving side: the grantor already said yes in theirs. A grant that fails either check is dropped and logged without the names.
- **Revoke wins at once.** A revoke is a signed `declined` fact. Q3 already says any source's latest decline denies and a decline beats a grant at equal time, so a revoke needs no new rule. A signed grant lifts older declines of that one person and no one else's, only when it is the newest fact of all, only on the grantee's machine, and a later decline of any source denies again (`a_revoke_denies_at_once`, `a_signed_grant_lifts_only_for_its_grantee`, `a_signed_grant_never_lifts_another_persons_no`, `a_forged_grant_is_dropped`, `a_grant_after_a_newer_decline_does_not_lift`).
- **Delivery.** In a shared business space a grant travels as an entry of its own kind, which an older release keeps and does not apply (sync's rule). Outside a space it is a base64url token the grantor hands over, in the ticket's own envelope shape.

**Where sync's model does not fit, and what this slice adds.**

1. Sync's keys are per computer, not per person, and a computer that rejoins makes new keys. So a person has a set of verified fingerprints, one per approved computer. A grant or revoke signed by any current member of the set counts. A removed computer's key signs nothing after the last sequence its removal named; what it signed before stands until revoked.
2. Sync has no person-to-person statement: its entries live inside one workspace and its signed object is a ticket for the relay. This slice adds one signed kind, `brain grant v1`, in the ticket's shape, and no second key model.
3. Sync's approval verifies a key to let it into a space, not to name a person across spaces. People record that approval as `verified_by = sync_approval` with the workspace id; the same key seen in two spaces is one fingerprint.

**What is built now.** Only this: `Source::Signed` is a named arm (it already falls into `Unknown`, whose decline denies and whose grant is ignored), and the `person_keys` table is not added until the slice is planned (a migration only adds, so it can arrive later). Nothing here changes the plan.

## Not in this spec

Companies and deals; a person file in the vault; recording consent for mail beyond the `ai` scope; reading people out of old notes in bulk; matching by similarity or voice; a user-run model for other brain users; a UI beyond the agent tools; desk adopting brain people.

## Calls

1. **A person file in the vault, or only the store.** Chosen: store only, a page by tool. Other way: a made note per person, readable in the user's own editor, at the cost of a second copy that drifts.
2. **Names match loosely to deny, never to allow.** Chosen. Other way: handles only, which lets a returning guest with a changed phone through.
3. **One scope or two.** Chosen: `record` and `ai`. Other way: one flag, which cannot say "keep, but not to a model".
4. **A decline lifts by its own source or a `told` with evidence.** Chosen. Other way: latest wins.
5. **The model proposes only.** Chosen, no override.
6. **No retroactive deletion.** Chosen; `due` names what exists.
