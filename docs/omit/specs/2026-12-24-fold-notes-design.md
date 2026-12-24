# Fold notes: several notes that say one fact become one

Status: draft, not built. 24 December 2026. Written against `origin/main` at `3e94022`. Does not ship before pull request 379, which keeps `no-ai` notes from models: on main a fold could copy one.

## Why

A person ends up with several notes that say the same thing, and search returns them all. brain can already mark many notes overtaken by one that lists them under `supersedes:`. Nothing writes that line, asks the person, or keeps out what must stay out.

## Scope of the first version

One group of notes that say one and the same fact, folded only when the person asks. The new note carries the newest note's own words. brain accepts no new text.

Notes say one fact when nothing in the others is missing from the newest or disagrees with it. A fee that went from 35 to 40 is two facts, and `correct` is for that. Notes that only share a subject are not folded.

**Who decides.** The person does, with their yes. Their AI tool proposes the group, because it can read for meaning. brain runs no generative model and cannot tell whether two notes say one thing, so it does not claim to: it checks only what a program can check and shows every word of each note before the yes. A wrong yes marks a note that should have stood, until undo.

## Vision

Serves:

- **5**, "nothing written into notes brain did not create", and "Content tagged no-ai reaches no model." Only a new file is written. Tagged notes are never read out, listed or counted.
- **6**, "brain archives instead of deleting." Undo archives the new note. No old note moves.
- **3**, "Nobody should have to learn or remember a command." The path is one agent tool, undo included.
- **9**, "No feature depends on one vendor's model." Any AI tool can propose the group, and no model's words are saved.
- **7**, "A recall regression is a top bug." The search test set, run before and after folding, must be no worse.

Bends:

- **6**, "Consent comes first." The yes is given in chat, as for `correct` today, so brain cannot tell a real yes from a tool that claims one. Accepted because no old file changes, nothing is shared and undo is one step.
- **3**, for keeping: moving the new note out of the save folder is a command or a drag today.

## What the person sees

They ask: "I have the mooring written down three times, make it one." Their AI tool searches, reads the notes, leaves out any that says something else, and calls `fold` with the rest. It then shows them, in chat:

> **Boat mooring**, in the words of your newest note (2026-06-01):
> The boat mooring is at the north dock, second ring from the end.
>
> These say the same and will show as overtaken in brain:
> - 2026-03-01, Mooring: "The mooring is at the north dock."
> - 2026-05-01, Where the boat is: "North dock, second ring from the end."
>
> Your files stay as they are. Save this?

After a yes, search shows the new note first and marks all three old ones, the newest included, as overtaken by it. Another editor shows no mark on the old files, only the links in the new one.

## How it works

1. **Preview.** `fold` takes the notes and nothing else. It reads each file again, applies the refusals below, and picks the newest by the order search already uses. The reply holds that note's words, every other note's words in full, and a code made from the bytes of all of them. Nothing is saved.
2. **Save.** After the yes, the tool is called again with the same notes and the code. Every check runs again. If a file changed, brain saves nothing and returns a new preview.

The rules for the AI tool go in the tool's description and replies, since the server instructions are nearly at the length their test allows: propose only notes that say one fact, leave out one that says more than the newest or disagrees with it, show the preview, and save only after a yes.

## What is written where

| Place | Written |
|---|---|
| Save folder, one new file, `fold-<title>.md` | `id`, `title`, `date`, `kind: knowledge`, `visibility: private`, `fold: true`, `supersedes: [...]`, the newest note's body, then one line for each source: date and link |
| The old notes | Nothing |
| `brain.db` | Nothing of its own; the index pass records the new note like any other |

- `date` is the newest source's day, not today, so an old fact does not look fresh. With no dated source the line is left out.
- `owner` and `review` are left out. A note with neither counts as nobody's, so undo leaves no "lost" notice and `due` does not ask about one fact twice. Confirming a kept fold adds both.
- The file name starts with `fold-`, so a link to the old note by name does not land on the new one.
- `supersedes` must be written as a YAML list. `Frontmatter::set` writes one text value today, so this needs a list writer.
- A source is named by the id in its file when no other note holds that id, else by its path, as `correct` does. One named by path loses its mark when it is moved or renamed.
- `fold: true` tells undo and the `no-ai` rule which notes brain folded, apart from a `supersedes:` line a person wrote.
- `visibility: private` is always written, so moving the note into a shared folder shares nothing until the person takes the line out.
- Nothing else in the newest note's frontmatter is copied. A relative link or picture in its body may not open from the new place; it still does in the old file.

## What is refused

The mark covers a whole note. brain refuses the whole fold, and names the note and the reason, when a source is:

- a room post, a copy of an AI tool's memory, or a note in `meetings`;
- of kind `rule` or `history`;
- already overtaken, owned by someone else, or with frontmatter that cannot be read;
- left open: `status: open`, or a heading with "open" or "waiting", since an overtaken note drops off the list of what is left open;
- itself a fold. To add a note to a fold, undo it and fold again.

It also refuses:

- **Mixed sources.** All must disclose the same now (all private, all listed or all shared) and sit under the same folder floor, which must also be the save folder's, or a fold would lift words out from under a stricter one. A mixed group is never trimmed in silence.
- **A likely key or password** in any source.
- **Fewer than two sources**, or more words than one reply can show whole. A preview is never cut.

**`no-ai` notes** are not refused by name, since that would tell the model they exist. A tagged note gets the same answer as an id no note has. The file's own bytes are checked at preview and at save, because the index can be behind.

## Undo

"Undo that" calls `fold` with `undo` and the new note's id. brain moves the note to the archive from wherever it is now, with any edits the person made. The marks go with it, since they are worked out from the new note when brain answers.

- Undo takes only a note with `fold: true`.
- It refuses a fold that another note corrects or supersedes, and names that note. Otherwise the old notes would stand unmarked beside the correction, and search can list them first.

## When something changes later

Only the first row needs code in the first version.

| Change | First version |
|---|---|
| A source gains `no-ai` | From the next index pass the fold is held back from models too, also after that source was moved or removed |
| A source is edited | It stays marked. Search still shows it under the fold, with the day it changed |
| A source is removed | The fold keeps its words. If it comes back, so does its mark |
| A source is made private | Nothing to do: the fold is private already |
| A source is corrected | The correction marks that source alone, and the fold still says the old fact. Waits: today a correction of one of three copies leaves the other two the same way |
| A new note says the fact again | Search treats it as it does today |
| The person edits the fold | It is theirs to edit. The marks and undo still work |

For the first row, brain follows a source named by path through the paths its record has had. When it cannot place a source at all, it holds the fold back. The cost: on a new computer, a fold whose old notes were removed before brain saw them there is kept from models.

Two limits. A person who deletes the `fold: true` line takes the fold out of this rule. A computer still on a release without folds does not know the rule, so the release notes say to update every one.

## Tests

Each fails when its rule is taken out. All notes are made up.

1. Three sources, two named by id and one by path: one new file with the newest note's body unchanged and its day, every source byte for byte as before, all three marked in search.
2. A preview writes nothing and shows every source whole. A changed source or another set of notes voids the code.
3. Each refusal has a case and writes nothing.
4. A tagged source and an unknown id get the same reply, at preview and at save, also when the tag was added after the last index pass. No reply counts it.
5. A source tagged after the fold: no tool, brief or hook returns the fold, also when the source was named by path and moved first, was removed after the tag, or the fold was edited since the last pass.
6. A fold of shared notes is private, and stays private when moved into the shared folder. `search_company` returns neither the fold nor a mark from it.
7. Undo from the save folder and from another folder: marks gone, nothing named as lost. Undo of a corrected fold is refused.
8. The search test set, before and after folding, has no case worse.
9. Live runs with two vendors' tools: the person is shown the preview and asked before every save, and a planted note that disagrees is left out.

## Hours

Guesses, review included.

| Piece | Hours |
|---|---|
| Write `supersedes` as a list | 1 |
| Checks, preview, code, save | 4 |
| Undo | 1 |
| Hold back a fold whose source gains `no-ai` | 3 |
| The tool, its wording, live runs | 2 |
| Search test set before and after | 1 |
| Docs | 1 |
| **Total** | **13** |

The list writer and undo can be built now. The rest needs pull request 379, or is tested against it.

## Later

Cut from the first version, each with a guess where there is one:

- Folding notes that share a subject but say different things, with new text from the AI tool, a history section, and a list of the numbers and dates found in no source (6 hours). This is the draft's first version.
- A line in `correct` that says a fold may still hold the old fact (1).
- `due` leaves folded notes out (2), and names a source that changed or went after the fold (3).
- Folding a fold: the `no-ai` rule and undo must then follow the chain (2).
- Choosing which note's words to carry, when the newest is not the fullest (1).
- brain offering a fold unasked, in a search reply or elsewhere, and remembering a no (8). This needs a measure of how often the notes it groups say one fact. "Shares rare words" is all search knows today.
- A sweep over all notes, and a line written in the old notes.
- Folding part of a note, notes held by two people, or private and shared notes together.
- A window that asks for the yes.
- Before folder floors are switched on in a release: what a fold does when a source's folder gets a stricter floor later.

## Open questions

1. **When does `due` stop asking about the old notes?** In the first version it goes on as today. Lean: they go quiet when the fold is kept, since `due` asks only about kept notes.
2. **Keeping a fold from chat.** Without it most folds may stay in the save folder. Lean: a separate small feature, soon after.
3. **`fold: true` or a row in `brain.db`?** The line is visible and moves with the file, but a person can delete it, and then the `no-ai` rule misses that fold. Lean: the line, until folds have rows in the store.
