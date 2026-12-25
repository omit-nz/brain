# Work

`brain work` keeps what is owed, who owns it, what it waits on and when it moved. It lives in
`brain.db` beside your notes. It is made by `brain index` or a daemon's start.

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
| `add <title>` | a queued node; `--tier`, `--due`, `--owner`, `--target`, `--target-date`, `--done-check`, `--closes-on` |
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
take the post back.

A `blocked` node is unblocked before `done`. `done` is refused while an open node leads into the
node: finish or drop each of those, `unblock` a blocker's edge, or undo the change that added the
edge.

## Answers

`await <node> --room <room> --author <name>` prints the line that answers the node:
`answered work:<id>`. Only a post by that author in that room, made after `await`, with a line
beginning with it, closes the node. A wrong room or author is taken back by undoing the `await`, or
after a later change by `release` then `lock` (a locked node) or `block` then `unblock` (an active
one), and then `await` again.

## Closed by asking a program

Some work is done when something outside brain says so. Say it when you add the node, as a kind and
a reference:

```
brain work add "the flour arrives" --closes-on shop:17 --owner sam --target "the flour order" \
    --target-date 2026-12-30T17:00:00+13:00 --done-check "the shop says it was signed for"
```

Only brain closes that node, by asking a program you chose about `17`. `done`, with or without
`--evidence`, and `await` are refused on it, and so is an undo that would leave it done. `drop` still
gives it up. The kind and the reference cannot be changed or taken off later. One open node at a
time holds a reference: adding it again is refused and names the node that has it, so a program that
adds nodes can run again.

The daemon asks while the node is `locked` or `active`, about every 5 minutes. `open` and `show` say
how it went:

- `not asked yet`, or `not asked while queued` (or `blocked`);
- `said not yet`, with when;
- `could not tell`, with why and when: no program, a failure, a time out, an answer brain could not
  read. It closes nothing, and brain asks again;
- `it is settled, but` with what still holds the node open, such as an open node that leads into it.

A program that says the thing will never happen drops the node, with what it read. A node blocked on
it then shows its blocker as dropped, and its follow-up still asks.

### Naming the program

Put `work-programs.toml` beside `config.toml`, with a full path for each kind:

```
shop = '/Users/sam/bin/brain-shop'
```

Only this file names a program. brain reads it before each round and never writes it, and no node,
post, tool or `brain` command can name or change one. The program runs as you, with what you can
read and reach. Anything that can edit your files can edit this one, an AI session you let write
there too. A session can choose the reference, so name only a program that is safe to run with any.

### Writing a program

brain runs it like this, for any system you want to ask:

- **Arguments:** one, the reference, exactly as it was given. No shell reads it. It is one line, is
  not empty and does not start with `-`. Treat it as untrusted.
- **Around it:** no input; the daemon's environment, which may have a short `PATH`; no promise about
  the current folder. A script needs its `#!` line. On Windows it is an `.exe`, not a `.bat` or
  `.cmd`, which need a shell.
- **Time:** 30 seconds. Then it is killed. On macOS and Linux what it started is killed too, also
  when it ends by itself. Programs run one at a time.
- **Output:** one line of UTF-8 text on standard output, at most 4096 bytes. Standard error is
  dropped.

| Line | Meaning |
| --- | --- |
| `done: <what you read>` | it happened; the node is closed with that as its evidence |
| `not yet` | it has not; words after a colon are allowed and not kept |
| `never: <what you read>` | it never will; the node is dropped with that as its evidence |

- **Exit code:** 0 with one of those lines. Any other code means it could not tell, whatever it
  printed.

Anything else is "could not tell" too, a `done` or a `never` without what was read included. When
you cannot reach what you ask, exit with an error: never say `not yet` for something you did not
read. What you read is kept with the node and shown to sessions, so leave secrets out of it. The
program may be asked the same thing many times, and it should only read.

## Who closed it

No command proves who you are, so nothing says a node was closed by you: it was an agent session, a
terminal, a post under a name, a program brain asked, or an agent with no session. `--evidence` on
a node closed by hand is a label its closer typed, not a proof. A decision an agent closed reads "closed
by an agent, not answered by you", and so does each open node it released. A closed node is never
consent.

## Undo

An agent undoes only its own session's changes, and one with no session undoes none. You can undo a
close brain made after asking a program, and brain then asks again. An undo is not
itself undone. Once a blocker has been written again (`await`, `lock`, `link`) the `block` can no
longer be undone, and `unblock` is the way out.
