# Feed contract: one way for an outside item to come in

Status: draft design, 1 January 2027. No code. Read against `origin/main` at `b6b93be47f`, and `feat/source-door` (not merged) at `10f6ec4c7b`. Nothing was built or run.

## Vision

- Principle 1 (joins what the person uses): mail, chat and other sources stay where they are; brain takes what it is handed.
- Principle 3 (no commands): the person answers yes or no in chat.
- Principle 5 (local first): items, readings and work stay in `brain.db`.
- Principle 6 (consent): text from a source is data. A filter holds an item before a model reader gets it. A guess adds nothing by itself.
- Principle 9 (model agnostic): the contract and the first feeder use no model.

It bends principle 3 in one place: taking back a whole write still needs a terminal (see Undo).

## The answer

An outside thing comes in as an **item**. brain's own readers of rooms and sessions put an item through the same intake as the source door, so filters and the duplicate rule apply once. A reader turns an item into a **reading**: add this work, or this work looks finished. One function in brain applies readings to the work graph. The source door, plugins and brain's own readers all use that item and that function.

```
source door ─┐
plugin      ─┼─> item ─> filters ─> reader ─> reading ─┬─ sure   ─> work node
brain reader┘                                          └─ unsure ─> short list ─> yes or no
```

## The item

| Field | Who sets it | Note |
| --- | --- | --- |
| `source` | brain or the caller | see below |
| `ref` | feeder | stable id in that source |
| `link`, `who`, `said_at`, `text` | feeder | as the source door has them today |
| `thread` | feeder, optional | joins a message and its replies |
| `from_me` | feeder, optional | the person sent it |
| `changed_at` | feeder, optional | when the source says it last changed |
| `gone` | feeder, optional | removed at the source |
| `filters` | brain only | names of the filters that matched |
| `rev` | brain only | goes up on every insert and change |

**Names of sources.** The source door already limits a name to `a-z 0-9 - _`. brain names a plugin's source `plugin.<name>` and its own readers `brain.<name>`. A caller cannot type a dot, so it cannot pose as either. The key is `(source, ref)`, as today. Dotted names do not count toward the limit of 32 source names.

**Where it is kept.** `source_items`, in the `sources` namespace from `feat/source-door`. The new columns go into that branch's first step before it merges, or into a second step after.

## The same item twice, changed, removed

- **Same content again:** nothing changes. The reply says `already_there`.
- **Changed content:** the row is replaced, filters are run again and `rev` goes up, so readers see it again. A copy with an older `changed_at` is ignored. This changes the source door, where a later copy changes nothing today.
- **A change never rewrites a work node.** The person or an agent may have edited it. A reader may raise a reading such as "this may be finished" or "the words changed".
- **Removed at the source:** only a feeder that can tell sends `gone`. The words, link and sender are cleared and the key stays, so it is not added again. Open work from it gets a reading "its source was removed". Nothing is dropped or closed for that.
- The source door cannot see a removal today. Say so in `docs/sources.md`.

## Who may read an item

- brain runs the filters (`brain_note::matching`) on the item's text when it arrives and when it changes. The sender cannot set or clear them.
- One function hands items to readers. A model reader never gets a row with a filter that holds from models, or a filter this brain does not know.
- A person can also mark a whole source "no model". It is kept in brain's settings, not sent by the feeder.
- A held item makes no work node, even from a rule reader. A node's title is read by AI tools through the `work` tool and `due`, so quoted words would leak. `brain status` counts held items by source. Making nodes from held items is not in these pieces.
- An item that becomes held after it made a node: the title is withheld from a model caller from then on (piece 4, which lands before any feeder).
- **Limit:** the scheduled agent that feeds the source door has already read the item at its source. The filters hold for brain's readers, not for that agent.

## Readings

A new table in brain-work, `work_readings`:

| Column | Meaning |
| --- | --- |
| `source`, `ref`, `reader`, `key` | unique together. `key` tells apart two things in one item |
| `kind` | `add`, `close`, `removed` |
| `sure` | yes or no |
| `node` | the node it made or is about. No foreign key |
| `title`, `quote` | what the reader found |
| `answer` | none, yes, no |
| `at`, `batch` | when, and which write |

The unique key is what stops the same item becoming two nodes, across reruns and restarts. The row stays after its node is undone or its item is removed by age. No foreign key, because undoing an add deletes the node.

**One function.** `apply(reading)` writes the row and the node in one transaction through the existing write door, with `Writer::Bridge(<source>)`. A sure `add` goes in at once. An unsure one only writes the row, which is the short list.

**What is sure.** Only code that ran no model and read a structured fact, such as "this post is an ask, by the person". Anything a model worked out is unsure. Fields that a model run agent filled in (all of the source door's) are unsure too.

**What is on a node.** Its source is found through `work_readings.node`. `work show` prints the source name and the link. The node's `adapter_kind` and `adapter_ref` are not used for this: `add` does not set them, the write log leaves them out so an undo cannot put them back, and they carry no unique index on main.

**The short list.** Unanswered unsure readings. `due` shows at most five and the count of the rest. One new agent tool answers one reading with yes or no. The agent asks the person first, as with `confirm`. A no is kept, so the same thing is not asked again.

## Who may add, propose and close

| Who | Add | Propose closing | Close |
| --- | --- | --- | --- |
| Source door | no, it hands in items only | no | no |
| Rule reader in brain | sure facts | yes | only on a structured fact about its own node |
| Model reader | nothing by itself | yes | never |
| Plugin script | through `apply`, unsure unless it names a structured fact | yes | no |
| Agent the person is talking to | after the person's yes | yes | as today |
| Person | yes | yes | yes |

"A structured fact" is a state the source itself records, such as "this request is closed". A reply arriving is not one: it proposes. The existing close by an `answered work:<id>` line stays as it is.

## Undo

- **Take back one fed node (normal path):** answer no to its reading. A queued or locked node nobody has touched since is dropped, and the reading records the no. This is a drop, not a deletion, so any agent may do it for the person.
- **Undo the whole write:** `brain work undo <batch>` at a terminal. An agent cannot: the door lets a writer undo only its own batches, and this batch belongs to the source.
- An undone or dropped node is never added again by the same reading.
- The write log keeps node titles, including after an undo. See Clashes.

## An item no reader has looked at

- It stays, unindexed and unsearchable, as the source door keeps it now.
- Each reader keeps the last `rev` it finished. A reader that fails does not move past the item. After three failures on one item it records it as unreadable and moves on.
- `brain status` says, per source, how many items no reader has read and the oldest one.
- With `--remove-after-30-days`, unread items are removed too. The removal counts them, and `status` says how many went unread. Without it, the 200 MB limit refuses new items as now.
- A source that stops handing in shows as quiet in `status` (`last_run` is already kept).

## First feeder: sent, waiting for an answer

No model. Two inputs.

1. **The person's own ask posts** in rooms (kind `ask`, authored under the person's name, addressed with "For <name>"). Sure. The node is added and locked in one write: owner is the person, target is the post, waits for "an answer from <name>", done check "an answer from <name> has been read". A reply in that room from that name proposes closing. The existing room wait is not used: the answerer never saw the node's id, so cannot write the answer line.
2. **Sent items** from the source door (`from_me` true) whose last line that is not a quote ends with `?`, with no later item from someone else in the same `thread`, two days after `said_at`. Unsure, so it goes on the short list. A later reply proposes closing, or withdraws the reading if nobody has answered it.

Items with no `thread` make no reading, since a reply could not be seen. The question mark rule and the two days are guesses. Measure both on the made up reading test set (`eval/reading-work`, on `cloud/reading-test-set`) before the feeder is on by default.

## Orders given in a chat

The session reader runs when a session has ended. An order that was done or withdrawn in the same session makes no reading at all. One still open at the end makes an `add` reading, with `source` `brain.session`, `thread` the session id, and `ref` the session id and turn. A model finds orders, so it is unsure and goes on the short list. A resumed session that finishes the order raises a `close` reading.

brain has no "session ended" fact that is sure for every tool. Lean: a session file unchanged for two hours has ended.

It reads only what past sessions already allows: the switch, left out folders and deletes all hold first.

## The work graph's move to the new store

Release 0.14 keeps the graph in `work.db`; main keeps it in `brain.db`. The move adds one step, `brain_work/0003_wakes_late` (unpushed on 1 January, so the name may change), with columns on `work_nodes` and three tables beside it. After it, ports from the release line change the verbs: they take `&mut Work` where main takes `&mut Connection`.

**Must wait for the move:** anything that writes the work graph (pieces 2 to 7). `work_readings` is a step numbered after the move's, and `apply` is written against `&mut Work` after the names check is ported.

**Need not wait:** piece 1, which touches only the `sources` namespace.

**Clashes:**

| Where | Clash | Lean |
| --- | --- | --- |
| Step numbers | a readings step made now would collide | take the next number after the move merges |
| Verb signatures | `&mut Connection` becomes `&mut Work` | write `apply` once, after |
| Names check (ported) | a title quoted from an item may name someone the check refuses | the reading stays on the short list with the refusal, and no node is made |
| Wakes (ported) | `block` writes more | the feed never blocks a node |
| Folding an old `work.db` into `brain.db` | a feeder that runs first adds rows the fold does not expect | no feeder writes until the fold has run. Check this against the fold's code, which was not read |
| `adapter_kind`, `adapter_ref` | the plugin design counts on these for its reference. A unique index on them was in a change that was closed | plugins use `work_readings` too, and these columns stay unused by the feed |
| Write log | `batches` and `changes` keep titles, so words quoted from an item outlive the item, its 30 days and a delete by the person | piece 5 adds a scrub for fed nodes, before any feeder |
| `session` forget and other deletes | the scrub of kept copies does not know items or readings | same piece 5 |

## Pieces

One pull request each, in order. No sizes: none was measured.

| # | Piece | Proof (red first) | Waits on |
| --- | --- | --- | --- |
| 1 | Item contract: new fields, changed and removed items, filters and `rev` at intake, dotted source names | same ref twice; changed words; older copy; a `#no-ai` item is not handed to a model reader | the source door merging (no open pull request on 1 January) |
| 2 | `work_readings` and `apply`, answering no, source shown by `work show` | one node for one item read twice, also after undo; no node from a held item | the move, the names check port |
| 3 | Short list in `due` and the yes or no tool | unsure adds nothing; a no is not asked again; five shown and a count | 2 |
| 4 | Titles withheld from model callers | `work` tool and `due` do not print a held title | 2 |
| 5 | Forget: items, readings, fed titles and their log bodies | a deleted session's words are in no live file or copy | 2 |
| 6 | First feeder, both inputs, unread counts in `status` | test set results; a reply proposes and closes nothing | 1, 3, 4, 5, the test set merged |
| 7 | Session reader for orders, then room and meeting readers | an order done in the same session makes nothing | 6, a model slot (none on main) |

Plugins: `brain.work.add({ title, ref })` in the plugin design calls `apply` with source `plugin.<name>` and `key` from `ref`. If the plugin's first slice is built before piece 2, its add verb waits for piece 2 rather than keeping its own record of refs. Its `done` verb is left out of the first version. Its `put` writes notes, which is a different door and is not changed here.

## Open questions

1. **May an agent close a fed node on its own?** Today any agent may close any node, and `show` says an agent did. The ruling is that nothing closes on a model's word. Lean: keep the verb, say in its description to close only when the person said so, and show "closed by an agent, not answered by you". A stricter gate needs a window the person answers, and belongs to all nodes, not only fed ones.
2. **Should a plugin's rule ever be sure?** Lean: not in the first version. A script's claim of a structured fact cannot be checked.
3. **Should changed content replace the old words?** Lean: yes, keep only the newest. Keeping versions multiplies what a delete must find.
4. **Should removal at 30 days spare unread items?** Lean: no. The person chose removal; tell them what went unread.
5. **Where does the first short list show besides `due`?** Lean: nowhere yet.
6. **Is the person's own ask post worth feeding at all?** Most people have no rooms, and most posts are by sessions. Lean: keep it, since it is the one sure input today, and judge the feeder on the sent items.
