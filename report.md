# Folding notes that already exist into one

Design only, no product code. Read against `origin/main` at `3e94022`. Line numbers are that commit's.

## Answer

brain can already mark many notes overtaken by one, and undo it, without touching any of them. A new note whose frontmatter lists them under `supersedes:` is enough. What is missing is something that writes that line, asks the person, and keeps out what must stay out.

**The smallest first version** is one agent tool, `fold`. The person's own AI tool writes the text. brain checks the sources, writes the history part itself, shows the result and saves one new note after a yes. The old files are never written to. Undo archives the new note, and the marks go with it.

**brain should propose from a search, not from a sweep of all notes.** A sweep was built and parked (`feat/proposal-pass-parked`, `cc338bf3`): almost all its proposals paired unrelated notes, and its tightest rule was still wrong too often to ship. A question supplies the subject that a sweep has to guess.

**It should not ship before PR 379.** On main nothing keeps a `no-ai` note from a model, so a fold could copy one.

I ran a throwaway test over a made-up vault with word search only (the models could not be fetched here). Facts from it are marked "tested".

## 1. What exists and what is missing

| Need | On main | Missing |
|---|---|---|
| Find notes on one subject | `Index::subject`, `search.rs:797`: hits holding the question's two rarest words. Used by `newer_first`, `search.rs:838`, to mark `older_than` | It runs inside one judged search and its group is not returned. It means "shares rare words", not "same subject" |
| Find by meaning | `nearest`, `search.rs:583`: notes near a question | No note-to-note use. `profiles.rs:5-8` records that a line and its opposite score closer than a paraphrase, so nearness cannot decide a fold |
| Find exact copies | `notes_text_hash` index, `index2/0001_index.sql` | Nothing reports them |
| Mark notes overtaken | `supersedes:` takes a list (`note.rs:167`); `overtakers`, `recent.rs:263`, works the mark out at read time; `mark_overtaken`, `search.rs:1008`, puts the new note above each old one. Tested with three sources | Nothing writes `supersedes:`. `correct` names one note under `corrects:` (`capture.rs:131`). `Frontmatter::set` (`frontmatter.rs:296`) writes one text value; a list written as quoted text marks nothing (tested) |
| Record a proposal or a no | Table `supersessions` has `proposed`, `accepted`, `refused` (`store/0001_store.sql:88`) | No code writes it. The only read is the notice about gone notes (`store.rs:215`). It holds pairs of notes, so it cannot hold a no to a fold that was never written |
| Leave overtaken notes out of lists | `unconfirmed` (`lib.rs:394`) and `written_since` (`lib.rs:444`) do | `due` does not (`DUE_SQL`, `lib.rs:494`): folded notes keep asking for review (tested) |
| Undo | `inbox skip` archives a note (`inbox.rs:144`), and the archive is never indexed. All marks went (tested) | No agent tool for it. The archived fold is then named as lost for seven days, because it had an owner and a review day (tested) |
| Respect `no-ai` | `kept_from_ai`, `no_ai.rs:16` | Nothing calls it. A tagged note is an ordinary hit (tested). PR 379 fixes this |

`brain-index/src/fold.rs` is the database upgrade and has nothing to do with this. Give the new module another name.

## 2. The first version

**How a proposal is made**

1. The person asks for one note on a subject, or a search reply ends with one line: "3 of these notes look like one subject. If the person wants one note, offer `fold`." brain adds the line when three or more notes in that reply are in the subject group, none is overtaken and all pass section 3. It is said at most once a session. It reuses the group the search already made, so there is no line when the search was not judged by the local cross-encoder.
2. The person's AI tool reads the notes in full, drops any that are about something else, and calls `fold` with a title, the ids and the current state in at most about 350 words. No model runs inside brain, and any vendor's will do.
3. brain re-reads each source file, applies section 3, and builds the note. brain writes the history part itself, one line per source: date, title, link. It lists every number and date in the draft that is in no source. This check is plain text matching. It does not prove the wording is right.
4. The call returns a preview and a code made from the draft and the bytes of every source. Nothing is saved.

**What the person sees**, in chat: the whole note, the notes it would overtake by title and date, any number or date not found in them, and "Your old notes stay as they are. Save this?"

- **Yes:** the tool is called again with the same draft and the code. If the draft or any source changed since the preview, brain refuses and shows a new one.
- **No:** brain remembers the set of ids and stays quiet until a note outside the set joins the subject.

**What is written where**

| Place | Written |
|---|---|
| Save folder, `0-inbox/<title>.md` | One new file: `id`, `title`, `date`, `owner`, `review`, `kind: knowledge`, `visibility: private` unless every source is shared now, `supersedes: [...]`, the current state, then `## History` |
| The old notes | Nothing. The mark shows in brain's answers and not in the file, so another editor shows only the link from the new note |
| `brain.db` | Only a no, as one `meta` key. No migration |

A source is named by its frontmatter id when it has a unique one, else by path, as `correct` does. A source with no id loses its mark if it is moved or renamed (tested). `fold` says which sources those are. The full fix is rows in `supersessions`, which follow a rename.

**Undo:** `fold` with `undo` moves the new note to `_archive`, wherever it is by then and with any edits the person made. There is nothing to restore in the old notes.

**What happens later**

| Change after a fold | First version |
|---|---|
| A source is edited | It stays marked overtaken (tested), so new facts in it would be missed. `due` must name it: "changed since it was folded" |
| A source gains `no-ai` | The fold is held back from models from the next index pass |
| A source is removed | The fold keeps its words. `due` says the source is gone |
| A source is corrected | `correct` must correct the fold instead, or the fold keeps the wrong fact unmarked |
| A new note joins the subject | `older_than` marks the fold as today. Folding again takes the old fold and the new note |

## 3. What must not be folded

The mark covers a whole note. If one paragraph of a note is folded, everything else in it reads as replaced too. That is the main risk.

**brain refuses**

- Room posts, copies of an AI tool's memory, and meeting notes. The first two have their own life cycle, and a meeting note records an event.
- Kinds `rule` and `history`, and later `decision` and `did_not_work`. Each is a record of its own; `replaces` is their path.
- A note already overtaken, one owned by someone else, one with broken frontmatter, or one with `status: open` or an open or waiting heading (a fold takes it off the open list, `open.rs:44`).
- A draft or source that looks like it holds a key or password.

**Only the AI tool and the person can catch**

- A note about more than one subject.
- A rule or decision with no `kind`, which reads as `knowledge` (`note.rs:43`).
- Notes that disagree where the newer one is not the ruling. The draft must say they disagree and not pick one.
- A source document whose exact words matter.

**Private notes**

- All sources must match on three things: place (kept, private or inbox), what they may disclose now, and folder floor. A mixed group is refused, never trimmed in silence.
- The fold lands in the save folder, which is always private (`docs/visibility.md:23`), and carries `visibility: private` unless every source is shared. Moving it into a shared folder later publishes nothing until the person removes that line.
- `search_company` never proposes a fold.

**`no-ai` notes**

- They are not listed, counted or hinted at. A reply that says "one note was left out" tells the model that it exists. PR 379's view, which hides tagged rows from a model, gives this for the proposal line.
- `fold` also runs `kept_from_ai` on each source's bytes at preview and at save, since the index can be behind the file. A tagged id gets the same answer as an unknown id.

## 4. Work and what it waits on

Hours are guesses of agent time, review rounds included.

| Piece | Hours | Waits on |
|---|---|---|
| Write `supersedes:` as a list from `capture::write` | 2 | nothing |
| Checks, preview, code, save, undo without the lost notice | 8 | PR 379 to ship |
| The `fold` tool, its wording, live rehearsals | 5 | nothing |
| `due` leaves out overtaken notes | 2 | nothing |
| The "what happens later" table | 6 | PR 379 for the tag row |
| The proposal line and the remembered no | 5 | the measurement below |
| Search test set before and after folds; read proposals by hand | 5 | the private test set |
| Spec with its `## Vision` section, docs, limits | 3 | nothing |
| **Total** | **36** | |

The tool's wording must live in its description and replies: the server instructions are at 2,044 of the 2,047 characters their test allows.

**Gate:** folding makes no case in the search test set worse, and at least 8 in 10 proposal lines, read by hand, name notes that are one subject. If the second fails, ship `fold` on request and leave the line out. The 8 in 10 is my number.

**Waits on other work**

- **Work graph (PR 434):** not needed. Its write door gives batches and undo, worth using once folds are rows in `supersessions`.
- **Typed notes:** not needed to start. Recording whether a file had a `kind` would let brain warn about untyped rules and decisions.
- **Canonical notes:** not needed to start. Its parser is needed to edit a fold in place instead of folding again.
- **Folder sync:** not needed. Sync is designed to leave the inbox and private notes out, so a fold reaches nobody else until its owner moves it into a synced folder and takes out the private line. A remembered no stays on one computer. Two people folding the same notes would make two folds, and the newer one wins the mark. Settle that before folding shared folders.

**One conflict with the design paper.** It checks for `superseded_by` on the old note. Writing that line would change a file the person made. The mark has to be read from the new note, as brain does today.

## 5. Choices for the product owner

1. **Is a yes in chat enough, or must a window ask?** brain cannot tell a real yes from a tool that claims one. *Lean: chat, as `correct` works today. No old file changes, nothing is shared and undo is one step. A window is stronger, but it opens only on a Mac today.*
2. **May brain write an "overtaken" line in the old notes?** *Lean: no. The cost is that other editors do not show the mark. If wanted, make it a separate question for each fold.*
3. **Should brain propose unasked in the first release?** *Lean: yes, the one line in a search reply, but only if it passes the gate. Never a sweep.*
4. **Where does the new note live?** *Lean: the save folder, private, until the person moves it. The cost is that `due` does not ask about it until then, and on main keeping a note is a command, so a keep from chat is needed soon after.*
5. **May a fold mix private and shared notes if the result is private?** *Lean: no for now. It is safe on the day, but one later edit could publish private words.*
6. **How many notes make a proposal?** *Lean: three. Two is a correction, which exists. On request, two is fine.*
7. **Can the first version wait for PR 379?** *Lean: yes. The parts that do not touch note text can be built meanwhile.*
