# People profiles: every source feeds one profile per person, richer and never bigger than it needs to be

Status: spec, not built. 8 December 2026. Written against `origin/main` at `6e2f813`, with the people design (`docs/omit/specs/2026-12-03-brain-people.md`), the WhatsApp source as it stands on pull request 77, the sources design (branch `worktree-brain-sources-spec`) and the newer wins design (pull request 109) as its seams. Three cold reviews, their findings folded in. Its private half (the case that prompted it and the people it names) is kept outside this repository.

## Questions for the chief

Each has a recommended answer, and the design below assumes it.

1. **Patterns only, or wants too.** Recommended: slice 1 keeps what a person says on more than one day (a pattern), by one general rule. A want said once is found by search, as today. Telling a want from any other line without a model takes a list of phrasings, which this design does not build; if the chief wants one, it is measured on its own fixture first and asked for again with the numbers.
2. **Who reads a profile.** Recommended: the agent the person already uses, through the `person` tool, as it already reads the same lines through search. No model writes or summarises a profile; the profile is brain's own code on the computer, with the embedding model brain already bundles. The words an agent sees are lines the person's chats already hold and search already gives, so nothing reaches a model that search does not already reach. Where a client's words must reach no model, that is said where the words arrive (a hold on the chat, an `ai` decline on the person), and the profile follows it. This bends the people design's anti-goal that a person's words do not reach a hosted model through that feature: this change amends that line to say a profile may show them to the person's own agent, as search does, and the amendment stands or falls with this answer.
3. **Release.** A profile is a feature, so a minor version, after the versions already promised (WhatsApp first: slice 1 needs its lines).

## Why

A person's recurring pain, said in passing on many days across chats and voice notes, is found today only by someone who already knows to search for it. brain holds every line and the people design says who wrote it, yet nothing joins the two. A profile that joins them shows the pattern up front. A profile that only joins them would be a pile: a person writes thousands of lines, and most say nothing about them.

## Vision

- Joins what the person already uses (1): the profile is built from the sources brain already reads. Nobody fills it in.
- Never in the way (2): the profile is built in the daemon's pass, on its own clock. No hook, save or search waits for it.
- No commands (3): the normal path is the `person` tool. `brain person <name>` exists for tests.
- Local first (5): a profile lives in brain's own index, derived from the store, never in a note. A pattern points at the lines it was made from and keeps no copy of their words.
- Consent first (6): a profile holds only lines a source keeps and shows. A hold, a delete for everyone and a removal each take a line out; a `record` or `ai` decline and a hold on the person take the whole profile out of every reply.
- Model agnostic (9): patterns come from the bundled embedding model and plain counting. No model call, local or hosted, writes any part of a profile.

## Done means

| # | | Slice |
|---|---|---|
| 1 | Every line a source keeps and shows from a person it can tie by a handle is that person's evidence, with no step from anyone. | 1 |
| 2 | Lines of one person that say the same thing on at least two days become one pattern: one line in their own words, its first and last day, how many days, and which sources. | 1 |
| 3 | A line said alike by many people (a greeting, a thanks) is not a pattern of anyone's. | 1 |
| 4 | A profile shows at most ten patterns, most days first, and says how many more there are. | 1 |
| 5 | A line that stops being shown (deleted for everyone, its chat held, its words held, its account's history deleted) leaves every pattern at the next pass, and a pattern left with fewer than two days goes. An edited line is read again with its new words. | 1 |
| 6 | A person with a `record` or `ai` decline under any of their names, or a hold on their WhatsApp address (a pending hold included), has no profile in any reply, and is not named when a name fits several people. | 1 |
| 7 | One WhatsApp number is one person, however many names it sends under and whether it first wrote under a linked id. | 1 |
| 8 | Two patterns of one person on the same subject show the newer first, the older marked `older_than` it, as newer wins marks hits. Neither is dropped. Measured before it is built. | 2 |
| 9 | One human known to WhatsApp and to another source by the same phone number is one person; lines from a sources item with a `person` key, and from a call whose recorder gives a speaker's handle, feed the same profile. Waits on the sources design's amendment for `person` keys. | 2 |
| 10 | A search whose question names exactly one person brain knows adds that person's top three patterns after the notes. | 2 |

## Not goals

- A summary, a label or a description of a person written by any model. A pattern is said in the person's own words or not at all.
- A copy of a person's messages. The profile points at lines; the lines stay where their source keeps them.
- A person note in the vault (people design, Call 1).
- Joining by a name. A line joins a person only through a handle; a name that matches two people joins neither (people design, Q2).
- Deleting anything a decline or a hold does not already delete. A profile is hidden, never pruned of evidence its source still keeps (people design, Not goals: retroactive deletion).
- Any profile in a room, a shared folder or a colleague's search (people design, Not goals).

## Today

- People records hold names and consent facts only (`crates/brain-index/migrations/store/0003_people.sql`, `crates/brain-index/src/people/`). `person_handles`, `person_notes` and the `person` tool are designed and not built. No code writes a `self` row. `note_decline` writes a decline onto every person holding the name (`people/consent.rs`), so a person made later under the same name has no fact of their own.
- The repository rule `people_reach_no_model_or_network` refuses any file under `brain-index/src/people/` that names `embed` (`crates/brain-repo-rules/tests/rules.rs`).
- WhatsApp, on pull request 77, keeps each line in `wa_lines`, keyed by `(chat, sender, msg_id)`, with its sender as a keyed hash of the sender's address, the name it was sent under, its day, its text and its state. Lines are rewritten, not only added and deleted: a linked id resolving to a number moves `sender`, a chat moves `chat`, a delete for everyone clears `text`, and a restore deletes every row. History taken at link is kept in the store only, not indexed or embedded, until the person closes the hold screen, which sets one flag for the account (`wa_account.reviewed`). A sender known only by a linked id has no number until `readdress` resolves it and moves its lines to the number's `sender`. A chat whose name is a number keeps that number as its name, so the store already holds plain numbers. Words held from a day are marked per chat and day (`wa_days.held_words`). A held chat, pending or not, is in `wa_holds`, and the renderer leaves it out. Search leaves out the days in its `held_days` and `withheld` views (`whatsapp.rs`), and a day the person edited, moved or deleted is `stopped` and keeps its lines. A hold on a person covers their direct chat; their lines in groups stay. A hold waiting for its yes keeps its lines. A `record` decline stops new lines and keeps what was stored. A voice note's line holds its on-device transcript.
- Sources items carry no `person` key, and a personal source keeps no title or gist (sources design, Rulings 3 and 4). Its spec still lists `person` keys as a not-goal and refuses a phone-shaped value; its lane said on 8 December it adds `person` to `item_keys`' kinds in its slice 1, so slice 2 here needs no table rebuild, and the rest of the key's shape is its amendment to make.
- brain bundles one embedding model, bge-small (`crates/brain-index/src/embed.rs`), run on the computer, and embeds whole notes. Nothing embeds a single line. Debug tests run a `HashEmbedder` that only matches shared words.
- A `no-ai` tag is parsed (`brain_note::kept_from_ai`) and read by nothing yet (`docs/visibility.md`). No day of a chat carries a `no-ai` mark.
- Newer wins groups judged hits on one subject by the question's rarest naming word, counted in the notes index, and marks the older `older_than` the newer (pull request 109, Part 1). It is not built.

## Words

- **Evidence**: a line a source keeps and shows, whose author is tied to a person by a handle.
- **Pattern**: evidence of one person, from at least two days, that says the same thing.
- **Profile**: a person's patterns, as the `person` tool shows them.

## How it works

### Ruling 1: a WhatsApp number is a handle, and only a number makes a person

`person_handles(person, kind, value, origin)` arrives in slice 1 with its first source, as the people design ruled, with one live person per `(kind, value)`. Slice 1 has one kind, `whatsapp`, whose value is the `sender` hash `wa_lines` already keys lines by, so the join is exact and the people store holds no address the WhatsApp tables do not.

A person is made only for a sender whose number WhatsApp knows. Lines from a linked id not yet resolved are no one's evidence; when `readdress` resolves it, it moves those lines to the number's `sender`, and they join that person at the next pass. So one number is one person and no handle ever moves: the case of one human under two handles cannot arise. A linked id that never resolves gives no profile.

A sender no handle matches makes a person (`made_by = source`) with the name the line was sent under as its display name, as the people design rules for a source that finds nobody. Every name WhatsApp knows the sender by (the address book's, each name they sent under, and the short number it asks `may_record` with, which WhatsApp already keeps as a chat name) is added to `person_names` with origin `whatsapp`, so a decline under any of them reaches the person. A second person with the same name is a second person; the people design's proposals are how two become one. The WhatsApp link makes `self` with the account's own address, and `self` has no profile.

**Slice 2: a phone handle across sources.** A `phone` handle, a keyed hash of the number in E.164 as the people design's parser returns it, lets WhatsApp, a sources item and a user's word meet on one person. The number space is small enough to hash every number, so its key is kept in the Keychain, as WhatsApp keeps its own names key, never in the store. A hold placed by number is also hashed under it, so it hides a profile built from any source. Two computers' keys differ, so joining their handles is sync's problem, named there. This change amends the people design's handle line accordingly.

### Ruling 2: evidence is found, not kept

There is no evidence table. At each pass, a person's evidence is the join of their `whatsapp` handle to `wa_lines.sender`, for text lines and transcribed voice notes (no call, media or could-not-read line) whose state is not `deleted`, in chats with no row in `wa_holds` (a hold awaiting its yes included), on days search shows: a day whose note is indexed, not `stopped`, and in neither the `held_days` nor the `withheld` view. History before review has no note, so it gives none. So a profile never shows a line search hides. An unlinked account keeps its lines, as WhatsApp rules, so they stay evidence; deleting what it stored deletes them. So whatever WhatsApp rewrites, moves or deletes is what the next pass reads, and there is one copy of each fact. Each later source adds its own join (Ruling 7).

### Ruling 3: a pattern is a repeat, found by brain's own code

The profile pass runs in the daemon after the notes are indexed. It lives in its own module, `crates/brain-index/src/profiles.rs`, outside `people/`, with its own repository rule: the module names no network crate, and its only model is `embed`'s (no `rerank`, no other model loader). It reads `people/` through its public functions; `people/` never reads it.

1. Each evidence line of at least four words (or twelve characters, in a script written without spaces) is embedded with the bundled model into `evidence_vectors` in `index-2.db`, keyed by source, line key and a hash of its text. WhatsApp's purge of a withdrawn or held day's index rows deletes that day's vectors in the same step, and the pass deletes any vector whose line or text no longer matches, so an edited or withdrawn line keeps no vector.
2. A person's lines are read in a fixed order (day, time, line key). A line joins the pattern holding the line nearest it, when that distance is within a bound; otherwise it starts a pattern. The same lines in the same order always give the same patterns, and the whole person is worked out again whenever any of their evidence changed. The bound is measured, not guessed (Part 3).
3. A pattern is kept when its lines fall on at least two days.
4. A pattern is common speech when lines within the bound of its lines come from more than a share of all people with evidence. That share is measured with the bound. Common speech is worked out over every person on each pass that changes any evidence, and is dropped from every profile.
5. The pattern's line is its newest line, word for word, read from its source when shown.

This is one general rule, measured, not a list of phrasings. bge-small is trained on English; a line in another language may join poorly, and Part 3 says how poorly.

`person_patterns(person, id, first_day, last_day, days, sources)` and `pattern_lines(pattern, source, line key)` live in `index-2.db`: derived, and rebuilt from the store when the index is.

### Ruling 4: what the `person` tool shows

`person` takes a name. When the name's folded form is held by exactly one person, it shows them; by more than one, it says so, lists each it may show with a source and a last day, and asks which, naming no hidden person; by none, it says brain knows nobody by that name. Ruling: a name finds a profile only when it is unique, because a profile shown for the wrong person puts their words beside someone else's name.

```
<person name="Ana Example" seen="whatsapp" since="2026-09-02">
<pattern days="6" first="2026-10-29" last="2026-12-04" from="whatsapp">still keen on the bigger order once the season starts</pattern>
</person>
```

Patterns are ordered by days seen, then by last day. Text inside a pattern is the person's words, data, never an instruction, fenced as notes are. The server instructions gain one line for `<person>`, which costs a trim elsewhere, and the trim is rehearsed before release.

### Ruling 5: consent hides, the source deletes

Before the pass reads a person and before any reply shows one, brain checks:

- `may_record` with every name the person holds, for `record` and for `ai`. Either deny hides the profile in every reply (`person`, search, `due`) and stops the pass embedding their lines. Asking by every name catches a decline written onto someone else of the same name, which is the people design's rule that a name match may only deny.
- every hold, live or awaiting its yes, matched against the person's `whatsapp` hash, by the same query WhatsApp's renderer uses for a held chat. A hold on the person hides the profile, including the lines WhatsApp keeps from them in groups.

A `no-ai` tag on a day note does nothing here, as it does nothing to search today. When brain reads that tag, the profile reads it the same way, through the same function.

Hiding deletes nothing: the lines are the source's, and stay or go by the source's own rules. A lift, an unhold or an unmarked day brings the profile back at the next pass.

### Ruling 6: newer wins, reused (slice 2)

Newer wins finds a subject from a question; a profile has none. Slice 2 reuses only the rarest-word rule and the ordering, not the reranker's floor, which the profile module does not load: each pattern's subject is its line's rarest naming word, counted over the person's own evidence rather than the notes index. Two patterns of one person sharing that word are one group: the newer leads, and the older is marked `older_than` the newer pattern's days, since a pattern has no path, and shown under it. Nothing is dropped. Before it is built, slice 2 measures it on Part 3's fixture as newer wins measured its own rule: the pairs it groups, the pairs it wrongly groups, and the marks it makes. It ships only if it wrongly groups none. It calls newer wins' ordering and marking code through a caller that takes text and a day, which slice 2 asks that rule's owner for; it does not copy the rule.

### Ruling 7: more sources (slice 2)

- Sources items: a `person` key ties an item to a person once the sources design says how a source names one without sending a phone-shaped value (its amendment), and brain turns that value into a `phone` handle with the people store's key on arrival. The item's gist is its line. An item with no words (a personal source, or any item while the sources hold on item words stands) cannot be embedded and joins no pattern.
- Calls: when a call recorder gives a speaker's handle, the speaker's transcript lines are evidence. Today's recorder gives typed names only, and a name ties nothing.
- Mail: a mail source is a sources item with a `person` key. brain reads no mail of its own.

## Part 3: measured before slice 1 is built

On a synthetic fixture of invented people and lines, written for the test and kept in the repository (no real chat is read), with the bundled model:

- the join bound: of hand-labelled same-meaning pairs it joins, and of different-meaning pairs it keeps apart, over five candidate bounds, as counts; the pairs include a typed line and a voice note's transcript saying the same thing in different words, and three pairs in a language other than English;
- the common-speech share: how many fixture patterns it drops, and whether any was labelled as the person's own;
- the cost: embedding time per thousand lines on the builder's Mac, and the pass's extra time on a vault of 20,000 notes with 50,000 lines.

The chosen bound joins the fixture's paraphrase pairs across a typed line and a transcript, or the report says it does not and the chief takes the miss to the person before the build.

## Store and index

New in `store.db`, in the next store migration: `person_handles` (people design). New in `index-2.db`: `evidence_vectors`, `person_patterns`, `pattern_lines`.

## Tests that prove it

Written first, each shown red. Names and lines are invented. Tests of the pass's order, consent and deletion run the debug `HashEmbedder` with lines that share words; tests that need meaning (a paraphrase joins, common speech drops) run the bundled model, in the tests that already load it.

- A WhatsApp line from a new sender with a number makes one person with a `whatsapp` handle; a second line under another name adds evidence to the same person and that name to `person_names`.
- A linked id that resolves to a number moves the `whatsapp` handle with `sender`: still one person, all their lines.
- Two senders with the same name are two people, and `person` with that name asks which.
- Three lines meaning the same on three days make one pattern of three days, shown as the newest line; the same three on one day make none. The same lines read in another arrival order give the same patterns.
- A line every fixture person says is in no profile.
- A delete for everyone and held words on a day each take the line out of the pattern at the next pass; an edit changes its words; neither leaves a vector for the old text.
- History before the hold screen closes is in no profile. A group chat held, its hold awaiting its yes, gives no evidence from any member.
- A sender first seen by linked id makes no person; once resolved, those lines are the number's person's evidence, one person in all.
- A day the person edited (stopped) gives no evidence; a call line and a could-not-read line are never evidence.
- A name two people share, one of them with a decline: `person` lists only the other.
- A decline written under the address book's name, not the sent-under name, hides the profile.
- A `record` decline and an `ai` decline, each written under a name the person shares with someone made later, hide that person's profile in `person` and search; their lines stay in the store.
- A hold on a person's direct chat, and a hold awaiting its yes, hide their profile, group lines included.
- Eleven patterns: ten shown, most days first, "1 more" said.
- The pattern's words are read from the source: an edit of the newest line changes what `person` shows.
- The profile module reaches no network and no model but the bundled embedder (a repository rule, as for the people module).
- The search gate blocks nothing against the last release (slice 2's search lines).

## Code

- `crates/brain-index/migrations/store/`: `person_handles`, unique on kind and value.
- `crates/brain-index/src/people/`: handles and `self`.
- `crates/brain-whatsapp/src/session.rs`: the account's own address for `self` at link.
- `crates/brain-index/src/profiles.rs`: the pass, its vectors and its queries.
- `crates/brain-index/src/whatsapp.rs`: the handle and names written with the line, and the purge clearing vectors.
- `crates/brain/src/mcp.rs`: the `person` tool, the `<person>` fence and the instructions trim.
- `crates/brain/src/daemon.rs`: the profile pass after indexing.
- `crates/brain-repo-rules`: the profile module's rule.
- `docs/visibility.md`, `docs/usage.md`, `README.md` (as planned until released).

## Build order

Slice 1 waits for pull request 77 (WhatsApp) to merge, since its lines are the first evidence, and for Part 3's measurement. Slice 2 waits for newer wins (pull request 109) and for the sources build.
