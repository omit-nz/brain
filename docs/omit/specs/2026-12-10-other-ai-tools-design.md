# brain from Codex and ChatGPT, and a left out folder that leaves out its memory too

Status: design, 10 Dec 2026. Nothing here is built. This repository is public, so it holds only what brain itself does. How omit keeps a client's brain up, and the folder it does that from, is omit's service and is specified in omit's own repository; the two are reviewed together.

## Intent

Two things, one deadline (Mon 14 Dec 2026, 09:00 NZDT).

1. A person who uses ChatGPT and Codex, not Claude, can ask their own brain from both. The maintainer, 10 Dec: "let's get the brain ready for him. he uses ChatGPT" and "we need the brain to be able to be connected to ChatGPT / Codex by then".
2. A promise omit makes to a client must be true of the software: work done for a client in a folder omit's brain was told to leave out leaves nothing in omit's brain. Today that holds for what was said in sessions and fails for auto-memory.

## Vision

- **1, joins what the person already uses.** They keep ChatGPT and Codex. brain adds itself to each tool's own list of servers and asks them to move nothing.
- **5, local first.** brain opens no port and gains no listener. For Codex, a local program the person's own tool starts. For ChatGPT, the person's AI vendor's own tunnel carries the same local program, so the only party that sees an answer is the vendor they said yes to. Nothing of omit's is in between.
- **6, consent.** A folder the person told brain to leave out is left out everywhere brain reads Claude Code's folders, not in one store only.
- **4, privacy jumps the order.** Part 1 is a privacy hole, so it ships first and alone.
- **8, say only what a release does.** The page this adds says what was proven and on which plan; the README says nothing until a release holds it.
- **9, model agnostic.** This is the first door that is not Claude's.
- **Bends 3, no commands for the person.** `brain connect codex` is a command, as `brain connect claude-code` is today, and the ChatGPT steps are clicks in ChatGPT plus two commands for a tunnel brain does not own. For the first client omit runs these at the install. A window that does it behind one question is the follow up, not this spec.

## What exists (read on origin/main 3172d9d0)

- Past sessions are read from one folder, `<home>/.claude/projects` (`crates/brain/src/sessions/mod.rs:110-113`). No config key or variable names another, and `CLAUDE_CONFIG_DIR` is read by nothing. A link inside the folder is passed over (`mod.rs:194`); the folder itself may be a link and is followed (`mod.rs:184`).
- `brain transcripts skip <folder>` leaves out every session whose recorded working folder is that folder or below it, and drops what it gave, in one transaction (`crates/brain-index/src/sessions.rs:580-642`). Tested: `a_left_out_project_is_not_read` (`crates/brain/tests/it/sessions.rs:250`).
- Auto-memory is copied from `<projects>/<project>/memory/*.md` into `<vault>/working-memory/<project>/` every minute (`crates/brain/src/import/memory.rs:19-86`, `daemon.rs:344-365`). No setting leaves one project out (`config.rs:198-208`). So a left out folder's sessions are gone and its memory is still copied.
- The MCP server is stdio only (`crates/brain/src/mcp.rs:1590`; `Cargo.toml:42`). `brain mcp --door other` is in the 0.8.0 release. The door changes counts and records only; tools, instructions and filters are the same at every door (`mcp.rs:389`, and the places it is read).
- No tool carries an annotation (no `read_only` in `mcp.rs`). The tool list is pinned by `the_server_lists_the_twenty_one_tools` (`crates/brain/tests/it/mcp.rs:207`).
- brain registers itself with Claude Code by running Claude Code's own command and editing none of its files (`crates/brain/src/connect.rs:30-61`). Nothing names Codex or any OpenAI tool.
- The daemon runs as a service on macOS only (`crates/brain-platform/src/service.rs:13`).

Outside brain, from OpenAI's pages as read on 10 Dec 2026:

- Codex reads `~/.codex/config.toml`; a local server is `[mcp_servers.<name>]` with `command` and `args`, added by `codex mcp add <name> -- <command>`. The desktop app, CLI and IDE extension share the file. A server has 10 seconds to start and 60 a call unless set (learn.chatgpt.com/docs/extend/mcp).
- ChatGPT connects to remote servers only, from Plugins, "Add custom MCP server". The help page says this is "available for ChatGPT Business and Enterprise/Edu customers on ChatGPT web", that in Business only admins and owners can add one, and that it cannot be added on mobile (help.openai.com/en/articles/12584461).
- ChatGPT takes OAuth or no authentication, and no static key. A tool not marked `readOnlyHint` is treated as a write and asks before each use (developers.openai.com/api/docs/guides/custom-mcp-server).
- OpenAI's Secure MCP Tunnel connects a server on a private machine to ChatGPT with no public address: `tunnel-client` runs on the machine, starts a stdio server by command, and dials out to `api.openai.com:443`. It needs a tunnel id and a runtime key from the person's OpenAI Platform organization, tied to their ChatGPT workspace. On macOS it installs with Homebrew and runs at login as a service. Its plans and price are not stated (developers.openai.com/api/docs/guides/secure-mcp-tunnels; github.com/openai/tunnel-client).

## Goals

- A left out folder gives brain no auto-memory, as it gives no sessions.
- `brain connect codex` makes Codex able to ask brain.
- ChatGPT can search a brain without asking the person to approve every search.
- One page says how each tool is connected, where the notes live and who can reach them.

## Non-goals

- An HTTP listener, OAuth or a relay in brain. The person's vendor ships the tunnel; brain widens nothing to match it.
- Reading Codex's or ChatGPT's own past sessions into brain. Sessions stay Claude Code's until a sources spec covers others.
- Hooks for Codex (context at a session's start, the advice to search first). The server's instructions do that work there.
- New door names for counts. Codex and ChatGPT come in as `other`, which the usage endpoint already takes. Telling them apart waits for someone to need the number.
- A server limited to one folder of the vault. That is the scoped reader design (`origin/worktree-scoped-reader-spec`), not built and not needed for a person reaching their own brain.
- Windows.

## Anti-goals

- Anything omit runs sitting between a person's notes and their AI. That would break principle 5 and the promise in Intent 2.
- A public address for a brain, even a secret one.
- A second list of left out folders. One list, read by both readers.

## Part 1: a left out folder leaves out its memory (ships first, alone)

The memory readers take the same list `brain transcripts skip` writes, and pass over a project that belongs to a left out folder. The filter sits in `memory::sources` (`crates/brain/src/import/memory.rs`), which both readers call: the daemon's follow pass (`import/follow.rs:105`) and the one-shot `brain import` (`import/mod.rs:433`). One place, so neither can copy what the other leaves out. A third thing reads the same folder: the trim of a long memory index, which a person switches on (`crates/brain/src/memory_trim.rs:111-126`), rewrites Claude Code's own files and keeps a copy of each under brain's data folder. It takes the same list and touches no left out project.

- **Which project.** Claude Code names a project folder after its working folder with every character that is not a letter or digit turned into `-`. A project is left out when its name is that form of a left out folder as stored (a skip is stored under every spelling `spellings` gives it, `sessions/mod.rs:771-787`, and each stored row is tried), or starts with that form followed by `-`. So `/work/kiln` leaves out `-work-kiln` and `-work-kiln-glazes-2026`, a project below it. It also leaves out `-work-kiln-shed`, which sessions would not: the name cannot tell `/` from `-`, and for a privacy fence the wide reading is the safe one. A memory pass already reports what it did not look at and why (`brain memory run`, the `skipped` list, `cli.rs:2031`); each left out project joins that list with the folder that did it, so a wide match is seen, not silent; `brain transcripts status` keeps its `left out: <folder>` line byte for byte, since tests and other tools read it; the help and the docs carry the word that memory goes too.
- **Where Claude Code keeps a memory.** Under the project of the working folder's root: the nearest folder above it that holds a `.git`, and for a worktree its main repository. brain already reads it so (`crates/brain/src/brief.rs:150-172`), and on 10 Dec, of 242 project folders holding a memory folder on a Mac, none was a worktree's. So leaving out a repository leaves out the memory its worktrees and subfolders write, which is kept under the repository's own name, and leaving out a plain folder leaves out the memory of every project below it. Leaving out a folder inside a repository cannot leave out that folder's memory: it is the repository's, shared with the rest of it, and the wide reading does not reach up. `brain transcripts skip` says so when the folder sits inside a repository, names the repository, and leaves its memory alone; the person leaves out the repository if that is what they mean.
- **The form is checked against real names.** Before the rule is written, the form is read off project folders Claude Code itself made for working folders holding a dot, an underscore, a space and a leading dot, and those pairs are the rule's test cases. If Claude Code's form differs from the one above, the rule follows Claude Code. Read on 10 Dec on a Mac with 1,092 project folders that hold sessions: every name is this form of a working folder its sessions record, and a dot, an underscore, a space and a leading dot each became `-`. No name there is longer than 130 characters and none comes from a folder with a letter outside ASCII, so those two cases are not shown and the rule claims nothing about them.
- **Copies already made.** They are archived at the first pass after the skip, with no two pass wait: the wait exists because a source that is missing may come back, and here the person said to leave it out. `archive_due` (`import/follow.rs:507-560`) is still the one gate; today it passes only a copy whose source is gone twice running, and it gains a second reason, the copy's project is left out. The early return for a pass with no sources (`follow.rs:106-112`) must not fire when the sources are empty because they were left out, or skipping the only project with copies would archive nothing. `brain transcripts skip` says that the folder's memory copies will be archived and where the archive is, because an archived copy is still a copy and only the person removes it for good; brain deletes no note.
- **Unskip** copies them again at the next pass.
- **Fail closed.** The list is in the sessions store. No store yet (sessions never switched on, so nothing was ever skipped) is an empty list, read without creating the store (`open_existing`, `sessions/mod.rs:125`). A store that is there and cannot be read copies nothing and is a failed pass, which the daemon tries again.
- **Words.** `skip`'s help, setup's leave out question (`setup.rs:298-300`), `docs/sessions.md` and `docs/memory.md` say the folder's memory is left out too. `brain setup --leave-out` gains the same meaning with no new flag.

Tests. The first four fail on today's code; the last passes today and says why it is there.

- `a_left_out_folder_gives_no_memory`: a memory under a project of a skipped folder is not copied; one under a project below it is not copied; a sibling project is. Run once through the follow pass and once through `brain import`.
- `skipping_a_folder_archives_the_memory_it_gave`: a copy made before the skip is archived and out of search after one pass, with that project the only one holding copies.
- `an_unskipped_folder_gives_its_memory_again`.
- `skipping_a_folder_inside_a_repository_says_its_memory_stays`: the reply names the repository, and a pass still copies that repository's memory.
- `a_session_kept_under_another_config_folder_is_never_read` and the same for memory: a session and a memory under `<home>/.claude-other/projects` reach neither store. These pass today; they pin the fact a no-copy promise rests on, so a later change that starts reading `CLAUDE_CONFIG_DIR` has to face them.

## Part 2: Codex

`brain connect codex` does what `brain connect claude-code` does, without the hooks: it runs `codex mcp remove brain`, then `codex mcp add brain -- <installed brain> mcp --door other [--as=<name>]`, and says "Codex can now search your brain; start a new session." It edits no file of Codex's. A missing `codex` program is said plainly. The remove's result is ignored, as it is for Claude Code (`connect.rs:36-42`), so a first connect with nothing to remove goes through. The exact `codex mcp add` and `remove` words are read from the installed Codex CLI's own help at the proof, before the command is written against them.

Tests: against a stub `codex` (as `connect.rs` tests stub `claude`), the two commands are run with those arguments, and a failed add leaves a message that says brain is not connected.

## Part 3: ChatGPT

brain changes one thing: five tools carry `readOnlyHint`: `search_my_brain`, `search_company`, `due`, `room_list` and `setup`. The rule: a tool is read only when, after it runs, no note, post, share, setting or mark that the person, another session or a later call can read back is different. brain's counts of its own use (`activity.db`, the call record) and its tidying of its own unreadable files (`offer::tidy_if_unreadable` in `setup`, `lost_told` in `due`) are not such a change; every tool makes them, and none is shown to anyone as content. One record a search makes can be read back: a question no note answered is kept in the gap list, with its words, and `brain gaps` shows it (`crates/brain/src/usage.rs:111-120`). That is brain keeping what it was asked, on the person's own computer; it is the question the person just put to their tool, no note changes, and nothing another person wrote is touched, so a search is still read only. Each of the five also carries `destructiveHint: false` and `openWorldHint: false`. `setup` keeps the hint only if the build confirms it takes no argument that writes a setting or a file; if it can, it stays a write and four tools carry the hint. Every other tool stays a write, so ChatGPT asks before a capture, a correction or a post. `room_read` stays a write because it marks posts read, which changes what the next reader is shown and what slips are raised; `tutorial` because the step it records changes what the next call says.

Test: `tools/list` gives the hint on exactly those five (the pinned list test grows a column).

The connection itself is OpenAI's tunnel around the server brain already has: `tunnel-client` starts `brain mcp --door other` on the person's Mac. `docs/other-tools.md` (new) holds the steps for Codex and for ChatGPT, and this, in plain words:

- **Where the notes live.** In the notes folder on the person's computer, with brain's index beside it. Connecting a tool moves nothing.
- **What leaves.** The answers a tool call returns (the notes that match a question, up to 32,000 bytes a reply) go to OpenAI, as anything typed into ChatGPT does. For Codex they go from the app on the same computer. For ChatGPT they go out through OpenAI's tunnel. They go nowhere else. No server of omit's is involved.
- **Who can reach it.** Codex: whoever is logged in to the computer. ChatGPT: the tunnel answers only the OpenAI organization and workspace it is tied to, its key is a private file on the computer, and the plugin is left unpublished, so it answers the person's account alone. Publishing it to a workspace would let its members search the notes; the page says not to.
- **When it works.** While the computer is awake and logged in. Asleep, ChatGPT gets no answer.
- **What OpenAI does with an answer.** Its pages do not say, for a custom server, whether answers are kept or trained on beyond "ChatGPT always respects your training data preferences". The page says that it is not stated.

The page states only what the proof below showed, names the plan it was shown on, and marks the rest as not yet tried.

## What the proof changed, 11 Dec

A Business workspace was there to use on 11 Dec, which replaces "no Business workspace is bought" below, and the line that the page calls ChatGPT not yet proven. Both halves were then tried on the maintainer's Mac against a scratch brain. Reading worked in Codex and ChatGPT without brain being named. Saving from ChatGPT needed a custom instructions block; `docs/other-tools.md` has it and what was and was not shown. Having the connector's own wording save "remember that..." was not enough. "Answers the person's account alone" under Part 3 is also withdrawn: it was not shown, and the page now says leaving the plugin unpublished may not be enough.

## Proof

- Part 1: the tests above, and `scripts/test.sh` whole.
- Codex: the Codex CLI, pointed by `brain connect codex` at a brain built from this branch under a scratch `BRAIN_HOME` with a made up vault, asks a question and names the note it answered from. The time from start to the first reply is measured against Codex's 10 second limit.
- ChatGPT: no workspace is bought for the proof (the maintainer, 10 Dec). Before Monday the tunnel half is tried on the maintainer's Mac as far as his own OpenAI login allows: `tunnel-client` starts the same scratch brain and holds its connection to OpenAI. If his login cannot make a tunnel, that is written down as found. The ChatGPT half, a search that runs with no approval prompt and a capture that asks first, is first shown on the first client's own workspace at their setup. Until then the page says ChatGPT is not yet proven, and the client's setup steps say so in plain words.

## Left to the builder

- Where the name rule lives, so sessions and memory share the list and the spellings (`spellings`, `sessions/mod.rs:771-787`) without a second copy of either.
- The exact `rmcp` 3.11 attribute for the hint.

## My calls

- No listener or OAuth in brain: OpenAI's tunnel does it, and it keeps omit out of the path.
- Wide name match for memory, and it is shown.
- Archive, not delete, for copies already made, and at once, not after two passes.
- Read only means nothing the person can read back changes; brain's own counts do not count.
- `--door other`, no new door names.
- Three pull requests, in this order: Part 1; Parts 2 and 3; the page once the proof has run.

## Open questions

Open question: which ChatGPT plan is the first client on, and are they the workspace's owner or admin? OpenAI's help page allows custom servers on Business and Enterprise/Edu only. On another plan, Codex holds for Monday and ChatGPT waits for a plan change or for a proof that their plan allows it. Asked through the chief of staff on 10 Dec.

## The maintainer's answers, 10 Dec 16:33 (relayed by the chief of staff)

- The Codex CLI and OpenAI's `tunnel-client` go on the maintainer's Mac for the proof, on his own OpenAI login, with the brain under test built from the branch under a scratch home and never installed. No Business workspace is bought.
- The first client gets a release cut on Sunday if all three pull requests are through their final review, and the maintainer cuts it. Otherwise they get 0.8.0 on Monday, which answers Codex through one `codex mcp add` line and would answer ChatGPT with an approval prompt on every search, and the release follows.
