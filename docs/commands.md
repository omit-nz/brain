# Commands

For power users and scripts. Nobody needs one to use brain day to day.

- `brain setup`: set brain up, taking the defaults, or `--guided` to be asked. On a brain already set up it restarts a running daemon and starts none.
- `brain init`, `brain status`, `brain update`: set up over an empty folder or one of brain's own notes, see what the index holds, install the newest signed release.
- `brain start`, `brain stop`, `brain daemon`: keep the index up to date at every login or in a terminal.
- Planned for the next release: `brain whatsapp link`, `brain whatsapp status`, `brain whatsapp unlink`, `brain whatsapp resume <chat> <day>`: link your WhatsApp account, see where it stands, unlink it, and write a day's note again ([WhatsApp](whatsapp.md)).
- Planned for the next release: `brain whatsapp hold <chat>`, `brain whatsapp unhold <chat>`: keep a chat, by its name or its number with the country code, out of brain, or ask to have it read again. A hold records nothing more and deletes what brain had of the chat; copies brain made of its own records may still hold it. `--number` is for a number your company's records keep out, which also drops what that number wrote in groups. A group day note you changed or moved keeps those words: brain leaves it out of its answers and `brain whatsapp status` says so. A copy you made of it is searched like any note.
- Planned for the next release: `brain share <folder>`, `brain share off`: ask to share one folder of your notes, which a system window asks you to confirm (macOS only at first), or share nothing again, at once.
- `brain index`, `brain search`, `brain show`, `brain gaps`, `brain due`: index now, search, print a note, list unanswered questions, the oldest 20 notes due for review (`--all` for every one) and recent notes with something left open.
- Planned for the next release: `brain misses`, `brain misses report`, `brain misses cases`: list what sessions reported a search missed or showed wrong, report one, and print them as search test cases (`--into <file>` adds those a file does not have yet).
- Planned for the next release: `brain slips`, `brain slips report`, `brain slips cases`: list the asks brain raised because their addressee was never shown them (and, marked shadow, those shown and never answered), report one, and print them as cases (`--into <file>` adds those a file does not have yet).
- `brain add`, `brain correct`, `brain inbox`, `brain inbox keep`, `brain inbox skip`: write a note into the inbox, correct one, and work through the inbox.
- `brain connect`, `brain mcp`: connect an AI tool, and serve it.
- `brain meetings`, `brain meetings open`: list your recorded meetings by date and length, and open one in TextEdit. brain prints no name and no word of them. `brain meet` records one, once the meet extension is installed: from a checkout, `scripts/install-meet.sh` builds and installs it (macOS 26 on Apple Silicon). Then `brain meet check` proves both sides are heard, `brain meet --no-ai` records a call your AI will not see, and `brain meet retry` and `brain meet drop` deal with one that was never written up.
- `brain calls`: the last tool calls your AI tools made and what each asked. No reply and no captured text is kept.
- `brain memory follow`, `brain memory run`, `brain memory unfollow`: follow Claude Code's auto-memory.
- Planned for the next release: `brain memory trim on`, `brain memory trim off`, `brain memory trim undo`: keep followed memory indexes short enough to load, stop, or put every moved line back.
- `brain transcripts status`, `brain transcripts on`, `brain transcripts off`, `brain transcripts pause`, `brain transcripts resume`: whether past sessions are read.
- `brain transcripts keep`, `brain transcripts skip`, `brain transcripts unskip`, `brain transcripts agents`: what of them is kept.
- `brain transcripts run`, `brain transcripts search`, `brain transcripts reset`: read what is due now, search it, set the store aside.
- `brain transcripts delete`: take a session or days out for good; it only says what it would take until `--apply`.
- `brain import learning-loop`: copy another brain's notes in. A copy gets no review date until you say it is still true: then brain asks again in 90 days, or `[review] days` in `config.toml` (7 to 365).
- `brain import clear-review-dates --imported-on <day>`: take out the review dates 0.2.5 and earlier stamped on what they imported. It only lists them until `--apply`. A date you confirmed stays.
- `brain room post`, `brain room new`, `brain room read`, `brain room list`: leave and read messages between sessions. Planned for the next release: `brain room watch`, to hear a room live.
- `brain clients`, `brain clients add`, `brain clients domain`, `brain clients contact`, `brain clients project`, `brain clients sign`, `brain clients list`: planned for the next release. The clients hours are placed on, and how their work is told apart.
- `brain clients mark`, `brain clients unmark`, `brain clients remove`: planned for the next release. Keep a client from AI models; loosening that asks you in a window.
- `brain clients import-old`: planned for the next release. Add the clients in a client file an earlier app on this computer kept, with their no-ai marks; it loosens nothing.
- `brain hours`, `brain hours on`, `brain hours off`: planned for the next release. A week's minutes per client per day (`--week` with a day names another week, `--json` is for other programs), and whether hours are kept; on asks you in a window.
- `brain hours bridge`: planned for the next release. Count hours now from the file the config's `[hours] old_capture` names, read only; the daemon does this every hour while hours are on.
- `brain usage`, `brain usage on`, `brain usage off`: see and set what omit is sent.
- `brain setup reminders`: turn brain's reminder to run setup off or on.
