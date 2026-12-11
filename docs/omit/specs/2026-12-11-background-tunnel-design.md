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
- `--notes-only` is passed on by `--hand-over` (`mcp.rs:74-77`), which today rebuilds the arguments from `--door` and `--name` alone and would serve everything.
- It has its own instructions, which name no tool it lacks. So do its replies: where the full server says "call turn_updating_on", or offers setup, this one says plainly what is wrong and that it is fixed on the computer, from Claude, Codex or a terminal.
- It is a flag, not a door. `--door` keeps its meaning, and Codex stays on the full set.
- A search through this server returns notes only. It leaves out past sessions, which `docs/visibility.md` says are never shared or sent and whose secret check is best effort, and everything under `rooms/`, which `docs/rooms.md` says does not leave the machine. A tunnel answers whoever in the OpenAI workspace can use it, which is a wider door than a tool on this computer. `rooms/` is matched in any letter case and left out before results are limited, ranked or judged a gap, and out of all three sources `due` reads (what is due, what was left open, what was lost). `correct` and `confirm` refuse a target under it, by path or by id; `capture` takes no target.
- Notes tagged `no-ai` are returned as every other door returns them today (`docs/visibility.md`). Applying the tag is separate work; until then the page and the connect window say so.
- `confirm` is in the set and rewrites a note's frontmatter, as it does today.

Tests: a session and a room post that match a query are not returned; the list is exactly the seven; each other tool, called by name, is an error and leaves the vault, the stores, the config and `launchctl` untouched, with the test driven from the full list so a new tool is refused until someone adds it on purpose; no text of this server holds the identifier of a tool outside the set that has a `_` in it, nor "setup tool", "tutorial tool", "clients tool", "hours tool" or "share tool" (several tool names are ordinary words, so a bare word search cannot hold); the not set up, updating and stopped replies are pinned whole; `--hand-over --notes-only` serves the seven.

This pull request rewrites `docs/other-tools.md`: it gives the flag, names the first release that has it (until one exists, says it is in the code and not yet in a release). For an earlier release it keeps the command without it and says that ChatGPT then gets every tool. What it says leaves the computer, and who can do what over the tunnel, are rewritten to match.

## Part 2: the tunnel as a login item

A second login item, `nz.omit.brain.tunnel`, runs `tunnel-client` itself. No brain process sits between launchd and it. `service.rs` takes from its caller the label, the arguments, when to restart and what its messages call the item, so the daemon and the tunnel share one path, including the rule about scratch brains. The tunnel restarts after any exit; the daemon keeps its rule of not restarting after a clean one.

It runs:

```
tunnel-client run
  --control-plane.tunnel-id <id>
  --control-plane.api-key file:<data>/tunnel/key
  --mcp.command "<installed brain, quoted by mcp.rs's quote> mcp --door other --notes-only"
  --health.unix-socket <data>/tunnel/health.sock
  --log.level info
  --log.http-raw-unsafe=false
```

- `<data>/tunnel` is a folder only the user can open (0700), and the key file is 0600. The socket is protected by the folder.
- A socket path longer than the system allows (about 103 bytes) stops `tunnel-client` from starting, which launchd would retry for ever. A long `BRAIN_HOME` can do that, so connect refuses it.
- Starts at login, and again if it exits. Output goes to `~/Library/Logs/brain/tunnel.log`.
- `BRAIN_HOME`, when set, goes into the item's environment, as it does for the daemon.
- **One folder.** The item records, in its environment variables, the notes folder the person agreed to, and the server it starts serves no other, checked before any of the seven tools opens anything: after `brain init --vault` elsewhere it answers that ChatGPT has to be connected again, and nothing from the new folder.
- A `BRAIN_HOME` or install path holding `,` or `=` is tried against `tunnel-client`'s `--mcp.command` parser, and refused at connect if it breaks it.
- The item waits 30 seconds between restarts, and `tunnel.log` is cut back at each start once it passes 5 MB, so a tunnel that cannot start neither spins nor fills the disk.
- **Updates.** A loaded tunnel item is restarted where an update is applied: in `brain update`, and in the daemon just before it execs the new binary (`daemon.rs:474-478`). Not on every daemon start, which at login would kill a tunnel launchd is still starting.
- Only `brain start` and connecting start the tunnel. Saying yes to background updating, `brain setup` and `brain init` never do, though they start the daemon: `cli::start` is split so that only the command starts both, and each of the four callers has a test.
- `brain stop` stops the tunnel first, then the daemon. An item that is not loaded is not an error, and the item is disabled either way, so it does not come back at the next login.
- The daemon's own `PATH` as a login item is short and has no Homebrew in it, so it looks for the program at `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`, in that order, and writes the path it found (the link, not what it points to, so `brew upgrade` keeps working). The path never comes from a tool or a request file, since the program is handed the key. Debug builds take an override for tests. If it is not found, nothing is written and brain says how to get it.

## Part 3: connecting and disconnecting

One new tool, `chatgpt`, on the full server only (22 tools), with `connect` (takes the tunnel id), `status` and `disconnect`. `brain connect chatgpt --tunnel-id <id>` and `brain connect chatgpt --off` do the same for a terminal and for tests.

The tunnel id must match `^tunnel_[A-Za-z0-9_-]{8,128}$`, checked by the tool, the command and the daemon. It comes from an AI and is shown in a window and written into a login item, so nothing else gets through.

**Connect.** The tool replies at once that a window is open; it does not wait, since a person may take minutes and Codex waits 60 seconds. The daemon opens one window, with a hidden field:

> **Connect ChatGPT to brain**
> Tunnel: tunnel_...
> ChatGPT will be able to search your notes, add notes, mark one as replaced or still true, and list what is due. What brain answers goes to OpenAI, including notes tagged no-ai. Anyone who can use this tunnel can do the same.
> Paste the tunnel's key, then press Connect.
>
> [Not now] [Connect]

Connect is the default button here, so that paste then Return does what it looks like. An empty field, "Not now", a close or five minutes without an answer is a no. So is anything that is not shaped like a key once its line ending is trimmed (under 20 characters, or holding a space or a control character), so that typing meant for another app is neither written nor sent. The window's text answer is never logged or put in an error. It takes its turn with the daemon's other windows. A login item's window may open behind other apps or refuse a paste: that is tried by hand before this part is built, and if it fails the window is made another way. On Connect the daemon writes the key, writes and loads the item, and keeps what came of it, which `chatgpt` `status` and `brain status` say.

- The request is read, expires, is replaced and is reported lost as a share request is. As with sharing, a count goes up on every request and every disconnect, and a yes to a window that is no longer the latest does nothing.
- The window shows the tunnel id because the request comes from an AI, which can be talked into asking by text it read. Nothing connects without a key the person pastes themselves.
- A request while the tunnel item is loaded in launchd (`launchctl print`), working or not, is refused and says to disconnect first; one waiting out its 30 seconds between restarts is loaded. Over a stopped item it opens the window again and replaces it, so a stop is never a dead end.
- The key is read from the window and goes only to the key file. It is never a tool argument, so it is in no trace.

**Disconnect** needs no window. It voids any connect window still waiting (the window stays on screen until answered or timed out, and its yes does nothing), stops and removes the item and deletes the key file. It works before setup and while the record is updating: its count and its lock are files in `<data>/tunnel`, not rows in the database, and the daemon holds that lock while it writes the key and the item. Its description tells the AI to call it only when the person asks. It says that the plugin in ChatGPT and the key on OpenAI's site are the person's to remove.

On a system other than macOS the tool and the command say that this is macOS only and point to running `tunnel-client` by hand. A daemon older than the tool never reads the request, which is reported lost as a share request is, with the advice to restart brain.

A tunnel started by hand from today's page serves every tool and keeps its key in `~/.openai-tunnel-key`. Connect's reply and the page say to stop it and delete that file.

## Part 4: status

When a tunnel item exists, `brain status` and its JSON say one of four things, read from the socket:

- **connected**: `control-plane` is `ok` and the `mcp` component is not `closed`, with when OpenAI last answered;
- **starting**: either is not yet known, which lasts up to the first long poll, about 30 seconds;
- **not connected**: the key was refused (HTTP 401), and to disconnect and connect again; or the reason `tunnel-client` gives; or that brain's server keeps exiting;
- **stopped**: nothing answers the socket. An answer brain cannot read is "not connected".

Both halves are needed: with a server that exits at once, OpenAI is still answered and `/readyz` still says ready. brain never reads `/readyz`. The socket is read with a plain HTTP/1.0 request and a 2 second limit, which needs no new dependency.

## Proof

- Part 1: the tests above, and `scripts/test.sh`.
- Parts 2 to 4: stubs for `launchctl`, the window and `tunnel-client`. The cases: a scratch brain leaves another's item alone; the item carries no key; the key file and folder modes; a bad tunnel id; refusal when the program is missing or the socket path is too long; a second request while a window is open; disconnect while a window is open, then yes; a yes given twice; `brain update` and the daemon's own update restart a loaded item, and a plain daemon start leaves it alone; after the notes folder changes, none of the seven tools answers from the new one; turning updating on leaves the tunnel stopped; `brain stop` with the daemon not loaded; disconnect leaves nothing; status in each state, including a server that exits at once.
- Against the real `tunnel-client` with a made up key and a scratch brain: the item's exact arguments open no TCP port, and the `--mcp.command` line starts brain from a path with a space in it.
- Live, with the maintainer, on a scratch brain: connect from Codex, check that ChatGPT lists the seven tools and no other, ask it, restart the Mac, ask again, disconnect. The scratch brain is installed under its own `BRAIN_HOME`, its daemon is started again by hand after the restart, and the maintainer's own brain is left stopped or untouched, since it may take the scratch item.

`docs/other-tools.md` also says how to remove a tunnel before removing brain. The count of tools is updated wherever it is written (`docs/install.md`, `mcp.rs`, the pinned test).

## Left to the builder

- How the router is built for the narrow set.
- The window's stand in for a hidden field in tests.

## My calls

- Seven tools, by a flag.
- brain runs no tunnel code; launchd runs OpenAI's program. `brew services` is not used: it reads one shared config file under Homebrew.
- A status page on a private socket instead of any port.
- One window that both asks and takes the key.
- Connected means OpenAI answers and brain's server is up. What ChatGPT's side thinks cannot be read from here.
- A yes to background updating does not reopen ChatGPT's access.
- ChatGPT gets neither past sessions nor room posts, with no switch to turn them on until someone needs one. Codex still gets both.
- macOS only.
- Two pull requests: Part 1, then Parts 2 to 4 with the page.
