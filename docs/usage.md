# Usage counts

omit looks at usage, never at notes.

brain counts how it is used, as numbers only, so omit can see what is working and what is not. The counts live in `activity.db` in brain's data folder, on your machine.

## What is counted

Each count is a kind of event, the door it came through and a number, per day:

- questions asked of the brain, by front door (Claude Code, Claude Desktop, the CLI);
- answers that drew on a kept note;
- captures written, kept and skipped; corrections; gaps logged and gaps later filled;
- search speed, in four bands (under 100 ms, under 300 ms, under a second, longer);
- daemon errors by kind (indexing, embedding, watching the vault, sending, updating).

Later parts of brain add answers from a colleague's note, notes due and reviewed, recalled notes and reflex verdicts, and the version running.

## What is never counted

Note text, titles, search or prompt text, names, email addresses, file paths, app or window names, URLs and screen text. No count carries a person's identity. omit sees how many people were active, never who.

A question no note answered is kept as a gap, with its words, so brain can tell you when a note answers it later. A question asked again while its gap is open, whatever the case of its letters A to Z or the spaces around it, and from whichever AI tool, is the same gap, listed once under the day it was last asked and counted once, on the day it was first asked. Gaps stay in `activity.db` on your machine; no report reads them.

When an AI session finds that brain missed, buried, misdated or got wrong something, its `report_miss` call keeps a miss in `activity.db` too: the search, what the session expected, what was true and where the truth lives, in the session's words. Misses stay on your machine until you delete `activity.db`, no report reads them, and they change no note. `brain misses` lists them, and `brain misses cases` turns them into search test cases.

`activity.db` also keeps the slips: asks posted in a room for a session that was never shown them, or shown and never answered ([rooms.md](rooms.md)). Each holds the ask's room, its author, who it was for, when it was posted, its first line and its path, and for one an AI session reported, what it said went wrong. Slips stay on your machine and no report reads them.

`activity.db` also keeps stuck work: the items brain watches for an event that has not come (your need files, the sessions that own work, and items a source puts), how long each expected event took before, and the stalls raised when one is overdue ([rooms.md](rooms.md)). An item marked private is never named in a stall, in `due` or in `due --json`. Stuck work stays on your machine and no report reads it. Of your open sessions, the first to take a turn hears a stall raised to you, once, as one line (the one the brief opens with is not said again, and no other session says it); a background job hears none. A brain older than the one that made these tables refuses the store as newer rather than read it, and `due` and the brief on a store this brain has not updated yet show no stalls and change nothing.

## Seeing the counts and switching sending off

`brain usage` says whether sending is on and where to, then today's counts, one `kind  door  n` line each, then every report sent: its day, when it was made and what came of it, the report exactly as it left, and its signature.

Sending is on by default. `brain usage off` stops the sending and keeps counting on this machine only; `brain usage on` turns sending back on. A day that had sending off for any part of it is never sent, and nor is any day before it, so counts made while off stay on this machine after you switch back on. The setting lives in `config.toml` under `[usage]`, and brain reads it before every send, so a running daemon stops at its next one; if you change it by hand rather than with `brain usage off`, only the days up to the last send that found it off are held back. Running `brain init` again keeps the setting.

A count that cannot be saved never stops what you were doing: brain says so in one line and carries on.

## What leaves, and when

One report per closed day, a JSON object with these fields and no others:

- `v`: the report format, 1.
- `workspace`: the public half of a key brain made for this install, kept in `usage.key` in its data folder (on macOS and Linux readable by you alone; on Windows it takes the folder's permissions, which are yours by default). It tells one install's days apart and names no one.
- `day`: the day counted, as `2026-11-24`.
- `version`: the brain version that made the report.
- `people`: 1 if brain was used that day, else 0. brain's own errors do not count as use.
- `counts`: each count of the day, as `event`, `door` (null when it has none) and `n`, plus `notes_due` when it is above 0: the number of your notes whose review date had come by that day, read from the index when the report is made, so a note reviewed since then is not in it.

The report is signed with the install's key, and the signature travels beside it in a `brain-signature` header, so omit can tell a report was not changed on the way.

omit's endpoint keeps the report's fields and the date it arrived, and nothing else of the request: no request logs, no address, no time of day. Your address is used only for a rate limit: past about 30 requests a minute from one address (one IPv6 network), the endpoint answers 429, and brain tries the day again at the next run. The endpoint runs on Cloudflare, which sees your address as it does for any site it serves.

The daemon sends at start and then hourly; today is never sent, only days that have ended. A run looks back seven days at most, from the first day anything was counted, so a laptop that was offline for a week sends each missed day once when it is back. Older days are never sent.

Before a report is sent, it is written to a usage ledger in `activity.db`, and a day is only ever sent as those ledgered bytes, so a retry repeats exactly what you can read in `brain usage`. A day omit accepted, or refused as a bad report (400, 401, 413 or 422), is never sent again; if brain stops after omit accepted a day but before it recorded that, the next run sends the same bytes again, and omit keeps them once. Any other answer, or none, leaves the day to be tried again at the next run, and that run stops at the first failure, waiting at most 10 seconds. A day that keeps failing holds back the days after it, and once it is more than seven days old it is never sent. brain follows no redirect, so a report reaches only the endpoint in your config.
