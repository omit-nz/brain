# People profiles: every source feeds one profile per person, richer and never bigger than it needs to be

Status: spec, 8 December 2026; slice 1a built. Joins by meaning are held, typed lines and transcripts alike, by the chief's ruling of 9 December 2026: on both bundled models a line and its opposite news score above a paraphrase, and a line joined to its opposite is a wrong answer. Slice 1a ships `cluster`, the text floor and two repository rules. A join comes back only with a check that passes `refuses_opposites`, in a change that lifts `profiles_hold_no_join` (Build order). Written against `origin/main` at `6e2f813`, with the people design (`docs/omit/specs/2026-12-03-brain-people.md`), the WhatsApp source as it stands on pull request 77, the sources design (branch `worktree-brain-sources-spec`) and the newer wins design (pull request 109) as its seams. Six cold reviews, their findings folded in, the sixth with no blocker; the fourth moved slice 1 off a copy of WhatsApp's senders in the people store, which every review found a new way for a hold or a decline to miss. Its private half (the case that prompted it and the people it names) is kept outside this repository.

## Questions for the chief

Answered 8 December 2026: the chief of staff took 1 and 3, the maintainer took 2; each as recommended. Question 3's build order: the parts that do not need pull request 77 are built first.

1. **Patterns only, or wants too.** Recommended: slice 1 keeps what a person says on more than one day (a pattern), by one general rule. A want said once is found by search, as today. Telling a want from any other line without a model takes a list of phrasings, which this design does not build; if the chief wants one, it is measured on its own fixture first and asked for again with the numbers.
2. **Who reads a profile.** Recommended: the agent the person already uses, through the `person` tool, as it already reads the same lines through search. No model writes or summarises a profile; the profile is brain's own code on the computer, with the embedding model brain already bundles. A profile shows only lines search shows (Ruling 2), so it adds no words an agent cannot already read. This bends the people design's anti-goal that a person's words do not reach a hosted model through that feature; this change amends that line, and the amendment stands or falls with this answer. One gap is search's, not this design's: an `ai` decline hides a profile, but WhatsApp asks only the `record` scope, so the same person's day notes stay in search. Closing it is a call on search, raised here and not made.
3. **Release.** A profile is a feature, so a minor version, after the versions already promised (WhatsApp first: slice 1 needs its lines).

## Why

A person's recurring pain, said in passing on many days across chats and voice notes, is found today only by someone who already knows to search for it. brain holds every line, and WhatsApp knows who wrote each one, yet nothing joins a writer's lines across days and chats. A profile that joins them shows the pattern up front. A profile that only joins them would be a pile: a person writes thousands of lines, and most say nothing about them.

## Vision

- Joins what the person already uses (1): the profile is built from the sources brain already reads. Nobody fills it in.
- Never in the way (2): the profile is built in the daemon's pass, on its own clock. No hook, save or search waits for it.
- No commands (3): the normal path is the `person` tool. `brain person <name>` exists for tests.
- Local first (5): a profile lives in brain's index, derived from what sources keep, never in a note, and holds no copy of anyone's words or names.
- Consent first (6): a profile holds only lines search shows, and a `record` or `ai` decline or a hold hides it whole. Whatever a source deletes, the profile loses at the next pass.
- Model agnostic (9): patterns come from the bundled embedding model and plain counting. No model call, local or hosted, writes any part of a profile.

## Done means

| # | | Slice |
|---|---|---|
| 1 | Every WhatsApp writer's text and voice lines that search shows are that writer's evidence, with no step from anyone, including lines stored before this release. | 1 |
| 2 | Lines of one writer that say the same thing on at least two days become one pattern: one line in their own words, its first and last day, how many days, and which sources. Held (9 December): no join by meaning yet (Build order). | 1 |
| 3 | A line said alike by many writers (a greeting, a thanks) is not a pattern of anyone's. Held (9 December): it needs a join by meaning. | 1 |
| 4 | A profile shows at most ten patterns, most days first, and says how many more there are. Held (9 December): there are no patterns until a join comes back. | 1 |
| 5 | A line search stops showing, or a source deletes, leaves every pattern at the next pass; a pattern left with fewer than two days goes. An edited line is read again with its new words. Held (9 December): the half on patterns. | 1 |
| 6 | A writer with a `record` or `ai` decline under their address-book name or newest name, or whose own address is held, has no profile in any reply and is not named when a name fits several writers. | 1 |
| 7 | A writer first seen by a linked id and later resolved to a number is one profile. Held (9 December): the half on patterns; the lines are still one writer's. | 1 |
| 8 | Two patterns of one person on the same subject show the newer first, the older marked as older. Neither is dropped. Measured before it is built. | 2 |
| 9 | A person known to WhatsApp and to another source by one phone number is one profile, joined to the people store; sources items with a `person` key and calls whose recorder gives a speaker's handle feed it. Waits on the sources design's amendment for `person` keys. | 2 |
| 10 | A search whose question names exactly one person brain knows adds that person's top three patterns after the notes. | 2 |

## Not goals

- A summary, a label or a description of a person written by any model. A pattern is said in the person's own words or not at all.
- A copy of anyone's messages or names. A profile points at lines and reads names where their source keeps them.
- A person note in the vault (people design, Call 1).
- Joining by a name. Lines join one writer only by the source's own address for them.
- Deleting anything a decline or a hold does not already delete. A profile is hidden, never pruned of what its source still keeps (people design, Not goals: retroactive deletion).
- Any profile in a room, a shared folder or a colleague's search (people design, Not goals).

## Today

- People records hold names and consent facts only (`crates/brain-index/migrations/store/0003_people.sql`, `crates/brain-index/src/people/`). `person_handles` and the `person` tool are designed and not built. `may_record` resolves every person holding a name, so a decline denies everyone who shares it.
- The repository rule `people_reach_no_model_or_network` refuses any file under `brain-index/src/people/` that names `embed` (`crates/brain-repo-rules/tests/rules.rs`).
- WhatsApp, on pull request 77, keeps each line in `wa_lines`, keyed by `(chat, sender, msg_id)`, with `sender` a keyed hash of the writer's address, `sender_name`, `day`, `kind`, `text` and `state`. The account's own lines carry `sender_name` `Me`, set from the message's own flag; the session knows the account's two addresses (`own`, its number and its linked id). A known writer's address-book name is in `wa_contacts` and overwrites `sender_name` on every one of their lines, so a name they wrote under is lost once they are a contact; with no name at all, `sender_name` falls back to the number. `readdress` moves a linked id's lines to its number's `sender` once resolved, except under a company hold. Before a line is kept, WhatsApp asks `may_record` with the address-book name, the sent-under name and the number. A writer with no name at all has the number as `sender_name` (`short`), and `readdress` writes it there too; otherwise the number is held only in the encrypted session. A voice line's text starts with `[voice, m:ss]` before its transcript. A hold (`WaTx::forget`) deletes the chat's lines, contacts and chat row; a hold on a person keeps their lines in groups, and only a company hold deletes a sender's lines everywhere. Search reads WhatsApp days through the `readable` view (`whatsapp.rs`), which leaves out held days, withheld and kept folders; a day the person edited, moved, archived or deleted is `stopped` in `wa_days`; history taken before the hold screen closes has no note. A `record` decline stops new lines and keeps what was stored.
- Sources items carry no `person` key, and a personal source keeps no title or gist (sources design). Its owner said on 8 December it adds `person` to `item_keys`' kinds in its slice 1; the key's shape is an amendment to that spec, not yet made, and slice 2 here cites it once it lands.
- brain bundles one embedding model, bge-small (`crates/brain-index/src/embed.rs`), run on the computer, and embeds whole notes. Debug tests run a `HashEmbedder` that only matches shared words.
- A `no-ai` tag is parsed and read by nothing yet (`docs/visibility.md`).
- Newer wins groups judged hits on one subject by the question's rarest naming word and marks the older `older_than` the newer (pull request 109). It is not built.

## Words

- **Writer**: one `sender` of WhatsApp lines, other than the account itself. In slice 2, a person of the people store.
- **Evidence**: a writer's line that search shows.
- **Pattern**: evidence from at least two days that says the same thing.
- **Profile**: a writer's patterns, as the `person` tool shows them.

## How it works

### Ruling 1: slice 1's profile is a WhatsApp writer, read where WhatsApp keeps them

A profile in slice 1 is keyed by `wa_lines.sender`. Nothing is copied into the people store: no person, name or handle. So when a hold deletes a chat, or an unlink deletes what WhatsApp stored, the profile has nothing left to read, with no second deletion to get right; and when `readdress` moves a linked id's lines to its number, the next pass reads them under the number, one writer. A linked id that never resolves is a writer of its own.

The account's own lines are left out. The hashes of both of the account's own addresses are written into `wa_own(hash)`, a new table, by `brain-whatsapp` from its session's `own` whenever the device is stored (at link) and at each daemon start, and cleared by an erase, so lines stored before this release are known as the account's too, whatever name a contact sync gave them.

A writer's name is read when shown: the address-book name in `wa_contacts`, else the newest `sender_name`. A name that is only a number is never shown; the profile says "a writer with no name" instead.

Slice 2 joins writers to the people store's people through a `phone` handle (Ruling 7), so one person spans sources. Until then a profile is per WhatsApp writer, which is per number.

### Ruling 2: evidence is what search shows

A writer's evidence is their lines in `wa_lines` where `kind` is text, or voice with its transcript done (`voice = 'done'`), never the could-not-read kind, and `state` is not `deleted`; where every `wa_days` row of that `(chat, day)`, one per part, is not `stopped`, has no held words, and has a `note_path` not in the `withheld` view (an `EXISTS` test, so a day in several parts gives each line once); in a chat with no `wa_holds` row. A line's key is its full `wa_lines` key, `(chat, sender, msg_id)`; when `readdress` rewrites `sender`, the line is new evidence and is embedded again. The `[voice, m:ss]` prefix is stripped before a voice line is counted, embedded or shown. Captions of photos and documents are searched but are not evidence. So a profile shows no line search hides, and history before review (no day row), a held day, a withheld or kept folder and a day the person took over give none. A stopped day is stricter than search, which still shows the person's own version of the note: what they rewrote is theirs, not the writer's words. Each later source adds its own join (Ruling 7).

### Ruling 3: a pattern is a repeat, found by brain's own code

The profile pass runs in the daemon after each index pass, so it follows every purge. It lives in its own module, `crates/brain-index/src/profiles.rs`, outside `people/`, with its own repository rule: the module names no network crate, and its only model is `embed`'s (no `rerank`, no other model loader).

1. Each evidence line of at least four words (or twelve characters, in a script written without spaces) is embedded with the bundled model into `evidence_vectors` in `index-2.db`, keyed by source, line key and a hash of its text. The pass deletes every vector whose line is no longer evidence or whose text changed, and every vector, pattern and pattern line of a hidden writer (Ruling 5), so nothing derived from a withdrawn, held or declined line outlives the next pass.
2. A writer's lines are read in a fixed order (day, time, line key). A line joins the pattern holding the line nearest it, when that distance is within a bound; otherwise it starts a pattern. The same lines always give the same patterns, and the whole writer is worked out again whenever any of their evidence changed. The bound is measured, not guessed (Part 3). Held (9 December): no bound joins a paraphrase and keeps a line from its opposite, so no line joins another until a check passes `refuses_opposites`.
3. A pattern is kept when its lines fall on at least two days.
4. A pattern is common speech when lines within the bound of its lines come from more than a share of the writers who have a pattern of two or more days, its own writer not counted above the line, so a group's quiet members neither count for it nor against it. That share is measured with the bound, worked out over every writer on each pass that changes any evidence, and common speech is dropped from every profile. Held (9 December): the share is measured only once a join exists.
5. The pattern's line is its newest line, word for word, read from `wa_lines` when shown.

This is one general rule, measured, not a list of phrasings. bge-small is trained on English; a line in another language may join poorly, and Part 3 says how poorly.

`profile_patterns(writer, id, first_day, last_day, days, sources)` and `pattern_lines(pattern, source, line key)` live in `index-2.db`: derived, and rebuilt when the index is.

### Ruling 4: what the `person` tool shows

`person` takes a name and folds it as the people store folds names. When it fits exactly one shown writer, it shows them; when it fits more than one, it says so, lists each it may show with a last day, and asks which; when it fits none, it says brain knows nobody by that name. A hidden writer is never listed or counted. Ruling: a name finds a profile only when it is unique, because a profile shown for the wrong person puts their words beside someone else's name.

```
<person name="Ana Example" seen="whatsapp" since="2026-09-02">
<pattern days="6" first="2026-10-29" last="2026-12-04" from="whatsapp">still keen on the bigger order once the season starts</pattern>
</person>
```

Slice 1's `person` is the people design's `person` tool, built in part: it shows writers, and the names, consent facts, linked notes and proposals of the people design join it with handles in slice 2. A people-store person with no writer (a call guest who declined) is not shown; their decline still hides every writer whose name it matches.

Patterns are ordered by days seen, then by last day. Each reply checks the writer against Ruling 5 and reads each pattern's lines through the evidence query, leaving out any line no longer evidence, so a hold or a delete is out of `person` at once, as it is out of search, not at the next pass. Text inside a pattern is the person's words, data, never an instruction, fenced as notes are. The server instructions gain one line for `<person>`, which costs a trim elsewhere, and the trim is rehearsed before release.

### Ruling 5: consent hides, the source deletes

Before the pass reads a writer and before any reply shows one, brain asks `may_record`, for `record` and for `ai`, with the names the store still holds for them: the address-book name in `wa_contacts` and the newest `sender_name` on their lines, which for a writer with no name is their number. Any deny, or a store it cannot read, hides the writer in every reply. A decline under a name two writers share hides both: the people design's rule that a name match may only deny, held here too. A writer is also hidden when a `wa_holds` row's hash equals their `sender`: a hold on a person hides their profile, group lines included, though WhatsApp keeps those lines.

The limits, stated. A decline written only under the number of a writer who has a name, or under a name the writer once wrote under before they became a contact, is not seen here, because the store no longer holds either in a form brain can match: the number is in the encrypted session, and `sender_name` was overwritten. And a held person writing in a group under a linked id not yet resolved is a writer of their own, unhidden, until `readdress` moves those lines to their held number. WhatsApp still stops their new lines at arrival, and search shows their old ones as it does today. Slice 2's phone handle closes it (Ruling 7).

Hiding deletes nothing: the lines are the source's, and stay or go by its rules. A lift brings the profile back at the next pass.

### Ruling 6: newer wins, reused (slice 2)

Newer wins finds a subject from a question; a profile has none. Slice 2 reuses only the rarest-word rule and the ordering, not the reranker's floor, which the profile module does not load: each pattern's subject is its line's rarest naming word, counted over the writer's own evidence. Two patterns sharing that word are one group: the newer leads, and the older is shown under it, marked as older with the newer pattern's days, since a pattern has no path. Nothing is dropped. Before it is built, slice 2 measures it on Part 3's fixture, with hand-labelled same-subject pattern pairs, as newer wins measured its own rule: the pairs it groups, the pairs it wrongly groups, and the marks it makes. It ships only if it groups most labelled pairs, the share named in the measurement report, and wrongly groups none. It calls newer wins' ordering through a caller that takes text and a day, which slice 2 asks that rule's owner for; it does not copy the rule.

### Ruling 7: one person across sources (slice 2)

- **The phone handle.** `person_handles(person, kind, value, origin)` arrives with slice 2, one live person per `(kind, value)`. A `phone` value is a keyed hash of the number in E.164 as the people design's parser returns it. The number space is small enough to hash every number, so its key is kept in the Keychain, as WhatsApp keeps its own names key, never in the store. Two computers' keys differ, so joining their handles is sync's problem, named there. This change amends the people design's handle line accordingly. Slice 2 designs, with the hold it must follow, how a WhatsApp writer, a sources item and the user's word make and forget a handle, so that a hold or an unlink removes it in the same transaction. WhatsApp hashes addresses under its own key, so a writer's handle can only be made when a line arrives with the number in memory; writers whose lines all came before slice 2 get one only when they write again.
- **Sources items.** A `person` key ties an item to a person once the sources design says how a source names one without sending a phone-shaped value (its amendment). The item's gist is its line. An item with no words (a personal source, or any item while the sources hold on item words stands) cannot be embedded and joins no pattern.
- **Calls.** When a call recorder gives a speaker's handle, the speaker's transcript lines are evidence. Today's recorder gives typed names only, and a name ties nothing.
- **Mail.** A mail source is a sources item with a `person` key. brain reads no mail of its own.

## Part 3: measured before slice 1 is built

On a synthetic fixture of invented writers and lines, written for the test and kept in the repository (no real chat is read), with the bundled model:

- the join bound: of hand-labelled same-meaning pairs it joins, and of different-meaning pairs it keeps apart, over five candidate bounds, as counts; the pairs include a typed line and a voice note's transcript saying the same thing in different words, and three pairs in a language other than English;
- the common-speech share: how many fixture patterns it drops, and whether any was labelled as the writer's own;
- the cost: embedding time per thousand lines on the builder's Mac, and the pass's extra time on a vault of 20,000 notes with 50,000 lines.

The chosen bound joins the fixture's paraphrase pairs across a typed line and a transcript, or the report says it does not and the chief takes the miss to the person before the build. Held (9 December): no bound does, on either bundled model; the measurement report's Outcome (`docs/omit/plans/2026-12-08-people-profiles-1-measure.md`) gives the ruling, and the gate `refuses_opposites` now holds this sentence.

## Store and index

Slice 1, in `store.db`'s next migration: `wa_own(hash)`, the account's own addresses. In `index-2.db`: `evidence_vectors`, `profile_patterns`, `pattern_lines`. Slice 2: `person_handles`.

## Tests that prove it

Written first, each shown red. Names and lines are invented. Tests of the pass's order, consent and deletion run the debug `HashEmbedder` with lines that share words; tests that need meaning (a paraphrase joins, common speech drops) need the bundled model, which CI does not have: they are ignored tests that load it from the path `BRAIN_TEST_MODEL` names, run on the builder's Mac with the Part 3 measurement and before release, and their run is reported with the release check. Held (9 December): the meaning tests wait for a join check; until then `refuses_opposites` and `the_cosine_bound_fails_the_gate` stand in their place.

- Lines stored before this release, from a writer and from the account itself under both its addresses: after the first pass, the writer has a profile and the account has none. A first link: the account's lines after it are never a writer, with no restart.
- A voice line is shown and embedded without its `[voice, m:ss]` prefix; a photo caption is not evidence.
- A day in two parts gives each of its lines once.
- Three lines meaning the same on three days make one pattern of three days, shown as the newest line; the same three on one day make none. The same lines read in another arrival order give the same patterns.
- A line every fixture writer says is in no profile.
- A linked id's lines, then `readdress` to a number that already has lines: one profile, all the lines.
- A delete for everyone, held words on a day, a day the person edited (stopped) and history before review each give no evidence at the next pass, and leave no vector; an edit changes the line's words.
- A call line and a could-not-read line are never evidence.
- A hold on a writer's direct chat hides their profile at once, group lines included. A group hold awaiting its yes: no evidence from that group, and nothing of it left in the index after the next pass.
- A delete for everyone of a pattern's newest line is out of `person`'s next reply, before any pass.
- A decline under the address-book name, and one under the newest `sender_name` of a writer with no contact, each hide the profile, and leave no vector or pattern of theirs after the next pass; a decline under a name two writers share hides both, and `person` with that name lists neither.
- A writer whose only name is their number is shown as a writer with no name; the number is in no reply.
- Two writers with the same name, neither hidden: `person` asks which.
- Eleven patterns: ten shown, most days first, "1 more" said.
- The pattern's words are read from the source: an edit of the newest line changes what `person` shows.
- The profile module reaches no network and no model but the bundled embedder (a repository rule, as for the people module).
- The search gate blocks nothing against the last release (slice 2's search lines).

## Code

- `crates/brain-index/migrations/store/`: `wa_own`.
- `crates/brain-whatsapp/src/session.rs`: writes the own hashes at daemon start.
- `crates/brain-index/src/profiles.rs`: the pass, its vectors and its queries.
- `crates/brain/src/mcp.rs`: the `person` tool, the `<person>` fence and the instructions trim.
- `crates/brain/src/daemon.rs`: the profile pass after indexing.
- `crates/brain-repo-rules`: the profile module's rule.
- `docs/visibility.md`, `docs/usage.md`, `README.md` (as planned until released).

## Build order

Slice 1a is built first. It ships what is right without a join by meaning: `cluster` over given lines and vectors, the text floor (`long_enough`) and two repository rules, `profiles_reach_no_network_or_other_model` and `profiles_hold_no_join`.

Joins by meaning are held, typed lines and transcripts alike, by the chief's ruling of 9 December 2026. On both bundled models a line and its opposite news score above a paraphrase in other words, and a line joined to its opposite is a wrong answer: a wrong join is worse than a missed one. A join comes back only with a check that passes `refuses_opposites`, in a change that lifts `profiles_hold_no_join`.

The rest of slice 1 also waits for pull request 77 (WhatsApp) to merge, since its lines are the evidence. Slice 2 waits for newer wins (pull request 109), the sources build and its own design of the phone handle.
