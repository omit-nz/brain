# brain money: money as a kind, read from the person's own bank exports

Status: designed 21 December 2026; revised the same day after an outside design review (round 1, below). Slices 1 and 2 are built on `feat-money-kind` (draft); slices 3 and 4 are not built. Written against `origin/main` at `af08b99`. This repository is public: every name, amount and account number here and in the fixtures is invented.

## Vision

The numbers are the principles of `VISION.md`.

- Joins what the person already uses (1): the person's bank already gives them a CSV export. brain reads that file where the person keeps it and moves nothing. It sets up no ledger the person has to keep.
- Never in the way (2): an import is one short transaction over one file. Nothing runs in a hook, a save or a session start, and nothing is said until someone asks.
- No commands for the person (3), bent until slice 4: slice 2's normal path to read is the `money` agent tool, but importing, the yes and removal are `brain money` commands, and rules are set in slice 3's. Slice 4 gives each an agent tool or a window. The feature is not done until slice 4 lands, and the PR says so.
- Make it work first (4): the generic mapped parser and the record come first, proven end to end on invented files. Named bank layouts come after, one at a time, each with its own fixture.
- Local first (5), bent until the store is encrypted: records live in brain's own record (`brain.db`), never in a note, never in a synced folder, in files only their owner can read, and never leave the computer. omit never sees a figure. The `money` tool gives the person's own AI vendor folded totals and counts only. `brain.db` is not yet encrypted at rest, because brain has no store encryption on main yet; money adds no mechanism of its own and the slice that makes money public waits on it (Open 5).
- Consent first (6): money is off until the person says yes in a window, as hours are. Off is written into every daily copy, so a restore never turns it back on. A removal is the person's own command and scrubs every copy. A transfer between the person's own accounts is only ever what the person's own rule says.
- Say only what a release does (8): nothing public names money until the release that ships slice 4; until then the README says nothing of it.
- Model agnostic (9): no model reads a statement. Parsing, keys and categories are plain rules, so any assistant can ask the tool.

## What it does

A sole trader downloads a CSV from internet banking. brain reads it on their computer and keeps one record per transaction. Their AI assistant can then answer "what did I spend on fuel last quarter" from totals, and a dashboard can later take the weekly numbers. Raw statement files stay where the person keeps them; brain keeps only the records.

### The kind

A transaction record: the day (a calendar date, as the bank prints it, never a moment in UTC), the ISO 4217 code of its currency, a signed amount as an integer count of that currency's minor units (money in is positive; a yen is one unit, a New Zealand dollar a hundred, a dinar of Kuwait a thousand), the description as read, the same description folded for matching, the bank's own transaction id where the export has one, the account label the person chose (never the account number), and when it was imported. No float is used anywhere on the path from the file to the totals.

### Where it lives

A `money` namespace of `brain.db`, in a new crate `brain-money` above `brain-index`, beside `brain-hours`.

The brief asked for a database file of its own, "as brain-hours". `brain-hours` no longer has one: the storage consolidation (`2026-12-11-storage-consolidation-design.md`, locked) folded `hours.db` into `brain.db` as the `hours` namespace and locked brain's own files at `brain.db` and `cache.db`. A fourth file would need its own copies folder, restore, fold and scrub, all of which `brain.db` already has. So money takes its own tables in `brain.db`, and gets from it, unchanged:

- Daily copies: the daemon's numbered copy of `brain.db` (`brain_index::copies`, seven kept) carries the money tables.
- Removal that scrubs every copy: `brain_index::scrub::in_every_target`, as `Hours::client_remove` uses, runs the same delete in every copy and archived store after the live change commits.
- A restore that never turns money back on: off is written into every copy, as hours' switch is.
- Made and migrated only by the writer: the daemon's `writer_index` names the namespace beside hours; every other open is `open_made`, and a store the writer has not migrated yet is `Updating`.
- Owner only: `db::open` makes brain's data folder `0700` and `brain.db` `0600`, and `copies::copy_today` makes `brain-copies` `0700`, on Unix; on Windows the data folder is under `%LOCALAPPDATA%`, whose access list is the user's. A test pins this for money.
- Off any synced folder: brain's data folder is the system's local data folder (`~/Library/Application Support` on macOS, `%LOCALAPPDATA%` on Windows, `~/.local/share` on Linux), none of which a stock system syncs. `BRAIN_HOME` can move it, so money refuses to turn on or import while a part of the data folder's path names a sync folder (iCloud's `Mobile Documents`, macOS's `CloudStorage`, `Dropbox`, `Google Drive`, `iCloudDrive`, `OneDrive`). It is a guard on names, not a wall.

An older brain does not know the namespace and opens `brain.db` as before: `db::Applied` judges only its own namespaces' steps. A release before named steps (0.9.0 and earlier) counts every step in the file and refuses it as newer, as it already does for hours.

This is recorded under Open with the recommendation to keep it.

### Reused

| From | What money takes |
|---|---|
| `brain-hours` | The crate shape (a store struct over `open_made`, `transaction`, a `settings` table), the switch (`Unasked`, `On`, `Off`; off reaches every copy), removal through `scrub::in_every_target`, the yes in a window (`hours_cmd::on`), the read tool beside a CLI, and the rules tried in order where the first that decides wins. |
| people (`brain_index::people`, `brain/src/people.rs`, `0003_people.sql`) | A kind with records of its own in brain's store, not a note; a CLI under the kind's name; consent read in one place that fails closed. |
| `brain/src/import/provider` | One reader per source behind a shared entry point, the same input giving the same result, so a second import finds nothing new; no network and no model. Money's layouts follow the same split: one parser per layout behind one `read`. |
| `brain_index::copies`, `scrub`, `db`, `brain_platform::fs` | Copies, scrub, migrations and the owner only folders and files, unchanged. |

### Import

`brain money import <file> [--account <label>]` reads one CSV.

- **Detect by header, refuse what is unknown.** brain looks through the first 20 lines for a header row it knows: a named layout's (slice 3) or one the person or their agent mapped before. A file whose header matches nothing is refused with what to do, and nothing is written. It never guesses a column.
- **The generic mapped parser first.** `--date <column> --date-format <format> --amount <column> --description <column>[,<column>] --currency <code>` name the columns by their header text, with `--id <column>` where the export has a transaction id. `--date-format` is one of `d/m/y`, `d/m/yy`, `y-m-d`, `y/m/d`, `d-m-y`. The mapping is kept against the exact header row, with the account label as its default, so the next file with that header is detected with no flags. Preamble lines above the header are passed over.
- **Signs.** Bank layouts differ, and the mapping says how, never the figures: one signed column with money in positive (`--amount`); one with spending printed positive, as a card export prints it (`--amount` with `--spend-positive`); or a debit and a credit column (`--debit` and `--credit`), each read as a positive figure, the amount being credit less debit, a row with both empty refused. Every layout ends as one signed amount.
- **Amounts.** An optional sign, digits with optional thousands commas, an optional point and at most as many decimals as the currency has (more only when they are zeros), an optional leading currency sign. Anything else refuses the row. The currency is one ISO 4217 code for the file; a code not on the list is refused.
- **Never counted twice.** A row with the bank's id is kept once per account and id. A row without one is matched on its account, day, currency, amount and its description folded: lower case, one space between words, and a masked card number (four or more of digits, `*`, `x` and `-`, with a `*` or an `x`) left out, since a bank prints those differently from one export to the next. Of the rows a file holds alike, only as many as the record does not already hold are added: max(0, rows in the file less rows held). So overlapping exports converge whatever their order, and the order of a day's rows never matters. Two same-day coffees for the same amount are two records in every export that holds both.
- **What it says.** Rows read, added, already held, refused; never an amount or a description. A refused row is named by its line number only.
- **Off until the yes.** While money is not on, an import refuses and writes nothing.

### Named NZ layouts (slice 3)

Each bank layout a bank documents publicly gets a parser and an invented fixture in its exact column order. As of 21 December 2026 only one is documented by the bank itself: BNZ's "Transaction History CSV Full data" for Internet Banking for Business, in the bank's IB4B CSV comparison table: 13 columns starting `Date,Amount,Payee,Particulars,Code,Reference`, DD/MM/YYYY, one signed amount, the header on the first row (its "Reports CSV" variant adds three lines above and a footer below). Slice 3 copies the header from that table, word for word, before it writes the parser. ANZ, ASB, Westpac and Kiwibank say a CSV exists and name no columns; third party converters describe them, but that is not the bank speaking. Those stay on the mapped parser, which remembers a header after its first mapping, until a layout is confirmed from the bank's own page or a person's own file. See Open.

### Categories and transfers

Rules the person sets: a word or words in the description place a transaction in a category. Rules are tried in the order they were added, and the first whose words appear together in the description (case and punctuation ignored) wins. What no rule places stays uncategorised; nothing is guessed. Categories are worked out when read, not stored on the record, so a new or removed rule applies to every record at once.

- **Transfers.** A rule with no category marks what it places as a transfer between the person's own accounts. A transfer is in neither money in nor money out; a period counts its transfers apart and never sums them. brain never guesses one, not even by matching a debit in one account with a credit of the same amount in another: until the person's rule says so, it is what it looks like.
- **Refunds.** A category is netted: its transactions are summed with their signs, so a refund placed in the category of what it refunds takes from that spending, and a category whose refunds outweigh its spending in a period shows as money in. Uncategorised is not netted, since it holds income and spending together, so a refund no rule places counts as money in.

### Read side

- Totals are by period and currency: a whole calendar month (`2026-11`) or an ISO week (`2026-W49`), worked from the calendar day alone. No total ever sums two currencies.
- `brain money` (slice 3) prints totals by month, currency and category to the person at the keyboard. `brain money lines [--month 2026-11]` (slice 3) prints the transaction lines, and only to a terminal: piped or captured, it refuses. That keeps an agent's shell from reading lines by the back door; it is a guard, not a wall, and the spec says so.
- The `money` tool, read only, answers whole calendar months only, `from` and `to` given as `2026-11`; a window of days or a week is refused. Per month and currency it returns money in, money out, the count and the transfers counted, by category, folded: a month of fewer than 3 transactions in a currency is left out, a category of fewer than 3 is folded into `other`, and while `other` holds fewer than 3 the next smallest category joins it. So no difference of two figures the tool shows stands for fewer than 3 transactions. Never a line, a description or an account label's transactions one by one.
- Money figures never go into a note by themselves. Nothing in brain writes a money figure to the vault, a log, stderr, the activity record or the call record (the call record keeps a tool's arguments, never its reply).

### Decision: may the AI see lines?

Recommended, and taken: the tool returns folded totals by whole month, currency and category, and counts, only. A line reaches the AI only when the person asks for it and says yes in a window that names the period and how many lines (slice 4); that yes covers one reply. Why: the totals answer the money questions a sole trader asks an assistant (what came in, what went out, where), while a line carries a counterparty's name and a reference, which is another person's detail (principle 6). With the folding, no figure the tool gives stands for one transaction alone.

### Dashboard feed

`brain_money::Money::numbers(today)` gives the ISO week holding `today`, a calendar day (Monday to Sunday, by the record's calendar day, never through UTC): per currency, money in, money out, the count and transfers, by category; and the same for each of the 12 months up to it. Plain `i64` minor units and counts, no float, no text but category names, currency codes and period labels. The dashboard reads on the person's computer, so its figures are not folded. Nothing pushes them anywhere in this work.

### Removal

`brain money remove --account <label>` or `brain money remove --all`, typed by the person: the records go from `brain.db` and from every copy. `brain money off` stops imports and writes off into every copy; what was imported stays until removed.

## Round 1: the outside review, taken and refused

An outside design review came back on 21 December 2026. It is a model's output, not the maintainer's ruling, so each point was judged here on its own.

1. **Dedupe by the bank's id, else by a folded description and counts.** Taken. It replaces the per-day counter, which kept rows apart by their place in a day and so missed a row whose description drifted between exports. The masked card number is the one noise left out, by the shape above; a suffix a bank adds in words is kept, since it is the same in every export. Two limits are kept and said: two exports that each hold part of one day and no row in common lose the second file's alike rows (bank exports run by whole days, save the day of download, and a later whole-day export holds the earlier part, so they converge); and a row read with an id and the same row read later without one, under one account, are two records, because a layout gives ids every time or never. The record no longer carries the hash of the file it came from: with counts, a record belongs to no one file. Test: `overlapping_exports_converge`, with `a_bank_id_is_the_key_where_the_export_has_one`.
2. **Fixed calendar buckets and folding for the AI.** Taken, with whole months only. Whole ISO weeks are refused for the AI tool: weeks and months overlap, a month less the weeks wholly inside it gives the days at its edges, and those chained from the first record isolate single days, which the folding of each bucket does not stop. Weeks stay in `numbers` for the dashboard, which reads on the computer. Folding takes a fewest of 3 per category, keeps `other` at 3 or more by folding in the next smallest, and leaves out a month of fewer than 3; uncategorised folds as any category does. What it does not stop: comparing one month's figures before and after a later import or a new rule; the person sets the rules (slice 3), and slice 4's rules tool must face this (Open 6). Lines stay behind the window. Tests: `custom_window_is_refused`, `small_bucket_folds_into_other`, with `ai_tool_returns_totals_not_lines`.
3. **Storage: private, unsynced, out of backups and indexes, encrypted.** Taken in part:
   - Owner only folders and files, and outside synced folders: taken, as in Where it lives. Tests: `money_lives_in_owner_only_files`, `money_lives_outside_a_synced_folder`.
   - Out of backups: refused for `brain.db`. It holds money with every other kind, and money records are business records a sole trader may have to keep for years (seven in New Zealand). The person's own backup is often the only copy off the disk, so excluding it trades a loss for privacy that encryption gives without the loss: once `brain.db` is encrypted, a backup holds only ciphertext. The screen context spec keeps its store out of backups because that store is a 90 day stream of moments; money is a record.
   - Out of indexes: no flag is set. The data folder is under `Library`, `AppData\Local` and `.local/share`, and `brain.db` is a SQLite file, which no stock indexer on the three systems reads for text as far as this review found; macOS's one folder flag is a `.noindex` name, which would move brain's data folder. To be confirmed on each system before slice 4 makes money public.
   - Encrypted at rest: not on main, so money waits. SQLCipher and the keyed opener `db::open_keyed` are PR #279 (open, unmerged); the key store `brain_platform::secret` (Keychain, Credential Manager, Secret Service) is a stub that end-to-end sync's Task 9 fills; the screen context spec (`worktree-screen-context-spec`, unmerged) puts its own store behind both. Money adds no second mechanism. Since money lives in `brain.db`, money is encrypted when `brain.db` is opened keyed through that same opener and key store; keying money alone would need a file of its own, which the storage consolidation refuses. See Open 5.
4. **Currency and calendar dates.** Taken. A mapping names one ISO 4217 code for its file; a code not on the 2025 list is refused; amounts are integer minor units of that currency, with its decimals from the list (0, 2, 3 or 4), never two by assumption; totals are per currency and never summed across currencies. Dates were already calendar dates; ISO weeks now come from the ISO week date of the calendar day. A currency column per row is not taken now: no New Zealand layout found has one, and a later layout entry can add it. Tests: `no_sum_across_currencies`, `week_boundary_is_calendar_not_utc`, with `amounts_are_signed_integers_in_cents`.
5. **Signs, transfers, refunds.** Taken. Debit and credit columns move from slice 3 into the record, beside spending printed positive; each layout's sign is what its mapping says, never inferred from the figures. A debit or credit marker column beside an unsigned amount is not taken: no layout found needs it. Transfers are the person's own rule, never guessed. Refunds net within their category; uncategorised does not net, for the reason above. Tests: `transfer_is_left_out_of_in_and_out`, `debit_and_credit_make_one_signed_amount`.

## Not in scope

- Bank connections. An aggregator such as Akahu would be a second source behind the same record shape: a `Feed` beside the CSV layouts that yields the same rows into the same `Money::import`, with the aggregator's transaction id as the bank id. It sends a token and receives figures over the network, so it needs its own spec, its own yes, and a ruling under principle 5. It plugs in at `brain_money::import`, and nothing in slices 1 and 2 assumes a file beyond that call.
- A web panel: the local web host owns views, and reads `numbers`.
- Invoices and tax.

## Open

1. **Which banks' layouts are documented enough to parse.** Recommended: BNZ's business "Full data" layout as the one named parser in slice 3; ANZ, ASB, Westpac NZ and Kiwibank stay on the mapped parser until the bank documents its personal export or the maintainer supplies the header of a real file (headers only, no rows). Taken.
2. **Whether the AI tool may ever return lines.** Recommended: only on the person's yes in a window naming the period and count, for one reply (slice 4); never by default. Taken.
3. **Where a later bank connection plugs in.** Recommended: at `brain_money::import`, as a feed beside the layouts, under its own spec. Taken.
4. **Its own file or a namespace of `brain.db`.** The brief said its own file; the locked storage consolidation says no new files. Recommended: the `money` namespace, which keeps copies, scrub and restore as they are. Taken; the maintainer can reverse it before slice 3, and the tables move whole.
5. **Encryption at rest.** Recommended: `brain.db` is opened keyed, whole, through the screen store's `open_keyed` and `brain_platform::secret`, under a spec of its own once PR #279 and Task 9 land; money ships slices 1 to 3 unannounced, and slice 4, which makes money public, waits on it. Taken; until then the PR and `docs/limits.md` (at slice 4) say the record is owner only but not encrypted.
6. **Rules an agent sets (slice 4).** Rules move transactions between categories, so an agent free to add rules and read totals before and after can isolate a transaction. Recommended: slice 4's rules tool adds a rule only on the person's yes in a window naming its words and category. Taken.

## Slices

Each slice is at most 800 lines of source, merges on its own, and its tests fail on the code before it. Lines of source: Rust and SQL a slice adds under `src` and `migrations`, wiring in other crates included, blank lines, comments, tests and fixtures apart. Round 1 grew the record past what one slice holds beside its commands, so the first slice is split in two: slices 1 and 2 are built on `feat-money-kind`, one pull request with each slice's lines counted apart.

| # | Slice | Source | Tests that fail on the code before it |
|---|---|---|---|
| 1 | The record: `brain-money` crate (namespace, switch, the synced folder guard, mapped parser with signed, spending positive, and debit and credit amounts, ISO 4217 minor units, the bank id and the folded-description count, rules with transfers, netted totals by period and currency, the folding, `numbers` by ISO week), the writer migrating it | 796 | `duplicate_import_counts_once`, `overlapping_exports_converge`, `a_bank_id_is_the_key_where_the_export_has_one`, `unknown_layout_is_refused_not_guessed`, `amounts_are_signed_integers_in_cents`, `debit_and_credit_make_one_signed_amount`, `no_sum_across_currencies`, `week_boundary_is_calendar_not_utc`, `transfer_is_left_out_of_in_and_out`, `small_bucket_folds_into_other`, `off_until_the_yes`, `removal_scrubs_every_copy`, `uncategorised_stays_uncategorised`, `a_mapped_header_is_known_next_time`, `preamble_lines_are_passed_over`, `a_day_is_read_in_its_named_format_only`, `first_rule_wins`, `off_reaches_every_copy`, `numbers_are_plain_integers_by_week_and_month`, `a_brain_without_money_still_opens_the_record`, `money_lives_in_owner_only_files`, `money_lives_outside_a_synced_folder` |
| 2 | The doors: `brain money on`, `off`, `import` (every mapping flag) and `remove`, the `money` tool answering whole months, folded | 240 | `ai_tool_returns_totals_not_lines`, `custom_window_is_refused`, `no_figure_in_any_log_or_note`, `import_is_refused_until_the_yes`, `money_turns_on_only_with_the_yes_in_a_window` |
| 3 | The person's side and named layouts: `brain money` totals (text and `--json`), `brain money lines` to a terminal only, `brain money rule add`, `list` and `remove`, transfer rules among them; BNZ business Full data with its invented fixture, in a layout table so each later bank is one entry and one fixture | about 450 | `lines_print_only_to_a_terminal`, `rules_are_set_listed_and_removed_by_the_person`, `bnz_full_data_is_read_by_its_header`, `bnz_reports_preamble_and_footer_are_passed_over`, `a_named_layout_wins_over_a_mapped_one_with_the_same_header` |
| 4 | The normal path, released once `brain.db` is encrypted (Open 5): the daemon asks the yes in a window when the agent asks to turn money on; a `money_import` tool for a file the person names; a `money_rules` tool whose every rule takes a yes in a window; lines for one reply on a yes in a window | about 600 | `the_yes_comes_from_a_window_the_daemon_opens`, `import_tool_reads_the_file_the_person_named`, `rules_tool_adds_a_rule_only_on_a_yes`, `lines_reach_the_ai_only_after_a_yes` |
