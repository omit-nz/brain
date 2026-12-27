# brain-money

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`.

## Process

Money as a kind, in the `money` namespace of `brain.db`, above `brain-index` beside `brain-hours` (designed in `docs/omit/specs/2026-12-21-brain-money-kind-design.md`).
One record per transaction read from a CSV the person downloaded from their bank: the calendar day the bank printed (never a moment in UTC), its ISO 4217 currency, a signed amount in integer minor units of that currency (money in positive; a yen is one unit, a dinar of Kuwait a thousand), the description, the account label the person chose (never the account number) and the bank's own transaction id where the export has one.
No float is used from the file to the totals.
Every import names its account, a label folded to lower case.
A file's layout is found by its header row within its first 20 records, from a mapping the person or their agent named once and that is kept for that exact header and that account together; a header and account no mapping names are refused, never guessed, a row whose date or amount cell holds a digit and no letter is refused as a header, and a mapping that differs from the one kept, for an account that holds records read by that layout, writes nothing.
A mapping reads one signed amount column, one with spending printed positive (a card export), or a debit and a credit column of positive figures, to one signed figure.
A file is read as UTF-8, with the bytes in it that are not UTF-8 read as Windows-1252; a row that does not fit its header, or is in another currency than a `Currency` column says, is refused, and so is a row whose date cell holds no digit (a summary line, empty or words), by its line alone; a row the bank marks pending is left out (it, and a row that does not fit its header, is answered before its date is read, so a bad date in either refuses nothing), and a date with a digit that does not read in the mapping's format, a line break in any cell, the header's included (a quote left open across rows), an empty id where the mapping names an id column, or a column named twice refuses the whole file; a refused row is named by its line as the person counts it.
Each record keeps the header of the layout it was read by, and a file is refused wherever its account holds another layout's record on a day inside the file's days, whichever layout is new; once the file is read into rows, with no lock held, one transaction looks at the switch again, looks up the kept mapping and everything held, and writes.
A row with a bank id is kept once per account and id; an id twice in one file, or held with another day, amount or currency, refuses the file; a row without one is matched on its account, day, currency, amount and its description folded (lower case, one space, a masked card number left out), and of the rows a file holds alike only as many as the record lacks are added, so overlapping exports come to the same record whatever their order.
Categories are the person's rules, tried in order, the first whose words stand together in a description wins, worked out when read; a rule with no category marks a transfer between the person's own accounts, left out of money in and out; what none places is uncategorised.
A category is netted, so a refund takes from its spending.
Totals are by calendar month or ISO week and by currency, never summed across currencies; for an assistant, `Totals::folded` leaves out a month of fewer than three transactions, folds categories of fewer into other, and where a side (in or out) of the month or a bucket stands for one or two transactions gives the month and every bucket as net and count only; a row of 0.00 counts for nothing, and a month left out is named with no figure.
Money is off until the person's yes in a window (`brain money on`, a command left out of the help until money is public), and that yes keeps records only: the `money` tool is listed and answers only after a second yes in a window of its own (`brain money assistant on`, only while money is on), which money off takes back in the same statement.
An answer in either window that is not yes writes nothing.
Both offs are written into every copy in one pass; it refuses to turn on or import while brain's data folder is inside a synced folder (by name, in any case, with links followed: iCloud, CloudStorage, Dropbox, Google Drive, OneDrive).
`brain money remove` deletes records here, tries to empty the live write ahead log (saying, each time, when a reader keeps it from emptying) and, through `scrub::in_every_target`, in every daily copy and archived store.
The writer's start migrates the namespace beside hours and work; an older brain does not judge it.
`Money::numbers` gives the ISO week holding a day, by currency and category, and the twelve months up to today's month, in plain integers, for a later dashboard; nothing sends them anywhere.

@../../processes/databases.md

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-money`
