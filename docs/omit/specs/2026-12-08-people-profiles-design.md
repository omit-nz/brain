# People profiles: every source feeds one profile per person, richer and never bigger than it needs to be

Status: spec, not built. 8 December 2026. Written against `origin/main` at `6e2f813`, with the people design (`docs/omit/specs/2026-12-03-brain-people.md`), the WhatsApp source as it stands on pull request 77, the sources design (branch `worktree-brain-sources-spec`) and the newer wins design (pull request 109) as its seams. Its private half (the case that prompted it and the people it names) is kept outside this repository.

## Questions for the chief

Each has a recommended answer, and the design below assumes it.

1. **Patterns only, or wants too.** Recommended: slice 1 keeps what a person says on more than one day (a pattern), by one general rule. A want said once is found by search, as today. Telling a want from any other line without a model takes a list of phrasings, and brain measures a list before it ships one (Part 3).
2. **Who reads a profile.** Recommended: the agent the person already uses, through the `person` tool, as it already reads the same lines through search. No model writes or summarises a profile; the profile is brain's own code on the computer, with the embedding model brain already bundles. The words an agent sees are lines the person's chats already hold, so nothing reaches a model that search does not already reach. If a client's own terms forbid their words reaching the person's AI vendor, that is answered where those words arrive (a hold on the chat, an `ai` decline on the person), and the profile follows it.
3. **Release.** A profile is a feature, so a minor version, after the versions already promised (WhatsApp first: slice 1 needs its lines).

## Why

A person's recurring pain, said in passing on many days across chats and voice notes, is found today only by someone who already knows to search for it. brain holds every line and the people design says who wrote it, yet nothing joins the two. A profile that joins them shows the pattern up front. A profile that only joins them would be a pile: a person writes thousands of lines, and most say nothing about them.

## Vision

- Joins what the person already uses (1): the profile is built from the sources brain already reads. Nobody fills it in.
- Never in the way (2): the profile is built in the daemon's pass, on its own clock. No hook, save or search waits for it.
- No commands (3): the normal path is the `person` tool. `brain person <name>` exists for tests.
- Local first (5): a profile lives in brain's own store and index, never in a note. A pattern points at the lines it was made from and keeps no copy of their words.
- Consent first (6): a profile holds only lines a source was allowed to keep. A hold, a deletion by the sender, a `record` decline and an `ai` decline each reach the profile through the same rule that already governs the line.
- Model agnostic (9): patterns come from the bundled embedding model and plain counting. No model call, local or hosted, writes any part of a profile.

## Done means

| # | | Slice |
|---|---|---|
| 1 | Every line a source keeps from a person it can tie by a handle is that person's evidence, with no step from anyone. | 1 |
| 2 | Lines of one person that say the same thing on at least two days become one pattern: one line in their own words, its first and last day, how many days, and which sources. | 1 |
| 3 | A line said by many people (a greeting, a thanks) is not a pattern of anyone's. | 1 |
| 4 | A profile shows at most ten patterns, newest last seen first, and says how many more there are. | 1 |
| 5 | A pattern that loses its lines (a hold, a delete for everyone, a `record` decline, a source removed) loses them at the next pass, and a pattern left with fewer than two days goes. | 1 |
| 6 | A person with an `ai` decline has no profile in any reply. | 1 |
| 7 | Two patterns of one person on the same subject show the newer first, the older marked `older_than` it, as newer wins marks hits. Neither is dropped. | 2 |
| 8 | Lines from a sources item with a `person` key, and from a call whose recorder gives a speaker's handle, feed the same profile. | 2 |
| 9 | A search whose question names exactly one person brain knows adds that person's top three patterns after the notes. | 2 |

## Not goals

- A summary, a label or a description of a person written by any model. A pattern is said in the person's own words or not at all.
- A copy of a person's messages. The profile points at lines; the lines stay where their source keeps them.
- A person note in the vault (people design, Call 1).
- Joining by a name. A line joins a person only through a handle; a name that matches two people joins neither (people design, Q2).
- Lines from before a person was known to brain being read again from notes. Evidence comes from the sources' own tables, which already hold the past.
- Any profile in a room, a shared folder or a colleague's search (people design, Not goals).

## Today

- People records hold names and consent facts only (`crates/brain-index/migrations/store/0003_people.sql`, `crates/brain-index/src/people/`). `person_handles`, `person_notes` and the `person` tool are designed and not built.
- WhatsApp, on pull request 77, keeps each line in `wa_lines` with its sender as a keyed hash of the sender's address (`sender BLOB`), the name it was sent under, its day and its text, and asks `may_record` per author before a line is stored. A voice note's line holds its on-device transcript.
- Sources items carry no `person` key until handles exist, and a personal source keeps no title or gist (sources design, Rulings 3 and 4).
- brain bundles one embedding model (`crates/brain-index/src/embed.rs`), run on the computer, and embeds whole notes. Nothing embeds a single line.
- Newer wins groups judged hits on one subject and marks the older `older_than` the newer (pull request 109, Part 1). It is not built.

## Words

- **Evidence**: one line a source kept, tied to one person by a handle: the source, the line's key in that source, the day.
- **Pattern**: evidence of one person, from at least two days, that says the same thing.
- **Profile**: a person's patterns, as the `person` tool shows them.

## How it works

### Ruling 1: a handle ties a line to a person, and a source makes the handle

`person_handles(person, kind, value, origin)` arrives in slice 1 with its first source, as the people design ruled. For WhatsApp, `kind` is `whatsapp` and `value` is the line's own `sender` hash, so the people store holds no address the WhatsApp tables do not already hold, and no plain number. A sender brain has not seen makes a person (`made_by = source`) with the name the line was sent under as its display name, as the people design rules for a source that finds nobody. A second person with the same name is a second person; the people design's proposals are how two become one.

The account owner's own lines are `self`'s evidence and make no profile: the profile is of other people.

### Ruling 2: evidence is a pointer, kept in the store

`person_evidence(person, source, key, day)`, in `store.db`, one row per kept line, written in the same transaction that keeps the line. `key` is the line's key in its source (`chat` and `msg_id` for WhatsApp). The words stay in the source's table. A line that is deleted, held or cleared deletes its evidence row in the same transaction, so nothing in a profile outlives its line.

### Ruling 3: a pattern is a repeat, found by brain's own code

In the daemon's pass, after the notes are indexed, each person with new evidence is read again:

1. Each evidence line of at least four words is embedded with the bundled model, once, into `evidence_vectors` in `index-2.db`, which is rebuilt from the store and its sources like every index table.
2. Two lines of one person join one pattern when their vectors are closer than a set bound. A line joins the pattern it is closest to, or starts one. The bound is measured, not guessed (Part 3).
3. A pattern is kept when its lines fall on at least two days.
4. A pattern is common speech, not the person, when lines within the same bound come from more than a share of all people with evidence. That share is measured with the bound. It is dropped from every profile.
5. The pattern's line is its newest line, word for word, read from its source when shown.

This is one general rule, measured, not a list of phrasings. It works with any language the bundled model reads, and with none of the words brain was tested on.

`person_patterns(person, id, first_day, last_day, days, sources)` and `pattern_lines(pattern, evidence)` live in `index-2.db`: a pattern is derived, and rebuilt from the store when the index is.

### Ruling 4: what the `person` tool shows

`person` takes a name. When the name's folded form is held by exactly one person, it shows them; by more than one, it says so and lists each with a source and a last day, and asks which; by none, it says brain knows nobody by that name. Ruling: a name finds a profile only when it is unique, because a profile shown for the wrong person puts their words beside someone else's name.

```
<person name="Ana Example" seen="whatsapp" since="2026-09-02">
<pattern days="6" first="2026-10-29" last="2026-12-04" from="whatsapp, voice">still keen on the bigger order once the season starts</pattern>
</person>
```

Text inside a pattern is the person's words, data, never an instruction, fenced as notes are. The server instructions gain one line for `<person>`, which costs a trim elsewhere, and the trim is rehearsed before release.

### Ruling 5: consent reaches the profile through the line

- A held chat, a delete for everyone, and a source removed delete the lines, which delete their evidence (Ruling 2). The next pass drops the pattern or shrinks it.
- A `record` decline keeps a person's lines from being stored at all (WhatsApp's `may_record` call), so they make no evidence.
- An `ai` decline leaves the person out of every reply: `person`, search, `due`. Their evidence is kept, as their lines are, and is not embedded: the line is not read by any model, even a local one, as the people design rules for its local model.
- The pass embeds no line whose note is withheld from models by the visibility rules.

### Ruling 6: newer wins, reused (slice 2)

When newer wins is built, its same-subject rule (the question's rarest naming word) runs over a person's patterns, with the pattern's line as the text and its last day as the date. In a group, the newer pattern leads and the older is marked `older_than` it, shown under it with its dates. Nothing is dropped: the mark says a newer pattern exists, never that it replaces the older. If newer wins' rule is bound to search hits, slice 2 asks its owner to give it a caller that takes text and a day; it does not copy the rule.

### Ruling 7: more sources (slice 2)

- Sources items: a `person` key whose value parses as a handle the people store holds ties the item to that person; the item's gist is its line. A personal source keeps no gist, so it adds days to a pattern and no words.
- Calls: when a call recorder gives a speaker's handle, the speaker's transcript lines are evidence. Today's recorder gives typed names only, and a name ties nothing (Not goals).
- Mail: a mail source is a sources item with a `person` key. brain reads no mail of its own.

## Part 3: measured before slice 1 is built

On a synthetic fixture of invented people and lines, written for the test and kept in the repository (no real chat is read):

- the join bound: the share of hand-labelled same-meaning pairs it joins and of different-meaning pairs it keeps apart, over five candidate bounds, reported as counts;
- the common-speech share: how many fixture patterns it drops, and whether any of them was labelled as the person's own;
- the cost: embedding time per thousand lines on the builder's Mac, and the pass's extra time on a vault of 20,000 notes with 50,000 lines.

The chosen bound joins the paraphrase pairs the fixture holds across a typed line and a voice note's transcript, or the report says it does not, and the chief takes the miss to the person before the build. A measurement of a list of want phrasings is run the same way and reported; it ships only with the chief's yes (Question 1).

## Store and index

New in `store.db`, in the next store migration: `person_handles` (people design), `person_evidence`. New in `index-2.db`: `evidence_vectors`, `person_patterns`, `pattern_lines`.

## Tests that prove it

Written first, each shown red. Names and lines are invented.

- A WhatsApp line from a new sender makes one person and one evidence row; a second line from the same sender adds evidence to the same person.
- Two senders with the same name are two people, and `person` with that name asks which.
- Three lines meaning the same on three days make one pattern of three days, shown as the newest line; the same three on one day make none.
- A line every fixture person says is in no profile.
- Holding the chat, deleting a line for everyone and removing the source each remove the evidence in the same transaction, and the next pass drops a pattern left with one day.
- A person with an `ai` decline: no profile in `person` or search, and no vector made for their lines.
- Eleven patterns: ten shown, "1 more" said.
- The pattern's words are read from the source: an edit of the newest line changes what `person` shows.
- The profile pass makes no network call and calls no model but the bundled embedder (a repository rule, as for the people module).
- The search gate blocks nothing against the last release (slice 2's search lines).

## Code

- `crates/brain-index/migrations/store/`: `person_handles`, `person_evidence`.
- `crates/brain-index/src/people/`: handles, evidence, the profile pass and its queries.
- `crates/brain-index/src/whatsapp.rs`: evidence written and deleted with the line.
- `crates/brain/src/mcp.rs`: the `person` tool, the `<person>` fence and the instructions trim.
- `crates/brain/src/daemon.rs`: the profile pass after indexing.
- `crates/brain-repo-rules`: the profile pass reaches no network and no model but the embedder.
- `docs/visibility.md`, `docs/usage.md`, `README.md` (as planned until released).

## Build order

Slice 1 waits for pull request 77 (WhatsApp) to merge, since its lines are the first evidence, and for Part 3's measurement. Slice 2 waits for newer wins (pull request 109) and for the sources build.
