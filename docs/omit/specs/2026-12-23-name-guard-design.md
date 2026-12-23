# One name guard: any script asks brain whether a text names a client

Status: design, not built. 23 December 2026. Written against brain `origin/main` (`d836533af`).

## What stays out of this repo

This repo holds the general system only. Client names, the lists that hold them, their paths and what a person's own scripts guard stay on that person's machine. Code, tests, fixtures, docs, defaults, commit messages and PR text use made-up names.

## Container check

- **A second vault or an OS boundary.** Ruled out. The risk is text leaving for a room, a public repo or another vendor's model, and those doors stay open.
- **A matcher in each script.** Ruled out: matchers fold text differently, so one list still gives several answers, and each new door starts from nothing.

So one matcher lives in brain, which already holds the room guard and runs where the names are.

## Why

brain stops a room post that names a listed client. Anything else a person runs that must stop a name (a commit hook, a bridge to another model, a build step) has to write its own matching, and matchers disagree on case, separators, Unicode forms, line breaks, word edges and what an empty list means. A name one refuses, another passes.

## Vision

Serves 6: a client's name does not pass a door the person closed to it. Serves 5: the check runs on this machine and no name leaves it. Serves 9: plain code, no model decides. Serves 1: it reads the files the person has, where they are. Bends 3 in two places: the person or their agent writes one small file in setup, and where there is no window yet (`dialog::can_ask`), a removed name is answered by deleting a file. On macOS the daemon asks the one later question in a yes/no window. Principle 2 holds: lists are read only when a guard asks.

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
- `records`: for active and past clients: the name, with and without a trailing legal word (a closed list in code; the shorter form counts only with three or more letters or digits); each domain; each mail address whole, and its domain unless free mail (a closed list in code); each contact name; each project name. A contact is stored as one untyped string, so it is a mail address if it holds `@`, a name if it has two or more words of letters and no digit, and otherwise ignored, which covers phone numbers.
- `except` removes entries that came from records only, never a line a person wrote. It matches a whole entry by the folding rule. Records left with no entry after it are an empty source.
- `files`: absolute paths, at most one `*` part, which is a whole part and not the last. A second `*`, a partial one or a trailing one is a config error. Every folder under the `*` must hold the file, so a new client is covered as soon as their file exists. A symlink or submodule there is an error, not skipped. An unknown key in `names.toml` is an error. Every file matched must give a usable entry.
- `git`: the same files at a ref, so a stale checkout still knows a client added upstream since its last fetch. `--ref <rev>` adds the files at one more rev for one call, for a check of a branch that adds a client: from every `git` source whose repo has that rev, and exit 3 when none has it. A `ref` or `<rev>` that starts with `-` is refused, and each is resolved to a commit with `git rev-parse --verify --end-of-options` before use. It does not fetch.

`rooms-guard.toml` is unchanged, and rooms check its `names_lists` beside `names.toml`. With no `names.toml` and no accepted file, rooms check `names_lists` alone and need no new file, matched by the rule below, so a few posts that pass today are refused (this replaces the matching rule of the 18 December room guard spec). An accepted file with no `names.toml` refuses a guarded post.

## One folding rule

- Characters that do not show are dropped. Matching is in any case, composed, decomposed and in compatibility form. In the text checked, valid UTF-8 stays as it is and each byte that is not part of it is read as Latin-1, byte by byte, never the whole input. List files must be UTF-8.
- Text is matched as written and again with escapes written out once: `\uXXXX` (surrogate pairs joined), `\u{...}` and `\UXXXXXXXX` as code points; `\xNN` and octal as bytes, decoded by the rule above; numeric HTML entities, decimal and hex; `&shy;`, `&zwnj;`, `&zwj;`, `&nbsp;`, `&amp;`, `&apos;`; and `\/`.
- A name's parts may be joined by nothing or by any run of characters that are not letters, digits, marks or line breaks. They may also be split over lines, when the whole run between them is white space and the signs the room guard joins across today. So a wrapped name is caught, and two words in separate quoted strings on separate lines are not. A match over lines is reported at the line where it starts.
- A name that is two single letters needs something between them. A single letter with signs matches as written. At `--word` the character on each side of a match must not be a letter, digit or mark, whatever the entry itself starts or ends with.
- A list line starting `#` is a comment. A byte order mark and leading white space are removed before that test. A line made only of white space, dashes, underscores, control characters, the signs `. / + ' = * ~ # | < >` and backtick, or rule drawing and bullet marks is skipped. Any other line with no letter or digit matches as written. A lone carriage return ends a line. A NUL byte makes the list unreadable.

Two edges, chosen by the caller: `inside` (the default) matches anywhere, also inside a longer word, for text that leaves for a third party. `--word` matches whole words, for rooms and other places people read.

## What a guard calls

```
brain names check [opts] < text                 one text
brain names check --paths [opts] < paths        NUL separated files to read
brain names check --batch [opts] < records      for blobs not on disk
brain names status        exit 0 every source usable, 3 not
brain names accept        exit 0 accepted or nothing to ask, 1 refused, 3 could not ask

opts: --word  --list <path, `*` allowed>  --allow <file>  --ref <rev>  --only-lists
```

| Exit | Meaning | Prints |
|---|---|---|
| 0 | clean | `clean`; with `--paths` and `--batch`, the lines below |
| 1 | named | line numbers, from 1, sorted, one a line; with `--paths` and `--batch`, the lines below |
| 2 | wrong usage | why |
| 3 | could not check | why, naming the source as written in the config |

With `--paths` and `--batch`, output is one line `<index> clean` or `<index> named` for every input, from 0, then a last line `checked <N>`. A missing line or a wrong count means nothing was checked. These are the codes of `brain people may-record`. `brain names` is dispatched before the rest of the command line, as `brain people` is, so no unhandled error can exit 1: every failure to check exits 3. Nothing on stdout, stderr or in `status` holds an entry, an expanded folder or a matching path. **A guard lets text through only on exit 0 with `clean` printed. For many inputs it lets through only those printed `clean`, only when the exit is 0 or 1 and the `checked <N>` line matches the number it sent.** Any input that cannot be checked makes the whole call exit 3, a directory, a pipe or a cut off `--batch` record included. A trailing NUL in `--paths` input is no extra path, and empty input is `checked 0`. A missing binary, an older brain, a crash, a timeout or a signal stops it. Guards call the installed brain by its full path.

- A `--batch` record is `<label bytes> <content bytes>` and a newline, then the label and the content. A path (as given) and a label are matched like content, so callers pass them relative to the root they publish.
- `--list` adds lists for this call, under the same rules as `files`.
- `--allow` lines are `label<TAB>name`, with an optional third column holding one exact line. A label is a path, or a repo and path. The name is matched to an entry by the folding rule, and the line, trimmed, to a whole line of the content, so a name split over lines is not cleared by a third column. It clears content only, never a path or label, and only a copy with no letter, digit, dot, dash or underscore touching it. It clears only its own entry: every other entry is still matched against the unchanged text, a longer name that holds the allowed one included. An allow file that cannot be read or parsed is exit 3.
- `--ref` with no `git` source, `--only-lists` with no `--list`, `--allow` with neither `--paths` nor `--batch`, and `--paths` with `--batch` are exit 2.
- `--only-lists` reads no `names.toml`, no records and no memory, and needs no home folder, for a machine that has only a list. Without it a missing `names.toml` is exit 3, rooms excepted as above.

The room guard calls the same library, loading lists only when a guarded post or `status` asks. Files need no daemon. Records need a store the daemon has made and brought up to date; if not, exit 3 says to start it, or to update brain when the store is newer. They are read through a new read only open with a short time limit, so a check works in a read only sandbox and does not stall a hook.

## When a list is wrong

Exit 3, so the guard stops the text, when:

- `names.toml` is missing or cannot be parsed, or there is no entry at all;
- a source or list cannot be read or holds no entry (records that hold no client included), a file gives no usable entry, or a `*` matches nothing or a folder under it lacks the file;
- the accepted file or its key cannot be read or parsed, or one is there without the other;
- any entry seen before is gone.

## The memory holds no names

A list can shrink by mistake, and a deleted record leaves nothing behind to say it went. So brain remembers which entries it has seen, as keyed fingerprints and never as names.

- For each entry of the `names.toml` sources, after `except`, brain keeps an HMAC-SHA-256 of the line as written (trimmed), with the number of the source it came from. The folding rule is not part of the fingerprint, so changing that rule asks nothing. Rewriting a name in another case counts as one gone and one new.
- The key is 32 random bytes in its own owner-only file in brain's data folder, beside the accepted file. Someone holding both files can test a guessed name against them; they cannot read the names out.
- `--list`, `--ref` and `names_lists` entries are not remembered. New entries are added without asking; the file is replaced atomically under a lock, so two writers keep both sets. A check that cannot write it still answers, and a later one remembers.
- A missing fingerprint, even with the count unchanged, stops every check that reads `names.toml` until the person says yes.

The daemon opens that question as a window saying how many entries went from which source, as it does for `share` and `hours reopen`; the plan picks how a check tells it, without waiting on the answer. It cannot say which names, since it does not hold them. `brain names accept` opens the same window, and brain offers no terminal or tool way to answer it. Yes removes only the fingerprints the window counted, under the lock, so one that went while it was open is asked about next. No window opens while any source is unusable or `names.toml` is missing. Where there is no window, the reason printed names the file to delete.

`brain names status` exits 3 when a source is unusable, an entry is waiting or the accepted file cannot be read. `brain status` shows each source that cannot be used, named as written in the config, and the count of entries waiting. It also stops printing expanded client folder paths for `names_lists`, which it does today. A broken `names.toml` or a waiting entry refuses guarded rooms only.

## Guards

brain's room guard moves onto the matcher, at the word edge. Every other guard is the person's own script and calls `brain names check`: it picks an edge, and it lets text through only as the table above says. Which scripts a person has is theirs to record, outside this repo.

## Keeping real names out of this repo

No CI check can do this. CI runs after a push, when a name is already public, and checking there would mean copying the list to the host. So:

- The stop is on the machine that writes: a pre-push hook over the added lines, commit messages and ref names, and a check over PR and release text before it is sent, both calling `brain names check --word`.
- Until the command ships, that machine uses whatever private word check it has, wired at both points.
- What the repo itself can hold to is its own rule: made-up names everywhere, said in `CODING_STANDARDS.md`, and reviewers read for it.

## Reuse

`room_guard.rs` (list paths, `*`, patterns, fail closed), moved to a module both use; `UNSEEN`; `brain_hours::Directory`; `brain-platform/src/dialog.rs`; the exit codes of `brain people`; `regex`, `unicode-normalization`, `sha2` and `hmac`, all in the lockfile.

## Goals, non-goals, anti-goals

Goals: every listed name, in every spelling the folding rule allows, is caught at each door that asks; one place to fix a hole. Not: finding a nickname or misspelling nobody listed; any model in the decision; sharing lists between machines. Failure would be: a name in a room, a public repo, a log or a prompt that passed a guard; a second copy of the names kept by brain; so many false refusals that someone turns a guard off.

## Tests (red first)

Every name in a test or fixture is made up, and checked by hand to be on no real list.

1. `records = true` with no client in the records returns 3 and says which source is empty, never `clean`, also when another source has entries.
2. A fixture name in every source kind and every spelling the folding rule allows is caught at each edge that should catch it.
3. Every case the room guard's tests hold is carried over and still refused.
4. Each row of "When a list is wrong" returns 3; an entry swapped for another stops the check; a `--list` call does not change what the next call sees; a 0.13.0 room config needs no new file and refuses all it refused before; `accept` answered yes and no; a deleted accepted file and key where there is no window.
5. No output holds a fixture entry, and no file brain writes does: the accepted file and the key are searched for every fixture name in every spelling.
6. An allow line clears its own entry alone, a longer name holding it still named.
7. A missing output line and a wrong `checked` count are each visible to a caller.

## Limits

It guards against accident: someone with a shell can delete the accepted file and key, edit `names.toml` or skip a guard. A `files` source in a working tree beside a `git` source remembers a client added on a branch, so leaving that branch stops every check until a yes. Records are only as full as what was put in them. `inside` refuses ordinary words that hold a short name.

## Order and size

All estimates are guesses of agent work.

1. The matcher, the command with the room guard moved onto it, the sources, the fingerprint memory and the window (about 10 hours). It may pass the 800 line PR limit: the plan says whether it fits or asks for a waiver. It needs a release before any guard can call it.
2. The client mark on person and company notes, as one more record source, after the people and CRM work it reads (about 1 hour to read it).

## Open questions

Open question: should a listed accented name also match written without the accent? Recommended yes, both ways (accents are dropped from the entry and the text alike), for Latin, Greek and Cyrillic letters only (vowel signs in other scripts stay part of their word). It only adds refusals, and one room guard fixture that expects the unaccented form to pass flips.

Open question: should records add contact and project names, not only company names and addresses? Recommended yes, with `except` for ordinary words. A project with an ordinary name would otherwise refuse ordinary text.

Open question: how is a client whose name is an everyday word matched? One proposal is only beside a second sign, such as the company form or web address, which would let the bare name through every door. Recommended not in this build: the name matches alone, and a file that means the ordinary word is cleared with `--allow`, one label at a time (a copy inside a longer word or a path still refuses). Revisit if refusals keep coming.

Open question: should the key sit in the system keychain instead of a file? Recommended no in this build: the file already keeps names from being read, and a keychain differs on each system.

## Calls made here (check these while reading)

- Two edges, so a bridge to a model stays strict and rooms do not get noisier.
- A vanished entry stops every door, rooms included, until a yes, also after a real rename.
- An empty source is an error, records like any other. A machine with empty records leaves them out of `names.toml`.
- The command is `brain names`, with no MCP tool. A check never waits on the daemon; the daemon only opens the window.
