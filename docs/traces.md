# What brain keeps about its own decisions and the calls made of it

Each time Claude Code calls `brain hook`, brain records what it read and what it decided, so any
step can be read and replayed later on the same machine. One call is the exception: `brain hook post-write`,
which checks a note Claude Code has just written, records nothing and keeps no copy of what it
was given.

Before brain is set up neither a hook nor a tool call is recorded. On a brain made by `brain init` and never set up, the offer of setup is a step of the session-start run.

- `traces.db`, in brain's data folder: one run per hook, with each thing read (the hook's payload,
  which holds your prompt, and any note text) and each verdict. Secrets are scrubbed before
  anything is written. A memory copy, or a named memory index, that looks like it holds a credential
  is recorded as left out, never by its text. A run is dropped after 30 days, the next time brain opens the file, unless it
  is kept.
- The same file holds a run for each call of a tool an AI tool makes through `brain mcp`: the
  tool, the door it came by, when it was answered, what it asked, how long the reply was, whether
  it failed, and the ids of the notes the reply named. The folder a `share` call names is kept as asked,
  as every argument is. No reply is kept. A capture, a correction,
  a room post, their titles, the text of a `report_miss` call (its kind is kept as asked), the note a correction names, the name and value of a `clients` call, the post and what of a `report_slip` and the room and session names (a `report_slip`'s `owes` among them) of a call
  that failed are kept as their length, and so is anything over 2,000 characters. A question is kept as asked, so it holds whatever words were put
  in it. A call refused before it reaches its tool is not recorded, nor is one brain fails inside,
  and one can be missed when the store stays busy or brain is ended. `brain calls` reads them
  back, and they age out and are purged as the other runs are.
- The same file holds a run for each pass of `brain memory follow` that changed something, with the
  full text of each memory it copied or updated.
- When a note is removed, or stops being shared by a change to its file or its place (a change of
  the shared folder, `share off` included, purges nothing), the runs and verdicts holding its text, and the
  tool calls that named it, are purged at the next index pass, labelled verdicts too. That is tried once: what a pass that was cut short
  or a busy store misses ages out with the rest.
- A pass of `brain memory trim` that changed an index records, for each project, how many lines it moved and dropped: no line and no file name.
- Before `brain memory trim` or its `undo` changes a file it copies it into `memory-trim/` in brain's data folder, readable by you alone, never searched or sent: the first copy of each file and the newest 19. A copy is no trace and no purge reaches it. Copies stay, those of lines you have since removed included, through `trim off`, `trim undo` and `memory unfollow`, until you delete that folder.
- A followed memory that `brain memory follow` archived is set aside, not removed: archiving purges
  nothing. brain tracks the file it would bring back, the latest one it archived for that project
  and file name, until a copy for them is in the vault again. Deleting a tracked file purges the
  memory's runs and verdicts, once two passes have found it gone. Deleting any other file under
  `_archive` purges nothing. A memory that returns with other words is copied under the same id, so
  removing that copy can purge the old words' runs too. An id is archived when brain's archive
  records name it and no note in the index holds it. Anything that gives an agent or a person text
  from a run or a verdict must say which of its sources are archived, worked out when it is read,
  as `brain calls --json` does (the plain list says how many). Nothing else reads that text back yet.
- `cache.db`, beside it, holds the verdicts: one row per reflex per hook, with what it read, what it
  picked and any label you give it. The daemon drops a row with no label after 90 days.

A tool call that was answered from a past session also names it, as `session:<id>`, beside the
notes; the session's words are not kept in the run. `brain transcripts delete` purges the calls
that named a session it deletes.

Both files can be read by you alone, and neither is ever synced or sent. The usage report holds
counts only, and reads no run and no verdict. To remove the runs, delete `traces.db` and its `-wal` and `-shm`
neighbours. brain has no command that empties the verdicts, and `cache.db` also holds your search
index and what past sessions said, so deleting it removes far more than these. What an earlier
release kept in `verdicts.db` is in `legacy-pre-brain-db` too, and the `verdicts.db` left beside
`traces.db` holds none of it: keep that one, which stops an earlier release from writing again. The gaps and the misses sessions reported, the unread asks and which
asks brain showed to whom (by the ask's id and the session name, written at the read and dropped by
the daemon after a week, [usage.md](usage.md)) are kept in `brain.db`, and so are your clients and
hours: each client's name, sites, contacts, projects and signs, and the hours counted. `brain.db`
is also brain's record of your notes, so deleting it removes far more than these, and copies of it
from the last seven days brain ran are in `brain-copies`. `brain clients remove` takes a client off
the list. What an earlier release kept in `hours.db`, `activity.db` and their copies is in
`legacy-pre-brain-db`; keep the files of those names left beside `brain.db`, as with `verdicts.db`.
Any record brain could not read is set aside as a file whose name holds `.unreadable-`.

Each `new`, `join` or `watch` read of a room writes `room-readers/<hash>.read` in the data folder:
when the reader last read, the room and the reader's name, so a post addressed to it can tell where
it reads and whether it is still there. The file stays on your machine and is replaced at the next
read; the daemon deletes one older than a week unless it is the newest of its reader's name. If you
delete one yourself, brain stops counting that room as one the reader reads, and may take the
reader's last read from an older file; delete every file of a name and brain takes it as a reader
it has not seen.
