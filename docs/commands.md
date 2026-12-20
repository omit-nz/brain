# Commands

For power users and scripts. Nobody needs one to use brain day to day.

- `brain setup`: set brain up, taking the defaults, or `--guided` to be asked. On a brain already set up it restarts a running daemon and starts none.
- `brain init`, `brain status`, `brain update`: set up over an empty folder or one of brain's own notes, see what the index holds, install the newest signed release.
- `brain start`, `brain stop`, `brain daemon`: keep the index up to date at every login or in a terminal.
- `brain share <folder>`, `brain share off`: ask to share one folder of your notes, which a system window asks you to confirm (macOS only at first), or share nothing again, at once.
- `brain index`, `brain search`, `brain show`, `brain gaps`, `brain due`: index now, search, print a note, list unanswered questions, the oldest 20 notes due for review (`--all` for every one) and recent notes with something left open.
- `brain misses`, `brain misses report`, `brain misses cases`: list what sessions reported a search missed or showed wrong, report one, and print them as search test cases (`--into <file>` adds those a file does not have yet).
- `brain unread-asks`, `brain unread-asks report`, `brain unread-asks cases` (from the next release; `brain slips` is the name until then and keeps working): list the asks brain raised because their addressee was never shown them (and, marked shadow, those shown and never answered), report one, and print them as cases (`--into <file>` adds those a file does not have yet).
- `brain add`, `brain correct`, `brain inbox`, `brain inbox keep`, `brain inbox skip`: write a note into the inbox, correct one, and work through the inbox.
- `brain confirm` (from the next release): record that a note is still true, once you have said so. `brain show`, `brain correct` and `brain confirm` each take a note's id, its path (with or without `.md`), or its title. A title a note and its correction share names the newest correction; a name that other notes share is listed and refused.
- `brain connect`, `brain mcp`: connect an AI tool, and serve it. From the next release `brain connect antigravity` (or `agy`) connects Antigravity, and `brain connect antigravity --remove` takes it out.
- `brain meetings`, `brain meetings open`: list your recorded meetings by date and length, and open one in TextEdit. brain prints no name and no word of them. `brain meet` records one, once the meet extension is installed: from a checkout, `scripts/install-meet.sh` builds and installs it (macOS 26 on Apple Silicon). Then `brain meet check` proves both sides are heard, `brain meet --no-ai` records a call your AI will not see, and `brain meet retry` and `brain meet drop` deal with one that was never written up.
- `brain calls`: the last tool calls your AI tools made and what each asked. No reply and no captured text is kept.
- `brain memory follow`, `brain memory run`, `brain memory unfollow`: follow Claude Code's auto-memory.
- `brain memory trim on`, `brain memory trim off`, `brain memory trim undo`: keep followed memory indexes short enough to load, stop, or put every moved line back.
- `brain transcripts status`, `brain transcripts on`, `brain transcripts off`, `brain transcripts pause`, `brain transcripts resume`: whether past sessions are read.
- `brain transcripts keep`, `brain transcripts skip`, `brain transcripts unskip`, `brain transcripts agents`: what of them is kept. `skip` leaves a folder's auto-memory out too.
- `brain transcripts run`, `brain transcripts search`, `brain transcripts reset`: read what is due now, search it, set the store aside.
- `brain transcripts delete`: take a session or days out for good; it only says what it would take until `--apply`.
- `brain import learning-loop`: copy another brain's notes in. From the next release `--into <folder>` puts the copies in a folder of your vault, so two source vaults that share a path (`3-permanent/same.md` in both) stay apart; use the same `--into` each time you import a source again, or it is copied a second time. A note under `<folder>/0-inbox/` stays private and searchable, and `brain inbox` lists only the vault's own `0-inbox/`. A copy gets no review date until you say it is still true: then brain asks again in 90 days, or `[review] days` in `config.toml` (7 to 365).
- `brain import clear-review-dates --imported-on <day>`: take out the review dates 0.2.5 and earlier stamped on what they imported. It only lists them until `--apply`. A date you confirmed stays.
- `brain import chatgpt`, `brain import claude`, `brain import gemini`, each with an export (the zip as sent, the folder it was unzipped into, or its conversations file) and/or `--memory <file>`: one note per conversation under `ai-history/<provider>/`, and one for the memories and custom instructions you copied out of the provider's settings (ChatGPT's export holds no memories; Claude's holds them in `memories.json`). Gemini is read from Google Takeout, My Activity, Gemini Apps, in JSON. The same export again writes nothing; a note you have written in is left as it is, and a conversation that looks like it holds a key or password is not copied. Not in a release yet.
- `brain room post`, `brain room new`, `brain room read`, `brain room list`: leave and read messages between sessions, and `brain room watch` hears a room live.
- `brain clients`, `brain clients add`, `brain clients domain`, `brain clients contact`, `brain clients project`, `brain clients sign`, `brain clients list`: the clients hours are placed on, and how their work is told apart.
- `brain clients remove`: take a client off the list.
- `brain clients import-old`: add the clients in a client file an earlier app on this computer kept.
- `brain hours`, `brain hours on`, `brain hours off`: a week's minutes per client per day (`--week` with a day names another week, `--json` is for other programs), and whether hours are kept; on asks you in a window, so hours turn on only on macOS for now. brain records no time itself yet: hours are counted from the file an earlier app on this computer kept, once you name it as `[hours] old_capture` in `config.toml`, and your AI can put any stretch of time on a client, or take it out of the count.
- `brain hours bridge`: count hours now from the file the config's `[hours] old_capture` names, read only; the daemon does this every hour while hours are on.
- `brain usage`, `brain usage on`, `brain usage off`: see and set what omit is sent.
- `brain setup reminders`: turn brain's reminder to run setup off or on.
