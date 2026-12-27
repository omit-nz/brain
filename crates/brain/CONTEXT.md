# brain

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-hours`, `brain-index`, `brain-money`, `brain-names`, `brain-note`, `brain-platform`, `brain-reflex`, `brain-report`, `brain-seal`, `brain-sync`, `brain-wire`, `brain-work`. This crate itself depends on `brain-seal`, `brain-sync` and `brain-wire` only with `--features team-sync`. `brain-relay` is a dev-dependency, for tests that run client and relay together, and no test calls it yet.

## Process

`brain connect` (`connect`) registers the installed brain with a tool by that tool's own commands, a `mcp remove` then a `mcp add`, never by editing its files: Claude Code also gets the plugin and its hooks, Codex gets the MCP server and comes in as door `other`, and, as the two exceptions to never editing a tool's files, a marked block of instructions in `$CODEX_HOME/AGENTS.md` (`codex_agents`) and, because Codex has no command to add a hook, brain's `SessionStart` and `UserPromptSubmit` entries merged into `$CODEX_HOME/hooks.json` (every other entry as it was, a file it cannot read left alone, a link refused), which Codex skips until the person trusts them in `/hooks`, and `--remove` takes out the block, those two entries and the server, trying each and failing if any of them may be left; Antigravity gets the server and a plugin (`plugin-agy/`, installed by `agy plugin install`) whose hooks call `brain hook --door antigravity`, and also comes in as door `other`; `hook` then speaks Antigravity's JSON: `{}` for nothing, `injectSteps` for words, `{"decision":"continue"}` at a stop, and what a hook marks said (posts seen, staged files removed) it does only once its words are written.
Antigravity's `PostToolUse` cannot add to a session, so `post_write::stage_antigravity` keeps what a write put wrong in `push/<session>.post-write.<path hash>` as salted line digests (no note word or path in plain text; the salt sits beside the digests, so this keeps words out of reading, not out of guessing), under the session's write lock, and the next `PreInvocation` runs `drain_staged`, which finds the lines where they now are, checks them with `brain_note::guard` and says what is still wrong; two notes whose paths differ only in case share a file and are told apart by a salted exact path digest; Codex passes a server only a few of the caller's variables, so a set `BRAIN_HOME`, `XDG_DATA_HOME`, `XDG_CONFIG_HOME` or `APPDATA` is written into its entry.
An MCP tool carries the read only hint only when, after it runs, no note, post, share, setting or mark that the person, another session or a later call can read back is different, so ChatGPT runs it without asking: `search_my_brain`, `search_company`, `due`, `work`, `room_list` and `money`.
`setup` is not read only, and carries no hint.
The `money` tool is listed, and answers, only while the person has turned money on and said yes to their assistant reading its totals.
It gives totals and counts by whole month, currency and category, folded so a bucket or a side of fewer than three transactions is not shown on its own (the money spec's floor of 3 lists what that does not stop), never a transaction line, a description or an account, and never a window of days or weeks; it keeps to the reply limit, the newest whole months that fit, and says how many older ones it left out; its call record keeps its arguments, never its reply.
brain's counts of its own use, its call record and the tidying of its own unreadable files are not such a change.
The one such record a search makes that a person can read as content is its own question in the gap list when no note answered it.
An MCP server opens the index once for each tool call and lets it go before the reply, so it holds no database between calls and reads an index rebuilt under it; a database a newer brain has migrated is said at the call, as a reload, not at start.
A server that is the installed brain, once an update replaces it, sends each tool list and call on to the new brain's own `brain mcp`, started at the first call after the update with the session's door and name and told whether the brief was given; a call that child loses is said as possibly done and never sent twice, a child that fails twice in a row is left until the next update, and calls are answered in the server's own process meanwhile.
Gaps the old server's searches logged stay with it, so a save the child takes does not take back a gap logged before the update.

`brain remote on` (`remote`) is brain's one listener: HTTP on `127.0.0.1` for as long as it runs, behind a tunnel the person owns, holding `remote.lock`; `brain remote off` leaves `remote.stop` for it to find.
Every request must name the public host or loopback, a browser's `Origin` must be the address's own, headers and then the whole body must each arrive within ten seconds, and at most 32 connections are open; the addresses it gives out come from `--url`, never from a request.

An extension is a program a person installs at `plugins/<name>/brain-<name>` in brain's data folder, which `brain <name>` runs in brain's place (`crates/brain/src/extension.rs`).
It is given `BRAIN_NOTES` (where finished notes go, which is brain's choice and decides who may read them), `BRAIN_WORK` (its own folder) and `BRAIN_ME`.
It runs as the person, so this is not a sandbox.
It lives in the data folder because an update replaces the whole install folder.
brain's own commands always win.

Set up means `config.toml` exists.
Before it does, `brain mcp` writes nothing, and looks for the config again at each call; the only writes a hook makes are `setup.json`, which holds the offer of setup, its lock, and the owner-only data folder they sit in.
Every write to the config is a read, change and save under `config.lock`, and `brain setup` writes it last, after the notes folder and the index.
The guided first run (`tutorial`) says what to ask next from the index and the stores; `setup.json` keeps the step reached, written only when its lock is free.
Note text there is the indexed one, fenced, never read from the file again.

The setup window (`setup_window`): on Claude Desktop's door, before any config, where a window can open, the `setup` tool starts `brain setup-window` detached (`brain_platform::process::detach`), and answers at once.
The window process takes no argument: it chooses the name and the folder it shows itself.
That process holds a lock in the temporary folder while it runs, which the server only looks at, writes beside it whether its window is open or setup is running, and leaves what to say in a third file there, which the next call says once; the server keeps no state, so Claude Desktop ending it leaves the window working.
Its yes runs the installed brain's own `brain setup` as a child process, unless a config appeared meanwhile.
The agent can only ask for the window: the tool takes no argument.
The extension's copy started before brain.pkg was opened (`hand_over`) starts `brain setup-window --installer` the same way and exits at once; that window says to open brain.pkg first, held to once by a lock and a marker in the temporary folder: none while one is open, none for a day after it is answered.

`brain memory follow` makes the memory import repeat: the daemon looks at the followed folder every minute (`import::sync`).
The folder is `[memory] projects`, read from `follow` too, the name releases up to 0.2.11 follow with nothing withheld; the new name is what keeps one still running from copying what this brain chose to.
`import.lock` is held from the ledger's read to its last save by every command that writes it.
A copy whose bytes are no longer what brain wrote is never archived.
One whose source is gone is archived when its ledger entry names the followed folder and two looks in a row found nothing there; every archive goes through one gate (`archive_due`), and any number may be due, because an archive is undone.
A project the pass did not read, as one behind a link, has nothing gone.
Where a project's memory folder links to another's, its copies and records move to that name, older records included; where both names have a copy, the old name's is due at once, and an archived copy counts as the new name's.
The ledger holds one record a source for copies in the vault or removed by the person.
An archived copy's record leaves it for `follow-archive.json` (`import::archived`), saved before the file moves, so nothing that rewrites the ledger can lose one.
Each pass first reconciles the two with the files, which finishes a pass cut short and is the only place a record is dropped; it saves the ledger before the records.
A returned source moves its file back; a returned and changed one is copied afresh under the same id.
`daemon::forget` keeps the traces of ids the records name.
A person's "still true" (`capture::confirm`) rewrites one note through the same writer, so a followed copy stays followed, and sets its time a microsecond earlier so the index reads it again.
A copy made before copies said when their memory was changed gets that one line (`date_copies`): only one the ledger accepts, of an unchanged source, through the writer that clears review dates, so the records take the new bytes before any note does.

For a tool with no session start hook, `brain mcp` puts what a session starts with (`brain::brief`) ahead of the reply to the first tool call it answers once brain is set up (`Server::brief`).
It gives none at door `claude_code`, nor as Antigravity's server while Antigravity's plugin is installed and not turned off (`plugin::installed_antigravity`), since those session start hooks give it; Codex is given it here, and again by its own `SessionStart` hook once the person trusts that.

`brain feed zernio` (`zernio`) reads the person's own Zernio account, only when they run it and only with GETs.
`connect` reads the key from standard input, never an argument, checks it with Zernio, and keeps it in `brain_platform::secret` and the ids of the ticked accounts in `[feed.zernio]` of the config.
`pull` writes one note a week under `feeds/zernio/` through the provider import's writer, so a note the person changed is left as it is, and one brain wrote is replaced only when every row it counts in its frontmatter is in the pull with at least as many numbers; so after a post with numbers is deleted, that week's note stays as it was until the person deletes it and pulls again.
The key is taken out of whatever Zernio sends before brain shows it or writes it into a note; the account ids in the config are saved as sent.

@../../processes/databases.md
@../../processes/hours.md
@../../processes/people.md
@../../processes/writer-lock.md
@../../processes/memory-trim.md
@../../processes/transcripts.md
@../../processes/rooms.md
@../../processes/sharing.md
@../../processes/vault-identity.md

## Outputs

The `brain` binary: the CLI, the daemon and the MCP server a person's sessions reach.

## Check

`scripts/test.sh -p brain`

Team sync compiles only with its feature, as CI tests it: `scripts/test.sh -p brain --features team-sync`.
