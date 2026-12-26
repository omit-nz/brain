# Work

From the next release `brain work` keeps what is owed, who owns it, what it waits on and when it
moved. It lives in `work.db` in brain's data folder, made by `brain index` or a daemon's start. An
earlier release never opens that file, so going back to one leaves the work as it is. The daemon
copies it each day into `work-copies` and keeps the newest seven; a lost or unreadable one comes back
from the newest copy that reads. After an update, restart the daemon: until then there is no
`work.db`, and `brain work` fails and says so.

```
brain work add "print the menu" --owner sam --target "the bakery menu" \
    --target-date 2026-12-30T17:00:00+13:00 --done-check "the menu is printed"
brain work open --owner sam
brain work start <node> --version 0 --guess 2 --waits-on person:noor --kind printing
brain work show <node>
brain work guesses
```

A node goes `queued`, `locked` (claimed: it needs an owner, a target, a date, a done check and a
[guess](#guesses)), `active`, then `done` or `dropped`. `blocked` is an active node that waits.

| Command | What it does |
| --- | --- |
| `add <title>` | a queued node; `--tier`, `--due`, `--owner`, `--target`, `--target-date`, `--done-check`, `--guess`, `--waits-on`, `--kind`, none of them needed |
| `lock`, `release` | claim a queued node, or give it back; `lock` takes what `add` does from `--owner` on |
| `start` | set a node going, claiming it with the same flags if it is queued; refused behind an open blocker |
| `block`, `unblock` | stop an active node on a blocker, with a time to ask again |
| `await` | let an answer posted in a room close the node |
| `done`, `drop` | close it, or give it up |
| `link --serves <node>`, `--blocks <node>` | join two open nodes |
| `open --owner <name>`, `--all` | what is neither done nor dropped, oldest moved first |
| `show <node>` | one node, its edges, what it is part of and who closed it |
| `guesses` | finished work by kind: the guess against the real hours |
| `undo <batch>` | take one change back |

Every command that changes a node takes `--version <n>`, the version you read from `open` or
`show`. If the node changed since, it is refused and shows the node as it is. Each change prints the
node, its new version and a batch id.

## Times

Times are `"YYYY-MM-DD HH:MM"` in this computer's time zone, or RFC 3339 with an offset. A due date
or target date may be past. A follow-up time may not.

## Guesses

Claiming a node (`lock`, or `start`) or moving its target date needs a guess of the hours the work
takes: `--guess 1.5`. A node that holds one keeps it, so it is not given again.

When the target date is more than an hour further off than the guess, the node must also say what it
waits for, with who: `--waits-on person:noor`, `lane:<who>` for another agent session, `ci:<which>`
or `client:<who>`. The refusal says which part is missing. `--waits-on ""` takes it off. It is only
words on the node: `block` and `await` are what stop it and let it go on.

`add` asks for neither, whatever dates it is given: the guess belongs to whoever takes the work.
Nothing turns these rules off. A node claimed before there were guesses can still be read, finished,
blocked, given back, dropped and undone.

`--kind` says what kind of work it is, in a few words of your own. `guesses` prints a line for each
kind, spelled as it was given, over its finished nodes: the guess, the real hours from the first
start to done, real divided by guess, and how much of the real hours was spent blocked, by blocker
class. A node with no guess, or closed without being started, is counted as finished and left out of
the hours. All of it is read from the moves the graph already keeps, so an undone move counts for
nothing.

## Blocking

`block` takes `--class` and `--by`. For `owner_decision`, `external_wait` and `dependency`, `--by`
is the node that is waited on, and finishing that node sets yours going again. For
`missing_ruling`, `tooling_ci` and `tooling_access` it is a reason. `--follow-up` and
`--follow-up-room` hold one room post, by `brain work`, that asks again. If it cannot be held the
node is still blocked, and `open` and `show` say `follow-up not scheduled`. `unblock` and `drop`
take the post back. It opens "For" and the owner, so a copy also goes to the room that owner reads.
When `open` says it is not scheduled, `unblock` and `block` again to be asked.

`brain room scheduled` lists the held posts and why any is not posted, and `brain room cancel <id>`
takes one back. Held posts are files in `room-scheduled` in the data folder. A release that does
not know them leaves them there, and the next daemon that does posts the ones past due, marked late.

A `blocked` node is unblocked before `done`. `done` is refused while an open node leads into the
node: finish or drop each of those, `unblock` a blocker's edge, or undo the change that added the
edge.

## Answers

`await <node> --room <room> --author <name>` prints the line that answers the node:
`answered work:<id>`. Only a post by that author in that room, made after `await`, with a line
beginning with it, closes the node. A wrong room or author is taken back by undoing the `await`, or
after a later change by `release` then `lock` (a locked node) or `block` then `unblock` (an active
one), and then `await` again.

## Client names

When `rooms-guard.toml` lists client names ([rooms](rooms.md)), no change may put one on a node,
whatever rooms it guards: in a title, owner, target, done check, wait, kind, reason, room, author or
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

The read only `work` tool gives your AI what is open, or one node with its target, done check,
guess, wait, kind and what it joins, so those words go to the model you connected. It changes nothing.
See
[what leaves](other-tools.md#what-leaves-and-who-can-reach-it).

## Who closed it

No command proves who you are, so nothing says a node was closed by you: it was an agent session, a
terminal, a post under a name, or an agent with no session. A decision an agent closed reads "closed
by an agent, not answered by you", and so does each open node it released. A closed node is never
consent.

## Undo

An agent undoes only its own session's changes, and one with no session undoes none. An undo is not
itself undone, and undoing a `block`, `drop` or `release` does not bring back an `await` the change
removed: `await` again. Once a blocker has been written again (`await`, `lock`, `link`) the `block` can no
longer be undone, and `unblock` is the way out.
