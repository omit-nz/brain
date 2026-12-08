# report_miss: a session tells brain what it missed, and each report becomes a search test case

Status: spec, not built. 7 December 2026. Written against `origin/main` at `42a9a6d`. One cold review, its findings folded in.

## Why

Every session on a person's machine finds out, sooner or later, that brain's answer was not enough: a fact it needed was never shown, or shown so low it was not read, or shown as current when it had been replaced. Today that knowledge dies with the session. The search test set that guards releases (`scripts/eval-search.py`, `docs/release.md` step 2) grows only when someone writes a case by hand.

The first real case: two sessions proposed a consent step for an app that already had one. Asked about it, brain returned the fact only at ranks 6 (a note on the consent design) and 10 (a room post saying it worked), under five room posts about the same app, and no note said the consent screen had shipped.

## Vision

Serves principle 7 (a recall regression is a top bug, and every stale or wrong answer becomes a case in the test set): this is how they become cases without a person writing them. Serves 3 (no commands): the normal path is an agent tool the server instructions tell every session to call; the command exists for tests and power users. Keeps 5 (nothing written into notes brain did not create): a report is kept in brain's activity store and touches no note. Keeps 2: one SQLite insert on the MCP thread pool, nothing added to a hook or a search.

## Done means

1. An MCP tool `report_miss`, called once, records a report in `activity.db`: the query the session ran, what kind of miss it was, what it expected brain to give, what was true, and where the truth lives. The vault is byte for byte the same after it.
2. `brain misses report ...` does the same from the command line (door `cli`), and `brain misses` lists reports newest first (`--json` for scripts).
3. `brain misses cases --into <cases.jsonl>` appends one case in `eval-search.py`'s format for every report not already in that file, and nothing else. Run twice, the second run appends nothing.
4. A case whose truth lives in a note brain indexes is measured by `eval-search.py`: the note must be in the top 5. A case whose truth lives outside the notes is kept in the file and reported as not measured, with a status saying why.
5. The server instructions tell every session to call `report_miss` when it learns brain missed, buried or misdated something.
6. `scripts/miss-e2e.py` reports a given miss into a throwaway brain home over a given vault, folds it into a scratch copy of a cases file, and runs `eval-search.py` on the copy with the built binary. Run on the first real case, the new case fails.

## Not goals

- No edit to any note, and no note written. When the truth belongs in the notes, the reply tells the session to offer capture (or correct, for a wrong note), which the person agrees to as today.
- No sending. Reports stay on the machine (see "Sending, later").
- No change to ranking. The fix for the first case is a second pull request (below).
- No relevance feedback: a report does not lift its note in later searches. It would turn reported cases green by grading search on its own answer key.

## Why not widen correct or confirm

`correct` writes a correction note into the person's inbox, says a named note is replaced, and is called only when the person agrees. `confirm` sets a note's review date when the person says it still holds. A miss is about brain, not about the person's notes: most misses have no wrong note to name (the first case had none), and the session that sees one should not need to stop the person to say so. Both stay as they are; `report_miss`'s reply points to them when a note is the cause.

## The tool

`report_miss`, description: "Tell brain it missed, buried, misdated or got wrong something you then found elsewhere, so it becomes a case in brain's search test set. Changes no note; no need to ask."

Arguments:

- `query`: the search brain was asked, as asked.
- `kind`: `missing` (not shown, or not in the first five), `stale` (shown as current but replaced), `wrong` (shown and untrue).
- `expected`: what the session needed brain to tell it.
- `truth`: what was true.
- `source`: where the truth lives: the note that holds it, by id or path in the vault, when one does (the best one, even if it says less than the whole truth), else a file path or a link.
- `shown` (optional): the id or path of a note brain showed that was stale or wrong.

The text arguments are recorded in the call trace as their length (`calls::counted`), as `capture` and `correct` are; `kind` is kept as given.

Reply: "Recorded as miss <n>; it joins brain's search test set." Then, when `source` is not a note brain holds: "If the truth belongs in their notes, offer capture." When `shown` names a note: "If they agree it is out of date or wrong, offer correct on it." A `source` or `shown` that names no note is not an error: the report is kept as the session gave it.

## The store

A new activity migration, `0003_misses.sql`:

```
CREATE TABLE misses (
    id INTEGER PRIMARY KEY,
    at TEXT NOT NULL,
    door TEXT NOT NULL,
    kind TEXT NOT NULL,
    query TEXT NOT NULL,
    expected TEXT NOT NULL,
    truth TEXT NOT NULL,
    source TEXT NOT NULL,
    shown TEXT
);
```

Each store names itself: the first report writes a random id under `meta` key `store`, so a report is `<store id>/<n>` wherever it is folded (several machines, a throwaway home). The migration moves `activity.db` to a version an older brain still running refuses, so its counts and gaps pause until it is restarted, as every migration does. `activity.db` is kept when the index is rebuilt; nothing but `brain misses` reads `misses`, and the usage report gains no field. Reports stay until the person deletes `activity.db`, as gaps do (my call: a report is the person's own sessions' words about brain, kept on their machine; a note removed later leaves its path in a report, as a gap keeps its question). A report holds text a session wrote, which may quote a note: it stays on this machine, as a gap's question does. `docs/usage.md` and `docs/traces.md` say so.

## Reports as cases

`brain misses cases` prints one JSON line per report, oldest first; `--into <file>` appends those whose `report` is not already in the file and prints how many it added. Each new case takes the file's highest numeric `id` plus one. One maintainer folds at a time; two runs at once can append a report twice, which `eval-search.py` refuses (an id or report used twice stops it), so nothing is measured wrong. A case:

```
{"id": <max+1>, "added": "<day of the report>", "from": "report_miss, <door>", "report": "<store>/<n>",
 "question": <query>, "expect": [...], "must_not_present_as_current": [...],
 "kind": <kind>, "expected": <expected>, "truth": <truth>, "source": <source>, "confirmed": false}
```

- Notes are resolved when the cases are made, against the vault and index of the brain home `brain misses cases` runs in. `expect` is `[path]` when `source` names an indexed note there (an id, a vault path, or an absolute path inside the vault, written as the vault path), else `[]`. The MCP reply resolves the same way at report time, only to choose its advice.
- `must_not_present_as_current` is `[path]` when `shown` resolves to a note, else `[]`.
- Every case with `expect` empty carries `"status": "its source is no note brain holds"`, which `eval-search.py` prints beside "not measured"; it measures no case without an expected note unless it is `must_not_be_gap`.
- `confirmed: false`: no person has checked the label. `eval-search.py` reads only the fields it knows.

A note can move after its case is folded (an inbox note kept into a folder). `eval-search.py` stops the whole gate when a case names a note that is not there. For a case with a `report` whose expected note has moved, it says "case <id>: not measured (its note has moved)" instead and goes on; a must-not note that moved is dropped from its case alone; a hand-written or required case still stops it, as now.

The cases file stays private and outside the repository, as `docs/release.md` says.

## The proof script

`scripts/miss-e2e.py --cases <cases.jsonl> --query <q> --source <note> [--expected <e>] [--truth <t>] [--vault <dir>] [--data <dir>] [--binary <path>]`: builds `brain` unless given one and makes its throwaway brain with the gate's own `home()` from `eval-search.py` (a copy of the vault, a backup of the installed index), so the two never drift. A source given as a path into the real vault names the same note in the copy. It reports the miss, folds it into a copy of the cases file with `brain misses cases --into`, prints the new case's id, then runs `eval-search.py` on the copy, `--candidate` and `--last` both the built binary, so a red case shows as `fail` and blocks nothing; the script exits as the gate does. The query and source are arguments: the script holds no one's notes. Its test, `scripts/miss-e2e.test.py`, runs it against a stand-in brain in CI.

## The fix, a second pull request

The first case was in the results at rank 6 (a note) and rank 10 (a room post), below five room posts. Its report names the note at rank 6 as `source`, so the case asks for that note in the top 5. A second pull request from the same work, test first, with that case red first and judged by the whole search set (no case regresses), names two defects apart:

- (a) room posts outrank notes for a fact question: the ranking change it makes.
- (b) no note records that something shipped, so the only true answer was a room post: a capture gap. It says where a "shipped" fact should come from (merged pull requests, say) and leaves building it to later work.

## Sending, later

A later step could add a count of reports per kind and door to the usage report, which is opt-in and holds counts only, never a query, truth or source. Not built here.

## Left to the builder

The list's columns and where the case-building code lives (a `misses` module beside `gaps.rs` is the default). The CLI flags are the script's; they change together.
