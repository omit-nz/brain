Past sessions of Claude Code, Codex CLI and Antigravity CLI are read by the daemon into `cache.db` (`brain_index::sessions`); the switch, the left out folders and what was deleted are in `brain.db`, which is not a cache, and exchanges outlive their files.
While reading is on, a session file within the window is read whole (`sessions::pass`), a batch of bytes a turn of the loop, newest first: one never read is due at once, still being written or not, and one that has changed since its last read is due again once the change time it had at that read is five minutes old (`AGAIN`).
No offset into a growing file is kept, so a read can hold a half answer, which is replaced when a later read of its exchange holds every record the held one does.
`take_file` is the one way anything is written from a file, and it reads the switch, pause, agents choice, skips, window and tombstones under a write transaction on `brain.db` that is held until the words are committed to `cache.db`, so a command run while the daemon reads still holds; the `brain transcripts` commands write the store themselves, since the daemon holds `writer.lock` for its whole life.
A turn that `holds_secret` is left out before it is stored or cut, and a brain of another version drops what its rule now takes.
Every removal leaves no bytes in the file or its log, unless another program holds the log, which a removal a person asked for says.
Claude Code copies a resumed or forked session's records under a new session id, so a delete tombstones the record ids the session's files hold, read or not, and each pass first takes the ids from a deleted session's changed files.
A session's title is a name it was given, or its first question still held; a removal drops the names of the sessions it touched.
Session text is never a `notes` row.
`search_my_brain` appends the exchanges the cross-encoder judged answer, or that hold every naming word of a search of `TOPIC_WORDS` words or fewer (the rule notes are kept by), fenced as `<session>`, at most three and within 8,000 of the reply's bytes; note search, gaps, usage counts and `search_company` do not see them.
Each exchange says whether the person typed its question into a session already running (not an agent's, not a prompt nobody typed, not the prompt the session was started with); hours place terminal time by it.
The flag came with the second migration of `transcripts.db`, the sessions file of a release before `brain.db`, which also had every session file read again.
`sessions::source` names the folders and says whose session each file is.
`sessions::parse::format` turns a line of Codex or Antigravity into the record a Claude Code line is read as, so what is left out for a key, skipped or deleted is decided once.
Antigravity's rows other than the person's and the model's own replies are tool output and are never taken, and a conversation's folder comes from its `conversation_summaries.db`, read only; where that cannot be read, its conversations wait.
The memory pass, `brain import` and the trim read the left out folders from the sessions store (`sessions::left_out`) and pass over every project `project_under` names, before touching it; that project's followed copies are archived on that pass, with no two pass wait.
A store that was never made leaves nothing out and is not made; one that cannot be read fails the pass.
These readers never migrate it.
A daemon of an earlier release never reads the list: it copies a left out memory again and moves its copy back until it is restarted.
