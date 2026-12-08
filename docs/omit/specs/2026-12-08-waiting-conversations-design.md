# Waiting conversations: brain knows who is waiting on the person, and a thank-you is not waiting

Status: design, not built. 8 December 2026. Written against `origin/main` at `6e2f813`. It builds on specs that are designed and not built, each on its own branch: needs in brain (`worktree-needs-in-brain-spec`), the CRM (`worktree-brain-crm-spec`), sources (`worktree-brain-sources-spec`), stuck work (`spec/stuck-work`), people profiles (`feat/people-profiles`), and the WhatsApp source (pull request 77, open).

## Why

A person who deals with customers needs one honest answer to "who is waiting on me?". The usual rule, "their message is the newest one", answers it badly: a customer's thank-you shows as work owed. After a few of those the person stops reading the list.

The answer is also context, and it belongs where the rest of the person's context is, not inside one app's screens. Any app may read it.

## Vision

The numbers are the principles of `VISION.md`.

- **1, joins what they use.** brain reads conversations from sources the person already has. Replying stays in their own mail and chat apps.
- **2, never in the way.** Nothing waits on a hook. A session start carries one line with a count and no names.
- **3, no commands.** The person asks in chat what needs them, and says in chat that something is dealt with. Commands exist for other programs and tests.
- **4, work first.** One mechanical rule, measured, before anything cleverer.
- **5, local first.** Everything stays in brain's store on the computer. Message text from a source is judged as it arrives and not kept. No reply from this feature carries message text.
- **6, consent.** A held chat or a person who said no gives no entry. brain sends nothing and replies to nobody.
- **7, every miss is a case.** A wrong entry, and a real ask that was hidden, each become a test case.
- **9, model agnostic.** No model, local or hosted, decides whether anyone is waiting.

Bends nothing.

## Goals

- One list of the people waiting on the person, across mail, chat and calls.
- A closing thank-you or acknowledgement never puts anyone on it.
- A real ask is never hidden by that rule without a way to see it.
- A company's context shows who there is waiting.
- Another program on the same computer can read the list and mark an entry dealt with.

## Not goals

- Replying, drafting or sending.
- A screen.
- A model reading messages.
- Promises made inside a call or a message ("I will send it Friday"). That is a later spec.
- The phone, until sync carries brain's store.

## Anti-goals

- A second list beside needs and stalls with its own way of closing things.
- A thank-you shown as waiting.
- An ask silently dropped.

## Words

- **Turn:** one thing that happened in a conversation: a message, a reaction or a call, by the person or by someone else.
- **Answerable:** a turn by someone else that leaves something for the person to do.
- **Waiting:** a conversation with an answerable turn after the person's last turn.

## One rule

A conversation waits on the person when it has an answerable turn after the person's last turn. It has waited since the earliest such turn. Nothing else is stored about its state: no "open", no "closed".

So these need no handling of their own:

- The person replies: their turn is now last, and nothing follows it.
- A thank-you after the person's reply: it is not answerable, so nothing waits.
- A question, then "thanks!": the question is still answerable and after the person's turn, so it waits, from the question.
- Messages arriving late or out of order: the state is read from turn times.
- The person says "that one is dealt with": brain records a turn of the person's own at that moment. A later message from the other side starts a new wait.
- The person says "not until Friday": the conversation is left out of the list until then, and a newer answerable turn brings it back at once.

## Which turns are answerable

A turn by someone else is answerable unless one of these holds:

1. It is a reaction, a deleted message or a system notice.
2. Its source says a machine wrote it (`auto`).
3. It is a call that its source says was not missed.
4. It is a closer.

**A closer** is a short text that holds nothing but acknowledgement. All of these:

- Text only: no attachment, voice note or link.
- No question mark in any script, and no digit.
- At most 12 words (Call 2).
- Every word is in the closer table, and at least one is thanks, praise, receipt, farewell or assent.

The closer table is data in the repository, not code: words and emoji, each in one class: thanks, praise, receipt, farewell, assent, address ("mate", the person's own name, the writer's name) and filler. One extra condition: when the person's last turn held a question mark, an assent word makes the turn answerable, because "yes" to "shall I go ahead?" leaves work to do. Thanks, praise and farewell close either way.

One unknown word makes the whole turn answerable. So the rule can only fail by showing too much. "Brilliant mate, thank you so much!" is a closer; "Thanks, send it over" is not, because "send" is not in the table. A language the table does not cover is shown as waiting.

A closer never hides an earlier ask (see One rule). The person can ask what brain treated as closed in the last 14 days, and a session lists those conversations, so a wrong call can be found.

A call: a missed call from the other side is answerable. An answered call, either way, is a turn of the person's own, since they spoke. A call whose source cannot say which is no turn at all.

In a group, the same rule applies to turns by anyone whose conversations count.

## Which conversations count

Decided when the list is read, never when a turn arrives, so a change applies to the past too.

- The person's word wins: "keep me on top of Ana", "leave that group out".
- Where brain has a CRM, a conversation counts when it is with someone at a company that is a client or has an open deal.
- Where brain has no CRM, a direct conversation counts when the person has written in it in the last 90 days.

A wait older than 14 days is not listed by name: the list ends with "and N that went quiet".

## Where turns come from

One writer, `turns::take`, and one table in `activity.db`: conversation key, time, whether it was the person, who wrote it, source, and whether it was answerable, with the version of the table that judged it. No message text. Turns older than 90 days are removed, except each conversation's last.

- **WhatsApp** (pull request 77): the client writes a turn as each event arrives, beside its lines, from the text it already holds. The account's own addresses say which turns are the person's. Reactions, which keep no line today, still write a turn. A held chat writes none, and a hold removes its turns.
- **Any other service** (mail, another messenger, a phone system): a source's record gains an optional `turn` field. Source records are pushed as they happen, as stuck work defines.

```json
{"id": "m-123", "rev": 1, "at": "2026-12-08T00:32:00Z",
 "turn": {"conversation": "c-9", "by": "them", "kind": "message",
          "from": {"handle": "ana@example.test", "name": "Ana Example"},
          "text": "Brilliant, thank you!", "attachment": false, "auto": false},
 "about": [{"company": "example.test"}]}
```

`text` is the newest part only, with quoted history removed by the source. brain judges it and drops it. `handle` is kept as a keyed hash and, where the CRM holds it, as that person's id. `name` is kept, as WhatsApp keeps a writer's name. An optional `open` field is an id or link the source gives so a program can open the conversation. A record with `gone` removes its turn; a higher `rev` judges it again.

This changes the sources design in two places, in the pull request that builds it: a personal source's turn keeps the writer's name, and the `turn.from.handle` field is read on arrival though handles are refused as keys.

brain reads no mail itself.

## One list, with needs and stalls

What needs the person comes from three places, and each thing is listed once:

| | What it is | Defined in |
|---|---|---|
| Stuck | something that stopped past its usual time | stuck work |
| Waiting on you | someone is waiting for the person's reply | here |
| Needs you | something an agent or program asked of the person | needs in brain |

`due` shows them in that order. **Waiting on you** lists up to five, clients first, longest wait first: name, company, source and how long. Never a number or an address in place of a name: with no name it says "someone at <company>", or "someone with no name". Then "and N more".

A waiting conversation is a stuck-work item with `next: person` and `progress` set to when it started waiting. Once stuck work raises it, it is listed under Stuck only. A program's own asks (an incident, an approval waiting) reach the same reply as items its source pushes, and brain adds no rule for them.

The session-start brief gains one line, a count and the longest wait, with no names: "3 people are waiting on you, the longest for 2 days." Names appear only when the person asks.

**Dealing with one.** No new tool. The `need` tool from needs in brain takes a waiting conversation's key: done records the person's turn, and a new `later` date holds it. A direct request from the person is the yes; the agent asks only when which one is unclear.

## Company context

The CRM's company view (`crm`) gains a "now" part: who there is waiting and since when, the date of the last exchange per source, open items tied to the company, notes linked to it, and hours spent this week. No message text. A person's view (`person`) gains the same for that person. Where there is no CRM, this part is not built and the list still works.

## Another program reads it

An app, such as a mail client, may show who is waiting without keeping its own rule.

- `brain waiting --json` (with `--company <domain or id>`): key, name, company, source, waiting since, held until, and `open`.
- `brain waiting done <key>` and `brain waiting later <key> <date>`.

Local only: brain opens no port. The program keeps no copy of the state; it reads again.

## Slices

Each is one lane and one release, in this order. All are features, so minor versions.

1. **The rule, and WhatsApp.** The turns table, the closer table, `turns::take`, WhatsApp turns, "Waiting on you" in `due`, the brief line, done and later, and the closed list. Needs pull request 77 and the needs-in-brain `need` tool.
2. **Pushed turns.** The `turn` field, so mail and other services join. Needs sources slice 1 and stuck work slice 2.
3. **Stalls.** Waiting conversations become stuck-work items. Needs stuck work slice 1.
4. **Clients and company context.** Counting by client state, the "now" part, and the read commands. Needs CRM slices 1 and 4. Until then the no-CRM rule applies.
5. **Calls.** Missed and answered calls from a source that can tell them apart. No source can today: WhatsApp's call events do not say, and brain's meeting notes are not calls the person missed.

## Done means

1. **The closer set.** At least 200 made-up lines labelled closer or ask, across trades that are not software. No ask is classed a closer. At least 80% of closers are. Every row of the closer rule is mutated out once, and a test goes red for each.
2. **The state matrix.** Every case under One rule and Which turns are answerable, as a test, each replayed twice and out of order with the same list.
3. **Properties.** Random turn streams, at least 10,000 a run: a conversation whose last turn is the person's never waits; adding a non-answerable turn changes nothing; waiting since is the time of an answerable turn.
4. **No text out.** A planted sentence in a turn appears in no reply, no `--json` output, no store table and no store copy.
5. **The real week.** On the owner's computer, counts only: how many newest messages were judged closers. The owner reads those locally. Any real ask among them fails the release and becomes a case.
6. **Chat.** A headless rehearsal over a scratch brain, several runs: "what needs me?" lists the waiting, "that one's done" removes it, a session reports a wrong entry unasked, and with nobody waiting `due` and the brief are byte for byte what they were.
7. **Misses.** `report_miss` gains `waiting_wrong` and `waiting_missed`, named in the instruction sentence that already fires when something is out of date. Each keeps the turn facts, not the text, and joins the fix run stuck work defines. A word is added to the closer table only by a change with its test.

## Questions for the owner

Open question: Which conversations count? Recommended: where there is a CRM, clients and companies with an open deal, plus anyone the person adds; where there is none, direct conversations the person has written in during the last 90 days.

Open question: May an agent be shown the name and company of someone waiting, though never their words? Recommended: yes, when the person asks what needs them, and never in the session-start line. It is the same question the CRM design asks about names.

## Calls made in this spec

1. The state is derived from turns; nothing is marked open or closed.
2. A closer is at most 12 words, every one known. The number and the table are measured on the closer set before slice 1 ships.
3. An unknown word shows the message: the rule errs toward showing.
4. The person's own reaction to the newest message counts as their turn; someone else's reaction opens nothing.
5. The person's yes to a question is work owed, so assent after a question is answerable.
6. Group chats follow the same rule as direct ones.
7. Waits older than 14 days are counted, not named.
8. No new tool: `need` closes and holds a waiting conversation.
9. The brief says a count and never a name.
10. Another program reads by command and `--json`, not a server.
