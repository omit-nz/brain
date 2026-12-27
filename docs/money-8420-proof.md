# The "8420" in cache.db: chance or a leak

Verdict: **chance**. The four digits were part of the vault's random id, which brain writes to `cache.db` as text. No money figure reached `cache.db` in any of 36,000 runs, and `cache.db` is finished before the first money row is written.

One part is inferred. The database of the red run is gone, so its bytes were never seen. What shows it is that the vault id is the only place in the file where those digits can turn up, and that the same red came back with no 8420 in the money data.

This is a measurement. No code or test was changed.

## The red run

CI run 52076982219, attempt 2, job 161047180810 (macOS 15), commit a0328b40, 2026-12-27 09:12:43 UTC. The test found `["8420"]` in `data/cache.db`. The money crate, `money_cmd.rs`, this test, and the `brain-index` files that write `cache.db` in this flow (`db.rs`, `fold.rs`, `reindex.rs`, `sessions.rs`, `upgrade.rs`) are the same there as at 6a8c5531, where this was measured.

## What writes to cache.db in this flow

Only `brain init` does.

1. `init` calls `writer_index` (`crates/brain/src/cli.rs:1333`, `crates/brain/src/daemon.rs:353`). It builds the file under another name, then closes it, removes its logs and renames it into place (`crates/brain-index/src/upgrade.rs:408` to `511`, `crates/brain-index/src/db.rs:529`).
2. Turning money on and adding the rule are the test's own writes to `brain.db` (`crates/brain/tests/it/money.rs`, `sql`).
3. `money import` and the `money` tool open `brain.db` alone (`crates/brain-money/src/store.rs:69`, `crates/brain/src/money_cmd.rs:179` and `254`).
4. The MCP server opens `cache.db` with `brain.db` attached (`crates/brain/src/mcp.rs:2464`, `crates/brain-index/src/lib.rs:105`), and in this flow writes nothing to it.

Checked by hash: in 200 of 200 runs (100 with the fixture, 100 with the long figure below) `cache.db` had the same bytes, inode and modified time just before money was turned on and after the MCP server had gone. No `-wal` file held a byte while the server was up.

An amount is also not kept as text. `brain.db` holds it as an integer (`crates/brain-money/migrations/brain_money/0001_money.sql:15`), so a copied database page would not spell "8420", and the export spells it "84.20".

## Table by table

"Empty" means no rows after the flow in the run listed by hand. In all 36,000 runs the file had the same size, and only the bytes listed under "What varies" differed.

| Table in cache.db | What can put digits there | In this flow | Can a money value reach it here |
|---|---|---|---|
| `meta` | `vault`: the vault's id, a version 7 UUID as text (`reindex.rs:735`, made at `reindex.rs:896`). `schema_version`: a count (`db.rs:834`). `rules`: a constant (`reindex.rs:627`). `index_ready`: 1 (`upgrade.rs:503`) | 4 rows. **The id is the only random text in the file** | No |
| `schema_migrations` | Step names such as `0001_index`, and the time to the second (`db.rs:827`) | 7 rows. The one run of four digits in a time is the year | No |
| `notes`, `notes_content`, `links` | Record ids, hashes, sizes, times and words of notes (`reindex.rs:1127`, `1169`, `1178`) | Empty: the vault has no notes | No |
| `notes_fts` and its tables | Words of notes, by trigger (`index2/0001_index.sql:46`) | Fixed settings only | No |
| `skipped` | Paths of files not read, and why (`reindex.rs:619`) | Empty | No |
| `vectors` | Hashes and floats (`embed.rs:310`, `450`) | Empty: no model runs | No |
| `session_exchanges`, `session_records`, `session_seen`, `session_titles`, `session_reads` | Words, ids and times of past sessions (`sessions.rs:504`) | Empty: past sessions are off and there are none | No |
| `session_exchanges_fts` and its tables | Words of past sessions, by trigger | Fixed settings only | No |
| `fence_meta` | `fence_mirror_complete`: 1 (`sessions.rs:1361`) | 1 row | No |
| The other `fence_` tables | Copies of what the person deleted, left out or declined (`sessions.rs:1481`) | Empty | No |
| `reflex_verdicts`, `reflex_picks`, `reflex_verdict_sources` | A hook's words, times and scores (`crates/brain-reflex/src/store.rs:135`) | Empty: no hook runs | No |
| `reflex_meta`, `sqlite_sequence` | Settings and counters | Empty | No |

File names without a folder are in `crates/brain-index/src`, and `index2/` is in `crates/brain-index/migrations`.

Outside this flow there is one known way for a total to get there: with past sessions on, an assistant's answer that quotes a total is kept as words of that session. `brain money remove` says so itself (`money_cmd.rs:241`). It plays no part in this test.

## What was run

A scratch script repeated the test's steps with the debug binary built from 6a8c5531: init, the two settings, the import, the rule, the MCP `money` call, and hanging up. It ran on Linux, 12,000 times for each fixture, with new folders each time. It searched the raw bytes of every file, and every value of every table, once while the MCP server was up and once after it had gone. The real test was also run 5 times and passed each time.

| Run | Fixture amount | Runs | Runs with "8420" in cache.db | Runs with "9215" in cache.db |
|---|---|---|---|---|
| 1 | 84.20, as committed | 12,000 | 2 | 2 |
| 2 | 73.60, so no 8420 anywhere in the money data | 12,000 | **1** | 1 |
| 3 | 739182645.07 | 12,000 | not searched for | not searched for |

Run 3 looked for the long figure as `73918264507`, `739182645.07`, `739182645` and `739,182,645.07`, and as the integer's bytes.

- In `cache.db`: **0 of 12,000**.
- In every other file outside `brain.db`: **0 of 12,000**.
- In `brain.db`: 12,000 of 12,000, as the integer in `money_transactions.amount` and its index. That is where it belongs, and it shows the search works.

In 100 further runs the net total the `money` tool gave was in no file.

No `-wal`, `-shm` or `-journal` file was there at either search, in any run.

## Every hit in cache.db

All six are in page 64, a table leaf page, in the live value `meta.value` where `key` is `vault`. Each was at the same offset at both searches. The next thing in the page is the neighbouring row, `schema_version`.

| Run | Found | Byte offset | Bytes around it (`.` for a byte that does not print) |
|---|---|---|---|
| 1 | 8420 | 262117 | `a534-7686-bacb-2d4618420f0f...).schema_versi` |
| 1 | 8420 | 262120 | `3-74c4-aab4-173ac7838420...).schema_version7` |
| 1 | 9215 | 262112 | `b6d2-3cc7-76f0-aea3-9215277ac65e...).schema_` |
| 1 | 9215 | 262119 | `f5-7272-bd6c-e09668592156...).schema_version` |
| 2 | 8420 | 262107 | `t01a2b6d8-2cc8-76f0-8420-37b0098c4152...).sc` |
| 2 | 9215 | 262107 | `t01a2b6dc-b982-703b-9215-8beed35dae0b...).sc` |

In runs 1 and 2, "8420" or "9215" was in `cache.db` exactly when it was in that run's vault id, 24,000 times of 24,000.

## What varies

Comparing the whole file byte by byte within each of the 12 workers' runs, only two places ever changed:

- bytes 7895 to 8190, the clock digits of `schema_migrations.applied_at`
- bytes 262094 to 262123, inside the vault id (it is at 262088 to 262123)

With the id taken out, the four digit runs in the file were the same in all 36,000 runs: 0001, 0002, 0003, 0004, 0005, 1970 and 2026. The id is the only place an "8420" can come from.

## The expected rate

The id has 36 characters. Its last two groups are random but for the first character of the fourth group, which is 8, 9, a or b. "8420" can be:

- the whole fourth group: 1 in 16,384
- at any of 9 places in the last group: 9 in 65,536

That is 13 in 65,536, or **1 in 5,041 runs**. The second group is the clock's low 16 bits, which adds 1 in 65,536 averaged over time, for 1 in 4,681 in all.

- Expected in 12,000 runs: 2.6. Seen: 2 in run 1 and 1 in run 2.
- As a wider check, over all 36,000 ids the mean rate in the last two groups for a four digit figure starting with 8 or 9 was 1 in 4,980, against the 1 in 5,041 worked out.

In the red run the id was made between about 09:12:43.2 and 09:12:43.7. Every id made then starts `01a2b6c6-0fc0` to `01a2b6c6-11a4`, which holds no 8420. So the digits were in the random groups.

This also fits what was and was not found. A UUID can spell "8420" but never "84.20" or a shop name, and a second figure such as "9215" in the same id would be rarer still.

## Also seen: the test can go red by chance in traces.db

The test reads `traces.db` too. That file holds a random run id and span id as text (`omit-agent-trace` 0.1.0, `src/store.rs:494`), so it hits more often than `cache.db`.

| Run | "8420" in traces.db | "9215" in traces.db | Runs the test would fail on either word, in any file it reads |
|---|---|---|---|
| 1 | 7 | 9 | 20 of 12,000 |
| 2 | 9 | 9 | 20 of 12,000 |

So about 1 run of this test in 600 goes red with no leak. The rate is the same with 84.20 in the fixture and without it. Run 3's figure never hit by chance.

## Limits

- The loops ran on Linux, not macOS. `db.rs`, `lib.rs`, `reindex.rs`, `sessions.rs` and `upgrade.rs` in `brain-index` hold no code for one system alone, but the rate was not measured on macOS.
- The red run's own `cache.db` was never seen.
