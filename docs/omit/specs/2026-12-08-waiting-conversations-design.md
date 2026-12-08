# Waiting conversations: brain knows who is waiting on the person, and a thank-you is not waiting

Status: design, not built. 8 December 2026. Written against `origin/main` at `6e2f813`, one cold review folded in. It stands on specs that are designed and not built, each on its own branch: the WhatsApp source (pull request 77, open), sources (`worktree-brain-sources-spec`), stuck work (`spec/stuck-work`, for pushed sources only), the CRM (`worktree-brain-crm-spec`), people profiles (`feat/people-profiles`, for its phone handle and its naming rule) and needs in brain (`worktree-needs-in-brain-spec`, for the order of `due` only).

## Why

A person who deals with customers needs one honest answer to "who is waiting on me?". The usual rule, "their message is the newest one", answers it badly: a customer's thank-you shows as work owed. After a few of those the person stops reading the list.

The answer is also context, and it belongs where the rest of the person's context is, not inside one app's screens. Any app may read it.

## Vision

The numbers are the principles of `VISION.md`.

- **1, joins what they use.** brain reads conversations from sources the person already has. Replying stays in their own mail and chat apps.
- **2, never in the way.** Nothing waits on a hook. A session start carries one line with a count and no names.
- **3, no commands.** The person asks in chat what needs them, and says in chat that something is dealt with. Commands exist for other programs and tests.
- **4, work first.** One mechanical rule, measured, before anything cleverer.
- **5, local first.** Everything stays on the computer. This feature adds no copy of anyone's message text, and no reply from it carries any.
- **6, consent.** A held chat or a person who said no gives no entry. brain sends nothing and replies to nobody.
- **7, a recall regression is a top bug.** Search is not touched, and the search test set runs unchanged.
- **9, model agnostic.** No model, local or hosted, decides whether anyone is waiting.

Bends nothing.

## Goals

- One list of the people waiting on the person, across mail, chat and calls.
- A plain closing thank-you or acknowledgement never puts anyone on it.
- What that rule leaves off can always be seen.
- A company's context shows who there is waiting.
- Another program on the same computer can read the list and mark an entry dealt with.

## Not goals

- Replying, drafting or sending.
- A screen.
- A model reading messages.
- Promises made inside a call or a message ("I will send it Friday"). That is a later spec.
- Raising a waiting conversation as a stall. The list is ordered by how long each has waited, and that is enough until real use says otherwise.
- The phone, until sync carries brain's store.

## Anti-goals

- A thank-you shown as waiting.
- Something left off that the person has no way to find.
- A second copy of a conversation that can disagree with its source.

## One rule

A **turn** is a message or a call in a conversation, by the person or by someone else.

A conversation waits on the person when someone else has an **answerable** turn after both the person's last turn and the point the person has **dealt with**. It has waited since the earliest such turn. Waiting is worked out when it is read; nothing stores "open" or "closed".

So these need no handling of their own:

- The person replies: nothing follows their turn.
- A thank-you after the person's reply: it is not answerable, so nothing waits.
- A question, then "thanks!": the question still waits, from when it was asked.
- Turns arriving late or out of order: the answer is read from their times.
- A message edited or deleted at its source: the next read sees it.

**Dealt with** is one mark per conversation, a time. When the person says "that one is done", it is set to the newest turn they were shown, not to the moment they spoke, so a message sent before that and delivered later still waits. When the person reacts to a message, it is set to that message's time. Undoing either removes the mark. Someone else's reaction is not a turn and marks nothing.

**Later** is the other mark: a date until which the conversation is left off. A newer answerable turn brings it back at once.

## Which turns are answerable

Whether a turn by someone else is answerable depends on that turn alone. It is, unless:

1. Its source says a machine wrote it.
2. It is a call its source says was answered.
3. It is a closer.

**A closer** is a short text that holds nothing but acknowledgement. All of these:

- Text only: no attachment, voice note or link.
- No question mark in any script, and no digit.
- At most 12 words (Call 2).
- Every word is in the closer table, and at least one is of a closing class.

The closer table is data in the repository: words and emoji, each in one class. The closing classes are thanks, praise, farewell and receipt ("got it", "noted"). The other classes cannot close alone: address ("mate", the person's own name) and filler ("so much", "ok", "no worries"). "Yes", "sure", "please" and every verb that asks for something are in no class.

One unknown word makes the whole turn answerable. "Brilliant mate, thank you so much!" is a closer. "Thanks, send it over" is not, nor is "Yes please", "ok" on its own, or a language the table does not cover. The rule is built to show too much when unsure. It has one known blind spot: an acceptance worded purely as thanks ("Perfect, thank you" to an offer made) is a closer though work may follow.

So the person can ask what was left off: conversations whose newest turn since theirs is a closer, from the last 14 days, by name and time. Saying one does need them puts it back on the list.

A **call**: missed, by someone else, is answerable. Answered, either way, counts as the person's turn, since they spoke. A call whose source cannot say which is no turn.

## Who counts, and the order

Every direct conversation counts unless the person says to leave it out. A group counts only once the person asks for it ("keep me on top of the supplier group"), and then anyone's turn in it counts, under the group's name.

The list is ordered, not filtered: conversations the person asked to keep first, then people at a client, then people at a company with an open deal, then everyone else; within each, longest wait first. Client and deal are read from the CRM where there is one, through the people's handles, and without it the order is by wait alone.

A wait older than 14 days leaves the list and is counted: "and 4 that went quiet". The person can ask for them and deal with them as with any other.

## One read, and what it never shows

Every door (the list, the left-off list, the quiet list, the session line, the company view, `--json`) calls one read, so one filter covers all of them. It leaves out:

- a held chat, and anything a source has removed;
- a person who has said no to being recorded or to a model;
- a record its source marked `no_ai`;
- WhatsApp history the person has not yet had the chance to hold.

A name that is only a number or an address is never shown: the entry says "someone at <company>", or "someone with no name", by the rule people profiles uses. Names are another person's words, so they are fenced as data in every reply to an agent. No reply carries message text.

## Where turns come from

**WhatsApp** is read where it already lives (`wa_lines`, pull request 77), as people profiles reads it. Nothing is copied, so an edit, a delete, a hold, an unlink, a restore and a changed address all apply at the next read. Which lines are the person's comes from the account's own addresses. Reactions keep no line today, so the client writes the person's own reaction as the dealt-with mark, nothing else.

**Any other service** (mail, another messenger, a phone system) sends turns through a source, pushed as they happen as stuck work defines. A source's record may carry `turn` in place of the item fields:

```json
{"id": "m-123", "rev": 1, "at": "2026-12-08T00:32:00Z",
 "turn": {"conversation": "c-9", "by": "them", "kind": "message",
          "from": {"handle": "ana@example.test", "name": "Ana Example"},
          "text": "Brilliant, thank you!", "attachment": false, "auto": false,
          "group": false, "open": "https://mail.example.test/c-9"},
 "about": [{"company": "example.test"}]}
```

| Field | Values |
|---|---|
| `by` | `me` or `them` |
| `kind` | `message`, `call_missed`, `call_answered` |
| `text` | the newest part only: the source removes quoted history and signatures. Absent means answerable |
| `attachment`, `auto`, `group` | true or false, false when absent |
| `open` | optional: an id or link a program uses to open the conversation |

`at` is required for a turn. `gone` removes it, and a higher `rev` replaces it. brain reads `text` as it arrives, keeps what it found (a closer or not) and drops the text. `handle` is kept as a keyed hash; `name` is kept, as WhatsApp keeps a writer's name. A changed closer table applies to a pushed turn only when its source sends it again.

This amends the sources design, in the pull request that builds it: a turn record is not an item; a source carrying personal information keeps a turn's `name` and `open`, which it drops for items; `turn.from.handle` is read on arrival though handles are refused as keys; and removing a source, or restoring a store, treats its turns as it treats its items. brain reads no mail itself.

## The store

Two tables in `store.db`:

- `turns` (pushed sources only): source, record id as the sources design keeps it, `rev`, conversation key, time, by, kind, closer, group, writer hash, writer name, company key, `no_ai`, `open`. Unique on source and record id. A turn older than the person's last turn in its conversation is removed after 90 days; nothing after it ever is.
- `waiting_marks`: conversation key, dealt-with time, later date, kept or left out.

A **conversation key** is a short id brain makes from the source and the source's own conversation id. WhatsApp's changed addresses are followed through the same table WhatsApp uses, so a conversation does not split.

## In chat

**One new tool, `waiting`.** With no arguments it lists who is waiting, each with its key. It also lists what was left off, or what went quiet. For one conversation it takes done, later (a date), keep, leave out, and undo. A direct request is the person's yes; the agent asks only when which one is unclear.

`due` gains a "Waiting on you" section: up to five, each with name, company, source, how long and key, then "and N more". When stuck work and needs in brain are there too, the order is Stuck, Waiting on you, Needs you, Due for review (this changes the needs design's "Needs you" first).

The session-start brief gains one line, with no names: "3 people are waiting on you, the longest for 2 days." It counts what the list counts, so not the quiet or the held.

The server instructions have almost no room left, so the line for this tool costs a trim, and the trim is rehearsed.

**Misses become cases.** "That was only a thank-you" is done with that reason. Putting a left-off conversation back is the other kind. Each keeps the facts of the turn and no text and no free words. A word joins the closer table only by a change with its test.

## Company context

Where the CRM is there, its company view (`crm`) and person view (`person`) gain who is waiting and since when, and the date of the last exchange per source. No message text.

## Another program reads it

An app, such as a mail client, may show who is waiting without keeping its own rule.

- `brain waiting --json` (with `--company <domain or id>`): key, name, company, source, waiting since, later, and `open`.
- `brain waiting done <key>`, `later <key> <date>` and `undo <key>`.

Local only: brain opens no port. The program keeps no copy of the state; it reads again. `open` is given here and not by the tool.

## Slices

Each is one lane and one release, in this order. All are features, so minor versions.

1. **The rule, and WhatsApp.** The closer table, the one read, the marks, the `waiting` tool, the `due` section, the brief line, the instructions trim. Needs pull request 77. Done 1 to 7.
2. **Pushed turns.** The `turn` field and the `turns` table, so mail and other services join. Needs sources slice 1 and stuck work slice 2. Done 2 to 4 again, for pushed turns.
3. **Clients and company context.** Order by client state, the company and person views, and the read commands. Needs CRM slices 1 and 4, and the phone handle that joins a WhatsApp writer to a person (people profiles slice 2).
4. **Calls.** From a source that can tell missed from answered. None can today: WhatsApp's call events do not say.

## Done means

1. **The closer set.** At least 200 made-up lines labelled closer or ask, from trades that are not software. No ask is classed a closer, apart from the named blind spot, which has its own cases. At least 80% of closers are. Each condition of the closer rule is mutated out once, and a test goes red for each.
2. **The state matrix.** Every case under One rule and Which turns are answerable, each replayed twice and out of order with the same list, with edits, deletes, a hold and a changed address.
3. **Properties.** Random turn streams, at least 10,000 a run: a conversation whose last turn is the person's never waits; adding someone else's non-answerable turn changes nothing; waiting since is the earliest answerable turn after both the person's last turn and the dealt-with time.
4. **Nothing leaks.** A planted sentence appears in no reply, no `--json` output and neither new table. Every door is tried against a held chat, a person with each decline, a `no_ai` record and unreviewed history.
5. **The real week.** On the owner's computer, the owner asks for what was left off and checks each in their own chat app. A real ask among them, outside the blind spot, fails the release and becomes a case.
6. **Chat.** A headless rehearsal over a scratch brain, several runs: "what needs me?" lists the waiting, "that one's done" removes it, "that was just a thank-you" records a case.
7. **Quiet when empty.** With nobody waiting, `due` and the brief are byte for byte what they were.

## Questions for the owner

Open question: Should every direct conversation count, with clients ordered first (as written), or only people at a client or with an open deal? Recommended: every direct one, so a new customer's first message is never missed; "leave them out" handles the rest.

Open question: May an agent be shown the name and company of someone waiting, though never their words? Recommended: yes, when the person asks what needs them, and never in the session-start line. It is the same question the CRM design asks about names.

## Calls made in this spec

1. Waiting is worked out from turns and two marks; nothing is stored as open or closed.
2. A closer is at most 12 words, every one known. The number and the table are measured on the closer set before slice 1 ships.
3. An unknown word shows the message, and "yes", "sure" and "ok" alone are shown.
4. The person's own reaction deals with the message they reacted to; someone else's reaction is nothing.
5. A group counts only when the person asks for it.
6. Waits older than 14 days are counted, not named.
7. One new tool, `waiting`, not a reuse of the needs tool, which has no "later" and refuses what is not a need.
8. A waiting conversation is not a stall.
9. The brief says a count and never a name.
10. WhatsApp is read in place; only pushed sources have a turns table.
11. Another program reads by command and `--json`, not a server.
