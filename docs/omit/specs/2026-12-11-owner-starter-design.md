# Owners: a post starts the owner a room is waiting on

Status: design, 11 Dec 2026. Spec only: nothing is built until the maintainer's walk. It builds on the push spec (`2026-12-08-push-design.md`), whose slice 1 shipped in 0.9.0.

## Why

Push wakes a session that is running. A post to a room whose owner has no running session wakes nobody: it waits until someone happens to read, and a post addressed to a name that reads other rooms and has read nothing for 2 hours is refused outright (`room::post`, `crates/brain/src/room.rs:112-147`, `asks::LIVE` at `crates/brain/src/asks.rs:96`).

People who split their work by folder, one contract per folder in the ICM way, want each owned folder answered by its own seat: a cheap model for a file, a middle one for a folder, the strongest for a domain, with assignment flowing down and review flowing up. Keeping a session open per folder does not scale: a few dozen idle sessions exhaust a laptop's memory. So owners are seats started on demand, never standing sessions. This spec closes the gap: a post makes the start, the owner does the work and ends.

## Vision

- **2, never in the way.** Nothing runs while nothing is posted. An owner runs once per batch of posts and ends; no session stays up waiting. A start adds no wait to a post, a hook or a save: the check runs beside the daemon's loop and the run is its own process.
- **3, no commands for the person.** The agent declares an owner through an MCP tool when the person asks, and the person answers one yes/no window. The person runs nothing.
- **6, consent comes first.** An owner run spends money unattended, so an owner works only after the person says yes in a window that names the room, the folder and the command. The yes lives where only the daemon writes, tied to the whole declaration, so an agent cannot make an owner live by editing a file, and any change to the command asks again. Caps hold every run. Text in a room is data: the run reads posts fenced, as every read is, and no post text reaches a command line.
- **9, model agnostic.** brain runs a declared command on an event and knows nothing about agents. The command can start Claude Code, Codex, a script or the person's own session starter.
- **4, make it work first.** One owner per room, on macOS, proven end to end. Reading owners from ICM contracts, and owners on Linux and Windows, are designed here and wait for their own plans.
- **5, local first.** Owners, runs and their records stay in the data folder. A run sends what it reads to the model its command starts, as any session the person starts does; the window says so.
- **Bent: 2, a little.** brain starts its first long-lived processes that are not brain's own daemon or listener. Each is capped, timed, recorded and ends by itself.

## What an owner is

A room has at most one owner:

```json
{"room": "catalog", "as": "catalog owner", "folder": "/Users/ana/work/shop/catalog",
 "start": ["claude", "-p", "--model", "sonnet", "--allowedTools", "mcp__brain__room_new,mcp__brain__room_post", "{prompt}"],
 "env": {"PATH": "/usr/local/bin:/usr/bin:/bin", "CLAUDE_CONFIG_DIR": "/Users/ana/.claude-work"},
 "declared": "2026-12-11T04:00:00Z"}
```

- `room`: the room it answers; one owner per room, so a new declaration for a room replaces the old one, and the run lock and the record key on the room.
- `as`: the name it reads and posts as, checked as `room_post` checks names. No two owners share a name, compared as `asks::name` normalises names, so a post addressed to it has one room to go to.
- `folder`: where the command runs. It must exist.
- `start`: the command, as an argument list, never a shell line. brain fills `{prompt}`, `{room}` and `{as}` and nothing else. The prompt is fixed text: "You own room {room} as {as}. Call room_new for {room} as {as}, act on what is new under this folder's rules, post what you did to {room} as {as}, and end." The default line allows brain's two room tools by name (built from the server name `connect` registers, one constant), since a headless run with nobody present can use only what it was allowed; what else it may do is the folder's own settings.
- `env`: what the command needs that the daemon's bare launchd environment lacks: PATH and the account folder of the session that declared it, by default.
- Stored in `<data>/owners.json`, written under `<data>/owners.write.lock` by read, change and `write_atomic`, as the follows file is.

**Declaring.** A new MCP tool, `room_own`: room, as, folder, model (the default line's `--model`), and optionally start and env. `room_own` with `remove: true` removes the room's owner. The tool description says to declare an owner only when the person asks for one. A declaration from a process that is itself an owner run (`BRAIN_OWNER_HOP` set, below) is refused.

**The yes.** `room_own` refuses, saying why, where brain cannot ask: off macOS (`dialog::supported` is false there, as `share::ask` refuses, `crates/brain/src/share.rs:131-137`) or with the daemon not running. Otherwise it writes the declaration and replies "Asked the person to say yes in a window; nothing runs until they do." The daemon finds it on its 1 s request poll, as it finds share requests (`daemon.rs:589-592`), and opens one window at a time, after any share or trimmer window already open (`dialog::ask`): "Let brain start this when a post lands in <room>? <the program, resolved to its full path, and its arguments> in <folder>, with <any env beyond PATH and the account folder>. It reads the room's posts and sends them to the model it runs." Yes stores, in the store's meta where only the daemon writes (as share's answers are kept), a hash of the whole declaration: room, as, folder, start and env. An owner runs only while its declaration's hash matches a stored yes, so an edit to `owners.json` by anything else, or any change to the command, needs a new yes. No, a close or the give-up removes the declaration.

The server instructions stand at 2,044 of 2,048 characters and do not change: the guidance lives in the tool description, as `room_join`'s does.

## When an owner starts

The daemon gets a notify event for every new `.md` in the vault, rooms included (`crates/brain/src/daemon.rs:869-877`, `matters` at 1063-1088). An event under `rooms/<room>/` for an owned room hands the room to an owners thread beside the loop, as `raise_slips` sits beside it, so no save waits on the check. The thread checks, in order:

1. **Something waits.** A post in the room is unseen by the owner's name, reads (a post not yet readable starts nothing until it reads, though `keep` keeps it), and passes `room_watch::keep` for it (not its own, any post, not only named ones). A new function in `room.rs` answers "posts unseen by NAME in R" without locking a reader or marking anything; today only `read_new` computes it, and it marks.
2. **Nobody holds it.** The room's holder file (`room-readers/<hash>.watch`) does not name a `session:<id>` whose listener lock is held (`push::alive`), and no run for the room is alive (its run lock is free). A live session that joined as the owner gets the post by push, as today. A `brain room watch` token is not counted: whether its reader is still there cannot be told (push spec), so the owner runs and the watch hears the post too.
3. **It may start a run.** Its hop is 0 (below), and it is not a post brain itself wrote as a slip.
4. **It is not the same posts again.** Each run records the newest post in the room when its command started. If the room's last run ended failed, or ended with a post up to that one still unseen, a start needs a post newer than it.
5. **There is room under the caps.** Below.

Then it starts `brain owner-run <room>` as a detached process and goes on.

**`brain owner-run`** is the run, and a command the person never needs. It takes the room's run lock and holds it for life, takes a run slot (caps), takes the checkout lock, starts the declared command in the folder, in a process group of its own, with `BRAIN_OWNER_HOP=1` added to its environment, waits, stops it at the time limit, writes the record, frees the locks and then runs the owners check once for every owned room, so a held-back owner or posts that landed during the run start the next run with no wait. It starts in its own process group, and the daemon's launch agent sets `AbandonProcessGroup`, so an update that restarts the daemon leaves a run to finish. A restarted daemon sees the held run lock and starts nothing beside it.

**The backstop.** Beside the slips tick, every 10 minutes, the owners thread runs the check for every owned room, so a start missed while the daemon was down happens within 10 minutes of it coming back.

## Runs

- **One run per room at a time**: `<data>/owners/<room>.run.lock`.
- **Two runs on the machine at a time**: two slot locks, `<data>/owners/slot-0.lock` and `slot-1.lock`. A run that gets neither ends at once without starting the command and without a record; whichever run ends next runs the check and starts it.
- **One run per checkout at a time**: `<data>/owners/<hash of the git top folder>.tree.lock`, or of the folder outside git. Two runs in one working tree would share its index and files. A run that cannot take it frees its slot and run lock and ends without a record; the run holding the checkout runs the check when it ends.
- **Time limit: 30 minutes.** A run still going is stopped with its process group and recorded as timed out, which counts as failed.
- **A day's limits: 20 runs per room, 60 on the machine**, the day as brain counts it (`clock::day_start`, 04:00 local). A run over a limit ends without starting the command and records "over the day's limit" once a day.
- **Recorded.** Each run is a row in the activity database (a migration): room, started, ended, exit, how it ended (done, failed, timed out, left posts unseen, over a limit), the newest post it could have seen. `brain owners`, a power-user command, lists owners and their last runs.
- **Listed until done.** `due` (the tool, the command and the brief's due lines) lists a room whose last run failed, timed out or hit a limit, until a run there ends done. Owner runs themselves hear nothing at session start: the session-start hook prints nothing and marks nothing when `BRAIN_OWNER_HOP` is set, so a run never takes a line meant for the person.
- **Output.** The command's stdout and stderr go to `<data>/owners/<room>.log`, the last run only. brain reads nothing from them.
- **Transcripts.** A run's own session transcript is read as any of the person's sessions is: it is their work, done for them.

## Hops

Two owners can answer into each other's rooms and wake each other with no end. `room::post`, which the MCP tool and `brain room post` both go through, writes `hop: 1` into the front matter of any post made while `BRAIN_OWNER_HOP` is set, and the copies it makes carry it too. A post with a hop starts no run. So a person's post can start an owner, and the owner's answer can wake a live session by push, but it cannot start a second owner. The hop stops accidental loops; a run allowed a shell could unset it or write a post file directly, and the caps are what hold then.

My call: one hop. Assignment that flows down (a domain owner asking a folder owner) needs a second; it waits until the ladder is measured, and is one number when it comes.

## Posts that never start a run

- The owner's own posts.
- Posts with a hop.
- Slips (`slip_of`): the ask they point at is the post that starts.
- Posts from another machine, once rooms sync (planned, `docs/planned.md`: sync between devices and colleagues), whether the person's own device or a colleague's. A synced room starts nothing until a spec for that says otherwise.

A copy (`copy_of`) is a post in the owned room like any other: when someone addresses the owner from another room, the copy is what starts it.

## Addressing an owner from another room

`room::post` copies a post "For NAME" to the room NAME read most recently and refuses it when NAME reads other rooms and has read nothing for 2 hours (`room.rs:112-147`). It skips a name with no reads at all, which a new owner is. For a name that is an owner's `as` (compared after `asks::name`), both change: the copy goes to the owner's room, and the post is never refused. That copy, at hop 0, starts the owner.

## The ICM ladder

- **Rooms per owned folder and per domain.** An owned folder is a folder with a contract (in brain's own repo, `crates/<crate>/` with `CONTEXT.md` once PR 123 merges). Its room is named from its path: the folder's last part, lower-cased, cut to the room-name rule (`^[a-z0-9][a-z0-9-]{0,39}$`), and refused when two folders would share a name. A domain is a folder of owned folders and gets a room the same way.
- **Files get no room.** A file seat is dispatched by its folder's owner as a subagent, and its result comes back as the subagent's reply. Rooms per file would number in the hundreds in brain alone, and each room is a place two owners can loop. Work that crosses files inside a folder is the folder owner's to split, so the folder is the smallest unit a post needs to reach.
- **Seats.** File: a small model, folder: a middle one, domain: the strongest, for example haiku, sonnet and opus. The seat is the model in the owner's `start`. Whether a small file seat holds up is an open measurement; nothing here depends on it.
- **Reading owners from contracts (designed, its own plan).** A reader takes a repo the person points brain at, finds each `CONTEXT.md` that names a seat, and declares its owner through the same path, window included. A contract's owner replaces a tool-declared one for the same room, so one rule says who owns a room. It ships only once a contract format with a seat field exists and a seat is measured.

## Linux and Windows (their own plans)

brain opens no window off macOS, and the detached run, the process-group stop and the service differ too. In this slice `room_own` refuses there, and the tests that start runs are `cfg(target_os = "macos")`; the refusal is tested on every platform.

## What changes

- `room.rs`: an unseen check that marks nothing; `post` writes the hop and sends an owner's copy to its room without refusing it.
- `mcp.rs`: `room_own`; the module doc's tool list and the tools/list test.
- New `owners.rs`: the store, the check, the locks, `owner-run`, the record.
- `daemon.rs`: the owners thread fed by room events, the 10-minute backstop beside the slips tick, the window for a new declaration and the stored yes.
- `crates/brain-platform/src/service.rs`: `AbandonProcessGroup` in the launch agent.
- `hook.rs`: session start prints and marks nothing in an owner run.
- The activity database: a runs table.
- `due`: a room whose last run did not end done.
- `docs/rooms.md`, `docs/commands.md` (`brain owners`, `brain owner-run`), and the README naming owners as planned until the release that carries them (Vision 8).

## Proof

**Integration tests** (`crates/brain/tests/it/owners.rs`, registered in `main.rs`), scratch home, the window replaced by `BRAIN_TEST_DIALOG`, the time limit and backstop shortened by `BRAIN_TEST_*_MS` overrides as `room_watch` tests do, and a stub command (a script that records its arguments, folder and environment, and can sleep, fail, read or post):

- A post in an owned room with no holder starts the command once, in the folder, with the prompt filled, `BRAIN_OWNER_HOP=1` set, and no post text on the command line.
- A declaration not yet said yes to starts nothing; a no removes it; a declaration from an owner run is refused; an owner whose `owners.json` entry changed after the yes starts nothing until a new yes; `room_own` refuses with the daemon not running, and off macOS.
- A second owner under a name another owner has is refused.
- A post while a live listener holds the room for the owner's name starts nothing.
- A post not yet readable starts nothing until it reads.
- A run that cannot take its checkout ends without a record, and the run holding it starts it when it ends.
- A post while a run is alive starts nothing; when the run ends with the post unseen, the next run starts with no wait.
- The owner's own post, a slip and a post with a hop start nothing; a copy addressed to the owner starts it.
- A run's post, through the MCP tool and through `brain room post`, carries the hop and starts no other owner.
- A run past the time limit is stopped and recorded as timed out; a failed run, or one that left its posts unseen, is not started again until a newer post lands.
- A third run waits for a slot and starts when one ends; a run over the day's limit starts nothing and is recorded once.
- Two owners in one git checkout never run at once.
- A run survives a daemon restart, and the new daemon starts nothing beside it (the daemon run as a plain child; launchd is checked by hand, below).
- A post "For <owner>" in another room is not refused, with the owner never having read or stale, and its copy in the owner's room starts it.
- The session-start hook in an owner run prints nothing and marks nothing.
- `room_own` writes, replaces and removes; two declarations sent together both land.

**End to end** (`scripts/owner-start.py`), on the Mac, reported in the PR, with the scratch rules of `push-wake.py` (own `BRAIN_HOME` and `HOME`, branch build only, never the live daemon or data folder): a scratch owner declared with the default start line at `--model haiku`, the only other flags being those that point the session at the scratch brain. A post starts it, it reads the post with `room_new` and posts an answer, it ends. Bars: the run starts within 2 s of the post, the answer is in the room with its hop, the run is recorded as done, no claude process is left after it ends, and a second post during the run is handled by the next run.

**By hand on the Mac, before the release** (a scratch brain cannot use the launch agent's label): with the installed daemon on the branch build and a scratch owner, a `brain update` during a run leaves the run to finish and record itself, and the updated plist carries `AbandonProcessGroup`.

## What is left to the builder

- The exact tool description, window text and replies of `room_own`, within the lines above.
- How the owners thread is fed from the loop.
- The `brain owners` output.

## Open questions

Open question: what may an unattended owner run do beyond reading and posting in its room? brain allows only its two room tools; the owned folder's settings decide the rest. My recommendation: edit and commit on a branch, never push or merge, set in the owned folder's `.claude/settings.json` by whoever declares the owner; brain checks nothing.

Open question: are 2 at once, 20 runs a day per room and 60 a day on the machine the right caps for what an owner run costs? They are my call from how many idle sessions a laptop holds, not from a measurement.

Open question: should this ship for everyone in brain, or first only for its maintainer until the end-to-end run has a week of records?
