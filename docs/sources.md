# Sources

Planned for the next release. What follows is what the next release does, and the build that has it is not out yet.

A source is a program you already have, or a short one anyone writes, that tells brain what a service says: how many errors a release threw last hour, how many people visited a site. brain runs it on a clock, keeps what it prints in its own store, and keeps all of it private. brain holds no accounts and makes no network call for a source: the program does, with its own credentials. brain ships the contract, a checker and two short examples, and no connectors.

## The record

A source prints one JSON object a line on standard output, and ends with one line holding the cursor. A record:

```json
{"id": "issue-4812", "rev": "2026-12-07T09:14:00Z", "at": "2026-12-07T09:14:00Z",
 "title": "TypeError in checkout", "gist": "Raised 212 times in the last hour on release 1.4.2.",
 "link": "https://errors.example.com/issues/4812",
 "about": [{"app": "shop"}, {"release": "shop@1.4.2"}],
 "measures": [{"name": "errors", "value": 212, "unit": "count", "window": "PT1H",
               "dims": {"app": "shop", "release": "shop@1.4.2"}}],
 "no_ai": false}
```

| Field | | |
|---|---|---|
| `id` | required | the record's id at the source, at most 200 characters, holding none of `& < > "` and no control character; with the source, its identity in brain |
| `rev` | required | an RFC 3339 time or a whole number, compared as such and of the same type for every revision of a record; a higher `rev` replaces the record |
| `at` | required, may be `null` | the source's own time for what the record says, as RFC 3339; `null` means unknown |
| `title` | optional | at most 120 characters |
| `gist` | optional | at most 60 words |
| `link` | optional | an `https` address back to the record at its source |
| `about` | optional | keys, at most 32 |
| `measures` | optional | numbers, below; a record with `at` null carries none |
| `no_ai` | optional | `true` keeps the record from every model |
| `gone` | optional | `true` says the source deleted the record |

A record is dated by `at`, never by when brain read it. A record that repeats the `rev` and content brain holds changes nothing, so reading the same lines twice, or in any order, leaves the same records. A higher `rev` replaces the title, gist, link, keys and `at`. A lower `rev`, or the held `rev` with other content, is refused: a source that changes a record says so with a higher `rev`. A run from a cursor does not list what did not change, so a record is gone only when the source says `gone`, with a higher `rev`; brain then clears its title, gist and link.

## Keys

`about` holds keys, each an object with one field. A key ties a record to something brain holds, and brain never ties by similarity.

- `company`: a domain, tied to the client whose domain it is.
- `note`: a note's id, the one brain shows as `<note id="...">`, tied to that note.
- `app`: a label, kept as said; records with the same label are tied.
- `release`: a release name, kept as said: the one the service gives, which an app that names releases `<app>@<version>` shows in that form, as the examples' fixtures do.
- `flag`: a flag key, kept as said.

Each key is at most 120 characters. A source cannot name a person. A key kind brain does not know means the source is newer than brain (see how a run ends).

## Measures

A measure is a number for one closed window:

- `name` and `unit`, each at most 64 characters;
- `value`, a number;
- `window`, an ISO 8601 duration that ends at the record's `at`, such as `PT1H`;
- `dims`, at most 16 string keys and values, each value at most 120 characters. What they say is held to the rule for identifiers and people below.

A point is identified by its source, name, dims, window end and window. The same point from a higher `rev` of its record replaces the value, and from the same or a lower one changes nothing. Points are kept when their record is revised.

The zero rule: a source reports a window once it has closed, and reports every closed window, zero included, for each set of dims it reports at all. A missing hour is a gap, never a zero, and an overlapping point of the same name, dims and window length is refused. Windows of different lengths are separate series. The two examples show it: an analytics service that leaves out an hour with no visits gets that hour back as a zero.

## The cursor

The last line is `{"cursor": "<position>"}`: a position at the source, such as a time, a sequence number or a page token, and never data. brain sets `BRAIN_SOURCE_CURSOR` to the cursor of the last run it took, and to nothing on the first run.

## How a run ends

- Exit code 0 and a cursor line: the run is taken, its valid records and its cursor.
- A line with a field this brain does not know, or a key kind it does not know: the source is newer than this brain. Nothing from the run is taken, the cursor stays, and brain says once that the source needs a brain update. Nothing is lost to an upgrade.
- A line with a bad value (a gist over 60 words, a link that is not `https`, an id, key, measure or dimension that looks like an email or a phone number, a `rev` lower than the held one, or the held `rev` with other content) is refused and counted. The rest of the run is taken.
- Any other end takes nothing and keeps the cursor: a crash, a run past 5 minutes, more than 64 MiB of output, no cursor line.

A source that has failed three runs in a row is named in the next session's brief and in `brain status`, with how it ended, until a run is taken. A run that prints more than 10,000 records is taken and said, so a source that floods is seen. brain never stores a source's standard error.

## No-ai and personal sources

A record with `no_ai` set to `true` reaches no model, and is not embedded.

A source that carries a client's personal information (their customers' names, emails, orders, messages) is declared personal when it is added or after. For a personal source brain keeps no title, gist or link, and keeps each record's id only as a hash made with a key held in brain's store. It keeps `rev`, `at`, the keys and the measures. What brain does not hold, no AI can be shown. Declaring a source personal clears what it already holds, at once (the daily copies of the store, up to seven, hold what it read until they age out); undoing that means removing the source and adding it again.

For every source, a record whose id, key, measure name or unit or dimension looks like an email address or a phone number is refused, and so is one whose title or gist does and brain would keep them, so a customer's identifier cannot enter as a label or an id (a hash is not a phone number, whether it is one run of hex digits with a letter among them, as a commit hash is, or five hex groups of 8, 4, 4, 4 and 12 a hyphen joins, as a UUID is; digits joined to any other word are judged, and 9 to 15 digits alone are a phone number, except in an id, which is held to the email rule alone since a numeric id is an ordinary one). A personal source's title and gist, and a gone record's, are dropped whatever they hold, and the counts are kept. Counts, zeros and ordinary labels are kept as the source sent them.

Someone who told brain not to record them is not recorded either: a record that names them in an id, key, measure or dimension is refused, and one that names them only in its title or gist is kept without its words, link included. Someone who told brain not to give their words to an AI is left out of what an AI is shown: an item that names them in its source, id, keys, title or gist is withheld whole, and a point that names them in its measure name, unit or dimensions is withheld alone.

The program is the first line of defence: the contract asks a source for counts and links, not people.

## What a source gets

The program is run without a shell, with:

- `HOME`, and a `PATH` of the system's folders, so it can read its own secret; on Windows also `SystemRoot` and `USERPROFILE`. Nothing else of brain's environment reaches it;
- `BRAIN_SOURCE_CURSOR`;
- nothing on standard input;
- an empty working folder that brain makes for the run and removes after it;
- a limit of 5 minutes.

A source runs every 15 minutes unless you say another interval, and never more often than every 5, on a thread of its own, so a slow or failing source adds no wait to a session, a hook or a save.

## Keys stay in the Keychain

A source reads its own token from the Keychain or a password manager (`security find-generic-password -s <service> -w` on a Mac), never from its command, because its environment holds nothing else. A command that holds what looks like a key is refused, and the window that asks you to add a source tells you to keep keys there. It is a check of common shapes of key, not of every opaque string, which is why the window shows the exact command you are saying yes to.

## Trying a source

`brain source check <command>` runs a command once, as brain would, and says what brain would take, refuse or hold back of it: one line for each record (its id, its time, how many keys and measures), a `line N:` for each refusal, the cursor and how the run ended. It shows the source's standard error as it runs and writes nothing, and it opens no store, so it does not show a record that the store would refuse for naming someone who said no to being recorded, or for a title or gist holding an email or a phone number. It exits 0 only for a run brain would take. Planned for the next release.

`brain index` also runs each due source once, when the daemon is not running.

## Adding and removing through your AI

Planned for the next release, these agent tools are how you add and remove a source, and no command is needed:

- `source_add` takes a name, the command, whether the source carries a client's personal information, and optionally how often it runs. A window then shows the name, how often it runs, that what it reads stays private, and each argument of the command quoted as it will run, and asks yes or no. A command with a control character in it is refused. The AI can ask and cannot say yes for you. The window is macOS only at first.
- `source_personal` declares an existing source personal, at once, with no window, since it only narrows what brain keeps.
- `source_remove` opens a window naming the source and how many records it read, and on yes brain stops running it and deletes what it read: its records, keys, measures and index rows (the daily copies of the store, up to seven, keep what it read until they age out). The words of a removed source leave brain's traces and the misses that quote them on the next routine pass.
- `measures` reads back what sources reported: the points of one measure, each with its source and window, newest first, matched and split by dims. Two sources that report one name are kept apart and never added together.

A store restored from one of its daily copies brings back every source it held then, one you have removed since too, and runs none of them. It serves none of their items either, not in `measures`, not tied to a note, not in a search, until you answer a new yes to adding that source, by its name or with its own command. Nothing it read is lost meanwhile: the items are served again on that yes.

## Examples

`examples/sources` holds two, in Python 3 with the standard library only, run as `python3 -I`:

- `errors.py` reads an error tracker with a Sentry-compatible API (GlitchTip serves it too): one record for each issue (it follows the tracker's pages, and ends the run rather than cut a window short), with its time, link, app and release and a gist of counts but no title, and one record for each closed hour and release the tracker returns in that run, with an `errors` count, zeros included (a record each, so a release name brain refuses, such as one of only digits, costs only its own hours).
- `analytics.py` reads Umami: one record for each closed hour with `sessions` and `pageviews` for each site, zeros included.

Both take `--base-url`, read the cursor from `BRAIN_SOURCE_CURSOR`, and read their token from the Keychain only. With `--replay <file>` they read a saved response and never call `security`; `test_examples.py` there runs both over hand-written fixtures through `brain source check`. They are examples to copy, not connectors brain maintains.
