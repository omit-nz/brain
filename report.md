# Report: draft spec for folding notes

- Wrote `docs/omit/specs/2026-12-24-fold-notes-design.md`, with the settled leans written in. Smallest first version: 24 hours, a guess.
- Checked on a debug build of `3e94022`, word search only, made-up notes: three sources are marked, an edited source stays marked, one with no id loses its mark when renamed, a correction leaves the fold unmarked, undo clears the marks, `due` still lists folded notes.
- Differs from the earlier report: `visibility: private` is always written, even when every source is shared; sources must match on what they disclose and on floor, not on folder place.
- Added: a `fold: true` line, so undo and the `no-ai` rule know a fold; undo refuses a fold that a later fold took in; a source tagged `no-ai` later holds back every fold built on it.
- Not settled: when `due` stops asking about the old notes, how a fold is kept from chat, and whether `fold: true` or a row in `brain.db` marks a fold. Each has a lean in the spec.
- Not checked: search with the models (they could not be fetched here), the seven-day lost notice (read in the code, not run), the length of the server instructions, and the parked sweep's results.
- Pull request 379 is still an open draft. I read its description and part of its diff, and did not run it.
- The `brain-repo-rules` rules tests pass. The full test suite was not run, since no code changed.
