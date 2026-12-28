# One name guard: any script asks brain whether a text names a client

Status: step one built in pull requests, not released. 23 December 2026. Written against brain `origin/main` (`d836533af`). The memory of names seen, the window, `brain names status` and `brain names accept` are built in pull requests too.

## What stays out of this repo

This repo holds the general system only. Client names, the lists that hold them, their paths and what a person's own scripts guard stay on that person's machine. Code, tests, fixtures, docs, defaults, commit messages and PR text use made-up names.

## Container check

- **A second vault or an OS boundary.** Ruled out. The risk is text leaving for a room, a public repo or another vendor's model, and those doors stay open.
- **A matcher in each script.** Ruled out: matchers fold text differently, so one list still gives several answers, and each new door starts from nothing.
- **No memory, only a smallest count per source.** It would catch a list that shrinks with almost no code. Ruled out: it misses one name swapped for another, and it cannot cover records, where a client removed and another added keeps the count.

So one matcher lives in brain, which already holds the room guard and runs where the names are.

## Why

brain stops a room post that names a listed client. Anything else a person runs that must stop a name (a commit hook, a bridge to another model, a build step) has to write its own matching, and matchers disagree on case, separators, Unicode forms, line breaks, word edges and what an empty list means. A name one refuses, another passes.

## Vision

Serves 6: a client's name does not pass a door the person closed to it. Serves 5: the check runs on this machine and no name leaves it. Serves 9: plain code, no model decides. Serves 1: it reads the files the person has, where they are. Bends 3 in two places: the person or their agent writes one small file in setup, and where there is no window yet (`dialog::can_ask`), the person answers a removed name by deleting a file the docs name. On macOS the daemon asks the one later question in a yes/no window. Principle 2 holds: lists are read only when a guard asks.

## Reuse

`room_guard.rs` (list paths, `*`, patterns, fail closed), moved into a library crate so any door brain adds calls the same matcher; `UNSEEN`; `brain_hours::Directory`; `db::open_read_only` with the made marker and migration checks of `open_made`; `fs::write_atomic` and `fs::Lock`; the request file pattern of `share`; `brain-platform/src/dialog.rs`; the exit codes of `brain people`; `regex`, `unicode-normalization`, `sha2` and `hmac`, all in the lockfile.

## Where names come from

The people graph is the source of who counts as a client. It is not all there yet, so list files feed the guard until it is.

- **Records:** what brain knows. Today that is the hours client directory (names, web domains, contacts, projects). A client mark on a person or company note joins it once the people and CRM work land. Each is a record source, and no caller changes when one is added.
- **List files:** plain text, one name a line, wherever the person keeps them.

## Sources

`names.toml` in brain's config folder, which is on the person's machine and in no repo:

```toml
except = ["Example Works"]

[[source]]
records = true

[[source]]
files = "/path/to/checkout/clients/*/names.txt"

[[source]]
git = "/path/to/checkout"
ref = "origin/main"
files = "clients/*/names.txt"
```

brain ships no default source and no default name.

- The entries are the union of every source.
- `records`: for active and past clients: the name, with and without a trailing legal word (with the signs or bracketed part after it, and an `and` before it) (the closed list `LEGAL` in `brain-names`, `src/records.rs`; the shorter form counts only with three or more letters or digits and is never an ordinary word such as `the`, and is taken from the name as the matcher reads it as well, with trade mark signs that end a word out, and signs that do not show out, save a zero width space read as a space); each domain, and its bare host where it is stored with a scheme, `www.`, `@` or a port, unless a path, query or fragment follows the host, or the host is free mail (or under one) or an address of numbers (`brain names check` and `brain status` count the domains that give no host, or have more after a host that no record gives alone); from each contact, every mail address in it, found by one pattern, and its domain unless free mail (the closed list `FREE_MAIL` beside it); a contact's name, only where the whole contact is `Name <address>` and the name is words alone, with no quotes, brackets, digits or other signs; each project name. A contact is stored as free text, and a name read out of free text was listed wrong or missed in new ways at each reading, so any other form gives no name: `brain names check` and `brain status` (under a room guard) say how many contacts gave none, as a count only, and the record is mended by hand. A name of under three letters or digits (two past the Latin alphabets) is not listed, and an address needs a dot in its domain. `except` clears a contact that is an ordinary word.
- `except` removes entries that came from records only, never a line a person wrote. It matches a whole entry by the folding rule. Records left with no entry after it are an empty source.
- `files`: paths, absolute in a `files` source and relative to the repo root in a `git` source, at most one `*` part, which is a whole part and not the last. A second `*`, a partial one or a trailing one is a config error. Every folder under the `*` must hold the file, so a new client is covered as soon as their file exists. A symlink or submodule there is an error, not skipped, and so is a matched entry at a git ref that is not a plain file, with or without a `*`. An unknown key in `names.toml` is an error. Every file matched must give a usable entry.
- `git`: the same files at a ref, so a stale checkout still knows a client added upstream since its last fetch. `--ref <id>` adds the files at one more commit for one call, for a check of a branch that adds a client: from every `git` source whose repo has that commit, and exit 3 when none has it. It is a full commit id: anything but 40 or 64 hex digits is exit 2, and the id of a tag, tree or blob is exit 3. It takes no name, since a branch name or `HEAD` could name something else in the folder a source gives. The configured `ref` is refused when it starts with `-`, and each rev is resolved to a commit with `git rev-parse --verify --end-of-options <rev>^{commit}` before use. Every git call clears the variables `git rev-parse --local-env-vars` names and `GIT_NAMESPACE`, which a hook inherits, and sets `GIT_NO_LAZY_FETCH=1`. It clears every variable that starts with `GIT_TRACE` and sets `GIT_TRACE2`, `GIT_TRACE2_PERF` and `GIT_TRACE2_EVENT` to 0, which overrules a gitconfig that turns those on. It does not fetch. A repo lacks a commit only when git says nothing on stderr as it looks, so a loose object or folder it cannot read is exit 3. git says nothing of a pack or pack index it cannot open, so such a repo reads as lacking the commit. A repo that lost a commit's object looks like one that never fetched it. A ref that more than one thing goes by, or a short id that more than one commit goes by, is refused, replace refs are not followed, no repo above the configured folder is read, and a Git LFS pointer or a file that starts as transcrypt, Ansible Vault, age or PGP ciphertext does is an error in place of a list. A `names_lists` file in one of those forms is refused too.

## Rooms

`rooms-guard.toml` keeps its `rooms` and `names_lists`, and rooms check `names.toml` beside them. `names_lists` becomes optional once `names.toml` exists, so a name is kept in one place. A process from 0.13.x reads `names_lists` alone and requires it: without that key it refuses every post in every room, and with it, it does not see `names.toml` sources. So the key stays until no 0.13.x process runs.

A `names_lists` line keeps its 0.13.0 path rules and refuses at least what 0.13.0 refused: it is matched as 0.13.0 matched it as well as by the rule below, so its `#` lines and signs are not skipped there. With no `names.toml` and no memory file, rooms need no new file, and a few posts that pass today are refused.

Two things in the 18 December room guard spec are replaced: its matching rule, and `brain status` naming a list by its full path (the test that asserts the expanded path flips). Its requirement that another tool's check agree with a shared fixture is dropped: that tool calls `brain names` instead. A refusal names the list or source as the config writes it.

## One folding rule

- Characters that do not show are dropped. Matching is in any case, in one form: look-alikes made plain, and a sign that would turn into letters, digits or marks, such as a trade mark, kept as a sign. A mark on no letter is dropped. Stroke letters, ligatures and sharp s (ø ł đ ð æ œ þ ħ ŧ ı ß) are read as plain letters, by the one table the people names use. In the text checked, valid UTF-8 stays as it is and each byte that is not part of it is read as Latin-1, byte by byte, never the whole input. List files must be UTF-8.
- Text is read two ways and no more: as written, and with escapes written out once: `\uXXXX` (surrogate pairs joined), `\u{...}` and `\UXXXXXXXX` as code points; `\xNN` and octal as bytes, decoded by the rule above; numeric HTML entities, decimal and hex; `&shy;`, `&zwnj;`, `&zwj;`, `&nbsp;`, `&amp;`, `&apos;`; `\n`, `\r`, `\t` and `\0`; `%XX` bytes; and `\/`. Two backslashes are not read as one. The second reading has no NUL bytes, written or escaped, and starts after a UTF-16 byte order mark, which reads UTF-16 letters.
- A text over 8 MiB is not read, and the guard refuses it.
- Known limits, since the guard stops accidents and not hiding: a name encoded twice; an escaped accent in a path with doubled backslashes right after a folder starting t, n or r; and at whole words, a name right after a written NUL.
- A list line is split into parts where the room guard splits one today. Two entries are the same name, for `except` and `--allow`, when their parts are equal after folding case, composition and compatibility form.
- A name's parts may be joined by nothing or by any run of characters that are not letters, digits, marks or line breaks. They may also be split over lines, when the whole run between them is white space and the signs the room guard joins across today, and the `>`, `#`, `*` and `|` that start a quoted line, with any diff `+` and `-` signs before them. So a wrapped name is caught, and two words in separate quoted strings on separate lines are not. A match over lines is reported at the line where it starts.
- A name that is two single letters needs something between them. A single letter with signs matches as written. At `--word` the character on each side of a match must not be a letter, digit or mark, whatever the entry itself starts or ends with.
- A list line starting `#` is a comment. A byte order mark and leading white space are removed before that test. A run of these at the start of a line, each with white space after it, is cut after folding: `*`, `-`, `+`, an en dash, em dash or minus, a middle dot or a bullet (`• ‣ ⁃ ∙ ⋅`), a shape, dingbat or emoji (U+25A0 to U+27BF, U+2B00 to U+2BFF, U+1F300 to U+1FAFF), an arrow (U+2190 to U+21FF), `»`, `›` or a font's private use sign. No other sign is, since a name may start with one, and a line of these alone is a divider. A line made only of white space, dashes, underscores, control characters, the signs `. / + ' ’ = * ~ # | < >` and backtick, or rule drawing and bullet marks, in any of its folded forms, is skipped. Any other line with no letter or digit matches as written. A lone carriage return ends a line. A NUL byte makes the list unreadable.

Two edges, chosen by the caller: `inside` (the default) matches anywhere, also inside a longer word, for text that leaves for a third party. `--word` matches whole words, for rooms and other places people read.

## What a guard calls

```
brain names check [opts] < text                 one text
brain names check --paths [opts] < paths        NUL separated files to read
brain names check --batch [opts] < records      for blobs not on disk
brain names status        exit 0 sources and memory usable and nothing waiting, 3 not
brain names accept        exit 0 asked or nothing to ask, 3 could not ask

opts: --word  --list <path, `*` allowed>  --allow <file>  --ref <id>  --only-lists
```

| Exit | Meaning | Prints |
|---|---|---|
| 0 | clean | `clean`; with `--paths` and `--batch`, the lines below |
| 1 | named | line numbers, from 1, sorted, one a line; with `--paths` and `--batch`, the lines below |
| 2 | wrong usage | why |
| 3 | could not check | why, naming the source as written in the config |

With `--paths` and `--batch`, output is one line `<index> clean` or `<index> named` for every input, from 0, then a last line `checked <N>`. A missing line or a wrong count means nothing was checked. These are the codes of `brain people may-record`. `brain names` is dispatched before the rest of the command line, as `brain people` is, and it catches a panic, so every failure to check exits 3 and none exits 1. Nothing on stdout, stderr or in `status` holds an entry, an expanded folder or a matching path. **A guard lets text through only on exit 0 with `clean` printed. For many inputs it lets through only those printed `clean`, only when the exit is 0 or 1 and the `checked <N>` line matches the number it sent.** Any input that cannot be checked makes the whole call exit 3, a directory, a pipe, a link or a cut off `--batch` record included. A trailing NUL in `--paths` input is no extra path, and empty input is `checked 0`. A missing binary, an older brain, a crash, a timeout or a signal stops it. Guards call the installed brain by its full path.

- A `--batch` record is `<label bytes> <content bytes>` and a newline, then the label and the content. A path (as given) and a label are matched like content, so callers pass them relative to the root they publish.
- `--list` adds lists for this call, under the same rules as `files`.
- `--allow` lines are `label<TAB>name`, with an optional third column holding one exact line. A label is the string the caller passed for that input. The name is matched to an entry by the folding rule, and the line, trimmed, to a whole line of the content, so a name split over lines is not cleared by a third column. It clears content only, never a path or label. A copy is the name exactly as the allow line writes it, in the same case and form, and it is cleared only when, passing over what does not show, neither side of it touches a letter, digit, mark, dash, dot, underscore, backslash, `&`, `%` or a byte that is not UTF-8, nor stands after a `;` or `}`, which end an escape. It clears only its own entry: every other entry is still matched against the unchanged text, a longer name that holds the allowed one included. An allow file that cannot be read or parsed is exit 3.
- `--ref` with no `git` source, `--only-lists` with no `--list`, `--allow` with neither `--paths` nor `--batch`, and `--paths` with `--batch` are exit 2.
- `--only-lists` reads no `names.toml`, no records and no memory, and needs no home folder, for a machine that has only a list. Without it a missing `names.toml` is exit 3, rooms excepted as above.

The room guard calls the same library, loading lists only when a guarded post or `status` asks. Files need no daemon. Records need a store the daemon has made and brought up to date; if not, exit 3 says to start it, or to update brain when the store is newer. They are read read only with a short time limit, so a check does not stall a hook. A store in WAL mode that was closed cleanly cannot be opened from a read only sandbox, so every writable connection brain opens keeps the WAL files in place, and a test runs the check with no daemon and a read only data folder.

## When a list is wrong

Exit 3, so the guard stops the text, when:

- `names.toml` is missing or cannot be parsed, or there is no entry at all;
- a source or list cannot be read or holds no entry (records that hold no client included), a file gives no usable entry, or a `*` matches nothing or a folder under it lacks the file;
- the memory file is there and cannot be read or parsed, or is there with no `names.toml`;
- any value seen before is gone.

## The memory holds no names

A list can shrink by mistake, and a deleted record leaves nothing behind to say it went. So brain remembers what it has seen, as keyed fingerprints and never as names, in one owner-only file in its data folder, `names-seen`: 32 random bytes of key and the fingerprints, then a keyed hash of the rest, so a file cut short is one that cannot be read.

- What is fingerprinted is each value that gives an entry before `except`, as its source holds it, trimmed: a list line, or a client name, domain or project name in the records, and from a contact each mail address and the name of `Name <address>`, as written there. Not the contact field as a whole, which changes for a phone number or another order. A record value that gives more than its own text (a legal name its short form, an address its domain) is fingerprinted a second time, marked, so that it is asked about when the record goes and a list keeps the text; the two count as one name. So such a value asks once when it moves from the records to a list, or when a change of the legal word or free mail list takes the derived entry from it, also where a list still holds that entry. This is the exception to a move between sources and such a list change asking nothing. Comments, skipped lines and ignored contacts are not values. Not the entries derived from it, so a change to the folding rule, the legal word or free mail lists, or `except` asks nothing. Rewriting a name in another case counts as one gone and one new.
- The fingerprint is HMAC-SHA-256 of the value alone, so moving a name from one source to another, or reordering sources, asks nothing. The number of the source that last held it is kept beside it, for the message only.
- Someone holding the file can test a guessed name against it; they cannot read names out.
- `--list`, `--ref` and `names_lists` values are not remembered. New values are added without asking, while nothing waits: one learned beside a value that is gone would itself read as gone once the list is put back. Writers make and replace the file atomically under a lock, so two keep both sets and make one key. Readers take no lock, so a check in a read only sandbox still compares. A check that cannot take the lock or write still answers, and a later one remembers. `brain names status` remembers too, and where a listed value still cannot be remembered it says so and exits 3, as `brain status` says it. A memory file that is there and cannot be read is exit 3.
- A missing fingerprint, even with the count unchanged, stops every check that reads `names.toml` until the person says yes.

The question is a window, opened by the daemon as for `share`. A check that finds a value gone leaves a request file in the data folder if it can, and never waits. `brain names accept` leaves the same request and returns without the answer. The daemon loads the sources and compares again off its main loop, then asks one window at a time: how many values went and from which source number. It cannot say which names, since it does not hold them. A no, or a window left unanswered, is kept in the memory file as a fingerprint of that set, and the same set is not asked again until `accept` is run: a check leaves no request for it, and `status` says that `accept` asks again. A no is dropped once a check finds every name back, so a later removal is asked about. A memory file that cannot be parsed is asked about in the same window, where yes starts a new one. brain offers no terminal or tool way to answer it. Yes removes only the fingerprints the window counted, under the lock, so one that went while it was open is asked about next. No window opens while any source is unusable or `names.toml` is missing. A refusal never says how to forget, since it may be read by the very session the guard is stopping. Where there is no window, the docs say which file the person deletes, and a person who stops using `names.toml` deletes it too.

`brain status` shows each source that cannot be used, named as written in the config, and the count of values waiting. A broken `names.toml` or a waiting value refuses guarded rooms only.

## Guards

brain's room guard moves onto the matcher, at the word edge. Every other guard is the person's own script and calls `brain names check`: it picks an edge, and it lets text through only as the table above says. Which scripts a person has is theirs to record, outside this repo.

## Keeping real names out of this repo

No CI check can do this. CI runs after a push, when a name is already public, and checking there would mean copying the list to the host. So:

- The stop is on the machine that writes: a pre-push hook over the added lines, file paths, commit messages and ref names, and a check over PR and release text before it is sent, both calling `brain names check` at the `inside` edge, since that text leaves for everyone.
- Until the command ships, review is the stop this repo can promise.
- What the repo itself can hold to is its own rule: made-up names everywhere, said in `CODING_STANDARDS.md`, and reviewers read for it.

## Goals, non-goals, anti-goals

Goals: every listed name, in every spelling the folding rule allows, is caught at each door that asks; one place to fix a hole. Not: finding a nickname or misspelling nobody listed; any model in the decision; sharing lists between machines. Failure would be: a name in a room, a public repo, a log or a prompt that passed a guard; a second copy of the names kept by brain; so many false refusals that someone turns a guard off.

## Tests (red first)

Every name in a test or fixture is made up, and checked by hand to be on no real list.

1. `records = true` with no client in the records returns 3 and says which source is empty, never `clean`, also when another source has entries.
2. A fixture name in every source kind and every spelling the folding rule allows is caught at each edge that should catch it.
3. Every case the room guard's tests hold is carried over and still refused, the status path assertion apart. A `names_lists` line starting `#` and one such as `A+` refuse what 0.13.0 refused.
4. Each row of "When a list is wrong" returns 3; an entry swapped for another stops the check; a `--list` call does not change what the next call sees; a 0.13.0 room config needs no new file and refuses all it refused before; `accept` answered yes and no; a deleted memory file where there is no window; a reorder of sources, a move between sources and a new free mail domain each ask nothing.
5. No output holds a fixture entry, and no file the guard writes does: the memory and request files are searched for every fixture name in every spelling.
6. An allow line clears its own entry alone, a longer name holding it still named.
7. A missing output line and a wrong `checked` count are each visible to a caller.
8. A check run with `GIT_DIR` set reads the `git` source's own repo.
9. With a name removed and a read only data folder, a check still returns 3.
10. The last release, run over a `rooms-guard.toml` beside a `names.toml`, is recorded: what it refuses with `names_lists` and without.
11. No refusal names the memory file.

## Limits

It guards against accident: someone with a shell can delete the memory file, edit `names.toml` or skip a guard. A `files` source in a working tree beside a `git` source remembers a client added on a branch, so leaving that branch stops every check until a yes. Records are only as full as what was put in them. `inside` refuses ordinary words that hold a short name. Compressed or encrypted content is not read.

## Order and size

All estimates are guesses of agent work.

1. Step one, in three pull requests of about 450 to 550 lines each (about 7 hours): the matcher in a library crate with the room guard moved onto it, over `names_lists` alone; then `names.toml`, the `files` and `git` sources and `brain names check` for one text; then records, `--paths`, `--batch` and `--allow`.
2. The memory and the window, one pull request (about 3). All four are one release: a guard calls the command only once the memory is in it.
3. The client mark on person and company notes, as one more record source, after the people and CRM work it reads (about 1 hour to read it).

## Open questions

Open question: should a listed accented name also match written without the accent? Recommended yes, both ways (accents are dropped from the entry and the text alike), for Latin, Greek and Cyrillic letters only (vowel signs in other scripts stay part of their word). It only adds refusals, and one room guard fixture that expects the unaccented form to pass flips.

Open question: should records add contact and project names, not only company names and addresses? Answered 27 December: yes, a contact name from the form `Name <address>` alone, with `except` for ordinary words. A project with an ordinary name would otherwise refuse ordinary text.

Open question: how is a client whose name is an everyday word matched? One proposal is only beside a second sign, such as the company form or web address, which would let the bare name through every door. Recommended not in this build: the name matches alone, and a file that means the ordinary word is cleared with `--allow`, one label at a time (a copy inside a longer word, or beside a dot, dash or underscore, still refuses; beside `@`, `/` or `:` it is cleared, as above). Revisit if refusals keep coming.

Open question: should the key sit in the system keychain instead of the memory file? Recommended no in this build: the file already keeps names from being read, and a keychain differs on each system.

## Calls made here (check these while reading)

- Two edges, so a bridge to a model stays strict and rooms do not get noisier.
- A vanished entry stops every door, rooms included, until a yes, also after a real rename.
- An empty source is an error, records like any other. A machine with empty records leaves them out of `names.toml`.
- The command is `brain names`, with no MCP tool. A check never waits on the daemon; the daemon only opens the window.
