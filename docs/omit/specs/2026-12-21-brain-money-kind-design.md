# brain money: money as a kind, read from the person's own bank exports

Status: designed, 21 December 2026. Slice 1 is built on `feat-money-kind` (draft); slices 2 and 3 are not built. Written against `origin/main` at `af08b99`. This repository is public: every name, amount and account number here and in the fixtures is invented.

## Vision

The numbers are the principles of `VISION.md`.

- Joins what the person already uses (1): the person's bank already gives them a CSV export. brain reads that file where the person keeps it and moves nothing. It sets up no ledger the person has to keep.
- Never in the way (2): an import is one short transaction over one file. Nothing runs in a hook, a save or a session start, and nothing is said until someone asks.
- No commands for the person (3), bent until slice 3: slice 1's normal path to read is the `money` agent tool, but importing, the yes and removal are `brain money` commands, and rules are set in slice 2's. Slice 3 gives each an agent tool or a window. The feature is not done until slice 3 lands, and the PR says so.
- Make it work first (4): the generic mapped parser and the record come first, proven end to end on invented files. Named bank layouts come after, one at a time, each with its own fixture.
- Local first (5): records live in brain's own record (`brain.db`), never in a note, and never leave the computer. omit never sees a figure. The `money` tool gives the person's own AI vendor totals and counts only; a transaction line reaches it only on the person's yes in a window (slice 3).
- Consent first (6): money is off until the person says yes in a window, as hours are. Off is written into every daily copy, so a restore never turns it back on. A removal is the person's own command and scrubs every copy.
- Say only what a release does (8): nothing public names money until the release that ships slice 3; until then the README says nothing of it.
- Model agnostic (9): no model reads a statement. Parsing, keys and categories are plain rules, so any assistant can ask the tool.

## What it does

A sole trader downloads a CSV from internet banking. brain reads it on their computer and keeps one record per transaction. Their AI assistant can then answer "what did I spend on fuel last quarter" from totals, and a dashboard can later take the weekly numbers. Raw statement files stay where the person keeps them; brain keeps only the records.

### The kind

A transaction record: the day (a civil date, as the bank prints it), a signed amount in integer cents (money in is positive), the description, the account label the person chose (never the account number), the SHA-256 of the file it came from, and when it was imported. No float is used anywhere on the path from the file to the totals.

### Where it lives

A `money` namespace of `brain.db`, in a new crate `brain-money` above `brain-index`, beside `brain-hours`.

The brief asked for a database file of its own, "as brain-hours". `brain-hours` no longer has one: the storage consolidation (`2026-12-11-storage-consolidation-design.md`, locked) folded `hours.db` into `brain.db` as the `hours` namespace and locked brain's own files at `brain.db` and `cache.db`. A fourth file would need its own copies folder, restore, fold and scrub, all of which `brain.db` already has. So money takes its own tables in `brain.db`, and gets from it, unchanged:

- Daily copies: the daemon's numbered copy of `brain.db` (`brain_index::copies`, seven kept) carries the money tables.
- Removal that scrubs every copy: `brain_index::scrub::in_every_target`, as `Hours::client_remove` uses, runs the same delete in every copy and archived store after the live change commits.
- A restore that never turns money back on: off is written into every copy, as hours' switch is.
- Made and migrated only by the writer: the daemon's `writer_index` names the namespace beside hours; every other open is `open_made`, and a store the writer has not migrated yet is `Updating`.

An older brain does not know the namespace and opens `brain.db` as before: `db::Applied` judges only its own namespaces' steps. A release before named steps (0.9.0 and earlier) counts every step in the file and refuses it as newer, as it already does for hours.

This is recorded under Open with the recommendation to keep it.

### Reused

| From | What money takes |
|---|---|
| `brain-hours` | The crate shape (a store struct over `open_made`, `transaction`, a `settings` table), the switch (`Unasked`, `On`, `Off`; off reaches every copy), removal through `scrub::in_every_target`, the yes in a window (`hours_cmd::on`), the read tool beside a CLI, and the rules tried in order where the first that decides wins. |
| people (`brain_index::people`, `brain/src/people.rs`, `0003_people.sql`) | A kind with records of its own in brain's store, not a note; a CLI under the kind's name; consent read in one place that fails closed. |
| `brain/src/import/provider` | One reader per source behind a shared entry point, the same input giving the same result, so a second import finds nothing new; no network and no model. Money's layouts follow the same split: one parser per layout behind one `read`. |
| `brain_index::copies`, `scrub`, `db` | Copies, scrub and migrations, unchanged. |

### Import

`brain money import <file> [--account <label>]` reads one CSV.

- **Detect by header, refuse what is unknown.** brain looks through the first 20 lines for a header row it knows: a named layout's (slice 2) or one the person or their agent mapped before. A file whose header matches nothing is refused with what to do, and nothing is written. It never guesses a column.
- **The generic mapped parser first.** `--date <column> --amount <column> --description <column>[,<column>]` (slice 2 adds `--debit <column> --credit <column>` in place of `--amount`) and `--date-format` (one of `d/m/y`, `d/m/yy`, `y-m-d`, `y/m/d`, `d-m-y`) name the columns by their header text. The mapping is kept against the exact header row, with the account label as its default, so the next file with that header is detected with no flags. Preamble lines above the header are passed over.
- **Amounts.** An optional sign, digits with optional thousands commas, an optional point and one or two decimals, an optional leading currency sign. Anything else refuses the row. With debit and credit columns, the amount is credit less debit, each read as a positive figure.
- **Never counted twice.** Each record's key is the account label, the day, the amount, the description and a counter of the same four within the day, in file order. The same rows imported again, alone or inside a wider export, give the same keys and add nothing. Two same-day coffees for the same amount are two records, since the counter tells them apart.
- **What it says.** Rows read, added, already held, refused; never an amount or a description. A refused row is named by its line number only.
- **Off until the yes.** While money is not on, an import refuses and writes nothing.

### Named NZ layouts (slice 2)

Each bank layout a bank documents publicly gets a parser and an invented fixture in its exact column order. As of 21 December 2026 only one is documented by the bank itself: BNZ's "Transaction History CSV Full data" for Internet Banking for Business, in the bank's IB4B CSV comparison table: 13 columns starting `Date,Amount,Payee,Particulars,Code,Reference`, DD/MM/YYYY, one signed amount, the header on the first row (its "Reports CSV" variant adds three lines above and a footer below). Slice 2 copies the header from that table, word for word, before it writes the parser. ANZ, ASB, Westpac and Kiwibank say a CSV exists and name no columns; third party converters describe them, but that is not the bank speaking. Those stay on the mapped parser, which remembers a header after its first mapping, until a layout is confirmed from the bank's own page or a person's own file. See Open.

### Categories

Rules the person sets: a word or words in the description place a transaction in a category. Rules are tried in the order they were added, and the first whose words appear together in the description (case and punctuation ignored) wins. What no rule places stays uncategorised; nothing is guessed. Categories are worked out when read, not stored on the record, so a new or removed rule applies to every record at once.

### Read side

- `brain money` (slice 2) prints totals by month and category to the person at the keyboard. `brain money lines [--month 2026-11]` (slice 2) prints the transaction lines, and only to a terminal: piped or captured, it refuses. That keeps an agent's shell from reading lines by the back door; it is a guard, not a wall, and the spec says so.
- The `money` tool, read only, returns per month: money in, money out and the count, each by category, with uncategorised counted apart. Never a line, a description or an account label's transactions one by one.
- Money figures never go into a note by themselves. Nothing in brain writes a money figure to the vault, a log, stderr, the activity record or the call record (the call record keeps a tool's arguments, never its reply).

### Decision: may the AI see lines?

Recommended, and taken: the tool returns totals by period and category, and counts, only. A line reaches the AI only when the person asks for it and says yes in a window that names the period and how many lines (slice 3); that yes covers one reply. Why: the totals answer the money questions a sole trader asks an assistant (what came in, what went out, where), while a line carries a counterparty's name and a reference, which is another person's detail (principle 6). One transaction alone in a category is still visible as its total; the description and counterparty are not.

### Dashboard feed

`brain_money::Money::numbers(today)` gives the week holding `today` (Monday to Sunday, by the record's civil day): money in, money out and the count; the same by category for that week; and money in and out for each of the 12 months up to it. Plain `i64` cents and counts, no float, no text but category names and month labels. Nothing pushes them anywhere in this work.

### Removal

`brain money remove --account <label>` or `brain money remove --all`, typed by the person: the records go from `brain.db` and from every copy. `brain money off` stops imports and writes off into every copy; what was imported stays until removed.

## Not in scope

- Bank connections. An aggregator such as Akahu would be a second source behind the same record shape: a `Feed` beside the CSV layouts that yields the same `(account, day, cents, description)` rows into the same `Money::import`, with the aggregator's transaction id as the source in place of a file hash. It sends a token and receives figures over the network, so it needs its own spec, its own yes, and a ruling under principle 5. It plugs in at `brain_money::import`, and nothing in slice 1 assumes a file beyond that call.
- A web panel: the local web host owns views, and reads `numbers`.
- Invoices and tax.

## Open

1. **Which banks' layouts are documented enough to parse.** Recommended: BNZ's business "Full data" layout as the one named parser in slice 2; ANZ, ASB, Westpac NZ and Kiwibank stay on the mapped parser until the bank documents its personal export or the maintainer supplies the header of a real file (headers only, no rows). Taken.
2. **Whether the AI tool may ever return lines.** Recommended: only on the person's yes in a window naming the period and count, for one reply (slice 3); never by default. Taken.
3. **Where a later bank connection plugs in.** Recommended: at `brain_money::import`, as a feed beside the layouts, under its own spec. Taken.
4. **Its own file or a namespace of `brain.db`.** The brief said its own file; the locked storage consolidation says no new files. Recommended: the `money` namespace, which keeps copies, scrub and restore as they are. Taken; the maintainer can reverse it before slice 2, and the tables move whole.

## Slices

Each slice is at most 800 lines of source, merges on its own, and its tests fail on the code before it. Lines of source: Rust and SQL a slice adds under `src` and `migrations`, wiring in other crates included, blank lines, comments, tests and fixtures apart.

| # | Slice | Source | Tests that fail on the code before it |
|---|---|---|---|
| 1 | The record and the mapped import: `brain-money` crate (namespace, switch, mapped parser with one signed amount column, keys, rules, totals, `numbers`), the writer migrating it, `brain money on`, `off`, `import` and `remove`, the `money` tool returning totals | 794 | `duplicate_import_counts_once`, `unknown_layout_is_refused_not_guessed`, `amounts_are_signed_integers_in_cents`, `off_until_the_yes`, `removal_scrubs_every_copy`, `uncategorised_stays_uncategorised`, `ai_tool_returns_totals_not_lines`, `no_figure_in_any_log_or_note`, `a_mapped_header_is_known_next_time`, `preamble_lines_are_passed_over`, `a_day_is_read_in_its_named_format_only`, `first_rule_wins`, `off_reaches_every_copy`, `numbers_are_plain_integers_by_week_and_month`, `a_brain_without_money_still_opens_the_record`, `import_is_refused_until_the_yes`, `money_turns_on_only_with_the_yes_in_a_window` |
| 2 | The person's side and named layouts: `brain money` totals (text and `--json`), `brain money lines` to a terminal only, `brain money rule add`, `list` and `remove`; debit and credit columns; BNZ business Full data with its invented fixture, in a layout table so each later bank is one entry and one fixture | about 400 | `lines_print_only_to_a_terminal`, `rules_are_set_listed_and_removed_by_the_person`, `debit_and_credit_make_one_signed_amount`, `bnz_full_data_is_read_by_its_header`, `bnz_reports_preamble_and_footer_are_passed_over`, `a_named_layout_wins_over_a_mapped_one_with_the_same_header` |
| 3 | The normal path: the daemon asks the yes in a window when the agent asks to turn money on; a `money_import` tool for a file the person names; a `money_rules` tool; lines for one reply on a yes in a window | about 600 | `the_yes_comes_from_a_window_the_daemon_opens`, `import_tool_reads_the_file_the_person_named`, `rules_tool_places_and_uncategorised_stays`, `lines_reach_the_ai_only_after_a_yes` |
