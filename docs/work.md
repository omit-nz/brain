# Work

From v0.14.0 `brain work` keeps what is owed, who owns it, what it waits on and when it
moved. It lives in `work.db` in brain's data folder, made by `brain index` or a daemon's start. An
earlier release never opens that file, so going back to one leaves the work as it is. A later change
to the graph moves the file on, and a brain from before that change cannot open it: it says the file
is newer than it knows, and to update brain. The daemon copies it each day into `work-copies` and keeps
the newest seven, so a copy made before such a change still opens in the older brain until seven newer
ones have replaced it. A lost or unreadable one comes back from the newest copy that reads. After an
update, restart the daemon: until then there is no `work.db`, and `brain work` fails and says so.

```
brain work add "print the menu" --owner sam --target "the bakery menu" \
    --done-check "the menu is printed"
brain work lock <node> --version 0 --waits-for "the printer to send a proof"
brain work open --owner sam
brain work show <node>
```

A node goes `queued`, `locked` (claimed: it needs an owner, a target and a done check, and says
what it waits for), `active`, then `done` or `dropped`. `blocked` is an active node that waits.
`start` takes a queued node through `locked` with nothing to wait for. Leaving `locked` clears the
wait, and `undo` brings it back.

No node needs a due date or a target date. Give one only when it was set outside the graph, and never make one up.

| Command | What it does |
| --- | --- |
| `add <title>` | a queued node; `--tier`, `--due`, `--owner`, `--target`, `--target-date`, `--done-check` |
| `refresh <node>` | update a queued node with one or more of `--title`, `--owner`, `--done-check` and `--due` |
| `lock`, `release` | claim a queued node with `--waits-for "<words>"`, or give it back |
| `start` | set a node going; refused behind an open blocker |
| `block`, `unblock` | stop an active node on a blocker, with a time to ask again |
| `await` | let an answer posted in a room close the node |
| `done`, `drop` | close it, or give it up |
| `link --serves <node>`, `--blocks <node>` | join two open nodes |
| `open --owner <name>`, `--all` | what is neither done nor dropped, oldest moved first |
| `show <node>` | one node, its edges, what it is part of and who closed it |
| `undo <batch>` | take one change back |

Every command that changes a node takes `--version <n>`, the version you read from `open` or
`show`. If the node changed since, it is refused and shows the node as it is. Each change prints the
node, its new version and a batch id.

`brain work refresh --version 2 --due "2026-12-31 17:00" <node>` changes only the due date.
The node keeps its id, edges, target date and any other fields you leave out. For parked work,
`--done-check ""` clears the check. Give it a new check before claiming it. A due date can be changed
but not cleared, so a parked node with one is still told of as its date nears and passes: `undo` the
change that set the date, or `drop` the node. `refresh` is not in a release yet.

## Times

Times are `"YYYY-MM-DD HH:MM"` in this computer's time zone, or RFC 3339 with an offset. A due date
or target date may be past. A follow-up time may not.

## Blocking

`block` takes `--class` and `--by`. For `owner_decision`, `external_wait` and `dependency`, `--by`
is the node that is waited on, and finishing that node sets yours going again. For
`missing_ruling`, `tooling_ci` and `tooling_access` it is a reason. `--follow-up` and
`--follow-up-room` hold one room post, by `brain work`, that asks again. If it cannot be held the
node is still blocked, and `open` and `show` say `follow-up not scheduled`. `unblock` and `drop`
take the post back. It opens "For" and the owner, so a copy also goes to the room that owner reads.
An `undo` that blocks a node again holds its post again, unless the time to ask is past, which it
says. When `open` says it is not scheduled, `unblock` and `block` again to be asked.

When the blocking node is finished, by `done` or by an answer, the owner of yours gets one post in
the follow-up room: `For sam: work:<yours> is free because work:<the blocker> is done.` The follow-up
is taken back. When the blocker is dropped, or its target date or due date passes while yours is
still blocked on it, the owner gets one post that says so, and yours stays blocked with its
follow-up. A date already past when you blocked is not told. If both dates pass between two looks,
that is one post.

The daemon makes these posts, within about 30 seconds. With none running, each is kept and posted
when one next starts. One that cannot be posted, such as in a room that cannot be written, is said
once in the daemon's log and tried again at each look. A post that is no longer true when the daemon
looks, because of an `undo` or because your node has moved on, is not made. A post waits for the
vault its room is in, as a held post does.

`brain room scheduled` lists the held posts and why any is not posted, and `brain room cancel <id>`
takes one back. Held posts are files in `room-scheduled` in the data folder. A release that does
not know them leaves them there, and the next daemon that does posts the ones past due, marked late.

A `blocked` node is unblocked before `done`. `done` is refused while an open node leads into the
node: finish or drop each of those, `unblock` a blocker's edge, or undo the change that added the
edge.

## What is late

Name one room in `work.toml`, beside `config.toml` in brain's config folder, and brain says there what is
late, and what is due within a day:

```toml
late_room = "late"
```

Only that file names it: no command, post, node or tool does. With no file, nothing is posted.

A node that is neither done nor dropped is told of once for each date it passes, its target date or
its due date: `work:<id> (owner sam) is past its target date, 2026-11-30 08:00 +13:00.` The post holds
no title and no other words of the node.

Within 24 hours before that date, the same node is told of once for it:
`work:<id> (owner sam) reaches its target date, 2026-11-30 08:00 +13:00.` It names the due date the
same way, and is still told of as late once the date passes. A date already past gets the late line
alone, and a notice that could not be posted before its date passed is dropped for the late one. This
notice is not in a release yet.

A date you move is told of again for the new one. What was told is kept by node and date, not by
owner: a node given to another owner after the notice ahead is not told of ahead again, so the new
owner hears of it once it is late, and a date moved back to one already told of is not told of again.

All that one look finds, late or due, is one post that lists it, as is what is so already when you
first name the room. The notice ahead is told once, and the late line once, or twice with owners'
rooms (below): naming another room does not tell either again.

To have the owner told first, name the shape of owners' rooms too:

```toml
late_room = "late"
late_owner_room = "lane-{owner}"
```

`{owner}` is the node's owner in lowercase, with dashes for spaces. A node past a date is then told
of in that room, and in `late_room` only if it is still past that date an hour later. The notice
ahead of a date is told once, in the owner's room: a node still open before its date is not told of
again in `late_room`, which gets the notice only if it could not be posted to the owner within the
hour. An owner with no such room, or a node with no owner, is told of in `late_room` at once, as is
one whose room is a link or has a listed name. brain does not make the room. A post still owed to an
owner's room moves to `late_room` when that is no longer the room of its nodes' owner. It moves
whole: one post for two nodes, of which one is given to another owner, takes both to `late_room` at
once.

The daemon posts within about 30 seconds, and what it could not post it says once in its log and
tries again. A file it cannot use is said there too, and nothing is posted. A node whose owner is a
name on your lists is left out.

A `work.db` that comes back from a copy in `work-copies` does not know what was posted since that
copy, by a wake or about a node late or due, so some of it can be posted a second time.

Telling of a date ahead adds a table to `work.db`. Once a brain that does it has run, brain 0.14.x
refuses that file: it says it is newer than it knows, and `brain work` does not work there.

The update leaves the graph as it was just before in `work.db.v6`, beside `work.db` in brain's data
folder. The next time brain starts its daemon or indexes your notes, it deletes that file. To go back:

1. First copy `work.db.v6` out of brain's data folder, if it is there, to a place of your own.
2. Stop the daemon (`brain stop` on macOS, elsewhere end `brain daemon`) and install brain 0.14.x.
   Stop it again if the install started it.
3. In brain's data folder, move `work.db`, with its `-wal` and `-shm` neighbours, somewhere else.
4. Move out of `work-copies` every copy made since the update. A copy is named `<number>.<day>.db`:
   take out those dated the day of the update or later. brain reads the highest number left, and one
   made since the update stops it rather than being passed over.
5. Copy your `work.db.v6` into brain's data folder as `work.db`, and keep the one you have. With no
   `work.db.v6`, skip this step.
6. Start the daemon.

With `work.db.v6`, what changed in the graph since the update is lost. Without it, the daemon says
which day's copy it restored, and what changed since that copy is lost. Seven newer copies replace
the older ones in `work-copies`, and with none left it starts an empty graph.

The daemon also updates brain to the newest release by itself, so it stays on 0.14.x only while no
newer release is offered to it.

## Answers

`await <node> --room <room> --author <name>` prints the line that answers the node:
`answered work:<id>`. Only a post by that author in that room, made after `await`, with a line
beginning with it, closes the node. A post your AI makes with `room_post` can close one too, under any
name it posts as (see [who closed it](#who-closed-it)). A wrong room or author is taken back by undoing the `await`, or
after a later change by `release` then `lock` (a locked node, which takes `--waits-for` again) or `block` then `unblock` (an active
one), and then `await` again.

## Client names

When `rooms-guard.toml` lists client names ([rooms](rooms.md)), no change may put one on a node,
whatever rooms it guards: in a title, owner, target, done check, wait, reason, room, author or
evidence.
The refusal does not say the name. A list brain cannot read refuses every change, and reading the
graph still works. A held post is checked again when it is due, and stays held if a name in it has
been listed since.

It knows only the names on your lists, as written there: not a nickname, a misspelling or a name
split over two fields. A name listed after a node was written stays on that node, which can still be
finished or dropped, and in the log of changes, which keeps each node as it was before and after every
change and is never cleared: taking the name off the node does not take it out of the log. A program that writes `work.db` itself is not checked.

Only a running daemon closes a node on its answer. It looks every 30 seconds, and at its start for
what was answered while none ran.

## Your AI

The read only `work` tool gives your AI what is open, or one node with its target, done check and what
it joins, each with what it waits for, so those words go to the model you connected. It changes
nothing. See
[what leaves](other-tools.md#what-leaves-and-who-can-reach-it).

## Who closed it

No command proves who you are, so nothing says a node was closed by you: it was an agent session, a
terminal, a post under a name, or an agent with no session. A decision an agent closed reads "closed
by an agent, not answered by you", and so does each open node it released. A closed node is never
consent.

Each post says how it was written, as `written_by` in its frontmatter: `agent` for one made over MCP
or by a command an agent ran, `terminal` for one typed at a terminal. A post that is not `terminal`, or
does not say, such as one from an earlier release, closes its node as an agent does. Only a decision
reads differently for that: any other node reads "closed by a post under the name" either way.

## Undo

An agent undoes only its own session's changes, and one with no session undoes none. An undo is not
itself undone, and undoing a `block`, `drop` or `release` does not bring back an `await` the change
removed: `await` again. Once a blocker has been written again (`await`, `lock`, `link`) the `block` can no
longer be undone, and `unblock` is the way out.
