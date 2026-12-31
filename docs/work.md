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

## Times

Times are `"YYYY-MM-DD HH:MM"` in this computer's time zone, or RFC 3339 with an offset. A due date
or target date may be past. A follow-up time may not.

## Blocking

`block` takes `--class` and `--by`. For `owner_decision`, `external_wait` and `dependency`, `--by`
is the node that is waited on, and finishing that node sets yours going again. For
`missing_ruling`, `tooling_ci` and `tooling_access` it is a reason. `--follow-up` and
`--follow-up-room` hold one room post, by `brain work`, that asks again. If it cannot be held the
node is still blocked, and `open` and `show` say `follow-up not scheduled`. `unblock` and `drop`
take the post back.

A `blocked` node is unblocked before `done`. `done` is refused while an open node leads into the
node: finish or drop each of those, `unblock` a blocker's edge, or undo the change that added the
edge.

## Answers

`await <node> --room <room> --author <name>` prints the line that answers the node:
`answered work:<id>`. Only a post by that author in that room, made after `await`, with a line
beginning with it, closes the node. A wrong room or author is taken back by undoing the `await`, or
after a later change by `release` then `lock` (a locked node, which takes `--waits-for` again) or
`block` then `unblock` (an active one), and then `await` again.

## Ringing

`ring --to <person> --question "<words>" --waits "<what cannot go on>" --as <your name>` asks a
question that stays open until it is answered. It makes one locked node owned by that person and
posts the question in the room `rings`. The same ask under the same name from the same session, while it is open, gives
the same node and posts nothing again, or posts it if the first post failed. Without `--as` the
answer is in `rings` only.

`answer <node> "<words>" --as <person>` posts `answered work:<node>` in `rings`, and in the room the
asker reads. Answered means exactly that: a post in `rings`, at least a second after the ring, under
the name that was rung, also when the node has a new owner since, with a line beginning `answered work:<node>`. The daemon closes the node on it. A
post under any other name does not. Names are not proof of who typed.

A post for your own name is copied to no room, so look in `rings` or `open --owner <you>`. A session
cannot post under this computer's owner name, and the `ring` tool never rings or answers under it:
answer from a terminal. `drop` ends a ring unanswered. A ring is open
only while it waits in `rings`: `release`, `block` once started, or `await` on another room ends that.
The `ring` tool does the same two things.

## Who closed it

No command proves who you are, so nothing says a node was closed by you: it was an agent session, a
terminal, a post under a name, or an agent with no session. A decision an agent closed reads "closed
by an agent, not answered by you", and so does each open node it released. A closed node is never
consent.

## Undo

An agent undoes only its own session's changes, and one with no session undoes none. An undo is not
itself undone. Once a blocker has been written again (`await`, `lock`, `link`) the `block` can no
longer be undone, and `unblock` is the way out.
