# List notes by date and by folder

Branch `cloud/282`, cut from `main` at 3fa88b4. It rebuilds the feature of #282 without merging its branch, `worktree-gap-5-list-notes`.

## What it does

- `brain notes`, and a `list_notes` tool with the read only hint, list notes newest first: id, path, title and the day each was written. A note that states no day shows the day brain first saw it, marked as such, and comes after the dated ones.
- `--month`, or `--from` and `--to`, `--folder` and `--limit` narrow the list (20 unless given; the tool names at most 100). A list by date says that notes with no day are not in it. A list cut short says there is more.
- A bad date, a bad month, a last day before the first, a month given with days, and a folder with nothing to list are refused.
- A note that another corrects or supersedes says which one. Room posts are not listed.
- The tool says when background updating is not running, since a new note is then missing.
- The trace of a refused `list_notes` call keeps its folder and days as lengths.

## How it uses main's filter

The list reads `known`, over `visible_notes`, the view every reader uses. `Index::as_model` already hides there what `brain_note::FILTERS` holds from a model, so the list has no rule of its own. A held note is answered as a missing one: no count, no mark, and a folder of held notes alone gives the same refusal as a folder that does not exist. The person at a terminal sees every note.

Source added: one new file, `crates/brain/src/notes.rs`, `Index::listed`, and the two doors. The old branch changed source in four crates; this one changes it in two.

## Left out of the old branch, and why

| Left out | Why |
| --- | --- |
| Holding any note whose text has `no-ai` anywhere, even in a longer word | Main's filter reads the tag. A list that held more than search does would be a second rule. **A note that only says the word, with no `#`, is now listed to a model.** |
| "N held from AI, and left out" | Main's other doors tell a model nothing of a held note. |
| "held from AI" under a note in the person's list | Main marks held notes for the person at no other door. |
| "a note that could not be checked" in place of a newer note's name | Main hides a note it cannot judge. **So when the newest replacement cannot be read, an older one can be named**, as search does today. |
| Leaving out and counting evicted files ("not checked"), `on_disk`, `read_if`, `BRAIN_TEST_EVICTED` | The filter goes by the file's size and time and opens it only when they changed, so an unchanged evicted note is listed without being fetched. One that changed and was then evicted is opened, which may fetch it; the filter does that for any reader. |
| Leaving out a note edited since the last index | The filter judges the file as it is now. If it is not held, it is listed with the title and day last indexed, as in search. |
| `index_shows_no_ai`, `was_tagged`, the file hash on each row, judging each note once | They served the old branch's own judging. |
| Changes to how the tag is read (underscores, a lone carriage return) | Main has its own version. |
| Counting an empty `BRAIN_CALLER` as a caller | Main reads an empty id as none, and a test there says so. |
| The background updating line on `brain notes` | No other read command prints it. The tool does. |
| Keeping the arguments as lengths while brain is updating | It needs a wider change to how every tool call is recorded. **Until then a folder or day sent in that moment is kept as typed in the local trace**, as room names are. |
| Skipping one over-long line and going on | The reply ends at the first note that does not fit and says there is more, so no older note stands in for a newer one. |
| Skipping the name maps when no note declares another | The list uses main's narrower lookup, which reads only the notes that declare one and those they name. |


## The old branch's tests

Its test file for the list had 73 tests. The rebuilt file has 54, and all pass against main's filter:

- 35 are unchanged.
- 11 keep their name, with what they expect moved to main's filter.
- 7 are old cases under a new name, since the old name spoke of the word, a count or "not checked".
- 1 is new: a note that only says the word is listed.

The old tests not carried over are those of the rows in the table above. Of the tests elsewhere, those of the tool list, of the reply sizes, of the notice that updating is not running, of the call trace and of what overtakes a listed note were carried over, some adapted; the unit tests of the old judging and of its longer reply code were not.

The old branch's tests of how the tag is read were also tried against main's filter, outside this branch: 12 of 13 pass. The other expects a file that is only `---` and a carriage return, with no words in it, to be held; main lets it out.

## Checks

Run on Linux, as root, on a debug build:

- Format, and clippy with warnings as errors over the whole workspace: pass.
- `brain-repo-rules`: pass.
- `brain`: unit tests pass (494). Integration: 1,850 pass, 47 fail. 46 of those fail the same way on unchanged `main` here. The other, `an_upgraded_server_is_started_with_the_callers_id`, met "text file busy" once with every test in one process, and passed six times out of six alone.
- `brain-index`: unit, 99 pass and 4 fail; integration, 858 pass and 54 fail. All of the failures are on unchanged `main` here too.
- 5,000 notes listed by month: under 0.1 s.

The model host is refused here, so the reranker compiled in was a stand-in file with no model in it, and nothing was embedded. Most of the failures are tests that need a model; a few are tests of file permissions, which mean nothing to root.

`no_tool_can_flood_a_session` is one of the 46. Its new `list_notes` calls stay inside the reply limit; it stops at its last line, which needs session search and so a model.

## Not run

- macOS and Windows: nothing was built or tested on either.
- Every test that needs the embedding model or the reranker.
- The `team-sync` build's tests, and the other crates' tests.
- An evicted file, on any system. What is said of one above is read from the filter's code.
- CI. `ci.yml` has no `workflow_dispatch`, so no run can be dispatched for this branch, and it opens no pull request. A pull request, or that trigger added to `ci.yml`, would run all of the above but the evicted file.
