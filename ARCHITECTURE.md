# Architecture

## Layers

Each crate depends only on the crates below it.

- `brain-report`: the names brain counts its own use by (kinds of event and the door they came through), and the usage report's types, signing and checking. No I/O, so the usage Worker builds it for wasm too. Contract: `crates/brain-report/CONTEXT.md`.
- `brain-seal`: all the cryptography of team sync, in one crate that depends on no other part of brain. Contract: `crates/brain-seal/CONTEXT.md`.
- `brain-wire`: what a computer and the team sync relay both check and neither decrypts. Contract: `crates/brain-wire/CONTEXT.md`.
- `brain-platform`: everything that touches the operating system. Platform-specific code lives there and nowhere else. Contract: `crates/brain-platform/CONTEXT.md`.
- `brain-names`: the one name matcher: which lines of a text name an entry of a list, and the memory of the names it has seen. Contract: `crates/brain-names/CONTEXT.md`.
- `brain-note`: one note. Frontmatter that round-trips byte for byte, the one function that decides what a note may disclose, who the person's choice lets read it (`Sharing`), the vault's own id file `.brain` (`Mark`), ids, wikilinks, the vault walk and the promote gate. Contract: `crates/brain-note/CONTEXT.md`.
- `brain-index`: brain's own record of the notes, the SQLite index beside it, embeddings and hybrid search. Contract: `crates/brain-index/CONTEXT.md`.
- `brain-release`: a release of approved notes for a knowledge service (designed, `docs/omit/specs/2026-12-06-knowledge-service-design.md`): the signed manifest, and the one set of rules for taking a release. No files, network or clock. Only `brain-serve` calls it. Contract: `crates/brain-release/CONTEXT.md`.
- `brain-hours`: hours per client, in `brain.db` beside the index, above `brain-index`. Contract: `crates/brain-hours/CONTEXT.md`.
- `brain-money`: money read from the person's bank CSV exports, in `brain.db` beside the notes, above `brain-index`. Contract: `crates/brain-money/CONTEXT.md`.
- `brain-work`: the work graph, in `brain.db` beside the notes, above `brain-index`. Contract: `crates/brain-work/CONTEXT.md`.
- `brain-serve`: a knowledge service's core, above `brain-release` and `brain-index`. A verified release is cut into one Markdown file a passage and indexed in a folder of its own (`Built`), and a question is answered by `brain_index`'s search over that folder with the cross-encoder judging; `brain-serve` holds no ranking. The passage a hit names is read from the release's own cut, never from the index, so an answer is word for word from one release. A question over 120 tokens or a limit outside 1 to 10 is refused here, so every door refuses alike. Nothing calls it yet. Contract: `crates/brain-serve/CONTEXT.md`.
- `brain-whatsapp-wire`: the WhatsApp reader's protocol and spool. Contract: `crates/brain-whatsapp-wire/CONTEXT.md`.
- `brain-whatsapp`: the reader, a program that sends nothing. Contract: `crates/brain-whatsapp/CONTEXT.md`.
- `brain-chats`: chats in `messages.db`. Contract: `crates/brain-chats/CONTEXT.md`.
- `brain-reflex`: the reflex engine. It runs the reflexes at a hook point, writes each verdict to `cache.db`, and records every run in `traces.db` with the published `omit-agent-trace` crate. A reflex reads the outside only through its `Cx`, so a recorded run replays with nothing read again. Every reflex ships in shadow. Beside the reflexes, a hook point can have standing context, which judges nothing and is traced the same way: a session starts with the notes due for review and the memory indexes the person named. See `docs/traces.md`. Contract: `crates/brain-reflex/CONTEXT.md`.
- `brain-sync`: the client of team sync, above `brain-index`, `brain-note`, `brain-platform`, `brain-seal` and `brain-wire`. One thread runs the passes and one reads the relay's socket (`threads`); the daemon starts them, only in a brain built with `--features team-sync`, which no release is. Contract: `crates/brain-sync/CONTEXT.md`.
- `brain-relay`: the relay of team sync: it checks a signed request against a log's access list and stores what it is given, which is only ciphertext it cannot read. Contract: `crates/brain-relay/CONTEXT.md`.
- `brain`: the binary. The CLI, the learning-loop import, the inbox, updates, the daemon, the MCP server and `brain hook`, which answers Claude Code's hooks inside 250 ms and always exits 0. `brain hook post-write` (`post_write`) checks the note a `Write` or `Edit` saved with `brain_note::guard`; it is not a reflex and records nothing, because its payload holds whole files, most of them not notes. Built with `team-sync`, which is off by default, it also holds team sync's line to the relay, the marks of an agent's write and the judge of what goes out. Contract: `crates/brain/CONTEXT.md`.
- `brain-usage`: omit's usage endpoint, a Cloudflare Worker. Its library turns a report `brain_report::accept` took into upserts of counts, tested natively on SQLite; its `shell` module, compiled only for `target_arch = "wasm32"`, is the Worker around them over D1. Contract: `crates/brain-usage/CONTEXT.md`.

`brain-repo-rules` holds no code. Its tests read the repository itself and fail when a repo rule breaks. Contract: `crates/brain-repo-rules/CONTEXT.md`.

## Processes

`processes/databases.md`, loaded with `brain-index`, `brain`, `brain-chats`, `brain-hours`, `brain-money`, `brain-sync`, `brain-reflex`, `brain-serve`.

`processes/hours.md`, loaded with `brain`, `brain-hours`.

`processes/people.md`, loaded with `brain-index`, `brain`.

`processes/writer-lock.md`, loaded with `brain-index`, `brain`, `brain-note`.

`processes/memory-trim.md`, loaded with `brain`, `brain-note`.

`processes/transcripts.md`, loaded with `brain-index`, `brain`, `brain-hours`, `brain-note`.

`processes/rooms.md`, loaded with `brain`, `brain-index`, `brain-note`.

Nothing is shared until a folder is chosen. Every shared reader judges a note by `Sharing::effective` over the folder in the record, so a choice holds at once with no pass. `brain share` and the `share` tool only leave a request in `requests/`, and only while the daemon holds `daemon.lock` (any writer holds `writer.lock`); the daemon takes it, gives it a pass of its own so the count is current, and asks on a thread of its own, so passes go on behind the window. Only a yes writes the folder, and not when sharing was turned off since the ask (a count, never a clock). A window left unanswered when a daemon stops is said by the next one and its answer is read by nothing. The window is macOS only; Linux and Windows say so. A notice a change owes the person (what stopped being shared at the update, a folder that moved, a pass that cannot tell which folder is the vault, which the daemon raises on each failed pass and takes back at the first that goes through) is kept in the record and said once at each door, `brain status` and a session's start.

A vault is recognised by its folder's identity first, then its path, then the id in `.brain` (`vaults::look`), and one path belongs to one vault: a vault moved onto another's path takes it. Where none of those settles it, `brain init` and `brain setup` ask; a typed no to "is this your notes folder, moved?" starts a fresh record and leaves the old one. While the daemon runs on macOS it finds a renamed or moved folder by its identity, moves the record, the config and the guards' full paths with it, and says so once. It never follows into a Trash. A link left where the folder was counts as moved, and no pass reads through it. Linux and Windows do not follow; `brain init` in the new place does. The follow ledger and its archive key on the vault id (`import::rekey`), and keep the current path for a release that compares paths alone.

## Platforms

CI builds and tests on macOS, Linux and Windows, on GitHub-hosted runners only. A draft pull request runs Linux alone; marking it ready, a push to a ready one, the merge queue and a push to main run all three. A test that means something only on Unix (file modes) asserts the Unix fact under `cfg(unix)` and the Windows fact under `cfg(windows)` inside `brain-platform`'s tests; neither is skipped. `.gitattributes` fixes LF line ends everywhere, so byte-compared files mean the same on every platform. `lint (ubuntu-24.04)` runs the screen tests on a desktop bus under Xvfb and under a headless GNOME Wayland session. `test` and `linux-shard`, which set `ORT_DYLIB_PATH`, and the release's `build` stage ONNX Runtime from NuGet with `scripts/fetch-ort.sh`, because GitHub's copy has been gone since November 2026. The reranker is compiled in. How CI stages the models and splits the Linux tests: `docs/omit/speed/split.md`.

On a pull request macOS and Windows run every test of the shipped build and, of the `team-sync` build, only the feature's own, in modules named `sync...`. Linux and the merge queue run every test of both, as does a push to main, less what the queue passed on that commit (`scripts/queue-proved.sh`).

`brain start`, `brain stop` and an update's restart change the launchd agent, on macOS only and only when `HOME` is the account's home in the user database (debug: `BRAIN_TEST_ACCOUNT_HOME`). On Linux and Windows start and stop say so, and `brain daemon` runs by hand. Launchd tests run on macOS only, on a stub in `BRAIN_LAUNCHCTL`.
