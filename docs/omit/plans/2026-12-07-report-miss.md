# report_miss plan

Spec: `docs/omit/specs/2026-12-07-report-miss-design.md`. Base: `origin/main` at `42a9a6d`. One cold review folded (the plan had been written against the spec before its own review; this text follows the reviewed spec). Every task is test first, one commit each, `feat:` for new behaviour; no version bump here. Tests run through `scripts/test.sh` (it sets `ORT_DYLIB_PATH`), one thread when the load is high.

## Task 1: the store keeps reports (done, 692d5c4)

`0003_misses.sql`; `Activity::report_miss`, `Activity::misses` (newest first), `Activity::store_id` (written once under `meta` key `store`). Tests: kept and listed newest first across a reopen; each store names itself once. Add: `an_activity_store_from_before_misses_gains_the_table` (a db with 0001 and 0002 applied by the earlier list takes a report once opened), which fails if 0003 is listed out of order.

## Task 2: `brain misses` (done, 3eb0491, with these added)

`misses` module in `main.rs`'s tree (not `lib.rs`), `Kind` shared by CLI and MCP. `misses::note` resolves an id (the record id search prints), a vault path, or an absolute path inside the canonical vault root. `misses::cases` folds after the file's highest id, keyed by `<store>/<n>`, oldest first; `brain misses cases` prints the same into an empty set.

Added: the note in the tests lives in a subfolder (`notes/a.md`) so a separator bug shows; stdout ids pinned as 1, 2, 3; a report counts nothing (the day's counts unchanged); `misses report` joins `a_command_before_setup_writes_nothing`; README `## Commands` gains a `brain misses` line (`the_readme_names_the_commands_the_cli_has`).

## Task 3: the MCP tool and the instructions

- `ReportMissArgs`, text fields `calls::counted`, `kind` kept as given. `report_miss` writes the report first, then resolves `source` and `shown` against the current index; a resolve error leaves both advice lines out and the report kept.
- Reply, exactly: `Recorded as miss <n>; it joins brain's search test set.`, then ` If the truth belongs in their notes, offer capture.` when `source` names no note, then ` If they agree it is out of date, offer correct on it.` when `shown` names a note.
- Instructions gain the spec's line after the correct and confirm line.
- Tests: tool list `the_server_lists_the_sixteen_tools`; the pinned `INSTRUCTIONS`; `report_miss` added to `each_tool` (before-setup and nothing-on-disk tests cover it); `report_miss_records_a_report_and_changes_no_note` with each reply exactly, a `shown` naming no note (no correct line, `shown` kept as given), the vault unchanged, the report listed with the MCP door; `calls.rs` pins lengths for text and `kind` as given.
- README: "sixteen tools" at both places, and the tool in the list of what they do.

## Task 4: eval-search.py takes report cases

- `check`: a `report` used twice stops it, as an id used twice does. A case with a `report` whose named note is not in the vault is left out of measuring and printed `case <id>: not measured (its note has moved)`; a hand-written case still stops the gate.
- Tests in `scripts/eval-search.test.py` (CI runs it), in its existing style.

## Task 5: the proof script and docs

- `scripts/miss-e2e.py` (first written as `miss-e2e.sh`; the second review moved it onto the gate's own `home()`, with a test in CI) with the spec's interface (`--cases`, `--query`, `--source` required; `--expected`, `--truth`, `--vault`, `--binary`). The query and note are passed on the command line and stay out of the repo and the PR. A throwaway `HOME` and `BRAIN_HOME` for the `brain` steps only; config written by hand; data seeded by SQLite backups of the installed index; eval-search run with the person's own `HOME`. No CI test (it needs a real vault, its index and ONNX Runtime); `bash -n` and shellcheck only.
- Run once on this Mac on the first case, with `shasum` of the vault's files and the installed data's db files taken before and after: equal, or the script is wrong.
- `docs/usage.md`: reports stay in `activity.db`, beside gaps, and no report reads them (keep the line `rules.rs` checks). `docs/traces.md`: `report_miss`'s text is kept as its length. `docs/release.md` step 2: fold reports with `brain misses cases --into` before the gate.

## Live check

A headless Claude Code rehearsal over a scratch brain home and a scratch vault where a planted fact sits below room chatter: several runs where the session finds the truth in a file outside brain, and a control arm with today's instructions. It passes when the session calls `report_miss` unasked, once, with the note as `source`, and the control arm does not. Before the release, not before the PR.

## Not in this plan

The ranking fix (second pull request, this lane). A retried call can record a report twice; two cases with one question measure the same thing and no deduplication is built. `confirmed` stays the field's name: the public code carries no person's name.
