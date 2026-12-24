# Fold notes: several notes on one subject become one

Status: draft, not built. 24 December 2026. Written against `origin/main` at `3e94022`. Does not ship before pull request 379, which keeps `no-ai` notes from models: on main a fold could copy one.

## Why

A person who writes a note each time something changes ends up with several on one subject, and search returns them all. brain can already mark many notes overtaken by one that lists them under `supersedes:`. Nothing writes that line, asks the person, or keeps out what must stay out.

## Vision

Serves:

- **5**, "nothing written into notes brain did not create", and "Content tagged no-ai reaches no model." Only a new file is written. Tagged notes are never read, listed or counted.
- **6**, "brain archives instead of deleting." Undo archives the new note. No old note moves.
- **3**, "Nobody should have to learn or remember a command." The path is one agent tool, undo included.
- **9**, "No feature depends on one vendor's model." brain runs no generative model. The person's AI tool writes the text, and brain checks it and keeps the history.
- **7**, "A recall regression is a top bug." The search test set, run before and after folding, must be no worse.

Bends:

- **6**, "Consent comes first." The yes is given in chat, as for `correct` today, so brain cannot tell a real yes from a tool that claims one. Accepted because no old file changes, nothing is shared and undo is one step.
- **3**, for keeping: moving the new note out of the save folder is a command or a drag today.

## What the person sees

They ask: "make one note of what I have on the boat mooring." Their AI tool searches, reads the notes, leaves out any about something else, and calls `fold` with a title, the notes and the current state as text. It then shows them, in chat:

> **Boat mooring**
> The mooring is at the north dock and costs 40 a month. The key is in the shed.
>
> **History**
> - 2026-03-01, Boat mooring fee
> - 2026-05-01, Boat mooring move
> - 2026-06-01, Boat mooring key
>
> Not found in your notes: nothing.
> These three notes will show as overtaken in brain. Their files stay as they are. Save this?

After a yes, search shows the new note first and marks the three as overtaken by it. Another editor shows no mark on the old files, only the links in the new one.

## How it works

1. **Preview.** `fold` reads each source file again, applies the refusals below and builds the note. brain writes the history itself, one line for each source: date, title, link. It lists every number and date in the draft that is in no source. That is plain text matching and does not prove the wording right. The reply holds the note and a code made from the draft and the bytes of every source. Nothing is saved.
2. **Save.** After the yes, the tool is called again with the same draft and the code. Every check runs again. If the draft or a source changed, brain saves nothing and returns a new preview.

The rules for the AI tool (ask first, say where notes disagree and do not pick, leave out a note about two subjects) go in the tool's description and replies. The server instructions are nearly at the length their test allows.

## What is written where

| Place | Written |
|---|---|
| Save folder, one new file | `id`, `title`, `date`, `owner`, `review`, `kind: knowledge`, `visibility: private`, `fold: true`, `supersedes: [...]`, the current state, `## History` |
| The old notes | Nothing |
| `brain.db` | Nothing of its own; the index pass records the new note like any other |

- `supersedes` must be written as a YAML list. `Frontmatter::set` writes one text value today, so this needs a list writer.
- A source is named by the id in its file when no other note holds that id, else by its path, as `correct` does. One named by path loses its mark when it is moved or renamed, so the preview says which those are.
- `fold: true` is new. It tells undo and the `no-ai` rule below which notes brain folded, apart from a `supersedes:` line a person wrote.
- `visibility: private` is always written, so moving the note into a shared folder shares nothing until the person takes the line out.

## What is refused

The mark covers a whole note, so one folded paragraph makes the rest of its note read as replaced. brain refuses the whole fold, and names the note and the reason, when a source is:

- a room post, a copy of an AI tool's memory, or a note in `meetings`;
- of kind `rule` or `history`;
- already overtaken, owned by someone else, or with frontmatter that cannot be read;
- left open: `status: open`, or a heading with "open" or "waiting", since an overtaken note drops off the list of what is left open.

It also refuses:

- **Mixed sources.** All must disclose the same now (all private, all listed or all shared) and sit under the same folder floor. A mixed group is never trimmed in silence.
- **A likely key or password** in the draft or a source.
- **Fewer than two sources.**

**`no-ai` notes** are not refused by name, since that would tell the model they exist. A tagged note gets the same answer as an id no note has. The file's own bytes are checked at preview and at save, because the index can be behind.

brain cannot catch a note about two subjects, a rule with no `kind`, or a source whose exact words matter. The AI tool and the person must.

## Undo

"Undo that" calls `fold` with `undo` and the new note's id. brain moves the note to the archive from wherever it is now, with any edits the person made. The marks go with it, since they are worked out from the new note when brain answers.

- Undo takes only a note with `fold: true`.
- It refuses a fold that a later fold has taken in, and names the later one, which must be undone first. Otherwise the oldest sources would lose their marks while the later fold stands.
- An archived note that had an owner is named as lost for seven days today. A fold undone on request must not be.

## When something changes later

| Change | First version |
|---|---|
| A source is edited | It stays marked. Search still shows it under the fold, with the day it changed |
| A source gains `no-ai` | From the next index pass the fold is held back from models too, and so is any later fold that took it in |
| A source is removed | The fold keeps its words |
| A source is corrected | The correction marks the source, not the fold, so `correct` says the fold may still hold the old fact and offers to correct it |
| A new note joins the subject | Search treats it as it does today. A new fold takes the old fold and the new note |

## Tests

Each fails when its rule is taken out. All notes are made up.

1. Three sources, two named by id and one by path: one new file, every source byte for byte as before, all three marked in search.
2. A preview writes nothing. A changed draft or source voids the code.
3. Each refusal has a case and writes nothing.
4. A tagged source and an unknown id get the same reply, at preview and at save, also when the tag was added after the last index pass. No reply counts it.
5. A source tagged after the fold: no tool, brief or hook returns the fold, or a later fold built on it.
6. A fold of shared notes is private, and stays private when moved into the shared folder. `search_company` returns neither the fold nor a mark from it.
7. Undo from the save folder and from another folder: marks gone, nothing named as lost. Undo of a fold inside a later fold is refused.
8. A number in no source is listed in the preview.
9. The last release reads a vault holding a fold and shows the marks.
10. The search test set, before and after folding, has no case worse.
11. Live runs with two vendors' tools: the person is shown the note and asked before every save.

## Left out

- brain offering a fold unasked, and remembering a no. This needs a measure of how often the notes it groups are one subject. "Shares rare words" is all search knows today.
- A sweep over all notes, and a line written in the old notes.
- Folding part of a note, notes held by two people, or private and shared notes together.
- A window that asks for the yes.

## The smallest version that could ship first

Fold on request, two or more sources, with preview, save, undo and the table above. Hours are guesses, review included.

| Piece | Hours |
|---|---|
| Write `supersedes` as a list | 2 |
| Checks, preview, code, save | 6 |
| Undo, without the lost notice | 2 |
| Hold back a fold whose source gains `no-ai` | 3 |
| The line in `correct` | 1 |
| The tool, its wording, live runs | 5 |
| Search test set before and after | 3 |
| Docs | 2 |
| **Total** | **24** |

The list writer and undo can be built now. The rest needs pull request 379, or is tested against it.

Next, not first: `due` leaves folded notes out (2 hours), names a source that changed or went after the fold (3), and the unasked offer with its measurement (8).

## Open questions

1. **When does `due` stop asking about the old notes?** `due` asks only about kept notes, and a fold starts in the save folder. If the old notes go quiet at once, nothing on the subject is asked about until the fold is kept. Lean: they go quiet when the fold is kept.
2. **Keeping a fold from chat.** Without it most folds may stay in the save folder. Lean: a separate small feature, soon after.
3. **`fold: true` or a row in `brain.db`?** The line is visible and moves with the file, but a person can delete it, and then the `no-ai` rule misses that fold. Lean: the line, until folds have rows in the store.
