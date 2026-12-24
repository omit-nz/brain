# Typed notes and canonical notes, checked against main

Read at `origin/main` `3e94022` (24 December 2026), 602 commits after the spec's base `eb2f5e18`.

## Answer

- **Build first: the two new kinds together with search by kind.** It waits on nothing. My guess is under 2 hours.
- **The spec still fits the code**, but five things in it would now go wrong (1a). Most of its line numbers have moved (1c).
- **The paper needs more correction.** Its YAML shape for `rests_on` cannot be read by brain's parser, and its merge rule is not what the sync branch builds.
- **Leave section 6 out.** The work graph covers owner and date. The main loss is that nothing lists a decision nobody put in the graph.
- **The work graph holds up typed posts only.** Folder sync holds up only two people editing one canonical note.
- **Five choices are the product owner's** (part 6). The largest is whether brain may rewrite a note in place.

## 1. What is out of date

### 1a. The spec: things that would go wrong

| Spec says | Main today |
|---|---|
| Section 1: one migration widens the `kind` CHECK | The CHECK is still at `crates/brain-index/migrations/index2/0001_index.sql:16`, but SQLite can only change it by rebuilding `notes`. Migrations run in a transaction with foreign keys on (`crates/brain-index/src/db.rs:207`, `:765-793`), and `notes_content` and `links` cascade from `notes`. A small SQLite copy of that shape lost its child rows on the rebuild. Cheaper: add one nullable column holding the kind as written. It also records whether the file had a `kind`. The next step is `0005`; steps `0003` and `0004` exist (`db.rs:53-60`). |
| Section 3: filter by kind before the pool is cut | Still needed: the cut is at `crates/brain-index/src/search.rs:744`, the filter at `:929`. But overtaken marks are read through the same view (`search.rs:1009-1014`) and stand only if that view holds both notes (`recent.rs:269`). Put the kind filter in that view and a decision replaced by a note of another kind looks current. Marks must be read without the filter. |
| Section 2: a typed post joins the default view | `one_post_per_room` puts every post after a room's best one below all other hits (`search.rs:479-490`). A second decision from the same room sinks. The spec does not cover this. |
| Sections 2 and 4: ids are written as lists | `Frontmatter::set` writes one plain value and quotes anything starting with `[` (`crates/brain-note/src/frontmatter.rs:296-324`). Lists can be read, not written. A list writer is new work. |
| Section 2: ids resolve "by the lookup `correct` uses (id or path)" | `correct` now calls `Index::resolve`, which also takes a path without `.md` or a title (`crates/brain/src/capture.rs:140`, `crates/brain-index/src/resolve.rs:73-149`). Decide whether `replaces` takes titles. I would say ids and paths only. |

### 1b. The spec: smaller drift

- **`--at` is on main**, for the command and for `room_post` (`crates/brain/src/mcp.rs:816-819`). Refusing it with `replaces` (section "The one seam", test 11) contradicts the work graph branch, where a held post keeps `replaces`.
- **More places list the three kinds** than the spec names: `guard.rs:272`, `post_write.rs:149`, `cli.rs:774`, `mcp.rs:703`, `mcp.rs:717`, and the "By kind" count in `due` (`mcp.rs:249`), which would leave out the new ones.
- **`did_not_work` would get other spellings.** The tool's enum is lowercased (`mcp.rs:702`), giving `didnotwork`, and the command line's default would be `did-not-work`. Name it explicitly in both.
- **"No dates are compared" (section 5) is not true of `supersedes`.** One whose note is dated earlier than its target is ignored (`recent.rs:246-249`). `corrects` ignores dates.
- **`room_new` returns early when nothing is new** (`mcp.rs:345-348`). The "has changed" line must be added outside that.
- **Folder floors are on main but off in every release build** (`crates/brain-note/src/floor.rs:13-29`). Section 6's floor promise does nothing for a person yet.
- **"The deny message" in section 5** has no owner: the same section says brain blocks nothing.
- **The Vision section names no principle**, which `CLAUDE.md` asks for.

### 1c. The spec: moved lines

| Spec cites | Now |
|---|---|
| `db.rs:521` | `db.rs:622-635` |
| `search.rs:523,691` | `search.rs:744`, `:929` |
| `search.rs:313` | `search.rs:333` |
| `lib.rs:333-345` | `lib.rs:394-411` |
| `lib.rs:383` | `lib.rs:413-424` |
| `capture.rs:62` | `capture.rs:66`, `:76` |
| `mcp.rs:1353` | `mcp.rs:1387` |
| `usage.rs:337` | `usage.rs:338` |
| `reindex.rs:876-896` | `reindex.rs:879-913` |

`note.rs:43`, `guard.rs:270-276`, `capture.rs:145-159`, `brief.rs:161` and `tutorial.rs:163` still hold.

### 1d. The paper

| Paper says | Code today |
|---|---|
| `rests_on: [{id, seen}]` in YAML | The parser reads no nested map (`frontmatter.rs:21-24`, `:153-218`). Use the paper's other form, `<id>@<12-hex>`, everywhere. |
| Never write `review` or `confirmed` into the file | `capture` writes `review` (`capture.rs:76`); `confirm` writes both (`capture.rs:235-255`). |
| One word-level merge; the losing text goes to History, with no conflict copies | `merge` on main is `todo!` (`crates/brain-sync/src/merge.rs:8`). PR 345 merges by line and makes a conflict copy on a clash. |
| Edit Current State in place | Nothing does. `correct` never edits its target (`capture.rs:129-130`). A planned `update` limits this to notes brain made and nobody has changed (`docs/specs/2026-11-30-own-store.md:174`). |
| Search answers from the top of the note | The vector and the reranker are given the note from its start, History included if it fits (`embed.rs:219-221`, `search.rs:151-153`). |
| `pulldown-cmark` for the parser | Not in `Cargo.lock`. `sha2` and `unicode-normalization` are. |
| `embed.rs:205-211`, `rerank.rs:451-454`, `search.rs:102` | `embed.rs:219-221`, `rerank.rs:449-453`, `search.rs:103` |

**The two documents also disagree.** The spec calls a note changed only when another note replaces it or a ruling bears on it. Once notes are edited in place, the id stays the same and the spec's check misses the change. So `rests_on` should carry the hash from its first release.

## 2. The smallest first piece

**`decision` and `did_not_work` in `capture`, plus `kinds` on `search_my_brain` and `--kind` on `brain search`.**

A person can then ask "what have we decided about suppliers?" or "have we tried this before?" and get those notes alone.

Why nothing smaller helps:

- **Kinds alone** change a label on a hit, not which notes come back.
- **The filter alone** sorts by three kinds, none of which is a decision or a failed attempt.
- **Replacing a note** already works through `correct`, so it is not a new first piece.

Its limits:

- It finds only notes saved with the new kinds. The reply should say untyped notes were left out.
- It does not warn the florist halfway through the catalogue. That needs `rests_on`, the piece to build next. Its "was replaced" half needs neither new kind.

## 3. Hours

**All guesses.** Mine are agent time to a green branch. They assume 5 to 10 minutes for each build and test round, which I did not measure. Review rounds are extra: on the work graph branch, fixes ran for about 14 hours by the clock after the first commit, over three tasks.

| Piece | First sizing | My guess | Why |
|---|---:|---:|---|
| Two kinds, with migration | 1.5 | 1 | A new column, not a table rebuild |
| Search by kind | 1 | 0.75 | Marks must bypass the filter |
| Typed posts, `replaces`, `about` | 2 | 1.5 | The branch has one post id, same room; notes and lists are new |
| `rests_on`, `room changed` | 3 | 2 | Reads both the room files and the index |
| Canonical parser, section hash | 2 | 0.5 | Small, no storage |
| Update in place, with history | 3 | 2 | Must not overwrite an edit made meanwhile |
| Search from current state | 2 | 1.5 | Plus a search test set run with the real models |
| **Total** | **14.5** | **9.25** | |

The first sizing leaves out section 6. If it stays, I guess 2 more hours.

Order: kinds and search by kind, section hash, typed posts, `rests_on`, update in place, search from current state.

## 4. What waits on what

**On the work graph (PR 434, open, not merged):**

- **Typed posts wait for it.** `room post --replaces` is built there, but takes one id, only of a post in the same room (`replaced` in `crates/brain/src/room.rs`). Replacing a note from a room still has to be built.
- **`rests_on` does not have to wait**, but should start after it: the branch changes `room.rs`, the `room_new` reply and `recent.rs`.
- **Dropping section 6 relies on later work.** The branch has the tables and the reads. The verbs, the commands and the read tool are tasks 4 to 6 of its plan, and nothing writes the tables yet.
- **An overlap to settle:** phase 1b links rule notes to work nodes and marks a node whose rule was replaced. `rests_on` asks the same of a post. Both should use one check.

**On folder sync (PR 345, draft):**

- **Only merging two people's edits to one canonical note waits.** On one computer, nothing here does.
- **PR 345 needs a new base.** It targets `feat/sync-folder-edges`, whose own PR (340) is closed. That branch's commits are in PR 409, also a draft, where `merge` is still `todo!`. So 409 lands first, then 345 on top.
- **PR 345 alone is not enough.** Two people who each edit the top and add a history entry both insert at the same place. By its rule that touching lines conflict, that makes a conflict copy. The paper's history merge is further work after 345.
- Team sync is also behind a feature that is off by default.

**On neither:** the kinds, search by kind, the parser and hash, update in place on one computer, search from current state.

## 5. Section 6: leave it out

**Yes, leave it out.** A work node has an owner, the owner's date and a hard date. The database refuses to let work be claimed without an owner and a date. A second list of the same facts in notes would drift from it.

What is lost:

1. **The nudge for a forgotten decision.** Section 6 lists a decision with no owner or date after a day. The graph knows only what someone added to it. This is the real loss.
2. **The place it shows.** `due` and the session brief reach a person unasked. In phase 1a the graph answers only when asked.
3. **The file.** `who` and a date in a note can be read without brain. A node lives in one computer's database.
4. **Time.** Section 6 could be built now; the graph's verbs are not built.

Two things to keep:

- A decision still gets the usual review date, so once it is a kept note `due` later asks whether it still holds.
- The 1b link should accept `decision` notes as well as `rule` notes.

If the first loss matters, add one line to `due` later: decisions that no work node links to.

## 6. Choices for the product owner

1. **May brain rewrite a note in place?** Principle 5 says no file the person made changes without their say. *Lean: only notes brain made and nobody has edited since, and only after a yes, as `correct` asks today. Every other note keeps `correct`.*
2. **Is old wording still found once it moves to History?** *Lean: yes, by its words and labelled as history, never as the current answer. Apply this only to notes brain shaped, so a person's own "History" heading does not drop out of search.*
3. **Do typed room posts join everyone's default search?** It changes results for people who never asked for it. *Lean: yes, once the search test set shows no loss.*
4. **Does section 6 go, with the loss in part 5?** *Lean: yes.*
5. **What does "decision" mean to a person?** In the work graph it is a question still waiting for an answer. In the spec it is something already decided. *Lean: keep "decision" for what was decided, and call the graph's one a "question".*

**Section hash, taken as the paper leans:** one hash, the first 12 hex characters of SHA-256 over the tidied Current State, or over the whole body when there is no History. Any change of wording there, even a typo fix, will ask people to look again.

## Not checked

- I ran no search and none of the note or index tests, only the repository rule tests, which pass with this file. Claims about behaviour come from reading the code, apart from the small SQLite trial in 1a.
- PR 409 was read only for its description, its file list and its `merge`. PR 345 was read for its description and `merge.rs`, not its `apply`.
- The watcher fix the spec mentions, and the paper's test figures, sync notes and `FolderDO` claims: I found no source for them on the branches I fetched.
- Whether these branches still pass their tests on today's main.
