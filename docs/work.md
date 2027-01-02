# Work

`brain work` keeps what is owed, who owns it, what it waits on and when it moved. It lives in
`brain.db` beside your notes. It is made by `brain index` or a daemon's start.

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

No node needs a due date or a target date. Give one only when it was set outside the graph, and
never make one up.

| Command | What it does |
| --- | --- |
| `add <title>` | a queued node; `--tier`, `--due`, `--owner`, `--target`, `--target-date`, `--done-check` |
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

## Listed names

With a [`rooms-guard.toml`](rooms.md), no change to a node may put a listed name on it, whether
its rooms are guarded or not: the title, owner, target, done check, wait, blocker, room, author
and evidence are all checked. The refusal names the list, never the name. While a list cannot be
read, every change is refused. An owner, and what a node is blocked on, is one line.

Only a change is checked. A name listed after it was written stays on the node and in the log of
changes, which is never cleared. A name that is misspelled or split over two fields is not caught,
and neither is a program that writes the database itself.

A follow-up post is checked when it is held and again when it is due, in whatever room it goes. It
is not posted while a name in it is listed.

## Times

Times are `"YYYY-MM-DD HH:MM"` in this computer's time zone, or RFC 3339 with an offset. A due date
or target date may be past. A follow-up time may not.

## Blocking

`block` takes `--class` and `--by`. For `owner_decision`, `external_wait` and `dependency`, `--by`
is the node that is waited on, and finishing that node sets yours going again. For
`missing_ruling`, `tooling_ci` and `tooling_access` it is a reason. `--follow-up` and
`--follow-up-room` hold one room post, by `brain work`, that asks again. If it cannot be held the
node is still blocked, and `open` and `show` say `follow-up not scheduled`. `unblock` and `drop`
take the post back, and so does `brain room cancel <id>`. A post that no blocked node waits for is
not posted, and `brain room scheduled` says so.

An `undo` that blocks a node again holds its post again, in the room it was blocked with. It says so
when it cannot: the time to ask is past, the node was blocked in another vault, or no room was kept.
When `open` says the follow-up is not scheduled, `unblock` and `block` again to be asked.

When the blocking node is finished, by `done` or by an answer, the owner of yours gets one post in
the follow-up room: `For sam: work:<yours> is free because work:<the blocker> is done.` The follow-up
is taken back. When the blocker is dropped, the owner gets one post that says so, and yours stays
blocked with its follow-up. These posts ask nothing, so they are never listed as unanswered.

The daemon makes these posts, within about 30 seconds. With none running, each is kept and posted
when one next starts. One that cannot be posted, such as in a room that cannot be written, is said
once in the daemon's log and tried again at each look. So is one that holds a listed name. A post
that is no longer true when the daemon looks, because of an `undo` or because your node has moved
on, is not made. A post waits for the vault its room is in, as a held post does. A node blocked
before rooms were kept has none to post in, and the log says so once.

A `blocked` node is unblocked before `done`. `done` is refused while an open node leads into the
node: finish or drop each of those, `unblock` a blocker's edge, or undo the change that added the
edge.

## Answers

`await <node> --room <room> --author <name>` prints the line that answers the node:
`answered work:<id>`. Only a post by that author in that room, made after `await`, with a line
beginning with it, closes the node. A wrong room or author is taken back by undoing the `await`, or
after a later change by `release` then `lock` (a locked node, which takes `--waits-for` again) or
`block` then `unblock` (an active one), and then `await` again.

## Who closed it

No command proves who you are, so nothing says a node was closed by you: it was an agent session, a
terminal, a post under a name, or an agent with no session. A decision an agent closed reads "closed
by an agent, not answered by you", and so does each open node it released. A closed node is never
consent.

## Undo

An agent undoes only its own session's changes, and one with no session undoes none. An undo is not
itself undone. Once a blocker has been written again (`await`, `lock`, `link`) the `block` can no
longer be undone, and `unblock` is the way out.
