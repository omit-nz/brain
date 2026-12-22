# Local web host: the daemon serves brain's views on this computer

Status: design, not built. Revision 2, 22 December 2026. Written against `origin/main` at `105ee05f`, with open PRs 278 (question windows on Windows and Linux), 392 (guided import) and 393 (`brain connect chatgpt`) read as they stood that day. "Changes from rev 1" at the end lists what this revision changed.

brain ships no desktop app. It runs as a background app, and what a person sees of it is a set of local web views in their own browser. The goal is brain fully self serve from those views, with what supports them. This spec is the host: where the views are served, who may see them, the first views, and how later ones plug in.

## Why

A person on Windows today meets brain through a PowerShell line, a console question at the end of the installer (PR 393) and commands. The yes or no window that principle 3 relies on opens on macOS only (`brain_platform::dialog::supported`), so on Windows there is no window at all. A browser is on every computer brain runs on, and a page can do what a console cannot: show what brain is doing, walk a person through setup, connect and import in one place, and take a file by drag and drop.

A page in a browser is also the easiest thing on a computer to reach by mistake: by another program, another user of the computer, or a web site the person has open. This spec is mostly about that.

## Vision

- Serves 3 (no commands for the person). On Windows, where no system window opens yet, a view is where setup, connect and import happen: the installer opens setup, the Start menu entry and the agent's `open_view` tool open status, and every step is a press, not a command. The commands stay for power users and tests.
- Serves 2 (never in the way). The host runs on threads of its own in the daemon, holds no lock on a request's path that a save or a hook waits on, and opens a browser tab only at the end of an install or when the person or their agent asks. If it cannot listen, the daemon runs on without it.
- Serves 5 (local first). The host listens on loopback only, loads nothing from off the computer, and sends nothing anywhere. Every view's code ships inside the signed release.
- Serves 6 (consent comes first). A view changes nothing on a page load; every change is a press. A press never stands in for a yes that needs a window today (below). Note text, room posts and anything another brain wrote is shown as text, never run or rendered as markup.
- Serves 1 (joins what the person already uses). The views run in the person's own browser, and setup points brain at the notes folder they already keep before it offers to make one.
- Serves 8 (say only what a release does). Docs and the views say "from the next release" until the release that carries them.
- Bends 3 in two places. A view opened outside brain's own launch (a bookmark, a typed address) shows no data and says to open it from brain, because a browser alone is not proof of who is at the keyboard; opening from brain is a press, not a command. And where the browser cannot read the launch file, the fallback is an address `brain open` prints in a terminal (below).

## What exists (read on origin/main at 105ee05f)

- `brain daemon` (`crates/brain/src/daemon.rs`): `run()` loops over `serve()` and, after an update, replaces the process with the new release. `serve()` takes `daemon.lock`, then `writer.lock`, then loads the config (`daemon.rs:540-544`) and fails with no config, so a daemon cannot start before setup. `serve()` returns and is called again when the config names another notes folder, and waits in a loop while the notes folder's drive is missing.
- `cli::start` (`cli.rs:2149`) loads the launchd agent on macOS and needs the config too (`cli.rs:2163`). The macOS install starts nothing: `pkg/scripts/postinstall` says the daemon starts when `brain setup` or `brain init` sets up the notes folder. `setup` starts the daemon on a first setup and restarts it when a config was there before (`setup.rs:269-276`).
- The inference server's private channel (`brain_platform::ipc`): a `0600` Unix socket in the data folder, or in a private folder under `/tmp` when the data folder's path is too long to bind in; on Windows a named pipe with a random name, `PIPE_REJECT_REMOTE_CLIENTS` and an access list of the current user alone, its name published in a user only file. The endpoint name is fixed (`infer.sock`, `infer.pipe`). `Server::drop` removes the whole `/tmp` folder it made (`ipc.rs:174-175`), `ipc::clear` takes only the data folder (`ipc.rs:208`), and a Windows pipe read has no deadline (`ipc.rs:448-452`).
- `brain status` (`cli.rs`, `fn status`) prints, or with `--json` writes, the daemon, the models, the index counts, notices, the vault and the version. Its JSON names no plugin and no connected tools. There is no agent `status` tool; the agent tools are the 21 in `mcp.rs`.
- `brain_platform::dialog` opens the one yes or no window, macOS only. PR 278 adds the Windows and Linux windows, with the check that the process's window station is visible. PR 347, which rev 1 named for that check, is closed.
- `brain_platform::service` runs the daemon as a launchd agent on macOS; on Windows and Linux the daemon runs by hand. PR 393 adds `brain_platform::task`, a per user logon task on Windows, and the user only file helpers `write_user_only`, `lock_to_user` and `create_dir_user_only` in `brain_platform::fs`.
- The status page this work seeds from is `tunnel-client`'s, as `scripts/chatgpt-tunnel.ps1` (PR 229) sets it up: the page has no sign in, so on port 8080 any program or user on the computer can read it and change its log level. The script moves it onto a Unix socket in a folder locked to the user, and the docs then have to say it "has no page to open in a browser". Both halves are the lesson: a page with no sign in must not sit on a port, and a page on a socket is no page for a person.
- `crates/brain` is a binary with a small library (`lib.rs`: `brief`, `fence`, `out`, `update`); a module of the binary cannot be reached by the integration tests in `crates/brain/tests/it`.
- `crates/brain-repo-rules` refuses an HTTP client crate (`reqwest`, `hyper` and six more) outside the usage report, keeps the test stub variables (`BRAIN_LAUNCHCTL`, `BRAIN_OPEN`, `BRAIN_AGY`) to debug builds (`fn confined`), and scans what a person reads for dashes and emojis (`nothing_a_person_reads_holds_a_dash_or_an_emoji`).
- `docs/omit/specs/2026-12-10-other-ai-tools-design.md` says brain "opens no port and gains no listener" (lines 15, 48 and 120).

## Container check

Why a web host and not something smaller. The views stay a local web host; this is decided, and the three alternatives fall short as follows.

- **A status page written to a file.** The daemon could write an HTML file and the person open it. It would be stale the moment it was written, a `file:` page cannot ask the daemon anything or send anything back, so setup, connect and import cannot happen in it, and it would still need something to open it. It shows; it cannot do.
- **Native windows.** A window toolkit for each system means three codebases, each signed and tested on its own, and a larger binary that the release signs and every update downloads. brain today has one yes or no window, on macOS, and the Windows and Linux ones are still in review (PR 278). Setup, connect and import need forms, progress and a file drop, which is far past a yes or no. The ask is no desktop app.
- **No views at all.** Commands and agent tools only. A person on Windows with no AI tool connected yet has no agent to ask, so connecting the first tool has to be a command; and nothing shows what brain is doing except `brain status` in a terminal. That leaves principle 3 unmet on the system with the most people.

A browser is already on every computer brain runs on, the views are one set of files for all three systems, and those files ship inside the signed binary. The cost is everything under "Who is at the keyboard" below.

This replaces the "no listener" lines of `docs/omit/specs/2026-12-10-other-ai-tools-design.md` for the loopback views only. Everything else there stands: no listener reachable from off the computer, no OAuth, no relay, and ChatGPT still reaches brain through OpenAI's tunnel, not through this host.

## Design

### What hosts it

The existing daemon. No new process, no service of its own, no window.

**The host lives as long as the process.** `run()` starts the host once, before its loop over `serve()`, and stops it when the process ends. So the host outlives a change of notes folder (`serve()` returning to be called again) and a missing drive (`serve()` waiting), and the status view can say "waiting for your notes folder" while it waits. An update replaces the process, which ends every session (below).

**The daemon can start before setup.** Today it cannot, so on a fresh install nothing could answer `brain open setup`. The order becomes: the daemon takes `daemon.lock`, starts the host and the control endpoint, and, while there is no config, waits for one, checking every 2 seconds. Once the config exists it takes `writer.lock` and opens the notes folder as `serve()` does now. While it waits it holds no `writer.lock`, so a terminal `brain setup` can build the index as it does today. `brain open` may start the daemon with no config: `cli::start` stops requiring the config (it builds the index first only when there is one), so on macOS `brain open` loads the launchd agent before setup too.

**A view never starts or restarts the daemon that serves it.** Setup called from a view runs the same steps as `brain setup` except `cli::start_daemon` and `cli::restart_daemon`: the daemon serving the page sees the new config and goes on into `serve()` itself. A terminal `brain setup` that finds the daemon already waiting leaves it running.

The server is a module of brain's library, `brain::web`, not of the binary, so the integration tests can start it directly. It takes its view table, its route handlers, a clock (`brain_platform::clock::Clock`) and its limits as arguments; the binary passes the real ones in, and tests pass their own. A request never holds `writer.lock` or `daemon.lock` itself: a handler that changes something calls the same function the command uses (`setup`, `connect`, `import::provider::run`), which takes the locks it always took. Work longer than a second (an import, a first index) answers at once with a job, and the page asks for its progress, so no request thread waits on a long lock and the vault watch never waits on a request.

It is a hand written HTTP/1.1 server over `std::net`, not a framework. The repo rule that bars `hyper` outside the usage report stays as it is, a framework would bring a large dependency tree into the process that holds the person's notes, and the server needs very little: `GET` and `POST`, one request a connection, fixed routes, fixed caps.

Its limits hold from the first commit:

- 10 seconds to send the request line and headers, and at most 16 KiB of them.
- 10 seconds without a byte while a body arrives.
- A body cap per route, named in the view table: 1 MiB unless the route says more. Only the import upload says more (4 GiB).
- `Content-Length` is required for a body. `Transfer-Encoding: chunked` (any `Transfer-Encoding`) is refused with 411 or 400, and so is a request with two `Host` or two `Content-Length` headers.
- 16 connections at once, `Connection: close` on every answer.

Another user of the computer can open all 16 connections and hold them for up to 10 seconds each, again and again, so the views stop answering for the person while they do. That user cannot read or change anything this way; it is noted, not closed.

### Bind address: 127.0.0.1, a port the system picks

The host binds `127.0.0.1` and port 0, so the operating system gives it a free port each time the daemon starts. It never binds `0.0.0.0`, `::` or a named interface. A loopback bind is reached only from loopback, so the host does not check the peer address again; a repo rule holds the bind instead.

Why loopback only: a view shows a person's notes, mail and history and can change them. Nothing outside the computer has any business reaching it, and loopback is the one address no other machine can reach and no firewall rule can open. Binding loopback also means Windows asks no firewall question, which it does for a program that listens on a network interface.

Why `127.0.0.1` and not `localhost`: `localhost` can resolve to `::1` or, on a badly set up computer, to something else, and the Host check below is exact. Why IPv4 only: one address is one check, and every supported system has `127.0.0.1`.

Why no fixed port: a fixed port can be taken, by another program or by another user's brain on the same computer, and a bookmark to it would carry no session anyway (below). The port is told to the launcher over the control endpoint each time, never read from a file a stale daemon left.

### Who is at the keyboard

A browser on the same computer is not proof of the person. Another Windows or macOS user of the computer can connect to any loopback port. A web site open in the person's own browser can send requests to `127.0.0.1` (a form post, or a page whose name it points at `127.0.0.1` once loaded, which is DNS rebinding). A program the person runs can too.

What brain can prove is the user account, through the private channel it already has: on Unix a socket file only this user can open, on Windows a named pipe whose access list holds this user alone and refuses remote clients. Only a process running as this user can talk to the daemon there. A browser cannot speak to a Unix socket or a named pipe, which is why `tunnel-client`'s page on a socket was no page at all. So the design joins the two: the private channel proves the user account, and a one time code carries that proof into the browser.

A session proves the user account, not the person. Any program running as the user can ask for a code and get a session, just as it can read the notes folder. That is why a press in a view never stands in for a yes that needs a window today (next section).

1. **Launch.** Something running as the person asks the daemon, over the control endpoint, to open a view: `brain open <view>`, the agent's `open_view` tool (from `brain mcp`, which runs as the person), the Start menu entry (which runs `brain open`), or the installer. The daemon makes a launch code (32 bytes from `getrandom`), good once and for 60 seconds, and answers with the port.
2. **Launch file.** The daemon writes `web/open-<random>.html` in the data folder, readable by this user alone (`write_user_only`: `0600`, or one protected rule for the user's SID). It holds one line: a refresh to `http://127.0.0.1:<port>/<view>#c=<code>`. The launcher hands that file to the person's default browser for `http` (below). So the code is in no command line: another user's `ps` (Linux shows every process's arguments) sees a file name it cannot open. The file is removed once its code is spent, or after 60 seconds, and the folder is emptied when the daemon starts.
3. **Session.** The shell page's `session.js` reads the code from the URL fragment (which a browser never sends to a server or in a `Referer`), removes it from the address bar, and posts it to `/session`. The daemon answers with a session token (32 bytes from `getrandom`) and spends the code. The page keeps the token in `sessionStorage`, which a browser keeps per tab and per origin, port included.
4. **Every data request** carries `Authorization: Bearer <token>`. Without a live token an API route answers 401 with no body.

**Opening the page.** The launcher asks the system for the default browser for `http` (Windows: `AssocQueryStringW` for the `http` scheme; macOS: Launch Services' default application for an `http` URL, then `open -a`; Linux: `xdg-settings get default-web-browser`, then `gio launch` of that desktop file) and starts that browser with the launch file's path. It never hands the file to the system's default for `.html`, since that can be an editor, which would show the code and no page. Tests replace the browser with `BRAIN_BROWSER`, which records its arguments; like `BRAIN_LAUNCHCTL` it is read in debug builds only and joins `fn confined`'s list.

**Where the browser cannot read the launch file.** A browser confined by its packaging (a Linux snap or flatpak) may not read the data folder. When the code is not spent within 60 seconds of the opener running, `brain open` asks the daemon for a fresh code and prints `http://127.0.0.1:<port>/<view>#c=<code>` in the person's own terminal, with "good once, for the next minute". The agent's `open_view` tool never gets the code, the address or the launch file's path: it returns once the opener ran, saying the page was asked for and that if none opened, `brain open <view>` in a terminal opens it. Only `brain open` waits.

**Sessions** live in the daemon's memory only. They end when the daemon stops (an update included), after 8 hours unused, and past 8 live sessions the oldest ends.

**A page whose daemon has gone.** A page left open after its daemon stops can send to whoever takes the port next. So `session.js`, on the first request that fails to connect or answers 401, drops its token, clears every field on the page, stops sending, and says "brain stopped or restarted. Open it again from brain." It never retries with the old token. A secret (the tunnel key) or a file (an import) is sent only straight after a fresh request with the live session was answered; if that fails, nothing is sent.

Why not a cookie: browsers do not keep cookies apart by port, so a cookie set by `127.0.0.1:<port>` is sent to every other server on `127.0.0.1`, including another user's or any development server the person runs. A cookie is also what makes a forged form post from a web site count. A header the page's own script adds is sent only by that page, and a web site cannot add it to a request to another origin without a preflight the host refuses.

Why not a long lived token in a URL: it ends up in history, in a bookmark and in a command line. The launch code is short lived, single use and only ever in a user only file, a fragment, or the person's own terminal.

Every request, before any route:

- **Host** must be exactly `127.0.0.1:<port>`, or the answer is 421 with no body. This is what stops DNS rebinding: a rebound page sends its own name as Host.
- **Origin**, when the browser sends one, must be exactly `http://127.0.0.1:<port>`, or 403. `OPTIONS` is always 403, and no answer carries an `Access-Control-Allow-*` header, so no other origin can read an answer or send the bearer header. The Origin behaviour is tried in Chrome and Edge (the CI browser test); it is untried in Firefox and Safari.
- `/session` takes a launch code and nothing else. It is the only route that changes state without a session.
- `GET` never changes anything. Every change is a `POST` with a session.
- Every answer carries `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'`, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer` and `Cache-Control: no-store`.

The view files (the shell page, `session.js`, each view's HTML, CSS and JavaScript) carry no data and are served without a session, so a page opened from a bookmark can say what to do. They are built into the binary (`include_bytes!`), so the release signature covers them and nothing on disk can swap them. They are plain files with no build step and no packages, and they load nothing from off the computer.

### What a press can and cannot do

A press in a view is the user account asking, not proof of the person. So a press never stands in for a yes that needs a window today: sharing a folder, hours, and recording a call still open the window they open now (macOS today, Windows and Linux with PR 278). A view may show that such a question is waiting and offer a press that asks the daemon to open the window; the yes is given in the window, not the page. What a press can do alone is what a command run as the person can do alone today: setup, connecting a tool, an import, and the fixes `brain status` names.

### The control endpoint

`brain_platform::ipc` takes an endpoint name, and the launcher uses its own, `control`, beside `infer`. So restarting the model server never takes the launcher down, and a launch never queues behind an embed. Each endpoint's server removes only its own socket, and the private `/tmp` folder (used when the data folder's path is too long) only when it is empty; `ipc::clear` takes the endpoint name. Today `Server::drop` removes the whole folder, which would take the other endpoint's socket with it.

The messages, one JSON object each way:

- `{"open": "<view>"}`: the daemon makes a code and the launch file, and answers `{"port": ..., "file": "<path>", "id": "<code id>"}`, or `{"off": "<why views are off>"}`.
- `{"spent": "<code id>"}`: whether that code was spent, so `brain open` knows the page loaded.
- `{"code": "<view>"}`: a fresh code with no launch file, for `brain open` to print when the file was not read. Only `brain open` sends it; `open_view` never does.
- `{"views": null}`: whether views are on, and if not, why, for `brain status`.

A client sets a deadline on every read: 5 seconds. On Unix the socket's read timeout does it. On Windows the pipe has none today (`ipc.rs:448-452`), so the control client reads on a thread of its own and gives up when the deadline passes.

An older daemon has no control endpoint. When `daemon.lock` is held but the endpoint is not found, `brain open` and `open_view` say "brain is running an older release: restart brain", not "brain is not running".

### Views that ship first

**1. Status.** What `brain status` says, as a page: the daemon, the models, the index (built, building and how far), the notes folder and counts, notices waiting, and the version. It is read only, asks the daemon every 5 seconds while the tab is visible, and has one button per notice that has a fix (each the same action the matching command takes, behind a press). It reads through one gather function that `brain status` also prints from, so the two never disagree.

New beyond `brain status --json`, and added to it in the same task so the two still agree: whether the plugin is written (today in the text output only), which AI tools are connected, whether views are on and why not, "waiting for setup" and "waiting for your notes folder" while the daemon waits, and the ChatGPT tunnel line once PR 393 lands. Before setup the page says brain is not set up and offers the setup view.

The seed is `tunnel-client`'s status page: what a page about a running thing should show, on a footing only this user can reach.

**2. Setup, connect and import, one flow.** Three steps on one page, each with a skip. The step reached is kept in its own file, `web/setup-view.json`, not in `setup.json`: a released process that rewrites `setup.json` drops a field it does not know, which would lose the step.

- *Setup.* The notes folder: the folders brain finds that look like notes (what `brain setup` already looks for), the one it would make, or a path typed in. A browser cannot hand a page a folder's path, so there is no folder picker. The press runs setup as `brain setup --auto` does, without starting or restarting the daemon (above), and the page shows the index building.
- *Connect.* Each AI tool brain finds on the computer (Claude Code, Claude Desktop, Codex, Gemini CLI, Antigravity, ChatGPT), with what connecting does in one line and a Connect press that runs the same `connect` code. ChatGPT is PR 393's flow moved from the console to the page: the plan question first and a stop on any plan off the list, the two links only the person's browser can follow, then the tunnel id and the key in a password field. The key is sent only after a fresh answered request, goes to the daemon in a `POST` body over loopback, is stored as PR 393 stores it, and is never sent back, logged or shown again.
- *Import.* PR 392's guided screens: where to request each export, then the file. The person drops the export onto the page or picks it; the page streams it to `/api/import/upload` (cap 4 GiB, `Content-Length` required, refused up front when the disk lacks room), the daemon writes it to `web/uploads/` through a streaming user only write (`brain_platform::fs::write_user_only_from`, a reader to a user only file under a temporary name with a byte cap, renamed when complete), runs `import::provider::run` on it, and removes its copy when the import ends, done or failed. The person's own export file is never touched.

This flow replaces the console offer PR 393 adds to `scripts/install.ps1`: the installer starts the daemon and runs `brain open setup`, once, when a person is at a visible desktop (the window station check in PR 278), and not when brain is already set up. A terminal `brain setup` and PR 392's terminal guided import stay for power users and tests.

### How a later view plugs in

A view is one entry in the view table the binary passes to `brain::web`: a name (its path), its files, and the API routes it may call, each marked read or change and each with its body cap. The host serves only what the table names; a path not in it is 404. Adding a view is adding an entry, its files and its handlers, with no change to the host, the session or the checks.

Dashboard blocks from the omit portal come in this way. A block's code is copied into brain's repository and ships inside the signed release, like every other view; it is never fetched from the portal when the page runs, because a page that loads code from a server can be changed by that server after the person said yes to it. Its data comes from the daemon's routes. A block that needs something from the portal (a team's numbers) gets it through a route whose daemon side does the fetch, under that feature's own consent and its own spec, so the page's `connect-src 'self'` never widens. Extensions (`plugins/<name>/`) cannot add views.

### Windows first, then macOS and Linux

The order follows the gap: Windows is where no window opens today.

- **Windows.** The daemon must run from logon with no console window. Task 0 does that with PR 393's `brain_platform::task`. The installer adds a Start menu entry, "brain", that runs `brain open` (status, or setup while brain is not set up), and opens setup once at the end of an install.
- **macOS.** The install starts nothing today; `brain setup` loads the launchd agent. With this work `brain open` loads it before setup too (above), and `brain.pkg`'s postinstall runs `brain open setup`. The yes or no window stays as it is for the questions it asks today.
- **Linux.** The daemon has no service. Where `brain open` finds no daemon and no service, it starts `brain daemon` as a detached process of this login, which runs until logout or `brain stop`. A user service is a later piece of work.

### Failure cases

- **Port taken.** The host asks the system for a free port, so no other program can hold its port first. If binding fails at all (no loopback, a security product refusing the bind, every port in use), the daemon runs on without views and says why once in its log. `brain status` and `brain open` name why views are off. Nothing else in the daemon waits or stops.
- **Daemon down.** `brain open` and `open_view` cannot reach the control endpoint and `daemon.lock` is free. They start the daemon (the launchd agent on macOS, the logon task on Windows, a detached `brain daemon` on Linux) with or without a config, and wait up to 10 seconds; if it is still not up, they say "brain is not running" and why it did not start. A page already open drops its session on the first failed request (above).
- **Older daemon.** `daemon.lock` is held but there is no control endpoint: "brain is running an older release: restart brain".
- **Browser blocked or missing.** No default browser for `http`, or an opener that fails: `brain open` and `open_view` say "brain could not open your browser" with the reason. The opener ran but the code was not spent within 60 seconds: `brain open` prints a fresh address with its code in the terminal (above); `open_view` has already returned.
- **Stale or foreign server.** The port comes from the live daemon over the control endpoint, so the launcher never sends a code to a port a dead daemon used. If the daemon dies between answering and the browser loading the page, and another program takes that port in that moment, that program gets a code it cannot spend anywhere and could show a page of its own. That gap is milliseconds and needs a program already watching for it; it is noted, not closed.
- **Two users, one computer.** Each user's daemon has its own port, control endpoint and sessions, and a tab pointed at another user's port gets the view files and no data. But a page left open after this user's daemon stopped could send to another user's daemon, or any program, that takes the port; what it sends is only what the page sends before its first failed request, and that is never a secret or a file (above).

### What a person must do themselves

- Approve the install (Windows SmartScreen, macOS Gatekeeper), as today.
- Press through setup, connect and import, or skip them.
- Answer in the window, not the page, for sharing a folder, hours and recording.
- For ChatGPT, still do on OpenAI's and ChatGPT's own pages what PR 393 lists: make the tunnel and a restricted key, add the custom server in ChatGPT, paste the custom instructions. The connect step links to each and says which comes back to the page.
- Request each export from ChatGPT, Claude or Gemini and wait for it to arrive; brain cannot do that for them.
- Open a view from brain (Start menu, the agent, `brain open`), not from a bookmark. A bookmark opens a page that says this. Where the browser cannot read the launch file, open the address `brain open` prints.
- On Linux, run `brain open` once per login, or `brain daemon` by hand, until a user service exists.

### Security review notes

Against `SECURITY.md`:

- **What brain sends** does not change: the host sends nothing off the computer and adds no outbound host. `SECURITY.md` gains a "What brain listens on" section: `127.0.0.1`, a port the system picks, a session only from brain's private channel, and the checks above.
- **Integrity of every update** now covers the views: their files are in the signed binary, never on disk or fetched.
- **Not done yet** gains three lines: the HTTP parser has caps and tests but is not yet fuzzed (principle 4 puts hardening after the feature is complete; a fuzz target comes with the hardening pass), the Origin check is untried in Firefox and Safari, and the views have not had an outside review.

Threat table, against `VISION.md`:

| Who | What they can do | What stops the rest |
|---|---|---|
| Another user of the computer | Connect to the port, fetch the view files, hold all 16 connections | No launch code: the control endpoint and the launch file are this user's alone; loopback traffic needs administrator rights to read |
| A web site in the person's browser | Send a request to the port, learn that brain is installed | Host check (rebinding), Origin check, no CORS, bearer header (no cookie to ride), `frame-ancestors 'none'` |
| Whoever takes the port after the daemon stops | Receive what a page left open sends | The page drops its token and stops on the first failed request; a secret or a file goes only after a fresh answered request |
| A browser extension with access to every site | Read the page, like any page | Not stopped. The docs say so, as they would for any web app |
| A program running as the person | Get a session, as it can read the notes folder | A press never stands in for a window's yes; otherwise out of scope, the same boundary as every file brain keeps |
| Text in a note, a room post, another brain's words | Try to run as code in a view | Views set `textContent` only; a repo rule refuses `innerHTML` and its kin in view files; CSP refuses inline script |
| A leaked launch code | Open one session | Good once, for 60 seconds, only in a user only file, a fragment, or the person's own terminal |
| A leaked session token | Read and change for up to 8 hours | Only in one tab's `sessionStorage`, never in a URL, a cookie or a log; ends when the daemon stops |

A secret typed into a view (the tunnel key) is held to PR 393's rules: user only file, in no command line, log, status or answer.

### Old releases

The host writes only new names in the data folder (`web/`, including `web/setup-view.json`), which no released process reads. `setup.json` gains nothing. No config key is added. A released `brain open` does not exist; a released daemon has no control endpoint and is named as older (above).

### Rules, and the test that holds each

| Rule | Test |
|---|---|
| Listens on `127.0.0.1` alone | `the_web_host_listens_on_loopback_alone`; repo rule `no_listener_binds_anything_but_loopback` |
| Host must be `127.0.0.1:<port>` | `a_request_for_another_host_is_refused` |
| Origin must be the host's own; no preflight, no CORS | `a_request_from_another_origin_is_refused`, `a_preflight_is_refused` |
| No chunked body, no repeated Host or Content-Length | `a_chunked_body_is_refused`, `a_repeated_host_or_length_is_refused` |
| Header and body time limits, body cap per route, connection cap | `a_request_past_the_header_cap_is_refused`, `a_slow_header_is_dropped`, `a_stalled_body_is_dropped`, `a_body_past_its_routes_cap_is_refused`, `connections_past_the_cap_are_refused` |
| Every answer carries the security headers | `every_answer_carries_the_security_headers` |
| Only views in the table are served | `a_view_not_in_the_table_is_not_served` |
| `GET` changes nothing | `no_get_changes_anything` |
| An API route without a live session gets 401 and nothing else | `an_api_request_without_a_session_gets_nothing` |
| View files carry no data | `the_view_files_are_the_same_with_and_without_a_session` |
| A launch code works once, for 60 seconds | `a_launch_code_works_once`, `a_launch_code_expires_after_a_minute` |
| A launch code comes only over the control endpoint | `a_launch_code_is_given_only_over_the_private_channel` |
| The launch file is this user's alone and goes once spent | `the_launch_file_is_this_users_alone_and_goes_once_used` |
| No secret is in the browser's command line | `the_browser_is_opened_with_no_secret_in_its_arguments` |
| Sessions end with the daemon, after 8 hours unused, past 8 | `a_session_ends_when_the_daemon_stops`, `an_unused_session_ends`, `a_ninth_session_ends_the_oldest` |
| A page drops its token and stops on the first failure; a secret or file follows only a fresh answer | `session_js_drops_its_token_on_a_failed_request`, `session_js_sends_no_secret_without_a_fresh_answer` |
| Each endpoint removes only its own socket | `dropping_one_endpoint_leaves_the_other_in_a_deep_data_folder` |
| The daemon starts with no config, serves views, and waits for setup | `the_daemon_serves_views_before_setup`, `the_daemon_opens_the_notes_once_setup_writes_the_config` |
| The host outlives a change of notes folder | `the_host_outlives_a_change_of_notes_folder` |
| Setup from a view does not start or restart the daemon | `setup_from_a_view_leaves_its_daemon_running` |
| A host that cannot listen leaves the daemon running and says why | `the_daemon_runs_on_when_the_web_host_cannot_bind`, `brain_status_says_why_views_are_off` |
| Launch with the daemon down, an older daemon, or the browser not taking the page | `brain_open_starts_the_daemon_or_says_it_cannot`, `brain_open_names_an_older_daemon`, `brain_open_prints_a_fresh_address_when_the_page_did_not_load` |
| The agent's tool gets no code, address or path | `the_open_view_tool_returns_no_code_address_or_path` |
| A request never holds the watch | `a_long_import_does_not_hold_a_save` |
| Status view and `brain status --json` agree | `the_status_view_says_what_brain_status_says` |
| Setup, connect and import in the view do what the commands do | `setup_in_the_view_writes_what_brain_setup_writes`, `connect_in_the_view_runs_the_same_connect`, `a_skipped_step_resumes_where_it_was_left` |
| A press never answers a window's question | `a_view_cannot_answer_a_share_hours_or_record_question` |
| A key typed in a view is never echoed or logged | `a_key_typed_in_a_view_is_never_echoed_or_logged` |
| An upload is user only and removed when its import ends | `a_streamed_write_is_user_only_and_capped`, `an_upload_is_removed_when_its_import_ends` |
| Views write no markup from data | repo rule `views_write_no_html_from_data`; browser test `a_note_title_with_markup_shows_as_text` |
| Views load nothing from off the computer | repo rule `views_load_nothing_from_off_the_computer` |
| View files hold no dash or emoji | `nothing_a_person_reads_holds_a_dash_or_an_emoji`, widened to the view files |
| `BRAIN_BROWSER` is read in debug builds only | `fn confined`'s list gains it |
| The installer opens setup instead of asking at the console | `install_opens_setup_instead_of_asking_at_the_console` (`install.test.ps1`) |
| A real browser renders the status view from a launch | `the_status_view_renders_in_a_real_browser` (`scripts/web-views.test.py`) |

How the tests hold it:

- The Rust tests are in `crates/brain/tests/it/web.rs` and `crates/brain-platform/tests/it/web.rs`. They start `brain::web` directly with a test view table and talk HTTP over a raw `TcpStream`, so no HTTP client crate is needed.
- **Timing.** Code and session expiry read the clock `brain::web` is given; the tests pass `FixedClock` and move it (60 seconds, 8 hours). The header, body and connection limits are a `Limits` value `brain::web` is given; the tests pass limits in milliseconds. The launcher's waits (10 seconds for a daemon, 60 seconds for a page) are read from `BRAIN_OPEN_WAIT_MS` in debug builds only, which joins `fn confined`'s list.
- **`the_browser_is_opened_with_no_secret_in_its_arguments`** reads the code out of the launch file the daemon wrote and asserts that no argument the `BRAIN_BROWSER` stub recorded contains it, or the address with it.
- **`a_launch_code_is_given_only_over_the_private_channel`** asserts that the count of codes the host has made stays at zero after a request to every route in the view table and to `/session`, each with and without a session, and that one message on the control endpoint makes it one.
- **Repo rules.** Each rule has a test that plants a bad file in a temporary tree (a `0.0.0.0` bind, an `innerHTML` in a view file, a script from `https://`) and asserts the rule finds it, and the live rule asserts it read at least one file, so a rule pointed at the wrong folder fails.
- **`session.js`** is tested with Node's built in test runner (`node --test`, no packages), with `fetch` and the page replaced: `scripts/web-views.test.mjs`, run by CI's `scripts` job.
- The one real browser test runs the headless Chrome or Edge that GitHub's hosted runners carry, on all three systems, with `--dump-dom` on a launch file, and checks the rendered status.

## Not in this spec

- A desktop app, a tray icon, a native window.
- Reaching the views from another computer or a phone. That needs its own spec: transport, pairing and a threat model of its own.
- Portal dashboard blocks themselves (the contract above is in this spec; the blocks are not).
- A Linux user service for the daemon.
- Fuzzing the parser (the hardening pass).

## Open

1. **Hand written HTTP, or a small server crate?** Recommendation, taken: hand written, for the reasons under "What hosts it". If the parser grows past 400 lines, revisit before adding to it.
2. **The console flash on Windows.** `brain.exe` is a console program, so a Start menu entry that runs it flashes a console. Recommendation, taken: the entry starts it minimised for now; a small windowless launcher is later work.
3. **Should the daemon open setup by itself when it finds brain not set up?** Recommendation, taken: no. A tab that opens on its own is in the way (principle 2). The installer opens it once, and the agent's existing setup offer gains "or open setup in your browser", which calls `open_view`.
4. **PR 393's console question.** This flow replaces it. Recommendation, taken: PR 393 lands as it is; task 7 removes the console question and keeps `brain connect chatgpt` for power users.
5. **Testing `session.js`.** Recommendation, taken: Node's built in test runner, which every hosted runner has, with no packages in the repository. Python's standard library has no WebSocket client, so driving a browser's DevTools from it, which rev 1 offered, is dropped.
6. **A Linux daemon started by `brain open`.** Recommendation, taken: a detached process for the login, until a user service exists, so `brain open setup` works on a fresh Linux install with nothing else.

## Tasks

Each task is at most 800 lines of source, JavaScript and HTML included, tests not counted. In this order; each names what it depends on and the tests that fail on the code before it. Tasks 1 to 4 depend on no open PR: task 1 copies PR 393's user only file helpers as they are there, and whichever of task 1 and PR 393 merges second drops its copy.

| # | Task | Source lines, about | Depends on | Tests that fail on the old code |
|---|---|---|---|---|
| 0 | The daemon runs from logon on Windows with no console window, through `brain_platform::task`; `brain start` and `brain stop` work on Windows | 350 | PR 393 | `start_on_windows_registers_the_logon_task`, `the_logon_task_runs_the_daemon_with_no_window` |
| 1a | `brain_platform::fs`: `write_user_only`, `lock_to_user`, `create_dir_user_only` copied from PR 393; `ipc` takes an endpoint name, each endpoint removes only its own socket and an empty private folder, `clear` takes the name, the Windows control read gets a deadline | 350 | none | `dropping_one_endpoint_leaves_the_other_in_a_deep_data_folder`, `a_user_only_file_and_its_folder_are_this_users_alone`, `a_pipe_read_gives_up_at_its_deadline` |
| 1b | `brain_platform::web::listen` (`127.0.0.1`, port 0); `brain_platform::browser`: the default browser for `http` on each system, started with a file, stubbed by `BRAIN_BROWSER` in debug builds | 400 | 1a | `the_web_host_listens_on_loopback_alone`, `the_default_browser_for_http_is_found`, `brain_browser_is_read_in_debug_builds_only`; repo rule `no_listener_binds_anything_but_loopback` and its planted file test |
| 2 | `brain::web` in the library: parser, limits, chunked and repeated header refusal, Host and Origin checks, security headers, the view table with per route caps, embedded files; started by tests with their own table, clock and limits | 700 | 1b | `a_request_for_another_host_is_refused`, `a_request_from_another_origin_is_refused`, `a_preflight_is_refused`, `a_chunked_body_is_refused`, `a_repeated_host_or_length_is_refused`, `a_request_past_the_header_cap_is_refused`, `a_slow_header_is_dropped`, `a_stalled_body_is_dropped`, `a_body_past_its_routes_cap_is_refused`, `connections_past_the_cap_are_refused`, `every_answer_carries_the_security_headers`, `a_view_not_in_the_table_is_not_served`, `no_get_changes_anything`; repo rules `views_write_no_html_from_data` and `views_load_nothing_from_off_the_computer` with their planted file tests; the dash and emoji scan widened |
| 3a | The daemon before setup: `run()` takes `daemon.lock`, starts the host and the control endpoint once, waits for a config before `writer.lock`; `cli::start` without a config; the control messages; "views: off" in `brain status`; the older daemon line | 600 | 2 | `the_daemon_serves_views_before_setup`, `the_daemon_opens_the_notes_once_setup_writes_the_config`, `the_host_outlives_a_change_of_notes_folder`, `the_daemon_runs_on_when_the_web_host_cannot_bind`, `brain_status_says_why_views_are_off`, `brain_open_names_an_older_daemon` |
| 3b | Sessions and launch: codes and tokens from `getrandom`, the launch file, `/session`, the bearer check, the shell page and `session.js`, `brain open` with its waits and printed fallback | 650 | 3a | `an_api_request_without_a_session_gets_nothing`, `the_view_files_are_the_same_with_and_without_a_session`, `a_launch_code_works_once`, `a_launch_code_expires_after_a_minute`, `a_launch_code_is_given_only_over_the_private_channel`, `the_launch_file_is_this_users_alone_and_goes_once_used`, `the_browser_is_opened_with_no_secret_in_its_arguments`, `a_session_ends_when_the_daemon_stops`, `an_unused_session_ends`, `a_ninth_session_ends_the_oldest`, `session_js_drops_its_token_on_a_failed_request`, `session_js_sends_no_secret_without_a_fresh_answer`, `brain_open_starts_the_daemon_or_says_it_cannot`, `brain_open_prints_a_fresh_address_when_the_page_did_not_load` |
| 4 | Status view: one gather function for `brain status`, `--json` and `/api/status`, with the plugin, connected tools and views lines; the view's files; the `open_view` agent tool; the real browser test in CI | 600 | 3b | `the_status_view_says_what_brain_status_says`, `the_open_view_tool_returns_no_code_address_or_path`, `a_note_title_with_markup_shows_as_text`, `the_status_view_renders_in_a_real_browser` |
| 5 | Setup and connect steps: folder choice, setup as a job that never starts or restarts the daemon, `web/setup-view.json`, each tool's connect, ChatGPT's form on PR 393's code, the window questions left to the window | 750 | 4, PR 393 | `setup_in_the_view_writes_what_brain_setup_writes`, `setup_from_a_view_leaves_its_daemon_running`, `connect_in_the_view_runs_the_same_connect`, `a_key_typed_in_a_view_is_never_echoed_or_logged`, `a_skipped_step_resumes_where_it_was_left`, `a_view_cannot_answer_a_share_hours_or_record_question` |
| 6 | Import step: PR 392's screens as a view, `brain_platform::fs::write_user_only_from` for the streamed upload, the import as a job, the upload removed after | 550 | 5, PR 392 | `a_streamed_write_is_user_only_and_capped`, `an_upload_is_removed_when_its_import_ends`, `a_long_import_does_not_hold_a_save` |
| 7 | Windows install: `install.ps1` starts the daemon and opens setup in place of PR 393's console question, at a visible desktop only; the Start menu entry; `docs/install.md`, `SECURITY.md` "What brain listens on", `ARCHITECTURE.md`, and the other AI tools spec's listener lines | 250 | 0, 5, PR 393, PR 278 | `install_opens_setup_instead_of_asking_at_the_console` |
| 8 | macOS: `brain.pkg` postinstall opens setup; the browser test and launch tests run on the macOS runner | 120 | 4 | `postinstall_opens_setup` (`postinstall.test.sh`) |
| 9 | Linux: a detached daemon from `brain open` where no service exists, docs | 150 | 3b | `brain_open_on_linux_starts_a_daemon_for_the_login` |

Every test above fails on `origin/main` at `105ee05f` because the module, route, command, message or script step it calls does not exist yet; each task's PR shows that failure on its parent commit.

## Changes from rev 1

- The daemon can start before setup and serves the views while it waits for a config; `brain open` may start it with no config. Rev 1 said macOS already runs the daemon from login; the install starts nothing, setup loads the agent.
- The host is started once by `run()`, outlives a change of notes folder or a missing drive, and setup from a view never starts or restarts the daemon serving it.
- `brain status` and `brain open` name why views are off; rev 1 named an agent `status` tool, which does not exist.
- `brain::web` is a library module taking its view table, handlers, clock and limits, so integration tests start it directly.
- Added "Container check", and why the views stay a local web host.
- `ipc` endpoints by name, each removing only its own socket; `clear` takes the name.
- Limits: 10 seconds for headers, 10 seconds without a byte for a body, a body cap per route, no chunked encoding, no repeated Host or Content-Length. The peer address check is dropped: the loopback bind and its repo rule hold it.
- The control messages, the older daemon line, the Windows read deadline, and `open_view` returning once the opener ran.
- The page is handed to the default browser for `http`, not the default for `.html`.
- A session proves the user account, not the person; a press never stands in for a window's yes.
- `brain open` prints a fresh address in the terminal where the browser cannot read the launch file; the agent's tool never gets a code, address or path.
- A page drops its token on the first failed request, and a secret or a file goes only after a fresh answered one. The two users claim is narrowed to match.
- Status lists what is new beyond `brain status --json`.
- The setup step is kept in `web/setup-view.json`.
- Each task names what it depends on; tasks 1 to 4 wait on no open PR. The window station check is PR 278's. The reference to a background app plan is dropped.
- This spec replaces the other AI tools spec's "no listener" lines for loopback views only.
- Task 6 names a streaming user only write in `brain_platform::fs`.
- Tests: the browser arguments test moves to task 3b and compares with the code in the file; each repo rule has a planted file test and asserts it read files; the shell page and `session.js` are in task 3b; each timing test names its clock or knob; `BRAIN_BROWSER` is debug only; codes and tokens come from `getrandom`; the view files join the dash and emoji scan; `session.js` is tested with Node's own runner.
- Another user can hold all 16 connections; Origin is untried in Firefox and Safari; the VISION.md table is a threat table.
- Tasks 1 and 3 were split (1a, 1b, 3a, 3b) after estimating them again.
