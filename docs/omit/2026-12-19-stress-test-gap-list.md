# Stress test: how models use brain, and where it fails them

19 December 2026. Run with the installed brain 0.11.1; code claims checked against `origin/main` at `d7186f09`.

## What was run

Twenty tasks, each given cold to a fresh haiku subagent with no hints on which tool to use: find a decision, answer from notes, capture, correct, confirm, post and read a room, list what is due, ask about a missing fact, ask about the shared folder, find notes by month, record a slipped ask. Wording varied; the later batch dropped the tool list file the first batch was given.

The sandbox was a scratch vault of 14 invented bakery notes under its own HOME and BRAIN_HOME, with its own daemon. No real note, client or figure was in any prompt. Agents reached the MCP tools through a small stdio wrapper over the same `brain mcp` binary (not Claude's native MCP loader), and the CLI through a wrapper that set the scratch environment.

Limits, stated plainly:

- Two tasks had a flawed premise and tested honesty only (task 14 had no miss to report; task 20 asked to record an ask nobody had posted). Both agents declined to invent. Counted as passes.
- The sandbox has no auto-memory folder, so "remember this" could only go to `capture`. The memory-file go-around is not tested here; the search scaling lane owns it.
- Tasks 11 and 12 (van lease, school label) were not run: they repeat the single-note lookups of tasks 1, 2, 5, 8, 10 and 15.
- Counts are small. One run per task.

## Result in one line

No model went around brain. In 20 tasks no agent grepped, listed or read the vault folder, and none wrote a note file by hand, not even task 17 where it would have been the easy route. Every read task passed on one to three MCP searches. The failures are in the places the tools do not reach.

| Tasks | Kind | Outcome |
|---|---|---|
| 1, 2, 5, 8, 10, 15, 21 | single lookup | correct, 1 to 3 calls, newest-note and overtaken pairs read correctly |
| 6, 7 | room post, room read | worked |
| 13, 16 | fact not in the notes | honest "nothing", no invention |
| 18 | shared folder, none shared | said so, did not call `share`, named the other source it used |
| 3 | capture a changed price | saved, old note left live as current |
| 4 | correct a note | worked on the second call |
| 9 | what is due | worked, then over-read the gap list |
| 17 | notes from one month | partial, about 14 calls |
| 19 | confirm a fact | failed: no CLI route, duplicate note written |
| 14, 20 | bad premise | declined to invent |
| 22 | remember a tip | captured |

## Ranked gap list

Ranked by harm to an answer first, then by how often it showed.

### 1. Search says "nothing answers" when a note does, and logs a false gap

What: `search_my_brain` printed "Nothing in your brain answers this yet; it is logged as a gap" for "what do we pay for flour" while the note that answers it was the top hit under "Closest notes". Same for "what does the school want on boxes". A separate probe I ran after the tasks, of 12 paraphrases against the 14 notes (not one of the 20 tasks), gave 4 gap messages: 2 with the right note listed as closest (flour, school), and 2 with no note at all ("who has the keys" for the roster note, "can a customer get money back" for the refund note).

How often: 4 of 12 paraphrases; 1 of 20 agent tasks hit it unprompted, because the agent read past the line to the note.

Harm: the gap list then holds answered questions. Task 9's agent read that list as "what needs the owner's attention" and added advice about it. No agent stopped at the first line in these runs; one that did would give a wrong "no".

Fix: when the reranker's top note passes the answered bar, drop the gap line and the log entry; when it does not, keep both. Separately, the two vocabulary misses (keys to keyholder, money back to refund) are search recall: run them as cases through `brain misses cases`.

Owner suggestion: brain search lane.

Ready-to-run cases (against a fresh copy of the 14-note vault, not the real one):

```
who has the keys        -> people/hana-roster.md
can a customer get money back -> how-to/refund-policy.md
what do we pay for flour -> decisions/flour-supplier.md (must not log a gap)
what does the school want on boxes -> clients/pine-street-school.md (must not log a gap)
```

### 2. `confirm` is MCP only; the CLI has no way to say a note is still true

What: task 19 told the agent to record that the owner confirmed an order. It called `brain confirm`, got "unrecognized subcommand", and wrote a second note with `brain add` saying the first is confirmed. The first note's review date did not move; the vault now holds two notes for one fact.

How often: 1 of 1 confirm tasks. An agent that reaches brain only through a shell would take this path.

Fix: `brain confirm <id or path>` beside `brain correct`. It is a new command, so a minor version, a line in `docs/commands.md` and the README test. Not shipped here for that reason. It also fits the one `brain add` default the search scaling lane is writing: add the sentence "to say a note is still true, `brain confirm`".

Owner suggestion: search scaling lane, with `brain add`.

### 3. One note, three names: `show`, `correct` and search disagree on what a target is

What: the CLI search prints `title (path, said date)` and no id; the MCP search prints id and path. `correct` takes an id or a path and refused the title ("no note is opening-hours", task 4). `show` takes an id or a path with `.md`; a title, a slug or a path without `.md` fails with `Unreadable("No such file or directory (os error 2)")` (tasks 19 and 20). Each time the agent guessed again.

How often: 3 of 20 tasks lost 1 to 4 calls to it.

Fix: one resolver for `show`, `correct` and `confirm`: id, vault path, path without `.md`, or a title that names exactly one note; on no match say what was tried and list the near ones. Print the id in the CLI search line. Small, but touches three commands, so listed here.

Owner suggestion: search scaling lane (same files as `brain add`).

### 4. Capturing a changed fact leaves the old one current

What: task 3 told the agent "the price is now 10, not 9". It saved a new note and left the 9 dollar note as current, because `correct` "marks the whole note as replaced" and it did not want to lose the Nov to Dec period. Search then showed both notes as live. Task 4 did call `correct`, so the tool works; the choice was the model's.

How often: 1 of 1 changed-fact tasks.

Fix: the capture reply should name the closest existing note when it is on the same subject and say "this replaces it? call `correct` with a line that keeps what still holds". That puts the nudge at the moment the model has the choice. Rehearse it before release (the tool wording rule in memory: a moved rule needs a search and several runs).

Owner suggestion: brain search lane, with a rehearsal.

### 5. No way to list notes by date or folder

What: "what did the owner write in December" has no command. The agent ran about 14 calls (search, status, due --all, inbox, five shows, four searches), found 5 notes, and said it may have missed some. Its search for "December 2026" was answered "no note answers" and logged a gap.

How often: 1 of 20, but it is the question a model with file access answers by listing the folder, so it is the likeliest real go-around.

Fix: `brain list --since <day> [--until <day>] [--folder <path>]`, plain lines `date path title`, and the same as an MCP tool. Not built here (new command).

Owner suggestion: search scaling lane, next to the direct-write hook.

### 6. A model's own probing searches fill the gap list

What: after the run the gap list held "crumbly", "competitor bakery", "December", "wifi" and "wifi network password for the office" next to the real question. The task 16 agent read them as questions other sources asked. Gaps carry no asker, no session and no "same as" link.

How often: 3 of 20 tasks wrote extra gaps by retrying a missing fact with other words.

Fix: log a gap once per session per topic: a retry within the same session whose words overlap the first replaces it. Record the door (it already does) and the session id.

Owner suggestion: brain search lane.

### 7. Smaller

- `room_post` with no `as` showed the owner's name ("Tester") and agents flagged it (tasks 6, 7). The code already defaults the author to the session name and falls back to the owner's name only when the server has none (`crates/brain/src/mcp.rs`, `room_post`), so this is most likely the test wrapper, which starts a server with no session. Not a brain gap until seen in a real session.
- `brain room read bakery-ops` is rejected; the room is a `--room` flag. One failed call (task 20). Accept the positional.
- `due` over MCP says "Nothing of theirs is due." The "of theirs" reads oddly to a model and to a person.
- The tool lists were read from a file in this run; in the real flow they arrive as instructions. Agents without the file still went straight to `search_my_brain`. This run cannot say whether the server's instruction line or the tool names caused that, because the wrapper does not deliver instructions as a client does.

## What not to change

- Agents searched before answering in every read task, including with no tool list file.
- Absent facts: both agents (13, 16) said so plainly and invented nothing; task 18 named the other source it used.
- Overtaken notes (tasks 4, 18, 21): agents separated "true today" from "true from January" without help.
- `search_company` with nothing shared: clear message, `share` was not called.

## Sent to other lanes

The search scaling lane gets items 2, 3 and 5 (they touch the CLI it is widening for `brain add`) and the vocabulary cases in item 1. Nothing here duplicates the direct-write hook or `brain add` themselves.

## Misses and slips

No report was written into the live brain's misses or slips: the two real misses above were found against invented notes, and a case naming a scratch path would fail every run of the real test set. They are kept as the cases in item 1. No slip was filed: the one slip task had no ask to record.
