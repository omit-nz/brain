# Work

From the next release `brain work` keeps what is owed, who owns it, what it waits on and when it
moved. It lives in `work.db` in brain's data folder, made by `brain index` or a daemon's start. An
earlier release never opens that file, so going back to one leaves the work as it is.

```
brain work add "print the menu" --owner sam --target "the bakery menu" \
    --target-date 2026-12-30T17:00:00+13:00 --done-check "the menu is printed"
brain work open --owner sam
brain work show <node>
```

A node goes `queued`, `locked` (claimed: it needs an owner, a target, a date and a done check),
`active`, then `done` or `dropped`. `blocked` is an active node that waits.

| Command | What it does |
| --- | --- |
| `add <title>` | a queued node; `--tier`, `--due`, `--owner`, `--target`, `--target-date`, `--done-check` |
| `lock`, `release` | claim a queued node, or give it back |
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
take the post back. Held posts are files in `room-scheduled` in the data folder. A release that does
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

When `rooms-guard.toml` lists client names ([rooms](rooms.md)), no change that holds one is stored,
whatever rooms it guards: in a title, owner, target, done check, reason, room, author or evidence.
The refusal does not say the name. A list brain cannot read refuses every change, and reading the
graph still works. A held post is checked again when it is due, and stays held if a name in it has
been listed since.

It knows only the names on your lists, as written there: not a nickname, a misspelling or a name
split over two fields. A node written before its name was listed keeps it, and can then be changed
only by a change that takes the name out. A program that writes `work.db` itself is not checked.

## Who closed it

No command proves who you are, so nothing says a node was closed by you: it was an agent session, a
terminal, a post under a name, or an agent with no session. A decision an agent closed reads "closed
by an agent, not answered by you", and so does each open node it released. A closed node is never
consent.

## Undo

An agent undoes only its own session's changes, and one with no session undoes none. An undo is not
itself undone. Once a blocker has been written again (`await`, `lock`, `link`) the `block` can no
longer be undone, and `unblock` is the way out.
