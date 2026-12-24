# Report: plan for note kinds and search by kind

- **Wrote** `docs/omit/plans/2026-12-24-note-kinds-and-search.md`: four tasks, on `origin/main` `3e94022`.
- **Checked** the earlier report's findings that bear on this. They hold: the CHECK, the cut before the filter, the marks, the spellings, the places that list three kinds. A SQLite trial of the new column kept every child row.
- **Not settled, my choice in the plan:** a note with no kind reads as knowledge today, so `knowledge` includes it, and the "left out" line shows only when notes with no kind were left out.
- **Not settled, my choice in the plan:** a search by kind logs no gap and leaves past sessions out.
- **Not settled:** whether sessions will pass `kinds` unprompted. The plan leaves that to a live check after merge.
- **Not checked:** the search test set is private, so the recall check has not been run. It has no typed notes, so it proves only that a search with no kind is unchanged.
- **Not checked:** the planned code and tests were not written or compiled. Only the repository rule tests were run, and they pass.
