# Report: fold notes spec, narrowed

- Rewrote `docs/omit/specs/2026-12-24-fold-notes-design.md` to one group, one and the same fact, only on request. New total: 13 hours, a guess, down from 24.
- brain takes no new text: the fold carries the newest note's words, and the preview shows every other note whole. So the number and date check, the drafted text and folds of folds went to the later list, with the offer, the sweep and the line in `correct`.
- The AI tool proposes that notes say one fact, the person decides, and brain checks only what a program can.
- Kept: every privacy rule, preview and yes, old files untouched, undo. The one later change that needs code is a source gaining `no-ai`.
- Added: the shared floor must be the save folder's too; the `no-ai` rule follows a source that was moved or removed; undo refuses a corrected fold; the fold takes its newest source's date, and no `owner` or `review`.
- Checked by hand-writing folds on a debug build of this branch, word search only: all sources marked, undo clears the marks with no lost notice, and undoing a corrected fold put the old notes above the correction. The `brain-repo-rules` tests pass; the full suite was not run, since no code changed.
- To confirm: I read "one fact" strictly, so a value that changed is two facts and goes to `correct`.
- Not settled: when `due` stops asking about old notes, keeping a fold from chat, `fold: true` or a store row. Pull request 379 is still open and was not run.
