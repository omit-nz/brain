# brain keeps the ChatGPT tunnel running, and ChatGPT gets the note tools only

Status: design, 11 Dec 2026. Nothing here is built.

## Intent

A person who asks their own brain from ChatGPT should not have to keep a terminal window open. Today ChatGPT reaches brain only while `tunnel-client run` is running by hand, and closing the window or logging out stops it (`docs/other-tools.md`). While that is so, ChatGPT is a trial.

An always on tunnel also raises what is at stake. brain asks for no sign in of its own, so whoever can use the tunnel can use every tool the server offers. The maintainer, 11 Dec 15:02, accepting a server that offers the note tools only: "ye that seems a fine compromise. the hooks and programmatic/mechanical checks are what keeps it properly safe". So the limit is enforced by the server, never by wording in a prompt.

## Vision

- **1, joins what the person already uses.** They keep ChatGPT, and OpenAI's own tunnel.
- **3, no commands for the person.** The normal path is to ask their AI to connect ChatGPT, then one window.
- **5, local first.** brain opens no port and gains no listener. The tunnel's own status page moves off the network, onto a socket only that user can open.
- **6, consent.** Nothing starts until the person has read what leaves, in a window brain opens, and pasted their own key into it.
- **8, say only what a release does.** `docs/other-tools.md` changes only for what the proof shows.
- **9, model agnostic.** The note tool server is not tied to OpenAI; any tool that should get notes and nothing else can run it.

## What exists (read on 221e09e9)

- The MCP server has 21 tools, the same at every door (`crates/brain/src/mcp.rs:897`). `--door` changes only what is counted (`mcp.rs:529`, `884`). The instructions name `share`, `share_off` and the `setup` tool (`mcp.rs:82-91`), and some replies name `turn_updating_on` (`mcp.rs:135`, `139`).
- The daemon is a login item, `nz.omit.brain`, macOS only. Starting, stopping, restarting and the rule that a scratch brain never takes another's item are in `crates/brain-platform/src/service.rs`. The label is a constant (`service.rs:9`). Tests stub `launchctl` with `BRAIN_LAUNCHCTL`.
- A window asks yes or no and nothing else (`crates/brain-platform/src/dialog.rs`). The MCP server opens none: a tool leaves a request and the daemon opens the window, as `share` does (`daemon.rs:185-228`).
- A running MCP server keeps running the old binary after an update, and a database a newer brain has migrated refuses it (`crates/brain-index/src/db.rs:36-37`). The daemon updates itself by exec, without `launchctl` (`daemon.rs:470-478`).

## What `tunnel-client` 0.0.22 does (tried on a Mac with a made up key and no account)

- It serves a status page with no sign in, by default on `127.0.0.1:8080`, and no flag turns it off. Its routes include changing the log level and starting Codex. `--health.listen-addr 127.0.0.1:0` only moves it to another port. With `--health.unix-socket <path>` it opened no TCP port at all.
- At `info` it logs no tool names, arguments or results. It does log the whole `--mcp.command` line, and what the server writes to stderr passes through.
- The server it starts inherits its whole environment, including a key given in a variable. A key given as `file:<path>` is not in the environment.
- With the network unreachable it stays up, and `/healthz` and `/readyz` still answer ready. `/health?details=true` reports the `control-plane` component as `degraded`, and `/metrics` has `commands_poll_last_successful_timestamp_seconds`.
- With no key it exits 1.

## Goals

- Once connected, ChatGPT reaches brain whenever the person is logged in and the computer is awake, across restarts and brain's updates.
- Connecting takes one request to their AI and one window.
- Through the tunnel, only seven tools exist.
- brain says truthfully whether the tunnel is connected.
- Disconnecting leaves no login item and no key.

## Non-goals

- Creating the tunnel or the key. Those stay clicks on OpenAI's site, as does adding the server in ChatGPT.
- Installing or updating `tunnel-client`.
- A listener, sign in or relay in brain.
- Hooks. ChatGPT has none. Codex hooks are separate work.
- Narrowing Codex or Claude. They run on the person's computer as the person.
- Windows and Linux. The `tunnel-client` command by hand still works there.

## Anti-goals

- A limit that holds only because a prompt or a description asks for it.
- An open port, even on `127.0.0.1`.
- The key in a login item, a variable, an argument, a chat or a log.
- Status that says connected when OpenAI cannot be reached.

## Part 1: the note tool server (ships first, alone)

`brain mcp --notes-only` serves exactly:

`search_my_brain`, `search_company`, `capture`, `correct`, `confirm`, `due`, `report_miss`.

- The other tools are not listed, and a call to one by name is refused by the server and changes nothing.
- It has its own instructions, which name no tool it lacks. So do its replies: where the full server says "call turn_updating_on", or offers setup, this one says plainly what is wrong and that it is fixed on the computer, from Claude, Codex or a terminal.
- It is a flag, not a door. `--door` keeps its meaning, and Codex stays on the full set.
- What a search returns does not change: it still includes room posts that are notes in the vault, and past sessions where those are on. The tools that post, share, manage clients and hours, or change settings are what is gone.
- `confirm` is in the set and rewrites a note's frontmatter, as it does today.

Tests: the list is exactly the seven; each other tool, called by name, is an error and leaves the vault, the stores, the config and `launchctl` untouched, with the test driven from the full list so a new tool is refused until someone adds it on purpose; no instruction, description or reply of this server names a tool outside the set, in each of the not set up, updating and stopped states.

`docs/other-tools.md` adds the flag to the command it gives.

## Part 2: the tunnel as a login item

A second login item, `nz.omit.brain.tunnel`, runs `tunnel-client` itself. No brain process sits between launchd and it. `service.rs` takes the label and the arguments from its caller, so the daemon and the tunnel share one path, including the rule about scratch brains.

It runs:

```
tunnel-client run
  --control-plane.tunnel-id <id>
  --control-plane.api-key file:<data>/tunnel/key
  --mcp.command "'<installed brain>' mcp --door other --notes-only"
  --health.unix-socket <data>/tunnel/health.sock
  --log.level info
  --log.http-raw-unsafe=false
```

- `<data>/tunnel` is a folder only the user can open (0700), and the key file is 0600. The socket is protected by the folder.
- Starts at login, and again if it exits. Output goes to `~/Library/Logs/brain/tunnel.log`.
- `BRAIN_HOME`, when set, goes into the item's environment, as it does for the daemon.
- **Updates.** The daemon restarts a loaded tunnel item every time the daemon starts. An update restarts the daemon, by `launchctl` or by exec, so the server is replaced on both paths with no rule of its own.
- `brain stop` stops both. `brain start` starts the tunnel again if its item exists.
- If `tunnel-client` is not found, nothing is written and brain says how to get it. The path found is written into the item whole, since launchd gives a login item a short `PATH`.

## Part 3: connecting and disconnecting

One new tool, `chatgpt`, on the full server only, with `connect` (takes the tunnel id) and `disconnect`. `brain connect chatgpt --tunnel-id <id>` and `brain connect chatgpt --off` do the same for a terminal and for tests.

**Connect.** The tool leaves a request and the daemon opens one window, with a hidden field:

> **Connect ChatGPT to brain**
> Tunnel: tunnel_...
> ChatGPT will be able to search your notes and add to them, through OpenAI. What a search finds goes to OpenAI. Anyone who can use this tunnel can do the same.
> Paste the tunnel's key.
>
> [Not now] [Connect]

"Not now" is the default, and a close or five minutes without an answer is a no. On Connect, brain writes the key, writes and loads the item, and does not report success until the control plane has answered a poll. If it has not within a short wait, the item stays and the reply says what `tunnel-client` reports.

- The window shows the tunnel id because the request comes from an AI, which can be talked into asking by text it read. Nothing connects without a key the person pastes themselves.
- A request while a tunnel is already connected is refused, and says to disconnect first.
- The key is read from the window and goes only to the key file. It is never a tool argument, so it is in no trace.

**Disconnect** needs no window. It stops and removes the item and deletes the key file. It says that the plugin in ChatGPT and the key on OpenAI's site are the person's to remove.

## Part 4: status

`brain status` gains one line when a tunnel item exists, from the socket: connected, with when OpenAI last answered; or not connected, with `tunnel-client`'s reason; or not running. It never reads `/readyz`. `brain stop` and a disconnected brain show nothing or "stopped", never connected.

## Proof

- Part 1: the tests above, and `scripts/test.sh`.
- Parts 2 to 4: stubs for `launchctl`, the window and `tunnel-client` (debug builds only, as the others are). The cases: a scratch brain leaves another's item alone; the item carries no key; the key file and folder modes; refusal when the program is missing; the daemon's start restarts a loaded item; disconnect leaves nothing; status for each of the three states.
- Against the real `tunnel-client` with a made up key and a scratch brain: the item's exact arguments open no TCP port, and the `--mcp.command` line starts brain from a path with a space in it.
- Live, with the maintainer, on a scratch brain: connect from Codex, ask ChatGPT, restart the Mac, ask again, disconnect.

## Left to the builder

- How the router is built for the narrow set.
- The window's stand in for a hidden field in tests.
- How long connect waits for the first poll.
- Whether `tunnel.log` needs a size limit: while offline it logs each retry, and how far the retry backs off was not seen.

## My calls

- Seven tools, by a flag.
- brain runs no tunnel code; launchd runs OpenAI's program. `brew services` is not used: it reads one shared config file under Homebrew.
- A status page on a private socket instead of any port.
- One window that both asks and takes the key.
- Past sessions stay in what a search returns. Taking them out would make ChatGPT's answers poorer than Codex's, and the window says that what a search finds goes to OpenAI.
- macOS only.
- Two pull requests: Part 1, then Parts 2 to 4 with the page.
