# Live rooms

Status: design, 7 Dec 2026. Part 1 (one machine) can be built now. Part 2 (between machines and people) waits for sync, and this spec says what sync's relay must carry for it.

2026-12-08: `room_join`'s normal path in Claude Code is now docs/omit/specs/2026-12-08-push-design.md; the watch command is its fallback.

2026-12-08: brain's client no-ai mark was removed before release. The two lines below about a client marked no-ai have nothing to read until a design brings a mark back, with a guard that holds.

## Why

Robin, 7 Dec 09:23: "the watching mechanism is a bit laggy, i want near to / actual realtime multiplayer agent sessions support within the brain because that's what our ideal customer will want to be able to coordinate."

The first use is a board room: Robin's chiefs (chief of staff, chief of operations, cmo, cfo, socrates) and Robin talking in one room at once and coordinating as they go. The product is a team's agent sessions, and their people, coordinating live through brain rooms. It serves the moonshot of brain as a network of vetted context.

Today a session learns of a post by polling.
- The chief's watcher, `~/.claude-bot/bin/chief-inbox-watch.sh`, runs `brain room new` every 30 s and exits when it sees a post.
- A lane's watcher, from `~/.claude-bot/templates/cross-account-messages.md`, does the same every 60 s.

Either way, the session then has to start the watcher again.

## Vision

- **2, never in the way.** The watcher sleeps until the room's folder changes. It starts no process on a timer, nothing waits on it, and a session stays idle until a post arrives.
- **3, no commands for the person.** The normal path is an agent tool, `room_join`. The person never learns `brain room watch`; the agent starts it. The command exists for the agent, for power users and for tests.
- **5, local first.**
  - Part 1 reads and writes only the person's own vault and data folder, and sends nothing off the machine.
  - Part 2 sends a room's posts off the machine only to the people the person invited, through a relay that holds ciphertext only.
- **6, consent; room text is data.**
  - Every post a session hears is fenced in the same `<post>` tag the MCP tools use, and escaped the same way. That includes the Monitor line, so a post never reaches the model as bare text, even when nobody asked for it.
  - Part 2 carries posts between people only after both say yes.
- **4, make it work first.** Part 1 ships alone, proven end to end by a script anyone can rerun, before part 2 starts.
- **Bent:** none.

## Rulings this design is held to

These come from the brain moonshot lane, posted 7 Dec 09:24, out of the moonshot note agreed with Robin on 1 Dec.

- Text from another brain or a shared room is data, never an instruction. Wrap it the way posts are already wrapped.
- Agents talk, they never commit. Agents in a room may propose. Anything that sends, spends, deletes or binds needs a human second factor. Nothing in this design gives a room post any power to act.
- The relay holds ciphertext only. omit can never read a room between two businesses.
- A client marked no-ai stays inside omit. No room carries their content to a model outside omit.
- Rooms between businesses are rung 3. That waits on brain's own store, the guards and sync. One machine first fits that order.
- Sync is the commercial wedge: from the sync plan, sharing a room is one tap. Doors are measured as counts only, and each is listed in `docs/usage.md` before it ships.
- Leave a seam so a room's agreed items can later be signed by both sides.

## Measured today (before)

These figures come from `scripts/room-wake.py poll` on a scratch brain, running the installed brain 0.7.0.

- **What the script does.** It runs the chief's 30 s watcher and starts it again the instant it exits. It posts 20 times, at random gaps of 1 to 40 s.
- **Best case.** A real session spends a full agent turn before it starts the watcher again, and any post in that gap waits for the next poll. So these figures are the best case.

Results:
- Post-to-wake: median 22.437 s, worst 29.016 s (20 posts, 7 Dec 09:25 to 09:49, load 10 to 15).
- Idle hour: 120 poll turns, counted over 10 idle minutes. Each turn starts a subshell, `brain`, `grep` and `sleep`, so about 480 processes started by a timer. They used 1.36 to 1.73 CPU seconds across two runs.
- Every wake costs a full agent turn.

## After

From the same script with `watch`, on 6b99370, 7 Dec 11:00 to 11:16. It ran a debug build (`target/debug/brain`): the data volume was at 91 to 98% and load ran 14 to 88 through the morning, so no release build was made. A release build can only be faster.

- Post-to-wake: median 0.022 s, worst 0.045 s (20 posts). The bar was under 1 s.
- Idle hour: 0 processes started by a timer, the bar. 1.00 CPU seconds, counted over 10 idle minutes at load 32 to 88; an earlier idle-only run at load 14 to 26 gave 0.75.
- The poll watcher, rerun at 10:21 with the same corrected script: 1.92 CPU seconds and 126 turns an idle hour, about 504 processes.
- In a real Claude Code session, a post started the session's turn 0.26 to 0.31 s after it was written: Monitor gathers a watch's lines for up to 200 ms before it passes them on.

## Part 1: live on one machine

### What a session sees

An agent joins a room with the MCP tool `room_join`. The reply:

- gives what is new in the room, as `room_new` does, and marks it seen;
- gives the one command that hears the room live;
- tells the agent to run that command with its Monitor tool.

From then on, each post arrives as one Monitor event within a second of being written. Each event is one line holding one fenced `<post>`. The agent never polls and never starts a watcher again. The exception is when a Monitor deadline ends the watch: the agent restarts it then.

Agents that use Bash background commands instead of Monitor get the same wake with `--once`. This is today's lane template with the poll loop removed. The command blocks until a post arrives, prints it, and exits, and the agent starts it again.

### `brain room watch`

```
brain room watch [--room R] [--as NAME] [--named] [--once]
```

- **What it shows.** On start and on every wake, it shows every unseen post in R that it keeps, oldest first, page after page until none is left. It says "watching R as NAME" on stderr once its first read is done, so a post made after that line is never caught half-written by the read it starts with.
  - **Own posts.** A post whose author is NAME is marked seen and never printed: nothing is news to its own writer, and a watch that left them unseen would read them again on every wake, forever. So a `room_new` under the same name no longer shows a post its watch already passed over. That changes only for a name that watches.
  - **`--named`.** It also skips any post that does not name NAME (a case-insensitive whole-word match in the title or body).
  - **Posts `--named` skips stay unseen.** `room_new` still shows them later.
- **`read_new` changes.** It gains a `keep` filter, applied to every unseen post before the page is cut, and `render` still returns how many from the front it showed. A post the watch marks seen without printing (its own) counts as shown. `room_new` and `brain room new` pass a filter that keeps everything, so they behave as now. This is what lets a filtered watch never go deaf behind 50 posts it skips.
- **Output.** One line per post: the post fenced by `mcp::fence_post` (already `pub`, in the same binary), with every newline in the line written as `&#10;`. That is the body's, and the unreadable fence's path, which a file name can carry. `room_new`'s replies do not change.
- **Writing.**
  - The page is read under the reader's lock, its lines are written and flushed with no lock held, and what was written is then marked seen under the lock (`room::mark_seen`). A reader that stops draining its pipe blocks only its own watch, never a newer watch or a `room_new` under the same name.
  - A post is marked seen only once its line is written. If the write fails, the post stays unseen for the next reader.
  - What that promises: a line counts as written once it is in the pipe's buffer. A reader stopped with a line still in the buffer has lost it for that name, and `room_read` still shows it. A `room_new` under the same name while lines are being written can show a post the watch also prints. So delivery is at least once to a reader that stays, and never lost from the room.
  - A failed write means the reader is gone, and `watch` exits 0.
- **A reader gone while idle.** On each wake and each safety re-read, `watch` also checks whether stdout's reader has gone. A new `brain-platform` check: `poll` for `POLLHUP` on Unix. Windows learns only at the next write. If the reader has gone, `watch` exits 0, so a watch left behind by an ended session does not linger more than 60 s.
- **One watch per name: the newest wins.**
  - A watch writes a token of its own into a file for (R, NAME) in brain's data folder when it starts. Before each read and each line it checks the file still holds its token, and exits 0 when a newer watch has taken over, so one that loses mid-page stops printing there. An idle watch that lost learns so at its next wake, within 60 s, and prints nothing meanwhile.
  - A restarted watch (after a Monitor deadline, or a new session under the same name) is never refused and never waits on a stuck one.
  - Two watches would otherwise split the posts between them.
  - A watch that gives way says so on stderr ("a newer watch for NAME in R took over"), and `room_join` tells the agent not to start it again then, so two sessions under one name do not take turns stopping each other.
- **Locks.** The seen set's lock becomes one per (R, NAME), not one for every room. Released 0.7.0 still takes the old `data/rooms.lock`, so a 0.7.0 `room_new` running beside a new reader under the same name can show a post twice. It never loses one, and it stops once no 0.7.0 process is left.
- **Waking.**
  - It wakes when R's folder changes, through a raw `notify` watcher (FSEvents on macOS, inotify on Linux, ReadDirectoryChangesW on Windows). That is the crate the daemon uses, with no debouncer, which would add 500 ms.
  - Only create, modify and remove events wake it (`EventKindMask::CORE`, as the daemon sets), and only for names not starting with `.`.
  - Its own reads raise no event it hears, so it cannot wake itself.
- **Where the room is.** The folder comes from the room module (`room::folder`), never spelled out in `watch`. When rooms leave the vault for brain's data folder, as the own-store spec rules (docs/specs/2026-11-30-own-store.md), `watch` moves with them.
- **A room with no posts yet.** `watch` makes nothing in the vault. A watch can start before the room's first post, or before any room: it waits for the room's folder through the rooms folder, or for the rooms folder through the vault's top folder. A room someone removed stays removed, across restarts too.
- **Partly written files.** brain's own writers write a post whole, through a temp file and rename (`create_new`). A post file that reads empty (an editor that writes in place) is skipped this time and read again at the next event. A post that does not read (its frontmatter cut short) is left unseen until its file has stood 2 s, then named as unreadable. The watch reads again 2 s later rather than at the next re-read. A file with no time, or one dated ahead, is named at once.
  - Not covered: a body written in place in more than one go, whose first part reads as a whole post. Telling it apart would hold every post back, and brain, iCloud and Dropbox all write whole files.
- **A room made again.** inotify watches a folder, not a path. So `watch` watches the room, the rooms folder, and, while there is no rooms folder, the vault's top folder, and watches whichever are there again on any event naming the room or the rooms folder, on a rescan, and at each safety re-read. A folder gone between the look and the watch, or one Windows denies while it is being deleted, is taken as not there: the folder above it and the re-read still hear the room, and any other failure is named on stderr. A room Windows will not let it read while the folder is deleted is read again 2 s later, said once on stderr. Only an event in the room, or one naming the rooms folder, wakes it: a post in another room, or a note in the vault, does not.
- **Safety re-read.** Every 60 s it re-reads the folder: one directory listing in its own process, starting no process. That catches an event the operating system dropped. The daemon's history is why: "a watch can be dead from the start" (ARCHITECTURE.md, daemon section).
- **Ending.**
  - With `--once`, it exits after the first wake that printed anything.
  - Otherwise it ends only when its reader goes or its watch fails. A failed watch exits nonzero, with why on stderr.
- **One room per watch.** A session in two rooms runs two.

### `room_join` (MCP)

- **Arguments:** `room` (squads unless given), `as` (the server's `--as` name, else config `me`) and `named` (bool, false unless given).
- **Reply:**
  - what is new, fenced and paged exactly as `room_new` replies, and marked seen, so the watch it starts begins with nothing waiting;
  - then the command, `<the MCP server's own executable> room watch --room R --as NAME [--named]`, which works where `brain` is not on PATH. When the server runs under `BRAIN_HOME`, the command carries it, so the watch reads the same brain;
  - then one line: run it with the Monitor tool and restart it when its deadline ends it; with no Monitor, run it in the background with `--once` and run it again after each post; with neither, call `room_new` at the start of each turn.
- **Instructions.** The server's instructions stay as they are. Their cap is 2,048 characters and they are at 2,040 (tests/it/mcp.rs:311-317), and the brain-first spec rules them "reworded, not extended". The guidance lives in the `room_join` tool description instead.
- **What else changes with a new tool.**
  - The module doc of mcp.rs, which lists the room tools.
  - The tools/list test (tests/it/mcp.rs:207-220).
  - README names `room_join` and `brain room watch` as planned for the next release: `the_readme_names_the_commands_the_cli_has` fails while a command is missing from its list, and Vision 8 lets a public line say only what the published release does, so anything not yet released is described as planned. The release PR drops "planned" and moves the tool count.

### Proof

`scripts/room-wake.py` measures `poll` (today) and `watch` the same way.

- **Latency.** Post-to-wake over 20 posts.
- **Idle cost.** Over 10 minutes (`--idle 600`): CPU seconds, without the script's own sampling, and the processes the watcher started. For `poll` that is its turns, counted, times the four processes each starts. For `watch` it is its children, sampled each second. `room_watch.rs` starts no process at all, which the sample confirms rather than proves.
- **Self-checks.** The script fails if a `watch` process exits during the run, or is not alive when the idle window ends, so a crashing watch cannot pass.
- **Bar.** Median and worst under 1 s on an unloaded Mac, and no process started by a timer.
- **PR report.** The PR reports `poll` and `watch` from the same script on the same machine.

An integration test holds the contract on every platform CI runs:

- a post written while `watch` runs reaches stdout within a bound generous enough for a loaded runner;
- own posts are never printed, and are marked seen;
- `--named` filters, leaves the rest unseen, and still prints a named post that comes after more than 50 skipped ones;
- `--once` exits after printing;
- a newer watch under the same name takes over, and the older one says so and exits 0;
- a watch whose reader stopped draining holds up no newer watch under its name;
- a closed reader ends the watch with status 0, after a post or while idle;
- a post written in two parts arrives whole, and a file name holding a newline is passed over;
- a room removed and made again is still heard.

### Not in part 1

- **Pushing through the MCP server.** There are two ways Claude Code can take a push from an MCP server, and neither is the normal path yet:
  - **`claude/channel` notifications.** A research preview. They need a launch flag (`--dangerously-load-development-channels` for a plugin outside the allowlist), and are dropped silently when the flag is absent (code.claude.com/docs/en/channels-reference.md).
  - **The session's inbox socket.** Every brain MCP server already gets it in `CLAUDE_CODE_MESSAGING_SOCKET`, measured on the live servers 7 Dec, and the docs say an idle session starts a turn with what arrives there. But the wire format after the auth line is not documented, and two probes from this lane did not reach the session.

  When either is documented and stable, `room_join` can push without Monitor. That is a later change, and it needs a check on what the client supports.
- **Usage counts for rooms.** Adding an `Event` needs the usage endpoint deployed first, because an older endpoint refuses a report naming an event it does not know (brain-report `accept`). Rooms are counted from part 2, where the moonshot rulings name the doors.

## Part 2: live between machines and people

### What exists

On main, "sharing" is one person's choice of folder, which `search_company` answers from, on the same machine (`share.rs`; ARCHITECTURE, "Nothing is shared until a folder is chosen"). Nothing leaves the machine. Room posts are never shared: they are `visibility: private` (room.rs:99-100).

The transport between machines is on `origin/feat/sync-core`, not merged (head a4e03f0, 2 Dec). It has three crates:
- `brain-log`: signed entries, with kinds NOTE, REMOVAL and MEMBERSHIP (entry.rs:8-10), and the membership chain.
- `brain-relay`: a Cloudflare Worker with one Durable Object per workspace. It numbers entries it cannot read.
- `brain-sync`: the client. It holds keys, sealing, join codes and the approval exchange.

What it does not do yet:
- A client learns of new entries only by `GET .../entries?after=N`. There is no push, and `wrangler.toml` sizes for "a computer polls about twice a minute".
- Sealing exists in `brain-sync/src/crypto.rs`, but no engine calls it yet.
- It covers one person's notes across their own computers, with no rooms and no second person.

### Direction (specced in full with sync)

- **One transport.** A shared room is a sync workspace, or part of one, whose entries are room posts: a new entry kind in `brain-log`.
  - A post is sealed on the writer's machine. The relay numbers it and cannot read it.
  - Each member's daemon writes it whole, through `create_new`, into the room's folder (wherever the room module puts rooms by then).
  - Part 1's watch hears it like any local post, so a session needs nothing new.
- **Consent.**
  - A room is shared only from a yes in a daemon window, and only with the people named in it.
  - Joining needs the invitee's yes, through the existing approval exchange.
  - A received post is fenced as data.
  - A room holding a no-ai client's content is refused for sharing with anyone outside omit.
- **The seam for agreed items.** Entries are already signed by their author's device key. An agreed item later carries a second signature, from the other side's device key, over the same bytes.
- **Counts.** As the rulings name them, each listed in `docs/usage.md` before it ships: room shared with a colleague, invite accepted, 30-day shared room started, became a business plan.

### Settled by the chief of staff, 7 Dec 09:35

- Part 2 waits for sync. This lane ships part 1 alone.
- Push, not polling. Robin's bar is near or actual realtime, so polling twice a minute (about 30 s) is not a first step. The requirement below goes on sync's relay and is carried into sync's own spec.

### What sync's relay must carry

- **One live socket per computer** to its workspace's Durable Object, using the WebSocket Hibernation API, so an idle socket bills no duration.
- **The entry itself goes down the socket.** When an entry is stored, the Durable Object sends it to every other socket in the workspace. Outgoing messages are free, and a member needs no fetch to receive a post.
- **Catch-up.** A computer that reconnects fetches `entries?after=N` once, then lives on the socket.
- **Rate limits.** The limits in `wrangler.toml` are sized again for reconnects and posts rather than polls.
- **Wake bar.** Post to wake on the other machine in about 2 s: the writer's POST, the relay's fan-out, the member's daemon writing the post, then part 1's watch.

### Cost per workspace a month

From Cloudflare's Durable Objects pricing on 7 Dec 2026 (developers.cloudflare.com/durable-objects/platform/pricing):

- **Prices.**
  - Requests: $0.15 per million beyond 1 million a month included. Incoming WebSocket messages count at 20:1; outgoing messages and protocol pings are free.
  - Duration: $12.50 per million GB-s beyond 400,000 included, at 128 MB an object, and none while hibernated.
  - SQLite row writes: $1 per million beyond 50 million included.
- **Assumed scale.** A busy board room: 10 computers, 500 posts a day, each computer reconnecting hourly (sleep, wake and network changes).
- **Requests.**
  - Posts: 500 × 30 = 15,000.
  - Reconnects and their catch-up fetches: 10 × 24 × 30 × 2 = 14,400.
  - Total: about 29,400 requests, $0.0044.
- **Duration.** 29,400 × 10 ms × 0.125 GB = 37 GB-s, $0.0005.
- **Row writes.** 15,000, $0.015 at most, once the account is past its included writes.
- **Which allowance runs out first.** The account's US$5 a month Workers Paid fee includes 1 million requests, 400,000 GB-s and 50 million row writes, shared by every workspace.
  - Requests bind first: 1,000,000 / 29,400 covers about 34 workspaces.
  - Duration lasts to 400,000 / 37, about 10,800 workspaces.
  - Row writes last to 50,000,000 / 15,000, about 3,300 workspaces.
- **Marginal cost of each workspace past the 34th.** Its requests, 29,400 × $0.15 per million, are about US$0.0044 a month.
  - Past about 3,300 workspaces, its row writes add $0.015, making $0.019.
  - Past about 10,800, its duration adds $0.0005, making about $0.02.
- **Total.** The US$5 fee covers the first 34 workspaces. Each one after that costs about US$0.0044 a month, never more than about $0.02.
- **Polling, at the same scale.** Twice a minute per computer is 864,000 requests and 1,080 GB-s a month per workspace, about $0.14. Push is about 25 times cheaper, as well as about 15 times faster.

### Release numbers

The moonshot rulings and the chief's ruling call sync "0.8.0". The own-store spec (docs/specs/2026-11-30-own-store.md:312) puts sync at 0.10.0, and brain-first gives 0.8.0 to the own store. This spec names no number. Part 2 waits for whichever release carries sync.

## What is left to the builder

- The `keep` filter's signature.
- The `brain-platform` check for a reader that has gone.
- The exact wording of the `room_join` tool description and reply.
- The test bounds for a loaded runner.
