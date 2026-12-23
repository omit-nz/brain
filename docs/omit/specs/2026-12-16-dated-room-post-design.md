# brain: a room post with a time on it

- Rev 5. Date: 2026-12-16. Target repo: `brain`, read at `origin/main` `5d272aed`. One PR. A feature, so a minor version bump.
- Public-repo safe: no names, lanes or clients from any real vault appear here or belong in its tests.

## Vision

Serves principles 2 (nothing to remember, no wait), 3 (the agent does it through `room_post`; the command line is for people who want it) and 5 (the held post stays in this machine's data folder). Bends none.

brain wakes the agents. A session that needs to do something on Friday says so once and stops thinking about it: no cron, no timer in a session that will be gone by then, nothing for the person to remember.

## Container check

A session already wakes on a room post. The only missing thing is writing the post later. So this is a held post and one check in the daemon loop that already runs. No scheduler, no new process, no new kind of wake, no recurrence, no natural-language dates. Not `at` or a launchd job per post: those are per-OS, and listing and cancelling would be rebuilt on each.

## Commands

```
brain room post --room ops --as planner --at "2026-12-18 16:43" "For builder: restart the import"
brain room scheduled [--room ops] [--json]
brain room cancel <id>
```

- `--at` takes `YYYY-MM-DD HH:MM` in the machine's time zone, or RFC 3339 with an offset. It is resolved once, at scheduling, to a UTC instant. A time at or before now is refused. A local time that does not exist or occurs twice (DST) is refused with the advice to give an offset.
- Scheduling runs every check `room::post` makes on room, author, title, text and size, and not the addressee freshness check. It checks the author with its ` (scheduled)` suffix (below) against the 60 character limit. It prints the id and the resolved time with its offset. The help text says to open a self-reminder with `For <your name>`, because a `--named` watch gives only posts that name or address the reader. If `daemon.lock` is not held it also prints that nothing will be posted until `brain daemon` is running (Windows and Linux have no service).
- MCP `room_post` gains the same optional `at`. Listing and cancelling are CLI only.
- `scheduled` lists id, time, room, author, title and, if the last attempt failed, why. `cancel` removes the held post and says so; an unknown or already posted id is an error that says which. Both are dispatched before `Vault::open`, so they work while the vault is missing.

## Held posts

One file per post, `<data>/room-scheduled/<uuid v7>.json`, written with `create_new`, owner-only: room, author, title, text, kind, `at`, the vault id from the vault's `.brain` marker, and whether the room existed at scheduling. Scheduling is refused if the marker has no readable id. A daemon serving a vault with a different readable id leaves the file held, and `scheduled` says which vault it waits for. A missing vault or unreadable marker is a failure (below), not another vault. It lives in brain's per-machine data directory and not in the vault, so it is not indexed, not searchable before its time, and a vault shared by a sync tool cannot make two machines post it.

## Firing

The daemon loop gains one deadline: every 30 s, list `room-scheduled/` and take each file whose `at <= clock.now()`, oldest first.

- The comparison is wall clock. The 30 s is only how often it looks: `Instant` does not advance while a Mac sleeps, so a deadline computed as "sleep until `at`" would fire late by the length of the sleep. After a wake, the next look is at most 30 s of uptime away.
- A due file is posted through `room::write` and the same addressee copies as `room::post`, with `posted` as the actual time and frontmatter `scheduled_for: <at>` and `scheduled_id: <id>`, then the held file is removed.
- **Never refused for a stale reader.** A reminder is most needed exactly when its addressee has read nothing for two hours. A copy that cannot be made is logged as today.
- **It wakes its own author.** A due post and its copies are written with author `<author> (scheduled)`. `own` compares the author exactly, so the post is nobody's own on any binary, old or new, and `asks::name` cuts at the parenthesis, so addressing still reads it as `<author>`. `room watch` does not change.
- **It is not a reply.** A post with `scheduled_id` is never a reply in `slips::due`, as a slip is not: its words were written before the ask it would seem to answer.
- **Late.** If it is posted more than 5 minutes after `at`, frontmatter also carries `late: true` and the body ends with a line `(posted late: it was due <at, local with offset>)`. The first line is untouched, so `For <name>` still addresses it.
- **Failure.** If the write fails while the daemon is running, or the room existed at scheduling and is gone now (a room someone removed stays removed; the error is `its room is gone`), the held file stays, the error is stored in it for `scheduled` to show, and the next look tries again. One failing post does not stop the others. A daemon that starts with the vault missing never reaches its loop, so `scheduled` says the vault is missing on its own.
- **Once.** Before writing, the daemon looks in the room for a post with this `scheduled_id` dated at or after `at` (as `slips::post` does with `slip_of`). If it is there, it only removes the file, so a kill or a failed remove between the write and the remove does not post again. The addressee copies are written before the original, each skipped if its room already holds a copy with this `scheduled_id` dated at or after `at`, so a kill or a failing original neither loses nor repeats a copy. The original's id is the held file's uuid, passed to `room::write` by the caller, so a copy's `copy_of` is known before the original exists and is the same on a retry. Only a post with the `scheduled_id` and no `copy_of` counts as posted, for the daemon's look and for `cancel`. `cancel` looks in the rooms for that `scheduled_id` first, held file or not: if it is there it says already posted and removes any leftover file; with no post and no file, the id is unknown. While the vault is missing it cancels on the held file alone. No journal.
- **Cancel against firing.** Both take `room-scheduled.lock` (`Lock::acquire`), and the daemon holds it from reading the file through the write, the remove and storing any error, so an error write cannot recreate a cancelled file. If the daemon got there first, `cancel` says it was already posted.

## What it does not do

It posts. If no session is watching the room at that time, the post waits unread like any other, and one addressed to another reader brain knows is raised by the existing unread-ask slip. A self-addressed one is not raised; it waits for the next `room new` or watch under that name. Starting a session that is not running stays with whoever watches the room.

## Tests

In `crates/brain/tests/it/`, red first, time through `--now` and the daemon's `BRAIN_TEST_*` interval pattern (`BRAIN_TEST_SCHEDULED_EVERY_MS`).

1. Scheduled for later: no file under `rooms/`, listed by `scheduled`, absent from search with `include_rooms` after an index run in which the same query finds an ordinary room post.
2. Due: the daemon posts it once, author `<author> (scheduled)`, with `scheduled_id`, and the held file is gone.
3. Not yet due: nothing posted. Witness: a second, due post in the same daemon run has appeared before the absence is asserted.
4. Due long before the daemon starts: posted on the first look, `late: true`, late line last, first line unchanged.
5. Due within 5 minutes: no `late`.
6. `room watch --once` as the author fires on its self-addressed scheduled post, plain and with `--named`. Control: the same author's ordinary post still does not.
7. Self-addressed, scheduled in a room the author does not read: the author's `watch --once` on the room it does read fires on the copy.
8. Addressee whose last read is over 2 h old: the scheduled post is written. Control: the same text posted now is still refused.
9. Another author's addressee who reads another room: the copy lands there.
10. `cancel` before due, also with the vault missing: never posted (witnessed as in 3). `cancel` after posted: error saying so. Unknown id: error.
11. Past time, malformed time, a nonexistent local time and a doubled local time (both under a pinned `TZ`), an empty text, a bad room name, an author too long once suffixed: refused, nothing held.
12. Vault removed once the daemon is in its loop: held, `scheduled` shows the error, posted once the vault is back. A room deleted after scheduling is not recreated, `scheduled` says it is gone, and a second due post behind it, for a room that exists, is still posted.
13. Scheduling with no daemon running prints the warning and still holds the post.
14. MCP `room_post` with `at` holds; without `at` behaves as today.
15. An unread ask to the author, then the author's scheduled post to the asker fires: the unread-ask slip is still raised.
16. Schedule, switch to another vault, schedule a second, due post there and run the daemon past both times. Once the second has appeared (the witness that a look ran): nothing from the first under the new vault's `rooms/`, the file still held, `scheduled` names the vault it waits for.
17. Put the held file back after it fired: no second post, and the file is removed. Put back again, `cancel` before the next look says already posted and removes it.
18. The original's write fails across two looks, with an addressee who reads another room: once a second, due post scheduled behind it has appeared after each failure (the witness that both looks ran), that room holds one copy of the first, and `cancel` does not say already posted.

## Done when

Merged and in a release on this Mac, shown by one real post scheduled five minutes ahead that wakes a `room watch --once`. The close-out names the version, so sessions that check back on a timer can stop.

## Changes from rev 1

- B1: due post and copies are authored `<author> (scheduled)`; the `scheduled_id` own-post exemption is gone and `room watch` is unchanged. Tests 6 and 7.
- I1: a scheduled post is never a reply in `slips::due`. Test 15.
- I2: the unread-ask slip is promised only for another known reader.
- I3: the held file records the vault id; another vault's daemon leaves it held. Test 16.
- I4: the write is keyed on `scheduled_id`, which also answers `cancel` after posting. Test 17.
- Minors: list and cancel before `Vault::open`; missing-vault-at-start wording; absence tests get a witness; pinned `TZ`; `--named` help and test; a removed room is not recreated; the OS scheduler ruled out by name; the lock's span stated.

## Changes from rev 2

- Test 16 waits for a witness post in the second vault.
- No readable vault id refuses scheduling; a missing vault is a failure, not another vault.
- `cancel` looks for the posted `scheduled_id` before trusting a held file. Test 17.
- Copies are written before the original, so a kill between them loses no copy.

## Changes from rev 3

- A copy already made is skipped on retry, only an original counts as posted, and the original's id is the held uuid. Test 18.

## Changes from rev 4

- Test 18 waits for a witness that the second look ran (minor M4 of the rev 4 recheck). Nothing else.
