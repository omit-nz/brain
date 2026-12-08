# Push: brain wakes the session that needs it

Status: design, 8 Dec 2026. Slice 1 (rooms) is built from this spec. Slices 2 (due) and 3 (notes) are designed here and each gets its own plan.

## Why

Robin, 8 Dec 16:04: "i do want to look into a proper push mechanism please cause that's the first key to making the brain a proactive layer".

Robin, 8 Dec 12:52, the base principle for omit and client work: "swap to event driven / webhooks ... as opposed to watching which burns tokens even when you're not needed".

Today a session hears a room in one of two ways, and both cost it turns while nothing happens:

- **Lanes** run `brain room watch --room R --as NAME --once` as a background Bash command. It exits on a post, and the session must start it again after every wake. A session that forgets, or is mid-turn when it should re-arm, goes deaf.
- **Chiefs** trialled `room_join` plus `brain room watch` under Claude Code's Monitor tool from 16:02. Monitor caps a watch at 30 minutes (code.claude.com/docs/en/tools-reference.md, Monitor tool), so the session wakes on each expiry to restart it. A successor and its predecessor under one name took the watch from each other on every restart ("a newer watch for chief of staff in chief-inbox took over"). On 8 Dec at 16:06 two live MCP servers named "chief of staff" were running at once (pids 8252 and 8578).

## Vision

- **2, never in the way.** A session that follows a room spends no turn, starts no process and runs no command while nothing is posted. Nothing waits on a hook or a save.
- **3, no commands for the person.** The normal path is the agent tool `room_join`, once. The agent runs no watcher and re-arms nothing. `brain listen` exists only for Claude Code to start from brain's plugin.
- **5, local first.** Everything stays in the person's data folder and vault, on one machine. Nothing new leaves it.
- **6, room text is data.** Every pushed post is fenced by `mcp::fence_post`, exactly as `room_new` and `brain room watch` fence it.
- **4, make it work first.** Slice 1 ships alone, proven end to end by a script anyone can rerun, before due and notes start.
- **9, model agnostic.** Nothing here depends on a model. The wake path is Claude Code's. Other clients (Claude Desktop, other agent tools) keep `room_new` and `brain room watch`, as today.
- **Bent:** none.

## What can push into a Claude Code session

Checked against Claude Code's docs and changelog on 8 Dec (Claude Code 2.1.339), and by a throwaway spike.

| Path | Documented | Wakes an idle session | Why not, or why |
| --- | --- | --- | --- |
| **Plugin monitor** (`monitors/monitors.json`) | Yes: plugins/components.md "Monitors", plugins-reference.md "monitors". The manifest key sits under `experimental`, "whose manifest shape may still change". | Yes, measured (below). | **Chosen.** Runs for the whole session, with no cap and no re-arm. |
| Channels (`claude/channel` capability, `notifications/claude/channel`) | Yes, as a research preview (channels.md). | Yes, per the docs. | A local server needs `claude --dangerously-load-development-channels server:<name>` at every launch. Without it, events are dropped silently. A brain plugin needs the same flag unless an admin allowlists it. Not usable on the normal path. |
| Inbox socket (`CLAUDE_CODE_MESSAGING_SOCKET`) | Partly: path and the auth line (cross-session-messaging.md). The message line after the auth line is not documented. | Yes, per the docs. | Building on an undocumented wire format would make brain depend on an internal interface. A sender from outside the session also meets the `crossSessionInbound` per-message check. Not used. |
| `asyncRewake` hook | Yes (hooks.md). | Yes, on exit 2. | Its `timeout` still applies (600 s default), so it is a watch with an expiry, as Monitor is. |
| Background Bash, Monitor tool | Yes. | Yes. | Today's paths: re-armed after each fire, or capped at 30 min. |

**Spike, 8 Dec 16:08.** A throwaway plugin whose monitor blocked on a fifo, loaded with `--plugin-dir` into an interactive Claude Code 2.1.339 session (haiku):

- The monitor started once the folder was trusted, at session start.
- Its environment carried `CLAUDE_CODE_SESSION_ID`, the same id the session's MCP servers get, plus `CLAUDE_CODE_MESSAGING_SOCKET` and `CLAUDE_PID`.
- One line written to the fifo while the session sat idle showed as "Monitor event: PUSH hello-from-outside" and started a turn at once. The model answered it.
- The session's status line showed "1 monitor" running. It stayed idle with no turns until the line came.

What the docs say and the spike does not yet prove, so the proof must: that the monitor outlives 30 minutes, and how a line is delivered mid-turn (Monitor tool events queue for the next turn or tool call boundary). Plugin monitors do not start under `-p` (components.md), so headless sessions keep the fallback below.

## Slice 1: rooms

### What the agent does

It calls `room_join` once for each room it should follow. That is all.

- **When the session has a live listener** (below), the reply is what is new in the room, fenced and paged as now, then one line: "Joined R as NAME. Each new post now wakes this session on its own; run no watcher." When the join took the room from another session under the same name, a second line says so: "Another session following R as NAME no longer hears it."
- **When it has none** (`claude -p`, Claude Desktop, another agent tool, a Claude Code without plugin monitors, a session started before the release), the reply is today's reply unchanged: the `brain room watch` command and how to run it.
- `room_leave`, a new MCP tool with `room` and `as`, stops this session following R. Its reply: "Left R." or "This session was not following R."

No hook and no instruction text changes. The server instructions are at 2,005 of 2,048 characters and stay as they are. The guidance lives in the two tool descriptions.

### The listener

brain's plugin gains `monitors/monitors.json`, written by `plugin::write` with the other templates:

```json
[{"name": "brain", "command": "'{{brain}}' listen", "description": "brain: posts in rooms this session follows"}]
```

`when` is left to its default, `always`: it starts at session start.

`brain listen` is one process per session for that session's whole life:

- **Who it is for.** It reads `CLAUDE_CODE_SESSION_ID`. With none, it prints nothing and waits for its reader to go, so a client that starts it without an id is never woken.
- **Claiming the session.** It takes an exclusive lock on `data/push/<session id>.lock` and holds it for life. A held lock is how `room_join` knows the session has a live listener (`Lock::is_held`, as `daemon::running` probes `daemon.lock`). If the lock is already held (a second listener for one session), it prints nothing and waits for its reader to go.
- **What it follows.** It reads `data/push/<session id>.rooms`, one `room<TAB>name` per line, written by `room_join` and `room_leave`. It watches that file and re-reads it on any change. A file left by an earlier run of the same session id (a `--resume`) is taken as it stands.
- **Hearing a room.** For each followed room, it does what `brain room watch` does today, with the same rules: notify on the room folder with the rooms folder and vault top as fallbacks, the 2 s settle for half-written posts, the 60 s safety re-read, the own-post rule, `room_watch::keep`, a page read under the (room, name) lock, lines written and flushed with no lock held, then `room::mark_seen` for what was written, and slips' `asked_of` and `keep_asked`. Each post is one line holding one `fence_post`, newlines written as `&#10;`. One notify watcher serves every room the listener follows. The watch loop in `room_watch.rs` is refactored so `brain room watch` and `brain listen` run the same code. One room with a token check is the special case of many rooms.
- **Who holds a room.** The (room, name) holder file is today's watch mark, `room-readers/<hash>.watch`. `room_join` writes `session:<id>` there. The listener prints a room's posts only while the file holds its own session id. When it holds something else, the listener drops that room from its set, says so once on stderr, and removes the line from its `.rooms` file. A `brain room watch` started later under the same name writes its own token there as now, and takes the room the same way. Newest wins across both, as today.
- **Ending.** It exits 0 when its reader goes, as `watch` does (`process::reader_gone` at each wake and safety re-read). On exit it removes its `.rooms` file. A `.rooms` file whose lock nobody holds is a leftover: the next `room_join` for any session removes leftovers older than 7 days.

### Successor, closed, mid-turn

- **Successor under the same name.** The successor's prompt has it call `room_join`. Its join writes its own session id as holder, so its listener hears the room from then on. The predecessor's listener sees the holder change at its next wake and drops the room silently. The predecessor is never woken for it. Nothing re-joins on a timer, so nothing takes the room back. Stealing came from re-arming after a cap, and that no longer happens.
- **Two live sessions under one name, neither a successor.** The later join holds the room. The earlier session is told nothing, by design: the later join's reply names the change, and the agent that joined later is the one acting. This is the rule `brain room watch` already has.
- **Session closed.** Its listener's reader goes, so it exits and the room's holder is left naming a dead session. Posts stay unseen for NAME. The next session to join under NAME gets them in its join reply. Nothing is lost from the room.
- **Mid-turn.** The listener writes the line when the post lands. Claude Code holds a monitor's lines and gives them to the model at the next boundary. The proof measures this.
- **`/clear` and compaction.** Both the listener and the MCP server keep the session id they started with, so they stay paired. The proof checks that a post after `/clear` still arrives.

### Who decides a push is worth it

For rooms, a rule: the session followed R under NAME, still holds it, and the post passes `keep` (not its own; named, when `--named`). No model.

## Slice 2: due items (designed, its own plan)

- **Decider: a rule.** A note's review date arrives, for an owner who is the person (`config.me`), from the same query `due` runs (`Index::due`).
- **Who hears it.** Only sessions that chose to follow due items, never every session: every session already gets what is due at session start (`brief.rs`).
- **How it waits.** The listener sleeps until the next review moment, one timer to a known time. That is not a poll. It wakes again when the index changes a review date.
- **Subscribing.** Through the same `.rooms` file, as a follow kind the plan names. The plan picks the tool shape (an argument on `room_join`, or a `due` follow tool), measured against the 2,048-character instruction cap, which it does not touch.

## Slice 3: notes the current work needs (designed, its own spec)

- **Trigger: a rule.** A note saved or changed while a session follows something.
- **Decider: brain's own local ranker**, scoring the note against what the session follows. A model, local or not, is not the first decider: "what this work needs" has no rule, but the ranker brain already ships can judge it with no vendor model (Vision 9) and no spend.
- **Gate.** The threshold is measured on the person's real notes before it ships, counts only, and the spec reports how often it would have fired. Nothing is pushed on an unmeasured gate.
- A model judges only if the measured ranker cannot separate what the work needs from noise. That spec says so with the numbers.

## What it replaces, and the retirement

1. **Ship.** Slice 1 goes in the next minor release. It is new behaviour, so it is a `feat` (semver is enforced). The daemon refreshes the plugin folder on start (`daemon::run`, `plugin::refresh`), so the monitor reaches every Claude Code that loaded brain's plugin. Each session gets it from its next start.
2. **Lanes.** The lane template (`~/.claude-bot/templates/cross-account-messages.md`, outside this repo, the chief of staff's to edit) changes from "keep one one-shot `brain room watch --once` running" to "call `room_join` for your lane room once; run the command it gives only if it gives one". A lane started before the release keeps its one-shot watch until its successor.
3. **Chiefs.** They drop the Monitor trial and call `room_join` for `chief-inbox` once.
4. **lane-swap.** Needs no change: the successor's join takes the room, and stopping the old session ends its listener. The orphaned-watcher problem (a watch left running by an ended session, sharing the read mark) goes away for joined rooms, because the listener dies with its session.
5. **Stays.** `brain room watch` stays for other tools, power users and tests, and as `room_join`'s fallback. The Monitor line in the fallback reply stays for clients that have Monitor but no plugin monitor.

## Proof

**Integration tests** (`tests/it/listen.rs`), on every platform CI runs, against the built binary with a scratch home. Bounds as `room_watch.rs` sets them for a loaded runner.

- A post in a followed room reaches the listener's stdout. A room not followed stays silent.
- `room_join` over MCP, with `CLAUDE_CODE_SESSION_ID` set, while a listener for that id holds its lock: the reply says joined, carries no command, and the listener hears the next post.
- Joining with no listener holding the lock gives today's reply with the command.
- A second session's join under the same name: the second listener hears the next post and the first does not, and the first's `.rooms` file loses the line.
- `room_leave` stops the next post reaching the listener.
- A listener with no session id, and a second listener for one id, print nothing and exit 0 when their reader goes.
- A closed reader ends the listener with 0 and removes its `.rooms` file.
- `brain room watch` started after a join takes the room, as today, and the listener drops it.
- The existing `room_watch.rs` tests pass unchanged on the refactored loop.
- The plugin folder carries `monitors/monitors.json` naming the installed exe, and `claude plugin validate` passes on it when `claude` is on PATH.

**End to end** (`scripts/push-wake.py`), run on the Mac, reported in the PR:

- A scratch brain (its own `BRAIN_HOME`, `HOME` for `init`, stub `BRAIN_LAUNCHCTL` and `BRAIN_OPEN`). It never opens the live data folder or the installed daemon.
- One interactive Claude Code session (haiku), in a pty the script owns. It loads only the branch build's plugin folder and MCP server, never the live install's.
- The session is told to call `room_join` for a room and then wait. The script reads its transcript.
- **Idle window: 40 minutes**, past Monitor's 30-minute cap, with no post. **Bar: zero assistant turns in the window.**
- Then 10 posts at random gaps. **Bar:** each starts a turn, median under 2 s and worst under 5 s from post to the turn's first transcript record.
- One post while the session is mid-turn reaches it by the end of that turn.
- One post after `/clear` still arrives.
- A second session joining under the same name takes the room: the next post wakes only the second.
- The script fails if the listener process is not alive when the idle window ends.

## What is left to the builder

- The signature of the refactored watch loop and how `brain room watch` calls it.
- The exact wording of the two tool descriptions and replies, within the lines above.
- Whether `brain listen` is hidden from help or listed as planned, whichever the README command test allows.
- The leftover-file sweep's home (`room_join` or the listener's start).
- How `push-wake.py` drives the pty and finds turns in the transcript.
