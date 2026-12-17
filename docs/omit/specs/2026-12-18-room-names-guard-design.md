# Room names guard: a post that names a client never reaches a guarded room

Status: design approved, not built. 18 December 2026. Written against `origin/main` at `e37ace31`.

## Why

A room is read by whatever model the session in it runs on. Some rooms are read by a model that must not see a client's name, and brain copies posts between rooms on its own, so a person cannot hold that line by hand.

## Vision

Serves 6 (consent comes first): a client's name does not reach a room the person has closed to it. Serves 5 (local first): the check runs on this machine and no name leaves it. Serves 2: the lists are read only for a post into a guarded room. Serves 9: the rule is about rooms, whatever model reads them. Bends 3 (no commands) in setup only: the guard is a small file that the person or their agent writes once; after that nothing is asked of anyone.

## What it does

`rooms-guard.toml` in brain's config folder:

```toml
guarded = ["bot-inbox", "lane-bot*"]
names_lists = ["/path/to/clients/*/names.txt"]
```

- Both keys are needed and neither is empty.
- `guarded` is room names, each exact or ending in `*` for every room that starts so.
- `names_lists` is absolute paths. One whole part of a path may be `*`, and then every entry there that is not a plain file, a link included, must hold the file.
- A list is one name a line; blank lines are skipped.
- A name matches in any case, as a whole word, with spaces, underscores, dashes of any kind, control characters, full stops, slashes, plus signs and apostrophes inside it interchangeable and optional. A name that is two single letters needs one of these between them. Characters that do not show are dropped, and the text is matched both composed (NFC) and with look-alike forms of a letter made plain (NFKC). Each list is matched on its own.

A post into a guarded room is refused when its room, author, title, text, file name or any other word brain would write in it matches. The refusal reads `refused: names a client in <list>`, the entry as the guard file writes it, and never holds the name or a folder a `*` stands for. It holds for every writer of a post: `room_post`, `brain room post`, the copy made for an addressee, and the unread ask brain posts itself. A refused copy leaves the original posted and is named as not copied, with the refusal.

It fails closed. With a guarded room, a post into it is refused when there is no list, a path is relative, a list is missing, empty or unreadable, or a `*` matches no folder. A guard file that cannot be read or parsed refuses every post, since it cannot say which rooms it guards. With no guard file nothing changes. `brain status` names the guarded rooms, each list that cannot be used by its full path, and why a guard file cannot be used.

The file is its own, not a table in `config.toml`: a release already out drops keys it does not know when it saves the config, which would switch the guard off without a word. That release never writes this file. It also posts with no guard, so the guard holds only once every brain process on the machine is this one or later.

## Not a second vault

Running the guarded model under its own vault would need no code. It is rejected because the guarded rooms are how the other sessions send to it and hear from it.

## Limits

- It checks what brain writes as a post. A program that writes files into the rooms folder itself, a later edit of a post, and `brain import` writing into the rooms folder, are not checked.
- It does not stop a session reading a room that is not guarded.
- A name not on a list, a nickname included, passes.
- A guarded room's name typed wrong guards nothing, and nothing says so.
- An unread ask refused for a name is tried again each time and only the daemon's log says why.
- A list written without a `*` is named in the refusal as written, so a path holding a client's name says it.

## Done means

1. Each rule above has a test with made-up names that fails without it.
2. The matcher agrees with the omit plugin's client check on a fixture of made-up names.
3. `docs/rooms.md` describes the guard as from the next release.
