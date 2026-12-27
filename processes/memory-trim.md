`brain memory trim` is the one thing brain writes in Claude Code's folders, and only after a yes (a window the daemon opens, or `trim on`; the answer is `memory-trim.json`, held under `memory-trim.lock`).
Each time it looks at the followed folder, the daemon brings a long `MEMORY.md` under what a session loads: `brain_note::memory_trim` plans which of the oldest entries move into `_brain_<kind>.md` beside it, and drops from those files what the memories no longer bear out, so the files are the only record of what moved.
Copies go to `memory-trim/` first, brain's files are written before the index, and each write happens only over what was read.
See `docs/omit/specs/2026-12-06-memory-index.md`.
