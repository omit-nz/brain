# Waiting conversations: brain knows who is waiting on the person, and a thank-you is not waiting

Status: design, not built. 8 December 2026. Written against `origin/main` at `6e2f813`, four cold reviews folded in. It stands on specs that are not merged, each on its own branch (the stuck work one is not pushed yet): the WhatsApp source (pull request 77, open), sources (`worktree-brain-sources-spec`), stuck work (`spec/stuck-work`, for pushed sources only), the CRM (`worktree-brain-crm-spec`), people profiles (`feat/people-profiles`, for `wa_own`, its naming and consent rules and its phone handle) and needs in brain (`worktree-needs-in-brain-spec`, for the order of `due` only).

## Why

A person who deals with customers needs one honest answer to "who is waiting on me?". The usual rule, "their message is the newest one", answers it badly: a customer's thank-you shows as work owed. After a few of those the person stops reading the list.

The answer is also context, and it belongs where the rest of the person's context is, not inside one app's screens. Any app may read it.

## Vision

The numbers are the principles of `VISION.md`.

- **1, joins what they use.** brain reads conversations from sources the person already has. Replying stays in their own mail and chat apps.
- **2, never in the way.** The session start carries one line with a count and no names, within the hook's existing time budget.
- **3, no commands.** The person asks in chat what needs them, and says in chat that something is dealt with. Commands exist for other programs and tests.
- **4, work first.** One mechanical rule, measured, before anything cleverer.
- **5, local first.** Nothing here leaves the computer except what the person's own AI is told when they ask. This feature adds no copy of anyone's message text, and no reply from it carries any.
- **6, consent.** A held chat or a person who said no gives no entry. brain sends nothing and replies to nobody.
- **7, a recall regression is a top bug.** Search is not touched, and the search test set runs unchanged.
- **9, model agnostic.** No model, local or hosted, decides whether anyone is waiting.

Bends nothing.

## Goals

- One list of the people waiting on the person, across mail and chat.
- A plain closing thank-you or acknowledgement, in a language the rule covers, never puts anyone on it.
- Anything the list leaves off can be found by name.
- A company's context shows who there is waiting.
- Another program on the same computer can read the list and mark an entry dealt with.

## Not goals

- Replying, drafting or sending.
- A screen.
- A model reading messages.
- Calls. No source brain has can tell a missed call from an answered one. They join when one can, under their own spec.
- Promises made inside a message ("I will send it Friday"). A later spec.
- Raising a waiting conversation as a stall. The list shows how long each has waited, and that is enough until real use says otherwise.
- The phone, until sync carries brain's store.

## Anti-goals

- A plain thank-you shown as waiting.
- Something left off that the person has no way to find.
- A second copy of a conversation that can disagree with its source.

## One rule

A **turn** is a message in a conversation, by the person or by someone else. A message a machine wrote is nobody's turn: an automatic notice opens nothing, and an automatic reply of the person's answers nothing.

A conversation waits on the person when someone else has an **answerable** turn after both the person's last turn and the time the person has **dealt with** it up to. It has waited since the earliest such turn. Waiting is worked out when it is read; nothing stores "open" or "closed".

So these need no handling of their own:

- The person replies: nothing follows their turn.
- A thank-you after the person's reply: it is not answerable, so nothing waits.
- A question, then "thanks!": the question still waits, from when it was asked.
- Turns arriving late or out of order: the answer is read from their times.
- A message edited or deleted at its source: the next read sees it.

A turn at the same second as the person's last turn is covered by it.

## Marks

The person's word is kept as marks, each undone on its own. Every list hands out a **ref** for each entry: the conversation key and the time of the newest turn that was shown. A mark is made with a ref, so it covers nothing dated later than what the person was shown. A message dated earlier that arrives afterwards is covered too.

| Mark | Said as | Effect |
|---|---|---|
| done | "that one's done" | dealt with up to the ref's time. It only moves forward, so a repeat changes nothing |
| later | "not until Friday" | left off until the date. An answerable turn newer than the ref brings it back at once |
| needs me | "no, that one does need me" | the turn at the ref's time counts as answerable though the rule closed it, and a done mark at or after that time is removed |
| keep | "keep me on top of Ana" | listed first; for a group, counted at all |
| leave out | "leave them out" | not listed until undone. Keep and leave out are one mark; the later one said replaces the other |

Undo names the ref and the kind of mark. "That was only a thank-you" is its own action, wrong: a done mark that also records a case.

The person's own reaction to a message is a done mark at that message's time. Taking the reaction back does nothing; "undo" in chat does, though the same reaction delivered again would mark it again. A reaction in a held chat, or to a message brain has no line for, writes nothing. Someone else's reaction is nothing.

## Which turns are answerable

Whether someone else's turn is answerable depends on that turn alone: it is, unless it is a **closer**. A closer is a short text that holds nothing but acknowledgement. All of these:

- Text only: no attachment, voice note or link.
- No question mark in any script, and no digit.
- At most 12 words (Call 2).
- Every word is in the closer table, and at least one is of a closing class.

The closer table is data in the repository: single words and emoji, each in one class. The closing classes are thanks, praise, farewell and receipt ("got", "noted"). Two classes cannot close alone: address ("mate") and filler ("so", "much", "ok", "it"). The person's own configured name counts as address. "Yes", "no", "sure", "please" and every verb that asks for something are in no class.

One unknown word makes the whole turn answerable. "Brilliant mate, thank you so much!" is a closer. "Thanks, send it over" is not, nor is "Yes please", "No thanks", "ok" on its own, or a language the table does not cover. The rule is built to show too much when unsure.

It has one known blind spot. An acceptance made only of thanks, praise or receipt ("Perfect, thank you", "Great", "Got it", a thumbs-up, to an offer) is a closer, though work may follow. The cost of the alternative is that those same words, which end most conversations, would show every time.

So the person can ask what was **left off**: conversations that do not wait, whose newest turn since the person's own is a closer, from the last 14 days, by name and time. "That one does need me" puts it back.

## Who counts, and the order

Every direct conversation counts unless the person leaves it out. A group counts only once the person keeps it, and then anyone's turn in it counts, under the group's name.

The list is ordered, not filtered: kept conversations first, then people at a client, then people at a company with an open deal, then everyone else; within each, longest wait first. Client and deal are read from the CRM where there is one, by a pushed conversation's company key or a joined WhatsApp writer. Without either, the order is kept first and then longest wait.

A conversation whose newest answerable turn is more than 14 days old leaves the list and is counted: "and 4 that went quiet". A later date, when it comes, counts as new. Someone who writes again is listed again, with the age of their first unanswered turn.

## Finding anything

Four lists and one search reach every conversation, each with refs: waiting; left off; quiet; set aside (put off or left out). The search takes a name and finds any conversation that has one, groups and done ones included, so "keep me on top of the supplier group" and "undo that" work in a later session.

## When a source is not current

A list built on a source that has stopped is wrong in both directions. WhatsApp is not current when brain holds its messages and either it is not linked (logged out and banned included) or it has not been heard from for 3 hours. A person who never linked it, or erased what was stored, has no source there and sees nothing about it. A restored store, which shows an account not yet reviewed (`reviewed = 0`) and no messages, counts as holding them; an erased one has no account. Pull request 77 keeps no such time, so slice 1 adds it: the client writes when it last heard from the server while connected. A restored store has none until it does. A pushed source is not current when it has failed or gone silent, as stuck work defines.

Every list then says so: "WhatsApp has not been read since 3 December; what it shows may be answered." `due` shows that line even with nobody waiting, since an empty list would read as nobody. Its entries stay listed and are not counted in the session line, and `--json` carries a `not_current` list of source and time.

## One read, and what it never shows

Every door (the lists, the search, the session line, the company view, `--json`) calls one read, so one filter covers all of them. It leaves out:

- a held chat, a held person's messages in groups, and anything a source has removed;
- a person who has said no to being recorded or to a model, matched as people profiles matches them;
- a record its source marked `no_ai`, and any mark the CRM keeps against a model;
- WhatsApp history the person has not yet had the chance to hold.

The filter hides entries. It never removes the person's own replies from the working out. In a kept group, a held or declined member's turns count for nothing and show nowhere, and the group still waits on what others wrote.

A name that is only a number or an address is never shown: the entry says "someone at <company>" or "someone with no name". Names are another person's words, so they are fenced as data in every reply to an agent. No reply carries message text.

## Where turns come from

**WhatsApp** is read where it already lives (`wa_lines`, pull request 77). Nothing is copied, so an edit, a delete, a hold, an unlink and a restore apply at the next read.

- Which lines are the person's: `wa_own`, the account's own address hashes, as people profiles designs it. Whichever of the two ships first builds it.
- Every line of a chat is read, whatever the state of its day note. A message the person can see is a turn: text, voice, a picture or file, and one brain could not read (answerable). A deleted or removed message and a call line are not. The builder keeps a table over every line kind, and an unknown kind fails a test. Some messages keep no line today (contact cards, polls, live locations, orders among them), so slice 1 has the client keep a bare line for each, with null text, which reads as answerable and adds nothing to a day note or to search.
- Reactions keep no line today and the WhatsApp spec leaves them out. This spec changes that in one place: the person's own reaction writes a done mark. Reactions in history are not read.
- The conversation key is made from the chat's address hash. When WhatsApp changes a chat's address or joins two chats, the marks move in the same transaction; where both chats had a mark of one kind, the later time wins. A ref handed out before the move is refused and the list is read again. Two chats that WhatsApp's code never joins stay two conversations here, so a reply in one does not clear the other.
- An automatic reply set up in WhatsApp itself looks like the person's own message and answers the conversation.

**Any other service** (mail, another messenger) sends turns through a source, pushed as they happen as stuck work defines. A source's record may carry `turn` in place of the item fields:

```json
{"id": "m-123", "rev": 1, "at": "2026-12-08T00:32:00Z",
 "turn": {"conversation": "c-9", "by": "them", "with": "Ana Example", "from": "Ana Example",
          "text": "Brilliant, thank you!", "attachment": false, "auto": false,
          "group": false, "open": "c-9"},
 "about": [{"company": "example.test"}]}
```

| Field | Values |
|---|---|
| `conversation`, `by` | required; `by` is `me` or `them` |
| `with` | on every turn, the person's own included: the other party's name, or the group's |
| `from` | on `them` turns: the writer's name, which a decline is matched against, in a group above all; in a direct conversation `with` is matched too |
| `text` | the newest part only: the source removes quoted history and signatures. Absent means answerable |
| `attachment`, `auto`, `group` | true or false, false when absent |
| `open` | optional opaque id a program uses to open the conversation; one shaped like an address or a number is refused |

`at` is required. A higher `rev` replaces a turn. `gone` keeps the id and `rev` and clears the rest, so a replay cannot bring it back. As for items, the same `rev` changes nothing. brain reads `text` as it arrives, keeps whether it is a closer and drops the text. A changed closer table applies to a pushed turn only when its source sends a higher `rev`. A person with a record decline has their turns dropped on arrival, as the sources design does for items, and their name is not kept as `with` on the person's own turns either.

This amends the sources design, in the pull request that builds it: a turn record is not an item; a source carrying personal information keeps a turn's `with`, `from` and `open` (questions 2 and 3); and removing a source, or restoring a store, treats its turns as it treats its items. brain reads no mail itself.

## The store

In `store.db`:

- `turns` (pushed sources only): source, record id as the sources design keeps it, `rev`, conversation key, time, by, closer, word count, attachment, group, auto, `with`, `from`, company key, `no_ai`, `open`. Unique on source and record id. A turn older than the person's last turn in its conversation is removed after 90 days; nothing after it, and never a conversation's newest turn.
- `waiting_marks`: conversation key, kind, ref time, date. One row per conversation and kind.
- `waiting_cases`: when, kind (wrong or missed), source, conversation key, ref time (one row per conversation, kind and ref time), and the facts of the turn: closer, word count, attachment. No text and no free words.

A **conversation key** is a short id brain makes from the source and the source's own conversation id. Holding a chat removes its marks and cases; erasing WhatsApp's stored messages, or removing a source, removes all of theirs. Unlinking alone keeps them.

## In chat

**One new tool, `waiting`.** With no arguments it lists who is waiting. It lists left off, quiet and set aside, and searches by name. With a ref it takes done, wrong, later and a date, needs me, keep, leave out, and undo with the kind of mark. A direct request is the person's yes; the agent asks only when which one is unclear.

`due` gains a "Waiting on you" section: up to five, each with name, company, source, how long and ref, then "and N more" and the quiet count. With nobody to list and every source current there is no section. `brain due` and `brain due --json` gain it too. It shares `due`'s size limit, and `due`'s description and its "nothing is due" reply change to match. When stuck work and needs in brain are there too, the order is Stuck, Waiting on you, Needs you, Due for review (this changes the needs design, which puts "Needs you" first).

The session-start brief gains one line, with no names: "3 conversations are waiting on you, the longest for 2 days." It appears even when nothing else is due, after any stuck work and needs lines. The read looks only at conversations with a turn in the last 14 days or a later date that came due in them, which is all the line counts, so it fits the hook's time budget. It runs before the brief reads its notices, since reading a notice spends it and a slow read after that would lose it for good.

The server instructions have almost no room left, so the line for this tool costs a trim, and the trim is rehearsed.

**Misses become cases.** "That was only a thank-you" (wrong) and "that one does need me" (a miss) are each recorded, once per ref however often they are said. A word joins the closer table only by a change with its test.

## Company context

Where the CRM is there, its company view (`crm`) and person view (`person`) gain who is waiting and since when, and the date of the last exchange per source. No message text.

Joining a WhatsApp writer to a CRM person needs a phone handle. The CRM design keeps handles as written and people profiles keeps a phone as a keyed hash; those two must settle that before slice 3. A writer not joined is ordered by wait alone.

## Another program reads it

An app, such as a mail client, may show who is waiting without keeping its own rule.

- `brain waiting --json` (with `--company <domain or id>`): ref, name, company, source, waiting since, later date, and `open`.
- `brain waiting done <ref>`, `later <ref> <date>` and `undo <ref> <kind>`.
- `not_current`, as above.

Local only: brain opens no port. The program keeps no copy of the state; it reads again. brain cannot tell an app from an agent with a shell, so what this command gives, an agent can read. The tool does not give `open`. Giving it here changes the sources design, which hands out no link until its name filter exists (question 3).

## Slices

Each is one lane and one release, in this order. All are features, so minor versions.

1. **The rule, and WhatsApp.** The closer table, the one read, marks and cases, the `waiting` tool, the `due` section, the brief line, the instructions trim, `wa_own` if not yet built. Needs pull request 77. Done 1 to 7.
2. **Pushed turns and the read commands.** The `turn` field and the `turns` table, so mail and other services join, and `brain waiting` for other programs. Needs sources slice 1 and stuck work slice 2. Done 2 to 4 and 8.
3. **Clients and company context.** Order by client state, the company and person views, and `--company`. Needs CRM slices 1 and 4 and the settled handle. Done 9.

## Done means

1. **The closer set.** At least 200 made-up lines labelled closer or ask, from trades that are not software. No ask is classed a closer, apart from the named blind spot, which has its own cases. At least 80% of closers are. Each condition of the closer rule is mutated out once, and a test goes red for each.
2. **The state matrix.** Every case under One rule and every mark. Turns replayed twice and out of order give the same lists (marks apply in the order said), tried with edits, deletes, a hold, a changed address and every line kind.
3. **Properties.** Random turn and mark streams, at least 10,000 a run: a conversation whose last turn is the person's never waits; adding someone else's closer changes no entry's presence or waiting-since; waiting since is the earliest answerable turn after both the person's last turn and the done time; every conversation with a name is found by it.
4. **Nothing leaks.** A planted sentence appears in no reply, no `--json` output and none of the new tables. Every door that exists in that slice is tried against a held chat, a held person in a group, each decline and unreviewed history, and from slice 2 a `no_ai` record.
5. **The real week.** After slice 1 is released and installed on the owner's computer, after a week and at least 20 left-off entries, the owner checks each in their own chat app. A real ask among them, outside the blind spot, is fixed in a patch release before slice 2 starts, and becomes a case.
6. **Chat.** A headless rehearsal over a scratch brain, several runs: "what needs me?" lists the waiting, "that one's done" removes it, "that was just a thank-you" records a case, and a kept group is found by name.
7. **Quiet when empty, honest when stale.** With nobody waiting and every source current, `due` and the brief are byte for byte what they were. Each not-current state shows its line. Over a seeded year of messages the session start stays within its time budget.
8. **Pushed turns.** A replayed `gone`, a lower `rev`, an automatic reply and a removed source each leave the right list, and a done from the command line is gone from the next read.
9. **Context and commands.** A client is ordered before an open deal and that before the rest, and the company view and `--company` name who waits.

## Questions for the owner

Open question: Should every direct conversation count, with clients ordered first (as written), or only people at a client or with an open deal? Recommended: every direct one, so a new customer's first message is never missed; "leave them out" handles the rest.

Open question: May brain keep, and show an agent, the name and company of someone waiting, though never their words, including for a source that carries personal information (the sources design drops names from those today)? Recommended: yes, shown when the person asks what needs them, and never in the session-start line. It is the same question the CRM design asks about names.

Open question: May `brain waiting --json` give a source's opaque conversation id, so a mail client can mark the right thread, before the sources design's name filter exists? Recommended: yes, an id only, never a link or words.

## Calls made in this spec

1. Waiting is worked out from turns and marks; nothing is stored as open or closed.
2. A closer is at most 12 words, every one known. The number and the table are measured on the closer set before slice 1 ships.
3. An unknown word shows the message, and "yes", "sure" and "ok" alone are shown.
4. Thanks, praise or receipt closes even when it accepts an offer.
5. The person's own reaction deals with the message they reacted to; someone else's reaction is nothing.
6. A group counts only when the person keeps it.
7. A conversation silent for 14 days is counted, not named, and returns when they write again.
8. One new tool, `waiting`, not a reuse of the needs tool, which has no "later" and refuses what is not a need.
9. A waiting conversation is not a stall.
10. The brief says a count and never a name.
11. WhatsApp is read in place; only pushed sources have a turns table.
12. Another program reads by command and `--json`, not a server.
13. Calls wait for a source that can say missed or answered.
